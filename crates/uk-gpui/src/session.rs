//! The bridge to `uk-app`.
//!
//! `uk-app` owns all mod state: the frontend dispatches [`uk_app::Command`]s
//! and reads immutable [`uk_app::Snapshot`]s. The session publishes
//! [`uk_app::Event`]s over a flume channel, and the one-click IPC listener
//! publishes [`uk_app::host::oneclick::IpcMessage`]s over another.
//!
//! Both channels are drained by foreground tasks (see [`crate::app`]), so the
//! UI redraws when something happens instead of polling every frame.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow_ext::Result;
use flume::Receiver;
use gpui_kit::{App, Entity, EventEmitter};
use rustc_hash::{FxHashMap, FxHashSet};
use uk_app::{
    Command, Event, JobId, ModId, Session, Snapshot,
    error::AppError,
    host::oneclick::IpcMessage,
    model::{Manager, Platform},
    view::{Sort, filter_entries, sort_entries},
};

/// The maximum number of commands retained while foreground work is busy.
///
/// The IPC transport has its own bounded queue, but a long-running mod job
/// can outlive that queue. Bound the frontend queue as well so repeated
/// deferred inputs cannot grow memory without limit.
const MAX_PENDING_COMMANDS: usize = 256;

/// The localization key used when the frontend queue cannot retain a
/// deferred command.
pub const COMMAND_QUEUE_REJECTED_KEY: &str = "Queue_Rejected";

/// The frontend's handles to the session and the one-click IPC listener.
pub struct Bridge {
    /// The session: the only way to change mod state.
    pub session: Arc<Session>,
    /// The session's event stream.
    pub events:  Receiver<Event>,
    /// The one-click IPC messages.
    pub ipc:     Receiver<IpcMessage>,
}

impl Bridge {
    /// Opens the manager and the session.
    ///
    /// The mode override applies to this session only: it selects the active
    /// platform without writing the choice back to `settings.yml`.
    pub fn open(ipc: Receiver<IpcMessage>, mode: Option<Platform>) -> Result<Bridge> {
        let core = Arc::new(Manager::init_with_mode(mode)?);
        let session = Session::open(core)?;
        Ok(Bridge::from_session(session, ipc))
    }

    /// Builds a bridge around an existing session.
    pub fn from_session(session: Session, ipc: Receiver<IpcMessage>) -> Bridge {
        let events = session.subscribe();
        Bridge {
            session: Arc::new(session),
            events,
            ipc,
        }
    }
}

/// The result of submitting a command to the frontend's foreground queue.
#[derive(Debug, Clone)]
pub enum DispatchOutcome {
    /// The session accepted the command and the job is now foreground-busy.
    Started(JobId),
    /// The frontend retained the command until the current job completes.
    Queued,
    /// The frontend queue was full, so the command was not retained.
    Rejected,
    /// The session worker could not accept the command.
    Failed(AppError),
}

impl DispatchOutcome {
    /// Whether the command was started or retained successfully.
    pub fn accepted(&self) -> bool {
        matches!(self, Self::Started(_) | Self::Queued)
    }
}

/// Frontend-only events emitted by the shared session view.
#[derive(Debug, Clone)]
pub enum SessionViewEvent {
    /// A deferred command could not be retained because the queue was full.
    CommandRejected,
    /// The session worker rejected a command before accepting the job.
    CommandFailed(AppError),
}

/// Starts a foreground command if the shared frontend view is idle.
///
/// Every mutating frontend path uses this helper as its final busy check.
/// The returned job id is recorded synchronously, before another queued job
/// can make the session publish an intermediate idle snapshot.
pub fn dispatch_command(
    view: &Entity<SessionView>,
    session: &Session,
    command: Command,
    cx: &mut App,
) -> std::result::Result<Option<JobId>, AppError> {
    view.update(cx, |view, cx| view.dispatch_command(session, command, cx))
}

/// Submits a command, retaining it in the frontend queue when foreground work
/// is already running.
///
/// Deferred inputs such as IPC requests and native-picker completions use
/// this path. Ordinary user actions use [`dispatch_command`] so a stale or
/// racing click is rejected instead of unexpectedly running later.
pub fn submit_command(
    view: &Entity<SessionView>,
    session: &Session,
    command: Command,
    cx: &mut App,
) -> DispatchOutcome {
    view.update(cx, |view, cx| view.submit_command(session, command, cx))
}

