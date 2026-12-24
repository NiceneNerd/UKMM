//! One handler per command, all running on the session worker thread.
//!
//! Handlers never wait for user input. A question ("which options?", "which metadata?") is emitted
//! as [`Event::Inspection`], and the frontend answers with a follow-up command.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow_ext::{Context, Result, bail};
use rustc_hash::FxHashSet;
use uk_content::prelude::Endian;
use uk_manager::mods::Mod;
use uk_mod::{Manifest, Meta, ModOption, ModPlatform};

use super::State;
use crate::{
    apply::apply_changes,
    host::updates::VersionResponse,
    open::{Opened, open_mod},
    order::move_ids,
    package::{dev_update_mods, extract_mods},
    profile::ProfileName,
    session::{
        Command, Event, FolderKind, Inspection, InstallCandidate, MasterRef, ModId, OptionsPrompt,
    },
};

/// An opened mod, minus missing masters, which are reported separately and do not block install.
enum Classified {
    Ready(InstallCandidate),
    NeedsOptions(OptionsPrompt),
    WrongPlatform { mod_is: String, current: String },
}

impl State {
    /// Errors go to the frontend as `JobDone(Err(..))`; the worker catches panics.
    pub(super) fn handle(&mut self, cmd: Command) -> Result<()> {
        match cmd {
            Command::Open { path, meta } => self.inspect_path(&path, meta, None),
            Command::Install(candidate) => self.install(candidate),
            Command::InstallBatch { paths, replace } => self.install_batch(paths, replace),
            Command::SetEnabled { ids, enabled } => self.set_enabled(ids, enabled),
            Command::SetOptions { id, picks } => self.set_options(id, picks),
            Command::MoveTo { ids, index } => self.move_to(ids, index),
            Command::Apply => self.apply(),
            Command::CancelPending => self.cancel_pending(),
            Command::Deploy => self.deploy(),
            Command::Remerge => self.remerge(),
            Command::ResetPending => self.reset_pending(),
            Command::Uninstall(ids) => self.uninstall(ids),
            Command::AddToProfile { ids, profile } => self.add_to_profile(ids, &profile),
            Command::SwitchProfile(profile) => self.switch_profile(profile),
            Command::CreateProfile(profile) => self.create_profile(profile),
            Command::DuplicateProfile(profile) => self.duplicate_profile(profile),
            Command::RenameProfile { from, to } => self.rename_profile(from, to),
            Command::DeleteProfile(profile) => self.delete_profile(profile),
            Command::UpdateFromPath { id, path, meta } => self.inspect_path(&path, meta, Some(id)),
            Command::Reinstall(id) => self.reinstall(id),
            Command::DevUpdate { ids, folders } => self.dev_update(ids, folders),
            Command::Extract { ids, dest } => self.extract(ids, dest),
            Command::OneClick(url) => self.one_click(&url),
            Command::Reload => self.reload(),
            Command::ImportCemu(path) => self.import_cemu(path),
            Command::MigrateBcml => self.migrate_bcml(),
            Command::Package { source, dest, meta } => self.package(source, dest, meta),
            Command::ParseMeta(path) => self.parse_meta(path),
            Command::CheckForUpdates => self.check_for_updates(),
            Command::InstallUpdate(version) => self.install_update(version),
            Command::LaunchEmulator => self.launch_emulator(),
            Command::OpenFolder(kind) => self.open_folder(kind),
            Command::RegisterUrlHandler => self.register_url_handler(),
            Command::SaveSettings(draft) => self.save_settings(draft),
        }
    }

