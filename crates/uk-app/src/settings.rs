//! Editable settings drafts. A frontend edits a [`SettingsDraft`], and
//! [`SettingsDraft::validate`] turns it into a core [`Settings`], checking every platform config
//! before applying anything. Dump endianness comes from the [`Platform`], never from a path
//! substring. [`SettingsDraft::wipe_needed`] and the `SaveSettings` command decide when the old
//! deploy output must be wiped.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow_ext::{Context, Result};
use serde::{Deserialize, Serialize};
use uk_content::{constants::Language, prelude::Endian};
use uk_manager::settings::{DeployConfig, Platform, PlatformSettings, Settings, UpdatePreference};
use uk_reader::ResourceReader;

/// The dump source being edited in a [`PlatformDraft`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum DumpDraft {
    Unpacked {
        host_path:   PathBuf,
        content_dir: Option<PathBuf>,
        update_dir:  Option<PathBuf>,
        aoc_dir:     Option<PathBuf>,
    },
    ZArchive {
        content_dir: PathBuf,
        update_dir:  PathBuf,
        aoc_dir:     Option<PathBuf>,
        host_path:   PathBuf,
    },
    Packages {
        base:    PathBuf,
        updates: Vec<PathBuf>,
        dlc:     Vec<PathBuf>,
        keys:    PathBuf,
    },
}

impl DumpDraft {
    pub fn host_path(&self) -> &Path {
        match self {
            DumpDraft::Unpacked { host_path, .. } => host_path.as_path(),
            DumpDraft::ZArchive { host_path, .. } => host_path.as_path(),
            DumpDraft::Packages { base, .. } => base.as_path(),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            DumpDraft::Unpacked {
                content_dir,
                update_dir,
                aoc_dir,
                ..
            } => {
                content_dir
                    .as_ref()
                    .map(|d| d.as_os_str().is_empty())
                    .unwrap_or(true)
                    && update_dir
                        .as_ref()
                        .map(|d| d.as_os_str().is_empty())
                        .unwrap_or(true)
                    && aoc_dir
                        .as_ref()
                        .map(|d| d.as_os_str().is_empty())
                        .unwrap_or(true)
            }
            DumpDraft::ZArchive { host_path, .. } => host_path.as_os_str().is_empty(),
            DumpDraft::Packages {
                base,
                updates,
                dlc,
                keys,
            } => {
                base.as_os_str().is_empty()
                    && updates.is_empty()
                    && dlc.is_empty()
                    && keys.as_os_str().is_empty()
            }
        }
    }
}

impl TryFrom<&ResourceReader> for DumpDraft {
    type Error = anyhow_ext::Error;

    fn try_from(reader: &ResourceReader) -> Result<Self> {
        serde_json::from_str(&reader.source_ser())
            .context("Saved dump source does not match a known dump type")
    }
}

/// An editable per-platform configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformDraft {
    pub language: Language,
    pub profile: String,
    pub dump: DumpDraft,
    pub deploy_config: DeployConfig,
}

impl Default for PlatformDraft {
    fn default() -> Self {
        Self {
            language: Language::USen,
            profile: "Default".into(),
            dump: DumpDraft::Unpacked {
                host_path:   Default::default(),
                content_dir: Default::default(),
                update_dir:  Default::default(),
                aoc_dir:     Default::default(),
            },
            deploy_config: Default::default(),
        }
    }
}

/// The dump endianness for a platform. Taken from the platform rather than guessed from the path.
pub fn dump_endian(platform: Platform) -> Endian {
    Endian::from(platform)
}