/// Submits a deferred input through the common modal and busy admission path.
///
/// `modal_open` is true when a native picker or IPC completion arrived while
/// another modal was active. Such work must wait for that modal to close.
/// Foreground work is handled by [`SessionView::submit_command`], which queues
/// the command while a job is outstanding.
pub fn submit_deferred_command(
    view: &Entity<SessionView>,
    session: &Session,
    command: Command,
    modal_open: bool,
    cx: &mut App,
) -> DispatchOutcome {
    if modal_open {
        if queue_command(view, command, cx) {
            DispatchOutcome::Queued
        } else {
            DispatchOutcome::Rejected
        }
    } else {
        submit_command(view, session, command, cx)
    }
}

/// Queues a command until the shared frontend view is idle.
///
/// Returns `false` when the frontend queue is full and the command was
/// rejected.
pub fn queue_command(view: &Entity<SessionView>, command: Command, cx: &mut App) -> bool {
    view.update(cx, |view, cx| view.enqueue_command(command, cx))
}

/// Submits an update inspection while preserving its replacement target.
///
/// The target is attached to the eventual job id whether the command starts
/// immediately or is retained behind foreground work or an active modal.
pub fn submit_replacement_command(
    view: &Entity<SessionView>,
    session: &Session,
    command: Command,
    path: PathBuf,
    replace: ModId,
    modal_open: bool,
    cx: &mut App,
) -> DispatchOutcome {
    if modal_open || view.read(cx).is_busy() {
        return if view.update(cx, |view, cx| {
            view.enqueue_replacement_command(command, path, replace, cx)
        }) {
            DispatchOutcome::Queued
        } else {
            DispatchOutcome::Rejected
        };
    }

    match dispatch_command(view, session, command.clone(), cx) {
        Ok(Some(job)) => {
            view.update(cx, |view, cx| {
                view.remember_meta_replacement(job, path, replace, cx);
            });
            DispatchOutcome::Started(job)
        }
        Ok(None) => {
            if view.update(cx, |view, cx| {
                view.enqueue_replacement_command(command, path, replace, cx)
            }) {
                DispatchOutcome::Queued
            } else {
                DispatchOutcome::Rejected
            }
        }
        Err(error) => DispatchOutcome::Failed(error),
    }
}

/// A command retained by the frontend until foreground work becomes idle.
#[derive(Clone)]
pub struct PendingCommand {
    /// The domain command to run.
    pub command:     Command,
    /// An update replacement target to associate with the eventual job id.
    pub replacement: Option<(PathBuf, ModId)>,
}

/// The session data and list state shared by the root view and dock panels.
///
/// The snapshot and mod order belong to `uk-app`; filtering, selection, and
/// the table's sort and column widths belong to the frontend. Keeping those
/// values in one observable entity lets the Mods and Info panels agree without
/// either panel owning domain state.
pub struct SessionView {
    /// The latest immutable snapshot.
    snapshot: Arc<Snapshot>,
    /// The visible mod ids, in display order.
    visible: Vec<ModId>,
    /// How the mod list is sorted.
    sort: Sort,
    /// Whether the mod list is sorted in descending order.
    descending: bool,
    /// The case-insensitive name filter.
    filter: String,
    /// The selected mod ids, in selection order.
    selected: Vec<ModId>,
    /// The persisted widths of the Mods table's columns.
    column_widths: Vec<f32>,
    /// The blocking job currently running in the session.
    busy: Option<JobId>,
    /// Foreground jobs dispatched or announced but not yet completed.
    outstanding_jobs: FxHashSet<JobId>,
    /// Commands waiting for the session and the modal layer to become idle.
    pending_commands: VecDeque<PendingCommand>,
    /// The Install panel's current directory.
    install_path: PathBuf,
    /// The Install panel's directory history.
    install_history: Vec<PathBuf>,
    /// The Install panel's path input.
    install_path_input: String,
    /// Replacement targets for update inspections that need metadata.
    pending_meta_replacements: FxHashMap<JobId, (PathBuf, ModId)>,
}

impl EventEmitter<SessionViewEvent> for SessionView {}

