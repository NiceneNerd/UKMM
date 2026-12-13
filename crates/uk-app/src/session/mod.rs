//! Owns mod state between the core (`uk-manager`) and any frontend.
//!
//! Frontends dispatch [`Command`]s, read an immutable [`Snapshot`], and receive [`Event`]s. One
//! mutating job runs at a time on a worker thread. A panic in a job becomes
//! `Event::JobDone(Err(..))`, so the frontend stays alive.

mod command;
mod event;
mod handlers;
mod snapshot;
#[cfg(test)]
mod tests;

use std::{
    panic::AssertUnwindSafe,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use anyhow_ext::Result;
pub use command::{Command, FolderKind, InstallCandidate, OptionsPrompt};
pub use event::{Event, Inspection, MasterRef};
use parking_lot::RwLock;
use rustc_hash::FxHashMap;
pub use snapshot::{JobId, ModEntry, ModId, PendingSummary, Snapshot};
use uk_manager::{core::Manager, mods::Mod};
use uk_mod::Manifest;

use crate::{error::AppError, profile::ProfileName};

/// Runs commands against a [`Manager`] and publishes a [`Snapshot`] after each job.
pub struct Session {
    core: Arc<Manager>,
    tx: flume::Sender<(JobId, Command, bool)>,
    subscribers: Arc<RwLock<Vec<flume::Sender<Event>>>>,
    snap: Arc<RwLock<Arc<Snapshot>>>,
    next_job: AtomicU64,
}

impl Session {
    /// Seeds the working state from the manager's current profile.
    pub fn open(core: Arc<Manager>) -> Result<Session> {
        let (tx, rx) = flume::unbounded();
        let subscribers = Arc::new(RwLock::new(vec![]));
        let snap = Arc::new(RwLock::new(Arc::new(Snapshot {
            revision: 0,
            profile: ProfileName::from_existing("Default"),
            profiles: vec![],
            entries: vec![],
            pending: PendingSummary::default(),
            busy: None,
            progress: None,
            installing: 0,
        })));
        let mut state = State::new(core.clone(), subscribers.clone(), snap.clone());
        state.refresh_mods();
        state.publish();
        std::thread::Builder::new()
            .name("ukmm-session".into())
            .spawn(move || state.run(rx))?;
        Ok(Session {
            core,
            tx,
            subscribers,
            snap,
            next_job: AtomicU64::new(1),
        })
    }

    /// The manager this session runs on.
    pub fn core(&self) -> &Arc<Manager> {
        &self.core
    }

    /// The latest immutable snapshot.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snap.read().clone()
    }

    /// Every receiver sees every event; events are broadcast, not divided between receivers.
    pub fn subscribe(&self) -> flume::Receiver<Event> {
        let (tx, rx) = flume::unbounded();
        self.subscribers.write().push(tx);
        rx
    }

    /// Enqueues a blocking command: [`Snapshot::busy`] stays set while it runs.
    ///
    /// A shut-down worker is reported as a failed [`Event::JobDone`], so event-driven clients do
    /// not wait forever. Use [`Session::try_dispatch`] to learn about admission synchronously.
    pub fn dispatch(&self, cmd: Command) -> JobId {
        let (job, result) = self.dispatch_inner(cmd, false);
        if let Err(error) = result {
            self.report_dispatch_failure(job, error);
        }
        job
    }

    /// Enqueues a blocking command and reports worker admission synchronously.
    pub fn try_dispatch(&self, cmd: Command) -> std::result::Result<JobId, AppError> {
        let (job, result) = self.dispatch_inner(cmd, false);
        result.map(|()| job)
    }

    /// Enqueues a background command such as a startup update check. It emits events, revisions,
    /// and `JobDone` like any other job but never sets [`Snapshot::busy`].
    pub fn dispatch_background(&self, cmd: Command) -> JobId {
        let (job, result) = self.dispatch_inner(cmd, true);
        if let Err(error) = result {
            self.report_dispatch_failure(job, error);
        }
        job
    }

    /// Enqueues a background command and reports worker admission synchronously.
    pub fn try_dispatch_background(&self, cmd: Command) -> std::result::Result<JobId, AppError> {
        let (job, result) = self.dispatch_inner(cmd, true);
        result.map(|()| job)
    }

    fn dispatch_inner(
        &self,
        cmd: Command,
        background: bool,
    ) -> (JobId, std::result::Result<(), AppError>) {
        let job = JobId(self.next_job.fetch_add(1, Ordering::Relaxed));
        let result = self
            .tx
            .send((job, cmd, background))
            .map_err(|_| AppError::WorkerUnavailable);
        (job, result)
    }

    /// Reports a command the worker did not admit.
    fn report_dispatch_failure(&self, job: JobId, error: AppError) {
        for sender in self.subscribers.read().iter() {
            let _ = sender.send(Event::Error(error.clone()));
            let _ = sender.send(Event::JobDone {
                job,
                result: Err(error.clone()),
            });
        }
    }
}