    /// Validates the draft, wipes the old deploy output if the deploy config changed, saves,
    /// reloads, and resets the staged state in one job. A failed wipe aborts the save, so a stale
    /// output is never left behind by a successful save.
    fn save_settings(&mut self, draft: crate::settings::SettingsDraft) -> Result<()> {
        let core = Arc::clone(&self.core);
        let (new_settings, wipe, storage_changed) = {
            let old = core.settings();
            let wipe = draft.wipe_needed(&old);
            let storage_changed = old.storage_dir != draft.storage_dir;
            let new_settings = draft.validate(&old)?;
            (new_settings, wipe, storage_changed)
        };
        if storage_changed {
            log::warn!(
                "Storage folder changed — existing profiles/mods are NOT migrated to the new \
                 location"
            );
        }
        if wipe {
            let mode = core.settings().current_mode;
            core.settings()
                .wipe_output(mode.into())
                .context("Failed to wipe the old deploy output — settings were not saved")?;
        }
        {
            let mut settings = core.settings_mut();
            *settings = new_settings;
            settings.save().context("Failed to save settings")?;
        }
        self.reload()?;
        self.cancel_pending()?;
        let pending_reset = if wipe {
            self.reset_pending()?;
            true
        } else {
            false
        };
        self.emit(Event::SettingsSaved {
            output_wiped: wipe,
            pending_reset,
        });
        Ok(())
    }

    /// Runs on the worker thread, never in render code.
    fn launch_emulator(&mut self) -> Result<()> {
        let exe = self
            .core
            .settings()
            .platform_config()
            .and_then(|c| c.deploy_config.as_ref())
            .and_then(|c| c.executable.clone())
            .with_context(|| "No emulator executable is configured for the current platform")?;
        crate::host::shell::launch_emulator(&exe)
    }

    fn open_folder(&mut self, kind: FolderKind) -> Result<()> {
        use crate::host::shell::open_path;
        let path = match kind {
            FolderKind::Config => uk_manager::settings::Settings::config_dir().to_path_buf(),
            FolderKind::Storage => self.core.settings().storage_dir.clone(),
            FolderKind::DeployOutput => {
                self.core
                    .settings()
                    .deploy_dir()
                    .map(|p| p.to_path_buf())
                    .with_context(|| "No deploy output is configured for the current platform")?
            }
            FolderKind::Mod(id) => {
                let mod_ = self
                    .mods
                    .iter()
                    .find(|m| m.hash() == id.0)
                    .with_context(|| format!("Mod {} is not installed", id.0))?;
                if mod_.path.is_dir() {
                    mod_.path.clone()
                } else {
                    mod_.path
                        .parent()
                        .with_context(|| format!("{} has no parent folder", mod_.path.display()))?
                        .to_path_buf()
                }
            }
        };
        open_path(&path);
        Ok(())
    }

    /// Registers the `bcml:` URL scheme with the OS.
    fn register_url_handler(&mut self) -> Result<()> {
        crate::host::handlers::register_url_handler()?;
        log::info!("GameBanana 1-click handler registered");
        Ok(())
    }

    /// Downloads the one-click mod, then inspects it like
    /// [`Command::Open`](crate::session::Command::Open).
    fn one_click(&mut self, url: &str) -> Result<()> {
        if let Some(job) = self.busy {
            let message = "Downloading mod from GameBanana…".to_owned();
            self.progress = Some(message.clone());
            self.emit(Event::Progress { job, message });
            self.publish();
        }
        let (path, _name) = crate::host::oneclick::download_oneclick(url)?;
        self.inspect_path(&path, None, None)
    }

    /// Emits the verdict as an [`Event::Inspection`]; the frontend replies with a command.
    fn inspect_path(
        &mut self,
        path: &Path,
        meta: Option<Meta>,
        replace: Option<ModId>,
    ) -> Result<()> {
        match open_mod(&self.core, path, meta)? {
            Opened::Mod(mod_) => {
                let inspection = match self.classify(*mod_, replace, Some(path.to_path_buf())) {
                    Classified::Ready(candidate) => Inspection::Ready(candidate),
                    Classified::NeedsOptions(prompt) => Inspection::NeedsOptions(prompt),
                    Classified::WrongPlatform { mod_is, current } => {
                        Inspection::WrongPlatform { mod_is, current }
                    }
                };
                self.emit(Event::Inspection(inspection));
            }
            Opened::NeedsMeta(path) => {
                let suggested_name = path
                    .file_stem()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.emit(Event::Inspection(Inspection::NeedsMeta {
                    path,
                    suggested_name,
                }));
            }
        }
        Ok(())
    }