impl SessionView {
    /// Builds a view around `snapshot`.
    pub fn new(snapshot: Arc<Snapshot>) -> Self {
        let sort = Sort::Priority;
        let visible = sort_entries(&snapshot.entries, sort, false);
        let selected = snapshot
            .entries
            .first()
            .map(|entry| vec![entry.id])
            .unwrap_or_default();
        let busy = snapshot.busy;
        let outstanding_jobs = busy.into_iter().collect();
        Self {
            snapshot,
            visible,
            sort,
            descending: false,
            filter: String::new(),
            selected,
            column_widths: Vec::new(),
            busy,
            outstanding_jobs,
            pending_commands: VecDeque::new(),
            install_path: PathBuf::new(),
            install_history: Vec::new(),
            install_path_input: String::new(),
            pending_meta_replacements: FxHashMap::default(),
        }
    }

    /// The latest immutable snapshot.
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// The visible mod ids, in display order.
    pub fn visible(&self) -> &[ModId] {
        &self.visible
    }

    /// How the mod list is sorted.
    pub fn sort(&self) -> Sort {
        self.sort
    }

    /// Whether the mod list is sorted in descending order.
    pub fn descending(&self) -> bool {
        self.descending
    }

    /// The current name filter.
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// The selected mod ids.
    pub fn selected(&self) -> &[ModId] {
        &self.selected
    }

    /// The persisted Mods table column widths.
    pub fn column_widths(&self) -> &[f32] {
        &self.column_widths
    }

    /// The blocking job currently running in the session.
    pub fn busy(&self) -> Option<JobId> {
        self.busy
    }

    /// Whether foreground work is running or waiting to be admitted.
    ///
    /// A queued command keeps the frontend busy so the interface never
    /// publishes a false-idle frame between the current job and its queued
    /// continuation.
    pub fn is_busy(&self) -> bool {
        !self.outstanding_jobs.is_empty() || !self.pending_commands.is_empty()
    }

    /// Whether a session job is currently outstanding.
    pub fn has_outstanding_jobs(&self) -> bool {
        !self.outstanding_jobs.is_empty()
    }

    /// The Install panel's current directory.
    pub fn install_path(&self) -> &PathBuf {
        &self.install_path
    }

    /// The Install panel's directory history.
    pub fn install_history(&self) -> &[PathBuf] {
        &self.install_history
    }

    /// The Install panel's path input.
    pub fn install_path_input(&self) -> &str {
        &self.install_path_input
    }

    /// Replaces the Install panel's persisted browser state.
    pub fn set_install_browser(
        &mut self,
        path: PathBuf,
        history: Vec<PathBuf>,
        path_input: String,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        if self.install_path == path
            && self.install_history == history
            && self.install_path_input == path_input
        {
            return;
        }
        self.install_path = path;
        self.install_history = history;
        self.install_path_input = path_input;
        cx.notify();
    }

    /// Replaces only the Install panel's path input.
    pub fn set_install_path_input(&mut self, path_input: String, cx: &mut gpui_kit::Context<Self>) {
        if self.install_path_input == path_input {
            return;
        }
        self.install_path_input = path_input;
        cx.notify();
    }

    /// Replaces the snapshot and recomputes the visible rows.
    pub fn set_snapshot(&mut self, snapshot: Arc<Snapshot>, cx: &mut gpui_kit::Context<Self>) {
        if self.snapshot.profile != snapshot.profile {
            // Switching profiles clears the selection, matching the legacy
            // frontend's profile-change behavior.
            self.selected.clear();
        }
        self.snapshot = snapshot;
        // `JobStarted` and `JobDone` are the authoritative job lifecycle.
        // A snapshot is display state and may be stale, so it must never
        // create or remove an outstanding job.
        self.refresh_busy();
        self.recompute_visible();
        // The final snapshot is authoritative. Keep only ids that still exist;
        // an update event replaces the old id before this reconciliation.
        self.selected
            .retain(|id| self.snapshot.entries.iter().any(|entry| entry.id == *id));
        cx.notify();
    }

    /// Changes the sort and recomputes the visible rows.
    pub fn set_sort(&mut self, sort: Sort, descending: bool, cx: &mut gpui_kit::Context<Self>) {
        if self.sort == sort && self.descending == descending {
            return;
        }
        self.sort = sort;
        self.descending = descending;
        self.recompute_visible();
        cx.notify();
    }