/// The worker's state: the load order, per-profile pending manifests, and job bookkeeping.
struct State {
    core: Arc<Manager>,
    mods: Vec<Mod>,
    dirty: FxHashMap<String, Manifest>,
    revision: u64,
    busy: Option<JobId>,
    progress: Option<String>,
    installing: usize,
    subscribers: Arc<RwLock<Vec<flume::Sender<Event>>>>,
    snap: Arc<RwLock<Arc<Snapshot>>>,
}

impl State {
    fn new(
        core: Arc<Manager>,
        subscribers: Arc<RwLock<Vec<flume::Sender<Event>>>>,
        snap: Arc<RwLock<Arc<Snapshot>>>,
    ) -> Self {
        // Give every profile a pending entry up front, so a lookup never falls back to another
        // profile.
        let dirty = core
            .settings()
            .profiles()
            .map(|p| (p.to_string(), Manifest::default()))
            .collect();
        Self {
            core,
            mods: vec![],
            dirty,
            revision: 0,
            busy: None,
            progress: None,
            installing: 0,
            subscribers,
            snap,
        }
    }

    fn run(mut self, rx: flume::Receiver<(JobId, Command, bool)>) {
        while let Ok((job, cmd, background)) = rx.recv() {
            if background {
                self.emit(Event::BackgroundJobStarted(job));
            } else {
                self.emit(Event::JobStarted(job));
            }
            if !background {
                self.busy = Some(job);
            }
            self.progress = None;
            self.publish();
            let result = std::panic::catch_unwind(AssertUnwindSafe(|| self.handle(cmd)))
                .map_err(|e| AppError::Other(panic_message(e)))
                .and_then(|r| r.map_err(AppError::from_anyhow));
            if let Err(e) = &result {
                self.emit(Event::Error(e.clone()));
            }
            self.busy = None;
            self.progress = None;
            self.installing = 0;
            self.revision += 1;
            self.publish();
            self.emit(Event::Revision(self.revision));
            self.emit(Event::JobDone { job, result });
            if let Some(dump) = self.core.settings().dump() {
                dump.clear_cache();
            }
        }
    }

    /// Sends an event to every subscriber.
    fn emit(&self, ev: Event) {
        for sender in self.subscribers.read().iter() {
            let _ = sender.send(ev.clone());
        }
    }

    fn publish(&self) {
        *self.snap.write() = Arc::new(self.build_snapshot());
    }

    fn build_snapshot(&self) -> Snapshot {
        let profile = self.current_profile_name();
        let pending = self
            .dirty
            .get(profile.as_str())
            .cloned()
            .map(|manifest| PendingSummary { manifest })
            .unwrap_or_default();
        let profiles = self
            .core
            .settings()
            .profiles()
            .map(ProfileName::from_existing)
            .collect();
        Snapshot {
            revision: self.revision,
            profile,
            profiles,
            entries: self.mods.iter().map(ModEntry::from_mod).collect(),
            pending,
            busy: self.busy,
            progress: self.progress.clone(),
            installing: self.installing,
        }
    }

    fn current_profile_name(&self) -> ProfileName {
        self.core
            .with_mod_manager(|mm| ProfileName::from_existing(mm.profile().key().to_string()))
    }

    fn refresh_mods(&mut self) {
        self.mods = self.core.with_mod_manager(|mm| mm.all_mods().collect());
    }

    fn dirty_current_mut(&mut self) -> &mut Manifest {
        let key = self.current_profile_name().into_string();
        self.dirty.entry(key).or_default()
    }

    fn emit_pending(&self) {
        let profile = self.current_profile_name();
        let files = self
            .dirty
            .get(profile.as_str())
            .map(manifest_files)
            .unwrap_or(0);
        self.emit(Event::PendingChanged { profile, files });
    }
}

/// Number of files a pending manifest touches.
fn manifest_files(m: &Manifest) -> usize {
    m.content_files.len() + m.aoc_files.len()
}

fn panic_message(e: Box<dyn std::any::Any + Send>) -> String {
    let msg = if let Some(s) = e.downcast_ref::<String>() {
        s.clone()
    } else if let Some(s) = e.downcast_ref::<&str>() {
        (*s).to_string()
    } else {
        "An unknown error occurred, check the log for possible details.".to_string()
    };
    format!("{msg}\n{}", std::backtrace::Backtrace::force_capture())
}