    fn reinstall(&mut self, id: ModId) -> Result<()> {
        let old = self
            .mods
            .iter()
            .find(|mod_| mod_.hash() == id.0)
            .cloned()
            .with_context(|| format!("Mod {} is not installed", id.0))?;
        let path = self
            .core
            .with_preinstall_cache(|cache| Ok(cache.get(id.0).cloned()))?
            .with_context(|| format!("No cached original archive for {}", old.meta.name))?;
        let Opened::Mod(mod_) = open_mod(&self.core, &path, Some(old.meta.clone()))? else {
            bail!("Cached archive for {} requires metadata", old.meta.name);
        };
        let candidate = match self.classify(*mod_, Some(id), Some(path)) {
            Classified::Ready(candidate) => candidate,
            Classified::NeedsOptions(prompt) => {
                prompt.resolve(old.enabled_options).with_context(|| {
                    format!(
                        "The saved options for {} are no longer valid",
                        old.meta.name
                    )
                })?
            }
            Classified::WrongPlatform { mod_is, current } => {
                bail!(
                    "{} is for {mod_is}, but the current mode is {current}",
                    old.meta.name
                )
            }
        };
        self.install(candidate)
    }

    /// Reports missing masters first (they do not block the install), then the platform, then the
    /// options.
    fn classify(
        &mut self,
        mod_: Mod,
        replace: Option<ModId>,
        source_path: Option<PathBuf>,
    ) -> Classified {
        let missing: Vec<MasterRef> = mod_
            .meta
            .masters
            .iter()
            .filter(|(hash, _)| !self.mods.iter().any(|m| m.hash() == **hash))
            .map(|(_, (name, version))| {
                MasterRef {
                    name:    name.to_string(),
                    version: version.to_string(),
                }
            })
            .collect();
        if !missing.is_empty() {
            self.emit(Event::Inspection(Inspection::MissingMasters(missing)));
        }
        let platform = self.core.settings().current_mode;
        if !matches!(mod_.meta.platform, ModPlatform::Universal)
            && mod_.meta.platform != ModPlatform::Specific(platform.into())
        {
            let mod_is = match mod_.meta.platform {
                ModPlatform::Specific(Endian::Little) => "Switch",
                ModPlatform::Specific(Endian::Big) => "Wii U",
                ModPlatform::Universal => "any console",
            };
            return Classified::WrongPlatform {
                mod_is:  mod_is.to_owned(),
                current: platform.to_string(),
            };
        }
        if mod_.meta.options.is_empty() {
            Classified::Ready(InstallCandidate::ready(mod_, replace, source_path))
        } else {
            // An update starts from the picks the replaced mod had.
            let picks = replace
                .and_then(|old| self.mods.iter().find(|m| m.hash() == old.0))
                .map(|old| old.enabled_options.clone())
                .unwrap_or_default();
            Classified::NeedsOptions(OptionsPrompt::new(mod_, replace, picks, source_path))
        }
    }