    /// Changes the name filter and recomputes the visible rows.
    pub fn set_filter(&mut self, filter: String, cx: &mut gpui_kit::Context<Self>) {
        if self.filter == filter {
            return;
        }
        self.filter = filter;
        self.recompute_visible();
        cx.notify();
    }

    /// Replaces the persisted table column widths.
    pub fn set_column_widths(&mut self, widths: Vec<f32>, cx: &mut gpui_kit::Context<Self>) {
        if self.column_widths == widths {
            return;
        }
        self.column_widths = widths;
        cx.notify();
    }

    /// Records a foreground job as outstanding.
    ///
    /// Job ids are monotonic. A late event for an older job therefore cannot
    /// replace a newer job in the busy overlay.
    pub fn job_started(&mut self, job: JobId, cx: &mut gpui_kit::Context<Self>) {
        self.outstanding_jobs.insert(job);
        self.refresh_busy();
        cx.notify();
    }

    /// Records a foreground job as completed.
    pub fn job_finished(&mut self, job: JobId, cx: &mut gpui_kit::Context<Self>) {
        self.outstanding_jobs.remove(&job);
        self.refresh_busy();
        cx.notify();
    }

    /// Keeps the busy overlay pointed at the newest outstanding job.
    fn refresh_busy(&mut self) {
        self.busy = self
            .outstanding_jobs
            .iter()
            .copied()
            .max_by_key(|job| job.0);
    }

    /// Starts a foreground job if the frontend is idle.
    ///
    /// This is the final busy check for every mutating dispatch. The job is
    /// recorded before control returns, so a queued command cannot briefly
    /// publish a false-idle state.
    pub fn dispatch_command(
        &mut self,
        session: &Session,
        command: Command,
        cx: &mut gpui_kit::Context<Self>,
    ) -> std::result::Result<Option<JobId>, AppError> {
        if self.is_busy() {
            return Ok(None);
        }
        match session.try_dispatch(command) {
            Ok(job) => {
                self.job_started(job, cx);
                Ok(Some(job))
            }
            Err(error) => {
                cx.emit(SessionViewEvent::CommandFailed(error.clone()));
                Err(error)
            }
        }
    }

    /// Starts a foreground job, or retains the command while one is running.
    pub fn submit_command(
        &mut self,
        session: &Session,
        command: Command,
        cx: &mut gpui_kit::Context<Self>,
    ) -> DispatchOutcome {
        if self.is_busy() {
            if self.enqueue_command(command, cx) {
                DispatchOutcome::Queued
            } else {
                DispatchOutcome::Rejected
            }
        } else {
            match self.dispatch_command(session, command, cx) {
                Ok(Some(job)) => DispatchOutcome::Started(job),
                Ok(None) => DispatchOutcome::Rejected,
                Err(error) => DispatchOutcome::Failed(error),
            }
        }
    }

    /// Starts a command that was retained by the frontend queue.
    ///
    /// The caller must ensure that no job is outstanding. The replacement
    /// context, when present, is attached to the job id created here so a
    /// later metadata prompt remains scoped to the correct update.
    pub fn dispatch_pending_command(
        &mut self,
        session: &Session,
        pending: PendingCommand,
        cx: &mut gpui_kit::Context<Self>,
    ) -> std::result::Result<Option<JobId>, AppError> {
        if self.has_outstanding_jobs() {
            return Ok(None);
        }
        let PendingCommand {
            command,
            replacement,
        } = pending;
        let job = match session.try_dispatch(command) {
            Ok(job) => job,
            Err(error) => {
                cx.emit(SessionViewEvent::CommandFailed(error.clone()));
                return Err(error);
            }
        };
        self.job_started(job, cx);
        if let Some((path, replace)) = replacement {
            self.remember_meta_replacement(job, path, replace, cx);
        }
        Ok(Some(job))
    }

    /// Queues a command until the session and modal layer become idle.
    ///
    /// Returns `false` when the queue is full and the command was rejected.
    pub fn enqueue_command(&mut self, command: Command, cx: &mut gpui_kit::Context<Self>) -> bool {
        self.enqueue_pending(
            PendingCommand {
                command,
                replacement: None,
            },
            cx,
        )
    }