/// Compares the dump directories and paths, not just the host root.
fn dump_eq(a: &DumpDraft, b: &DumpDraft) -> bool {
    match (a, b) {
        (
            DumpDraft::Unpacked {
                content_dir: c1,
                update_dir: u1,
                aoc_dir: d1,
                ..
            },
            DumpDraft::Unpacked {
                content_dir: c2,
                update_dir: u2,
                aoc_dir: d2,
                ..
            },
        ) => c1 == c2 && u1 == u2 && d1 == d2,
        (DumpDraft::ZArchive { host_path: h1, .. }, DumpDraft::ZArchive { host_path: h2, .. }) => {
            h1 == h2
        }
        (
            DumpDraft::Packages {
                base: b1,
                updates: u1,
                dlc: d1,
                keys: k1,
            },
            DumpDraft::Packages {
                base: b2,
                updates: u2,
                dlc: d2,
                keys: k2,
            },
        ) => b1 == b2 && u1 == u2 && d1 == d2 && k1 == k2,
        _ => false,
    }
}

impl PlatformDraft {
    /// A draft for a platform with no saved config counts as changed only when it points at a dump
    /// or an output folder.
    pub fn differs_from(&self, saved: Option<&PlatformSettings>) -> bool {
        match saved {
            None => !self.dump.is_empty() || !self.deploy_config.output.as_os_str().is_empty(),
            Some(saved) => {
                self.language != saved.language
                    || match (
                        &saved.deploy_config,
                        self.deploy_config.output.as_os_str().is_empty(),
                    ) {
                        (None, true) => false,
                        (None, false) => true,
                        (Some(d), _) => d != &self.deploy_config,
                    }
                    // An undecodable saved dump source counts as a change, so `validate` re-checks
                    // it.
                    || !DumpDraft::try_from(saved.dump.as_ref())
                        .is_ok_and(|d| dump_eq(&self.dump, &d))
            }
        }
    }

    /// Builds a [`PlatformSettings`]. The dump endianness comes from `platform`.
    pub fn validate(self, platform: Platform) -> Result<PlatformSettings> {
        let dump = match self.dump {
            DumpDraft::Unpacked {
                content_dir,
                update_dir,
                aoc_dir,
                ..
            } => {
                let endian = dump_endian(platform);
                Arc::new(ResourceReader::from_unpacked_dirs(
                    content_dir,
                    update_dir,
                    aoc_dir,
                    endian,
                )?)
            }
            DumpDraft::ZArchive { host_path, .. } => {
                Arc::new(ResourceReader::from_zarchive(host_path)?)
            }
            DumpDraft::Packages {
                base,
                updates,
                dlc,
                keys,
            } => {
                if platform != Platform::Switch {
                    anyhow::bail!("NSP/XCI packages are only supported in Switch mode");
                }
                Arc::new(ResourceReader::from_packages(base, updates, dlc, keys)?)
            }
        };
        Ok(PlatformSettings {
            language: self.language,
            profile: self.profile.into(),
            dump,
            deploy_config: if self.deploy_config.output.as_os_str().is_empty() {
                None
            } else {
                Some(self.deploy_config)
            },
        })
    }
}

impl TryFrom<&PlatformSettings> for PlatformDraft {
    type Error = anyhow_ext::Error;

    fn try_from(settings: &PlatformSettings) -> Result<Self> {
        Ok(Self {
            language: settings.language,
            profile: settings.profile.to_string(),
            dump: DumpDraft::try_from(settings.dump.as_ref())?,
            deploy_config: settings.deploy_config.as_ref().cloned().unwrap_or_default(),
        })
    }
}

/// An editable copy of the core [`Settings`]. UI language is not included: it belongs to the
/// frontend's own state file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsDraft {
    pub current_mode: Platform,
    pub system_7z: bool,
    pub storage_dir: PathBuf,
    pub check_updates: UpdatePreference,
    pub show_changelog: bool,
    pub wiiu: Option<PlatformDraft>,
    pub switch: Option<PlatformDraft>,
}

impl SettingsDraft {
    /// Fails with context when a saved dump source cannot be decoded.
    pub fn try_from_settings(settings: &Settings) -> Result<Self> {
        Ok(Self {
            current_mode: settings.current_mode,
            system_7z: settings.system_7z,
            storage_dir: settings.storage_dir.clone(),
            check_updates: settings.check_updates.clone(),
            show_changelog: settings.show_changelog,
            wiiu: settings
                .wiiu_config
                .as_ref()
                .map(PlatformDraft::try_from)
                .transpose()
                .context("Invalid saved Wii U configuration")?,
            switch: settings
                .switch_config
                .as_ref()
                .map(PlatformDraft::try_from)
                .transpose()
                .context("Invalid saved Switch configuration")?,
        })
    }