    /// Installs a new mod or replaces an installed one. The profile is saved immediately, so the
    /// change survives a restart even without an apply.
    fn install(&mut self, candidate: InstallCandidate) -> Result<()> {
        let InstallCandidate {
            mod_,
            picks,
            replace,
            source_path,
        } = candidate;
        let core = Arc::clone(&self.core);
        let (id, dirty, updated, old_id) = match replace {
            Some(old) => {
                let old_mod = self
                    .mods
                    .iter()
                    .find(|m| m.hash() == old.0)
                    .cloned()
                    .with_context(|| format!("Mod {} is not installed", old.0))?;
                // Both manifests are read before anything is written, so a
                // broken archive cannot leave a half-replaced mod installed.
                let old_manifest = old_mod
                    .manifest()
                    .with_context(|| "Failed to read the manifest of the installed mod")?;
                let new_manifest = mod_
                    .manifest_with_options(&picks)
                    .with_context(|| "Failed to read the manifest of the mod being installed")?;
                let mut dirty = Manifest::default();
                dirty.extend(&old_manifest);
                dirty.extend(&new_manifest);
                // The staged file takes the installed file's place.
                if mod_.path != old_mod.path {
                    uk_manager::util::atomic_copy(&mod_.path, &old_mod.path)
                        .with_context(|| format!("Failed to replace {}", old_mod.path.display()))?;
                }
                let new_mod = core.with_mod_manager(|mm| -> Result<Mod> {
                    let new_mod = mm.replace(mod_, old_mod.hash())?;
                    if !picks.is_empty() {
                        mm.set_enabled_options(new_mod.hash(), picks.clone())?;
                    }
                    Ok(new_mod)
                })?;
                (ModId(new_mod.hash()), dirty, true, Some(old))
            }
            None => {
                let manifest = mod_
                    .manifest_with_options(&picks)
                    .with_context(|| "Failed to read the manifest of the mod being installed")?;
                let id = core.with_mod_manager(|manager| {
                    let installed = manager.add(&mod_.path, None)?;
                    if !picks.is_empty() {
                        manager.set_enabled_options(installed.hash(), picks.clone())?;
                    }
                    Ok::<_, anyhow_ext::Error>(ModId(installed.hash()))
                })?;
                let mut dirty = Manifest::default();
                dirty.extend(&manifest);
                (id, dirty, false, None)
            }
        };
        core.with_mod_manager(|mm| mm.save())?;
        if let Some(path) = source_path
            && path.is_file()
            && let Err(error) = core.with_preinstall_cache(|cache| cache.insert(id.0, path.clone()))
        {
            log::warn!(
                "Failed to cache {} for reinstall: {error:#}",
                path.display()
            );
        }
        self.refresh_mods();
        self.dirty_current_mut().extend(&dirty);
        self.emit_pending();
        if updated {
            self.emit(Event::Updated {
                from: old_id.unwrap_or(id),
                to:   id,
            });
        } else {
            self.emit(Event::Installed { id });
        }
        Ok(())
    }

    /// Installs paths in order, reporting per-file progress and collecting failures.
    ///
    /// A mod that needs option picks does not fail the batch: its [`OptionsPrompt`] is emitted as
    /// an inspection and the frontend answers with [`Command::Install`]. Only real failures
    /// (unreadable archive, wrong platform, conversion error) are aggregated.
    fn install_batch(&mut self, paths: Vec<PathBuf>, replace: Option<ModId>) -> Result<()> {
        let total = paths.len();
        self.installing = total;
        let mut errors: Vec<String> = vec![];
        for (index, path) in paths.iter().enumerate() {
            if let Some(job) = self.busy {
                let message = format!("Installing {} ({}/{})", path.display(), index + 1, total);
                self.progress = Some(message.clone());
                self.emit(Event::Progress { job, message });
                self.publish();
            }
            if let Err(e) = self.install_path(path, replace) {
                errors.push(format!("{}: {e:?}", path.display()));
            }
            self.installing = total - index - 1;
            self.publish();
        }
        self.installing = 0;
        self.progress = None;
        if errors.is_empty() {
            Ok(())
        } else {
            bail!(
                "One or more mods could not be installed. Details below:\n{}",
                errors.join("\n")
            )
        }
    }

    /// Opens and installs one path, deferring mods that need user input.
    fn install_path(&mut self, path: &Path, replace: Option<ModId>) -> Result<()> {
        match open_mod(&self.core, path, None)? {
            Opened::Mod(mod_) => {
                match self.classify(*mod_, replace, Some(path.to_path_buf())) {
                    Classified::Ready(candidate) => self.install(candidate),
                    Classified::NeedsOptions(prompt) => {
                        // The frontend resolves the prompt with an `Install` command, which the
                        // session queue runs after this batch job finishes.
                        log::info!(
                            "{} needs options — asking the frontend before installing",
                            path.display()
                        );
                        self.emit(Event::Inspection(Inspection::NeedsOptions(prompt)));
                        Ok(())
                    }
                    Classified::WrongPlatform { mod_is, current } => {
                        bail!(
                            "{} is for {mod_is}, but the current mode is {current}",
                            path.display()
                        )
                    }
                }
            }
            Opened::NeedsMeta(path) => {
                bail!(
                    "{} has no mod metadata — install it on its own to provide it",
                    path.display()
                )
            }
        }
    }