    /// Queues an update command with the replacement context it needs.
    ///
    /// Returns `false` when the queue is full and the command was rejected.
    pub fn enqueue_replacement_command(
        &mut self,
        command: Command,
        path: PathBuf,
        replace: ModId,
        cx: &mut gpui_kit::Context<Self>,
    ) -> bool {
        self.enqueue_pending(
            PendingCommand {
                command,
                replacement: Some((path, replace)),
            },
            cx,
        )
    }

    /// Queues a command envelope until the session and modal layer become idle.
    fn enqueue_pending(
        &mut self,
        pending: PendingCommand,
        cx: &mut gpui_kit::Context<Self>,
    ) -> bool {
        if self.pending_commands.len() >= MAX_PENDING_COMMANDS {
            log::error!(
                target: "uk_gpui",
                "The frontend command queue is full; a deferred command was rejected"
            );
            cx.emit(SessionViewEvent::CommandRejected);
            return false;
        }
        self.pending_commands.push_back(pending);
        cx.notify();
        true
    }

    /// Takes the oldest queued command, if any.
    pub fn take_pending_command(&mut self) -> Option<PendingCommand> {
        self.pending_commands.pop_front()
    }

    /// Returns a command to the front of the frontend queue.
    pub fn requeue_pending_command(
        &mut self,
        pending: PendingCommand,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        self.pending_commands.push_front(pending);
        cx.notify();
    }

    /// Records the replacement target for an update inspection.
    pub fn remember_meta_replacement(
        &mut self,
        job: JobId,
        path: PathBuf,
        replace: ModId,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        if self
            .pending_meta_replacements
            .insert(job, (path, replace))
            .is_some()
        {
            return;
        }
        cx.notify();
    }

    /// Takes the replacement target for a metadata inspection, if any.
    pub fn take_meta_replacement(
        &mut self,
        job: JobId,
        path: &Path,
        cx: &mut gpui_kit::Context<Self>,
    ) -> Option<ModId> {
        let (expected_path, replace) = self.pending_meta_replacements.get(&job)?;
        if expected_path != path {
            // A mismatched request must not consume the replacement target;
            // the correct path may still ask for it later.
            return None;
        }
        let replace = *replace;
        self.pending_meta_replacements.remove(&job);
        cx.notify();
        Some(replace)
    }

    /// Clears a completed job's replacement target.
    pub fn finish_meta_replacement(&mut self, job: JobId, cx: &mut gpui_kit::Context<Self>) {
        if self.pending_meta_replacements.remove(&job).is_some() {
            cx.notify();
        }
    }

    /// Selects only `id`.
    pub fn select_only(&mut self, id: ModId, cx: &mut gpui_kit::Context<Self>) {
        if self.selected == [id] {
            return;
        }
        self.selected.clear();
        self.selected.push(id);
        cx.notify();
    }

    /// Adds `id` to the selection if it is not already selected.
    pub fn select_also(&mut self, id: ModId, cx: &mut gpui_kit::Context<Self>) {
        if self.selected.contains(&id) {
            return;
        }
        self.selected.push(id);
        cx.notify();
    }

    /// Toggles `id` in the selection.
    pub fn toggle_selected(&mut self, id: ModId, cx: &mut gpui_kit::Context<Self>) {
        if self.selected.contains(&id) {
            self.selected.retain(|selected| *selected != id);
        } else {
            self.selected.push(id);
        }
        cx.notify();
    }

    /// Replaces the selection with the visible range from the first selected
    /// row through `id`.
    ///
    /// The legacy frontend anchors a Shift-selection to `selected.first()`,
    /// not to the first selected row in the current display order. The range
    /// replaces the old selection in either direction.
    pub fn select_through(&mut self, id: ModId, cx: &mut gpui_kit::Context<Self>) {
        let Some(target) = self.visible.iter().position(|visible| *visible == id) else {
            return;
        };
        let Some(anchor) = self.selected.first().copied() else {
            return;
        };
        let Some(first) = self.visible.iter().position(|visible| *visible == anchor) else {
            return;
        };
        let (first, target) = if first <= target {
            (first, target)
        } else {
            (target, first)
        };
        self.selected = self.visible[first..=target].to_vec();
        cx.notify();
    }