    /// Creates a default draft when `platform` has none, because the settings UI renders both
    /// platform sections.
    pub fn platform_draft_mut(&mut self, platform: Platform) -> &mut PlatformDraft {
        let slot = match platform {
            Platform::WiiU => &mut self.wiiu,
            Platform::Switch => &mut self.switch,
        };
        slot.get_or_insert_with(PlatformDraft::default)
    }

    /// Whether anything in the draft differs from the saved settings.
    pub fn differs_from(&self, saved: &Settings) -> bool {
        fn platform_differs(
            draft: &Option<PlatformDraft>,
            saved: Option<&PlatformSettings>,
        ) -> bool {
            match (draft, saved) {
                (Some(d), s) => d.differs_from(s),
                // Dropping a saved config counts only if it was non-empty.
                (None, Some(s)) => {
                    DumpDraft::try_from(s.dump.as_ref()).is_ok_and(|d| !d.is_empty())
                        || s.deploy_config
                            .as_ref()
                            .is_some_and(|d| !d.output.as_os_str().is_empty())
                }
                (None, None) => false,
            }
        }
        self.current_mode != saved.current_mode
            || self.system_7z != saved.system_7z
            || self.storage_dir != saved.storage_dir
            || self.check_updates != saved.check_updates
            || self.show_changelog != saved.show_changelog
            || platform_differs(&self.wiiu, saved.wiiu_config.as_ref())
            || platform_differs(&self.switch, saved.switch_config.as_ref())
    }

    /// Validates both platform drafts before building anything, so a bad config never leaves a
    /// half-applied settings file. A platform whose draft is unchanged keeps its saved config, and
    /// an untouched default draft for an unconfigured platform stays `None`. Scalar fields and the
    /// file path come from `old`.
    pub fn validate(self, old: &Settings) -> Result<Settings> {
        fn platform_into(
            draft: Option<PlatformDraft>,
            saved: Option<&PlatformSettings>,
            platform: Platform,
            label: &str,
        ) -> Result<Option<PlatformSettings>> {
            match draft {
                None => Ok(saved.cloned()),
                Some(d) if !d.differs_from(saved) => Ok(saved.cloned()),
                Some(d) => {
                    d.validate(platform)
                        .map(Some)
                        .with_context(|| format!("Invalid {label} configuration"))
                }
            }
        }
        let wiiu = platform_into(self.wiiu, old.wiiu_config.as_ref(), Platform::WiiU, "Wii U")?;
        let switch = platform_into(
            self.switch,
            old.switch_config.as_ref(),
            Platform::Switch,
            "Switch",
        )?;
        let mut settings = old.clone();
        settings.current_mode = self.current_mode;
        settings.system_7z = self.system_7z;
        settings.storage_dir = self.storage_dir;
        settings.check_updates = self.check_updates;
        settings.show_changelog = self.show_changelog;
        settings.wiiu_config = wiiu;
        settings.switch_config = switch;
        Ok(settings)
    }