    /// Saves the change immediately.
    fn set_enabled(&mut self, ids: Vec<ModId>, enabled: bool) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let core = Arc::clone(&self.core);
        let mut dirty = Manifest::default();
        core.with_mod_manager(|manager| -> Result<()> {
            for id in &ids {
                let manifest = manager.set_enabled(id.0, enabled, None)?;
                dirty.extend(&manifest);
            }
            manager.save()?;
            Ok(())
        })?;
        self.dirty_current_mut().extend(&dirty);
        self.refresh_mods();
        self.emit_pending();
        Ok(())
    }

    fn set_options(&mut self, id: ModId, picks: Vec<ModOption>) -> Result<()> {
        let core = Arc::clone(&self.core);
        // Stage the old manifest too so removed option files become orphans in
        // the limited merge.
        let (old_manifest, manifest) = core.with_mod_manager(|manager| -> Result<_> {
            let old_manifest = manager
                .get_mod(id.0)
                .map(|m| m.manifest())
                .transpose()
                .context("Failed to read the mod's current option manifest")?
                .unwrap_or_default();
            let manifest = manager.set_enabled_options(id.0, picks)?;
            manager.save()?;
            Ok((old_manifest, manifest))
        })?;
        let mut dirty = Manifest::default();
        dirty.extend(&old_manifest);
        dirty.extend(&manifest);
        self.dirty_current_mut().extend(&dirty);
        self.refresh_mods();
        self.emit_pending();
        Ok(())
    }

    /// `index` is a load-order index, never a row index.
    fn move_to(&mut self, ids: Vec<ModId>, index: usize) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut order: Vec<ModId> = self.mods.iter().map(|m| ModId(m.hash())).collect();
        move_ids(&mut order, &ids, index, |id| *id);
        let hashes: Vec<usize> = order.iter().map(|id| id.0).collect();
        let mut dirty = Manifest::default();
        for id in &ids {
            if let Some(mod_) = self.mods.iter().find(|m| m.hash() == id.0) {
                let manifest = mod_.manifest_with_options(&mod_.enabled_options)?;
                dirty.extend(&manifest);
            }
        }
        {
            let core = Arc::clone(&self.core);
            core.with_mod_manager(|manager| -> Result<()> {
                manager.set_order(hashes);
                manager.save()?;
                Ok(())
            })?;
        }
        self.dirty_current_mut().extend(&dirty);
        self.refresh_mods();
        self.emit_pending();
        Ok(())
    }

    /// A failed merge restores the staged files, so nothing is lost.
    fn apply(&mut self) -> Result<()> {
        let mods = self.mods.clone();
        let dirty = std::mem::take(self.dirty_current_mut());
        match apply_changes(&self.core, mods, Some(dirty.clone())) {
            Ok(()) => {
                self.refresh_mods();
                self.emit_pending();
                Ok(())
            }
            Err(e) => {
                self.dirty_current_mut().extend(&dirty);
                self.emit_pending();
                Err(e.context("Failed to apply pending changes"))
            }
        }
    }

    /// Discards the current profile's pending files.
    fn cancel_pending(&mut self) -> Result<()> {
        self.dirty_current_mut().clear();
        self.refresh_mods();
        self.emit_pending();
        Ok(())
    }

    /// Deploys the merged output.
    fn deploy(&mut self) -> Result<()> {
        let core = Arc::clone(&self.core);
        core.with_deploy_manager(|dm| dm.deploy())?;
        Ok(())
    }

    /// Re-merges without changing the mod configuration.
    fn remerge(&mut self) -> Result<()> {
        let core = Arc::clone(&self.core);
        apply_changes(&core, vec![], None).context("Failed to re-merge mods")?;
        self.refresh_mods();
        Ok(())
    }

    fn reset_pending(&mut self) -> Result<()> {
        let core = Arc::clone(&self.core);
        core.with_deploy_manager(|manager| -> Result<()> {
            manager.reset_pending()?;
            manager.save()?;
            Ok(())
        })
    }

    /// Removes mods from the current profile and saves immediately.
    fn uninstall(&mut self, ids: Vec<ModId>) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let core = Arc::clone(&self.core);
        let mut dirty = Manifest::default();
        core.with_mod_manager(|manager| -> Result<()> {
            for id in &ids {
                let manifest = manager.del(id.0, None)?;
                dirty.extend(&manifest);
            }
            manager.save()?;
            Ok(())
        })?;
        self.dirty_current_mut().extend(&dirty);
        self.refresh_mods();
        self.emit(Event::Removed { ids });
        self.emit_pending();
        Ok(())
    }

    /// Saves the target profile immediately, so the addition survives a reload.
    fn add_to_profile(&mut self, ids: Vec<ModId>, profile: &ProfileName) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let core = Arc::clone(&self.core);
        core.with_mod_manager(|mm| mm.create_profile_if(profile.as_str()))?;
        let name = profile.as_str().to_owned();
        let mut dirty = Manifest::default();
        core.with_mod_manager(|manager| -> Result<()> {
            for id in &ids {
                if let Some((_, manifest)) =
                    manager.copy_to_profile(id.0, Some(&name.as_str().into()))?
                {
                    dirty.extend(&manifest);
                }
            }
            Ok(())
        })?;
        self.save_profile_named(profile.as_str())?;
        let files = {
            let entry = self.dirty.entry(profile.as_str().to_owned()).or_default();
            entry.extend(&dirty);
            entry.content_files.len() + entry.aoc_files.len()
        };
        self.emit(Event::PendingChanged {
            profile: profile.clone(),
            files,
        });
        Ok(())
    }

    /// The selection lives in the frontend, which clears it.
    fn switch_profile(&mut self, profile: ProfileName) -> Result<()> {
        let core = Arc::clone(&self.core);
        self.ensure_profile_known(&profile)?;
        core.change_profile(profile.as_str())?;
        self.dirty.entry(profile.as_str().to_owned()).or_default();
        self.refresh_mods();
        self.emit(Event::ProfilesChanged);
        self.emit_pending();
        Ok(())
    }

    /// Registers a profile whose directory exists but was never loaded. Without that, switching to
    /// it would leave the core without a profile to work with.
    fn ensure_profile_known(&self, profile: &ProfileName) -> Result<()> {
        let core = Arc::clone(&self.core);
        let dir = core.settings().profiles_dir().join(profile.as_str());
        if !dir.is_dir() {
            // `change_profile` creates it.
            return Ok(());
        }
        let file = dir.join("profile.yml");
        if !file.exists() {
            fs_err::write(
                &file,
                uk_util::yaml::to_string(&uk_manager::mods::Profile::default())?,
            )?;
        }
        core.with_mod_manager(|mm| mm.add_profile(profile.as_str().to_owned().into()));
        Ok(())
    }

    /// Switching creates the profile when it does not exist yet.
    fn create_profile(&mut self, profile: ProfileName) -> Result<()> {
        self.switch_profile(profile)
    }

    /// Copies a profile with its mods and pending files.
    fn duplicate_profile(&mut self, profile: ProfileName) -> Result<()> {
        let core = Arc::clone(&self.core);
        let profiles_dir = core.settings().profiles_dir();
        let source = profiles_dir.join(profile.as_str());
        if !source.is_dir() {
            bail!("Profile {} does not exist", profile.as_str());
        }
        let mut new_name = format!("{}_copy", profile.as_str());
        let mut counter = 2;
        while profiles_dir.join(&new_name).exists() {
            new_name = format!("{}_copy{counter}", profile.as_str());
            counter += 1;
        }
        uk_manager::util::copy_dir(&source, profiles_dir.join(&new_name))?;
        // The core needs a profile file to load the copy.
        let profile_file = profiles_dir.join(&new_name).join("profile.yml");
        if !profile_file.exists() {
            fs_err::write(
                &profile_file,
                uk_util::yaml::to_string(&uk_manager::mods::Profile::default())?,
            )?;
        }
        core.with_mod_manager(|mm| mm.add_profile(new_name.clone().into()));
        self.dirty.entry(new_name.clone()).or_default();
        self.emit(Event::ProfilesChanged);
        Ok(())
    }

    /// Renames a profile and carries its pending files along.
    fn rename_profile(&mut self, from: ProfileName, to: ProfileName) -> Result<()> {
        let core = Arc::clone(&self.core);
        let profiles_dir = core.settings().profiles_dir();
        let source = profiles_dir.join(from.as_str());
        let target = profiles_dir.join(to.as_str());
        if !source.is_dir() {
            bail!("Profile {} does not exist", from.as_str());
        }
        if target.exists() {
            bail!("Profile {} already exists", to.as_str());
        }
        fs_err::rename(&source, &target)?;
        // The core keeps profiles in a map, which needs the new name.
        core.with_mod_manager(|mm| mm.add_profile(to.as_str().to_owned().into()));
        if self.current_profile_name().as_str() == from.as_str() {
            core.change_profile(to.as_str())?;
        }
        if let Some(dirty) = self.dirty.remove(from.as_str()) {
            self.dirty.insert(to.as_str().to_owned(), dirty);
        } else {
            self.dirty.entry(to.as_str().to_owned()).or_default();
        }
        self.refresh_mods();
        self.emit(Event::ProfilesChanged);
        self.emit_pending();
        Ok(())
    }

    /// Deletes a profile and any mod files no remaining profile uses. The active profile cannot be
    /// deleted.
    fn delete_profile(&mut self, profile: ProfileName) -> Result<()> {
        let core = Arc::clone(&self.core);
        if self.current_profile_name().as_str() == profile.as_str() {
            bail!("Cannot delete the active profile — switch to another one first");
        }
        let profiles_dir = core.settings().profiles_dir();
        let dir = profiles_dir.join(profile.as_str());
        if !dir.is_dir() {
            bail!("Profile {} does not exist", profile.as_str());
        }
        // The profile may have appeared on disk after the core was built. Register it, or
        // `get_profile` below panics.
        self.ensure_profile_known(&profile)?;
        // Capture the deleted profile's mods while it is still loadable.
        let deleted_mods: Vec<(usize, PathBuf)> = core.with_mod_manager(|manager| {
            manager
                .get_profile(Some(&profile.as_str().into()))
                .mods()
                .iter()
                .map(|(h, m)| (*h, m.path.clone()))
                .collect()
        });
        fs_err::remove_dir_all(&dir)?;
        // Remove mod files that no remaining profile references.
        let mut assigned = FxHashSet::default();
        for other in core.settings().profiles() {
            core.with_mod_manager(|manager| {
                assigned.extend(manager.get_profile(Some(&other)).mods().keys().copied());
            });
        }
        for (hash, path) in deleted_mods {
            if !assigned.contains(&hash) {
                log::info!("Removing orphaned mod file {}", path.display());
                // Cleanup failure must not fail the delete, but it must be logged.
                let result = if path.is_dir() {
                    fs_err::remove_dir_all(&path)
                } else {
                    fs_err::remove_file(&path)
                };
                if let Err(e) = result {
                    log::warn!(
                        "Failed to remove orphaned mod file {}: {e:?}",
                        path.display()
                    );
                }
            }
        }
        self.dirty.remove(profile.as_str());
        self.emit(Event::ProfilesChanged);
        self.emit_pending();
        Ok(())
    }

    fn dev_update(&mut self, ids: Vec<ModId>, folders: Vec<PathBuf>) -> Result<()> {
        let mods = self.mods_for(&ids)?;
        let core = Arc::clone(&self.core);
        let dirty = dev_update_mods(&core, mods, folders)?;
        core.with_mod_manager(|mm| mm.save())?;
        self.dirty_current_mut().extend(&dirty);
        self.refresh_mods();
        self.emit_pending();
        Ok(())
    }

    fn extract(&mut self, ids: Vec<ModId>, dest: PathBuf) -> Result<()> {
        let mods = self.mods_for(&ids)?;
        let core = Arc::clone(&self.core);
        extract_mods(&core, mods, dest)?;
        Ok(())
    }

    /// Rebuilds the managers and refreshes mods and per-profile pending entries.
    fn reload(&mut self) -> Result<()> {
        let core = Arc::clone(&self.core);
        core.reload()?;
        let profiles: Vec<String> = core.settings().profiles().map(|p| p.to_string()).collect();
        self.dirty.retain(|k, _| profiles.iter().any(|p| p == k));
        for p in &profiles {
            self.dirty.entry(p.clone()).or_default();
        }
        self.refresh_mods();
        self.emit(Event::ProfilesChanged);
        self.emit(Event::SettingsChanged);
        self.emit_pending();
        Ok(())
    }

    /// Imports Cemu settings, then reloads.
    fn import_cemu(&mut self, path: PathBuf) -> Result<()> {
        let core = Arc::clone(&self.core);
        crate::import_cemu_settings(&core, &path)?;
        self.reload()
    }

    /// Migrates a BCML installation, then reloads.
    fn migrate_bcml(&mut self) -> Result<()> {
        let core = Arc::clone(&self.core);
        crate::migrate_bcml(&core)?;
        self.reload()
    }

    fn package(&mut self, source: PathBuf, dest: PathBuf, meta: Meta) -> Result<()> {
        let core = Arc::clone(&self.core);
        crate::package::package_mod(&core, source, dest, meta)?;
        self.emit(Event::Packaged);
        Ok(())
    }

    /// Reports the parsed metadata as an event.
    fn parse_meta(&mut self, path: PathBuf) -> Result<()> {
        let meta = crate::package::parse_meta(&path)?;
        self.emit(Event::PackageMeta(meta));
        Ok(())
    }

    /// The outcome arrives as `UpdateAvailable`, `Changelog`, or no event.
    fn check_for_updates(&mut self) -> Result<()> {
        use crate::host::updates::ReleaseCheck;
        match crate::host::updates::check_releases(&self.core) {
            ReleaseCheck::OfferUpdate(version) => self.emit(Event::UpdateAvailable(version)),
            ReleaseCheck::Changelog(md) => self.emit(Event::Changelog(md)),
            ReleaseCheck::None => {}
        }
        Ok(())
    }

    /// The frontend restarts the process on [`Event::Restart`].
    fn install_update(&mut self, version: VersionResponse) -> Result<()> {
        crate::host::updates::install_update(version)?;
        self.emit(Event::Restart);
        Ok(())
    }

    /// Returns the mods in the order of `ids`.
    fn mods_for(&self, ids: &[ModId]) -> Result<Vec<Mod>> {
        ids.iter()
            .map(|id| {
                self.mods
                    .iter()
                    .find(|m| m.hash() == id.0)
                    .cloned()
                    .with_context(|| format!("Mod {} is not installed", id.0))
            })
            .collect()
    }

    /// The core only saves the active profile, so other profiles are written here.
    fn save_profile_named(&self, name: &str) -> Result<()> {
        let core = Arc::clone(&self.core);
        let yaml = core.with_mod_manager(|manager| -> Result<String> {
            let profile = manager.get_profile(Some(&name.into()));
            uk_util::yaml::to_string(&*profile).context("Failed to serialize profile data")
        })?;
        let path = core
            .settings()
            .profiles_dir()
            .join(name)
            .join("profile.yml");
        fs_err::write(&path, yaml)
            .with_context(|| format!("Failed to save profile data to {}", path.display()))?;
        Ok(())
    }
}