    /// Clears the selection.
    pub fn clear_selection(&mut self, cx: &mut gpui_kit::Context<Self>) {
        if self.selected.is_empty() {
            return;
        }
        self.selected.clear();
        cx.notify();
    }

    /// Carries a selection from an old mod id to its replacement id.
    pub fn replace_selected(&mut self, from: ModId, to: ModId, cx: &mut gpui_kit::Context<Self>) {
        if !self.selected.contains(&from) {
            return;
        }
        self.selected.retain(|id| *id != from);
        if !self.selected.contains(&to) {
            self.selected.push(to);
        }
        cx.notify();
    }

    /// Removes deleted mods from the selection.
    pub fn remove_selected(&mut self, ids: &[ModId], cx: &mut gpui_kit::Context<Self>) {
        let before = self.selected.len();
        self.selected.retain(|selected| !ids.contains(selected));
        if self.selected.len() != before {
            cx.notify();
        }
    }

    /// Recomputes the visible ids from the current sort and filter.
    fn recompute_visible(&mut self) {
        self.visible = sort_entries(&self.snapshot.entries, self.sort, self.descending);
        self.visible = filter_entries(&self.visible, &self.snapshot.entries, &self.filter);
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{AppContext, TestAppContext};
    use uk_app::{
        ProfileName, Snapshot,
        model::{Manager, Settings},
    };

    use super::*;

    fn test_session() -> (tempfile::TempDir, Session) {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir_all(dir.path().join("config")).expect("config directory");
        let settings = Settings::load_from(&dir.path().join("config").join("settings.yml"));
        settings.read().save().expect("save settings");
        let core = Manager::init_with(settings).expect("manager");
        let session = Session::open(Arc::new(core)).expect("session");
        (dir, session)
    }

    #[gpui_kit::test]
    fn queued_commands_keep_the_frontend_busy_between_jobs(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let snapshot = Snapshot {
            revision: 0,
            profile: ProfileName::from_existing("Default"),
            profiles: Vec::new(),
            entries: Vec::new(),
            pending: Default::default(),
            busy: None,
            progress: None,
            installing: 0,
        };
        let view = cx.new(|_| SessionView::new(Arc::new(snapshot)));

        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.job_started(JobId(1), cx);
                view.enqueue_command(Command::Remerge, cx);
                assert!(view.is_busy());
                assert_eq!(view.busy(), Some(JobId(1)));
            });
        });

        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.job_finished(JobId(1), cx);
                assert!(view.is_busy());
                assert_eq!(view.busy(), None);
                assert!(view.take_pending_command().is_some());
                assert!(!view.is_busy());
            });
        });
    }

    #[gpui_kit::test]
    fn deferred_commands_are_bounded(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let snapshot = Snapshot {
            revision: 0,
            profile: ProfileName::from_existing("Default"),
            profiles: Vec::new(),
            entries: Vec::new(),
            pending: Default::default(),
            busy: None,
            progress: None,
            installing: 0,
        };
        let view = cx.new(|_| SessionView::new(Arc::new(snapshot)));

        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.job_started(JobId(1), cx);
                for _ in 0..MAX_PENDING_COMMANDS {
                    assert!(view.enqueue_command(Command::Remerge, cx));
                }
                assert!(!view.enqueue_command(Command::Remerge, cx));
            });
        });

        cx.update(|cx| {
            view.update(cx, |view, _| {
                let mut retained = 0;
                while view.take_pending_command().is_some() {
                    retained += 1;
                }
                assert_eq!(retained, MAX_PENDING_COMMANDS);
            });
        });
    }

    #[gpui_kit::test]
    fn a_stale_completion_cannot_clear_a_newer_job(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let snapshot = Snapshot {
            revision: 0,
            profile: ProfileName::from_existing("Default"),
            profiles: Vec::new(),
            entries: Vec::new(),
            pending: Default::default(),
            busy: None,
            progress: None,
            installing: 0,
        };
        let view = cx.new(|_| SessionView::new(Arc::new(snapshot)));

        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.job_started(JobId(1), cx);
                view.job_started(JobId(2), cx);
                view.job_finished(JobId(1), cx);
                assert_eq!(view.busy(), Some(JobId(2)));
                view.job_finished(JobId(2), cx);
                assert_eq!(view.busy(), None);
            });
        });
    }

    #[gpui_kit::test]
    fn dispatch_marks_the_job_busy_before_the_session_event_arrives(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_dir, session) = test_session();
        let snapshot = session.snapshot();
        let view = cx.new(|_| SessionView::new(snapshot));

        cx.update(|cx| {
            view.update(cx, |view, cx| {
                let job = view
                    .dispatch_command(&session, Command::Remerge, cx)
                    .expect("dispatch the command")
                    .expect("start the command");
                assert_eq!(view.busy(), Some(job));
                assert!(view.is_busy());
            });
        });
    }

    #[gpui_kit::test]
    fn a_dispatched_pending_update_keeps_its_replacement_target(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (_dir, session) = test_session();
        let snapshot = session.snapshot();
        let view = cx.new(|_| SessionView::new(snapshot));
        let path = PathBuf::from("/mods/legacy.zip");

        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.enqueue_replacement_command(
                    Command::UpdateFromPath {
                        id:   ModId(10),
                        path: path.clone(),
                        meta: None,
                    },
                    path.clone(),
                    ModId(10),
                    cx,
                );
                let pending = view.take_pending_command().expect("pending update");
                let job = view
                    .dispatch_pending_command(&session, pending, cx)
                    .expect("dispatch the pending update")
                    .expect("start the pending update");
                assert_eq!(view.take_meta_replacement(job, &path, cx), Some(ModId(10)));
            });
        });
    }

    #[gpui_kit::test]
    fn a_stale_busy_snapshot_does_not_resurrect_a_completed_job(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let snapshot = Snapshot {
            revision: 0,
            profile: ProfileName::from_existing("Default"),
            profiles: Vec::new(),
            entries: Vec::new(),
            pending: Default::default(),
            busy: None,
            progress: None,
            installing: 0,
        };
        let view = cx.new(|_| SessionView::new(Arc::new(snapshot.clone())));

        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.job_started(JobId(1), cx);
                view.job_finished(JobId(1), cx);
                let mut stale = snapshot.clone();
                stale.busy = Some(JobId(1));
                view.set_snapshot(Arc::new(stale), cx);
                assert!(!view.has_outstanding_jobs());
                assert!(!view.is_busy());
            });
        });
    }

    #[gpui_kit::test]
    fn a_path_mismatch_does_not_consume_the_replacement_target(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let snapshot = Snapshot {
            revision: 0,
            profile: ProfileName::from_existing("Default"),
            profiles: Vec::new(),
            entries: Vec::new(),
            pending: Default::default(),
            busy: None,
            progress: None,
            installing: 0,
        };
        let view = cx.new(|_| SessionView::new(Arc::new(snapshot)));
        let path = PathBuf::from("/mods/legacy.zip");

        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.remember_meta_replacement(JobId(1), path.clone(), ModId(10), cx);
                assert_eq!(
                    view.take_meta_replacement(JobId(1), Path::new("/mods/other.zip"), cx),
                    None
                );
                assert_eq!(
                    view.take_meta_replacement(JobId(1), &path, cx),
                    Some(ModId(10))
                );
                assert_eq!(view.take_meta_replacement(JobId(1), &path, cx), None);
            });
        });
    }

    #[gpui_kit::test]
    fn metadata_replacements_are_scoped_to_their_update_job(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let snapshot = Snapshot {
            revision: 0,
            profile: ProfileName::from_existing("Default"),
            profiles: Vec::new(),
            entries: Vec::new(),
            pending: Default::default(),
            busy: None,
            progress: None,
            installing: 0,
        };
        let view = cx.new(|_| SessionView::new(Arc::new(snapshot)));
        let path = PathBuf::from("/mods/legacy.zip");

        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.remember_meta_replacement(JobId(1), path.clone(), ModId(10), cx);
                view.remember_meta_replacement(JobId(2), path.clone(), ModId(20), cx);
            });
        });

        cx.update(|cx| {
            view.update(cx, |view, cx| {
                assert_eq!(
                    view.take_meta_replacement(JobId(1), &path, cx),
                    Some(ModId(10))
                );
                assert_eq!(
                    view.take_meta_replacement(JobId(2), &path, cx),
                    Some(ModId(20))
                );
            });
        });
    }
}