    /// `Settings::wipe_output` removes the previous current platform's output folder, so the
    /// decision is keyed on that platform, not the draft's `current_mode`, which may have just
    /// changed. Switching platforms also counts, because the active output target changes. Edits
    /// to the inactive platform's deploy config do not.
    pub fn wipe_needed(&self, old: &Settings) -> bool {
        let mode = old.current_mode;
        let old_dep = match mode {
            Platform::WiiU => old.wiiu_config.as_ref(),
            Platform::Switch => old.switch_config.as_ref(),
        }
        .and_then(|c| c.deploy_config.as_ref());
        // Nothing was configured for the old platform, so there is nothing to remove.
        let Some(old_dep) = old_dep else {
            return false;
        };
        if self.current_mode != mode {
            return true;
        }
        let new_draft = match mode {
            Platform::WiiU => self.wiiu.as_ref(),
            Platform::Switch => self.switch.as_ref(),
        };
        match new_draft {
            Some(new) => {
                let new = &new.deploy_config;
                old_dep.layout != new.layout
                    || old_dep.method != new.method
                    || old_dep.output != new.output
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_settings(dir: &tempfile::TempDir) -> Settings {
        Settings::load_from(&dir.path().join("settings.yml"))
            .read()
            .clone()
    }

    /// Creates a fake unpacked dump (the reader checks these files exist).
    fn fake_dump(root: &Path) -> PathBuf {
        let content = root.join("content");
        std::fs::create_dir_all(content.join("Map/MainField/A-1"))
            .expect("create unpacked dump fixture directory");
        std::fs::write(
            content.join("Map/MainField/A-1/A-1.00_Clustering.sblwp"),
            b"",
        )
        .expect("write base resource for unpacked dump fixture");
        content
    }

    #[test]
    fn package_settings_round_trip_and_validate() {
        let dir = tempfile::tempdir().expect("create temporary settings fixture directory");
        let fixture = uk_testkit::switch::switch_packages(dir.path());
        let draft = PlatformDraft {
            dump: DumpDraft::Packages {
                base:    fixture.base_nsp.clone(),
                updates: vec![fixture.update_nsp.clone()],
                dlc:     vec![fixture.dlc_nsp.clone()],
                keys:    fixture.keys.clone(),
            },
            ..Default::default()
        };
        let platform = draft
            .clone()
            .validate(Platform::Switch)
            .expect("validate Switch package draft");
        let decoded =
            DumpDraft::try_from(platform.dump.as_ref()).expect("decode validated package dump");
        assert_eq!(decoded, draft.dump);

        let mut settings = test_settings(&dir);
        settings.current_mode = Platform::Switch;
        settings.switch_config = Some(platform);
        settings
            .save()
            .expect("save settings with a Switch package dump");
        let loaded = Settings::read(settings.file_path()).expect("reload saved Switch settings");
        let decoded = DumpDraft::try_from(
            loaded
                .switch_config
                .as_ref()
                .expect("saved Switch config")
                .dump
                .as_ref(),
        )
        .expect("decode saved package dump");
        assert_eq!(decoded, draft.dump);
        assert!(draft.validate(Platform::WiiU).is_err());
    }

    #[test]
    fn endian_comes_from_platform_not_path() {
        // A "content"-named folder must not imply Big endian.
        assert_eq!(dump_endian(Platform::WiiU), Endian::Big);
        assert_eq!(dump_endian(Platform::Switch), Endian::Little);
        // And a Switch dump under a "content" folder validates as Little.
        let dir = tempfile::tempdir().expect("create temporary settings fixture directory");
        let content = fake_dump(dir.path());
        let draft = PlatformDraft {
            dump: DumpDraft::Unpacked {
                host_path:   "/".into(),
                content_dir: Some(content),
                update_dir:  None,
                aoc_dir:     None,
            },
            ..Default::default()
        };
        assert!(draft.validate(Platform::Switch).is_ok());
    }

    #[test]
    fn validate_checks_all_platforms_before_applying() {
        let dir = tempfile::tempdir().expect("create temporary settings fixture directory");
        let old = test_settings(&dir);
        let mut draft =
            SettingsDraft::try_from_settings(&old).expect("build draft from test settings");
        // Broken Switch config (ZArchive pointing nowhere) plus a valid scalar edit.
        draft.switch = Some(PlatformDraft {
            dump: DumpDraft::ZArchive {
                content_dir: Default::default(),
                update_dir:  Default::default(),
                aoc_dir:     None,
                host_path:   dir.path().join("missing.wua"),
            },
            ..Default::default()
        });
        draft.system_7z = !old.system_7z;
        // Must fail, and must not produce a half-validated Settings.
        assert!(draft.validate(&old).is_err());
    }

    #[test]
    fn validate_rejects_missing_base_dir() {
        let dir = tempfile::tempdir().expect("create temporary settings fixture directory");
        let old = test_settings(&dir);
        let mut draft =
            SettingsDraft::try_from_settings(&old).expect("build draft from test settings");
        // A dump draft pointing at a nonexistent folder fails validation.
        draft.wiiu = Some(PlatformDraft {
            dump: DumpDraft::Unpacked {
                host_path:   "/".into(),
                content_dir: Some(dir.path().join("no-such-dump")),
                update_dir:  None,
                aoc_dir:     None,
            },
            ..Default::default()
        });
        assert!(draft.validate(&old).is_err());
    }

    #[test]
    fn untouched_default_draft_stays_none() {
        let dir = tempfile::tempdir().expect("create temporary settings fixture directory");
        let old = test_settings(&dir);
        let mut draft =
            SettingsDraft::try_from_settings(&old).expect("build draft from test settings");
        // Rendering the platform section creates a default draft, which must not validate into an
        // error or be saved.
        let _ = draft.platform_draft_mut(Platform::WiiU);
        let validated = draft
            .clone()
            .validate(&old)
            .expect("validate draft with untouched Wii U defaults");
        assert!(validated.wiiu_config.is_none());
        assert!(!draft.differs_from(&old));
    }

    #[test]
    fn wipe_needed_only_on_deploy_change() {
        let dir = tempfile::tempdir().expect("create temporary settings fixture directory");
        let old = test_settings(&dir);
        let mut draft =
            SettingsDraft::try_from_settings(&old).expect("build draft from test settings");
        assert!(!draft.wipe_needed(&old));
        draft.storage_dir = dir.path().join("elsewhere");
        assert!(
            !draft.wipe_needed(&old),
            "storage change alone must not wipe"
        );
    }

    /// Settings with a configured Wii U deploy output.
    fn configured_old(dir: &tempfile::TempDir) -> Settings {
        let content = fake_dump(dir.path());
        let dump = Arc::new(
            ResourceReader::from_unpacked_dirs(
                Some(&content),
                None::<&Path>,
                None::<&Path>,
                Endian::Big,
            )
            .expect("open unpacked Wii U dump fixture"),
        );
        let mut old = test_settings(dir);
        old.current_mode = Platform::WiiU;
        old.wiiu_config = Some(PlatformSettings {
            language: Language::USen,
            profile: "Default".into(),
            dump,
            deploy_config: Some(DeployConfig {
                output: dir.path().join("out"),
                ..Default::default()
            }),
        });
        old
    }

    #[test]
    fn wipe_needed_keys_on_old_mode() {
        let dir = tempfile::tempdir().expect("create temporary settings fixture directory");
        let old = configured_old(&dir);
        // Editing the inactive Switch platform must not wipe the Wii U output.
        let mut draft =
            SettingsDraft::try_from_settings(&old).expect("build draft from test settings");
        draft
            .platform_draft_mut(Platform::Switch)
            .deploy_config
            .output = "/elsewhere".into();
        assert!(!draft.wipe_needed(&old));
        // Changing the active platform's deploy output wipes.
        let mut draft =
            SettingsDraft::try_from_settings(&old).expect("build draft from test settings");
        draft
            .platform_draft_mut(Platform::WiiU)
            .deploy_config
            .output = dir.path().join("out2");
        assert!(draft.wipe_needed(&old));
        // Switching platforms wipes the old platform's output.
        let mut draft =
            SettingsDraft::try_from_settings(&old).expect("build draft from test settings");
        draft.current_mode = Platform::Switch;
        assert!(draft.wipe_needed(&old));
    }

    #[test]
    fn differs_from_matches_saved() {
        let dir = tempfile::tempdir().expect("create temporary settings fixture directory");
        let old = test_settings(&dir);
        let draft = SettingsDraft::try_from_settings(&old).expect("build draft from test settings");
        assert!(!draft.differs_from(&old));
        let mut changed = draft.clone();
        changed.show_changelog = !old.show_changelog;
        assert!(changed.differs_from(&old));
    }
}
