//! Strict, non-persisting readiness checks for guided first-time setup.
//!
//! Ordinary settings saves intentionally remain permissive: a frontend may use
//! them to save partial configuration. A setup wizard needs a stronger contract
//! before it can tell the user that UKMM is ready. This module checks each
//! selected platform without changing settings, and offers real filesystem
//! probes for the storage and deployment choices.

use std::{
    fs::OpenOptions,
    io::Write,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use fs_err as fs;
use uk_content::constants::Language;
use uk_manager::{
    settings::{DeployMethod, Platform},
    util::{create_symlink, remove_symlink},
};

use crate::settings::{DumpDraft, PlatformDraft, SettingsDraft, dump_endian};

const CONTENT_TEST: &str = "Map/MainField/A-1/A-1.00_Clustering.sblwp";
const UPDATE_TEST: &str = "Actor/Pack/Enemy_Lynel_Dark.sbactorpack";
const AOC_TEST: &str = "Pack/AocMainField.pack";
static PROBE_ID: AtomicU64 = AtomicU64::new(0);

/// The setup field associated with an issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SetupField {
    Platform,
    Base,
    Update,
    Dlc,
    Wua,
    Keys,
    Language,
    Storage,
    DeployOutput,
    DeployMethod,
}

/// A stable, frontend-localizable readiness failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SetupIssueKind {
    Required,
    NotFound,
    Invalid,
    Unsupported,
    LanguageUnavailable,
    NotWritable,
    PathOverlap,
    HardLinkUnsupported,
    SymlinkUnsupported,
}

/// One reason a draft is not ready for guided setup to finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupIssue {
    pub field:  SetupField,
    pub kind:   SetupIssueKind,
    pub path:   Option<PathBuf>,
    /// Low-level context useful for logs or an expandable error detail.
    pub detail: Option<String>,
}

impl SetupIssue {
    fn new(field: SetupField, kind: SetupIssueKind, path: Option<&Path>) -> Self {
        Self {
            field,
            kind,
            path: path.map(Path::to_path_buf),
            detail: None,
        }
    }

    fn with_detail(mut self, detail: impl ToString) -> Self {
        self.detail = Some(detail.to_string());
        self
    }
}

/// The result of inspecting a setup draft.
#[derive(Debug, Clone, Default)]
pub struct SetupReport {
    /// The platform this report describes, when it was produced for one.
    pub platform:  Option<Platform>,
    pub issues:    Vec<SetupIssue>,
    /// Languages actually present in the dump, in the game's canonical order.
    pub languages: Vec<Language>,
}

impl SetupReport {
    pub fn is_ready(&self) -> bool {
        self.issues.is_empty()
    }

    pub fn issues_for(&self, field: SetupField) -> impl Iterator<Item = &SetupIssue> {
        self.issues.iter().filter(move |issue| issue.field == field)
    }

    pub fn has_game_issues(&self) -> bool {
        self.issues.iter().any(|issue| {
            matches!(
                issue.field,
                SetupField::Platform
                    | SetupField::Base
                    | SetupField::Update
                    | SetupField::Dlc
                    | SetupField::Wua
                    | SetupField::Keys
                    | SetupField::Language
            )
        })
    }

    pub fn has_deployment_issues(&self) -> bool {
        self.issues.iter().any(|issue| {
            matches!(
                issue.field,
                SetupField::Storage | SetupField::DeployOutput | SetupField::DeployMethod
            )
        })
    }
}

/// Inspects one platform and reads its required dump resources.
///
/// This does not create directories or write probe files. It is suitable for
/// validating a game page before the user advances. The report may also
/// contain missing storage/output errors for the later setup pages.
pub fn inspect_platform(draft: &SettingsDraft, platform: Platform) -> SetupReport {
    let mut report = SetupReport {
        platform: Some(platform),
        ..Default::default()
    };
    let Some(config) = platform_config(draft, platform) else {
        report.issues.push(SetupIssue::new(
            SetupField::Platform,
            SetupIssueKind::Required,
            None,
        ));
        return report;
    };

    inspect_dump(platform, config, &mut report);
    if draft.storage_dir.as_os_str().is_empty() {
        report.issues.push(SetupIssue::new(
            SetupField::Storage,
            SetupIssueKind::Required,
            None,
        ));
    }
    if config.deploy_config.output.as_os_str().is_empty() {
        report.issues.push(SetupIssue::new(
            SetupField::DeployOutput,
            SetupIssueKind::Required,
            None,
        ));
    }
    inspect_path_overlaps(draft, config, &mut report);
    report
}

/// Inspects the active platform.
pub fn inspect_setup(draft: &SettingsDraft) -> SetupReport {
    inspect_platform(draft, draft.current_mode)
}

/// Probes every supplied platform, sharing one storage writability probe.
///
/// Probe files and links have unique names and are removed before returning.
/// Parent directories may be created, just as they would be by a real merge or
/// deployment. No settings are saved and no game files are changed.
pub fn probe_platforms(
    draft: &SettingsDraft,
    platforms: &[Platform],
) -> Vec<(Platform, SetupReport)> {
    let mut reports = platforms
        .iter()
        .map(|platform| (*platform, inspect_platform(draft, *platform)))
        .collect::<Vec<_>>();
    if reports.iter().any(|(_, report)| !report.is_ready()) {
        return reports;
    }

    if let Err(error) = probe_directory(&draft.storage_dir) {
        for (_, report) in &mut reports {
            report.issues.push(
                SetupIssue::new(
                    SetupField::Storage,
                    SetupIssueKind::NotWritable,
                    Some(&draft.storage_dir),
                )
                .with_detail(&error),
            );
        }
        return reports;
    }

    for (platform, report) in &mut reports {
        let Some(config) = platform_config(draft, *platform) else {
            continue;
        };
        let (dest_content, _) = config
            .deploy_config
            .final_output_paths(dump_endian(*platform));
        if let Err(error) = probe_directory(&dest_content) {
            report.issues.push(
                SetupIssue::new(
                    SetupField::DeployOutput,
                    SetupIssueKind::NotWritable,
                    Some(&dest_content),
                )
                .with_detail(error),
            );
            continue;
        }

        let method = config.deploy_config.method;
        let probe_result = match method {
            DeployMethod::Copy => Ok(()),
            DeployMethod::HardLink => probe_hard_link(&draft.storage_dir, &dest_content),
            DeployMethod::Symlink => probe_symlink(&draft.storage_dir, &dest_content),
        };
        if let Err(error) = probe_result {
            let kind = match method {
                DeployMethod::HardLink => SetupIssueKind::HardLinkUnsupported,
                DeployMethod::Symlink => SetupIssueKind::SymlinkUnsupported,
                DeployMethod::Copy => SetupIssueKind::NotWritable,
            };
            report.issues.push(
                SetupIssue::new(SetupField::DeployMethod, kind, Some(&dest_content))
                    .with_detail(error),
            );
        }
    }
    reports
}

/// Runs [`inspect_setup`], then probes the active storage and deployment paths.
pub fn probe_setup(draft: &SettingsDraft) -> SetupReport {
    probe_platforms(draft, &[draft.current_mode])
        .pop()
        .map(|(_, report)| report)
        .unwrap_or_default()
}

/// Probes one platform, sharing the implementation with [`probe_platforms`].
pub fn probe_platform(draft: &SettingsDraft, platform: Platform) -> SetupReport {
    probe_platforms(draft, &[platform])
        .pop()
        .map(|(_, report)| report)
        .unwrap_or_default()
}

fn platform_config(draft: &SettingsDraft, platform: Platform) -> Option<&PlatformDraft> {
    match platform {
        Platform::WiiU => draft.wiiu.as_ref(),
        Platform::Switch => draft.switch.as_ref(),
    }
}

fn inspect_dump(platform: Platform, config: &PlatformDraft, report: &mut SetupReport) {
    match &config.dump {
        DumpDraft::Unpacked {
            content_dir,
            update_dir,
            aoc_dir,
            ..
        } => {
            require_path(content_dir.as_deref(), SetupField::Base, report);
            if platform == Platform::WiiU {
                require_path(update_dir.as_deref(), SetupField::Update, report);
            }
            if let Some(path) = aoc_dir
                .as_deref()
                .filter(|path| !path.as_os_str().is_empty())
            {
                require_path(Some(path), SetupField::Dlc, report);
            }
            if let Some(path) = content_dir.as_deref() {
                if !path.join(CONTENT_TEST).exists() {
                    report.issues.push(SetupIssue::new(
                        SetupField::Base,
                        SetupIssueKind::Invalid,
                        Some(path),
                    ));
                }
                if platform == Platform::Switch && !path.join(UPDATE_TEST).exists() {
                    report.issues.push(SetupIssue::new(
                        SetupField::Base,
                        SetupIssueKind::Invalid,
                        Some(path),
                    ));
                }
            }
            if platform == Platform::WiiU
                && let Some(path) = update_dir.as_deref()
                && !path.join(UPDATE_TEST).exists()
            {
                report.issues.push(SetupIssue::new(
                    SetupField::Update,
                    SetupIssueKind::Invalid,
                    Some(path),
                ));
            }
            if let Some(path) = aoc_dir
                .as_deref()
                .filter(|path| !path.as_os_str().is_empty())
                && !path.join(AOC_TEST).exists()
            {
                report.issues.push(SetupIssue::new(
                    SetupField::Dlc,
                    SetupIssueKind::Invalid,
                    Some(path),
                ));
            }
        }
        DumpDraft::ZArchive { host_path, .. } => {
            if platform != Platform::WiiU {
                report.issues.push(SetupIssue::new(
                    SetupField::Wua,
                    SetupIssueKind::Unsupported,
                    Some(host_path),
                ));
                return;
            }
            require_path(Some(host_path), SetupField::Wua, report);
        }
        DumpDraft::Packages {
            base,
            updates,
            dlc,
            keys,
        } => {
            if platform != Platform::Switch {
                report.issues.push(SetupIssue::new(
                    SetupField::Base,
                    SetupIssueKind::Unsupported,
                    Some(base),
                ));
                return;
            }
            require_path(Some(base), SetupField::Base, report);
            require_path(Some(keys), SetupField::Keys, report);
            for update in updates {
                require_path(Some(update), SetupField::Update, report);
            }
            for package in dlc {
                require_path(Some(package), SetupField::Dlc, report);
            }
        }
    }
    if report.has_game_issues() {
        return;
    }

    let reader = match config.clone().validate(platform) {
        Ok(settings) => settings.dump,
        Err(error) => {
            let field = match config.dump {
                DumpDraft::ZArchive { .. } => SetupField::Wua,
                DumpDraft::Unpacked { .. } | DumpDraft::Packages { .. } => SetupField::Base,
            };
            report.issues.push(
                SetupIssue::new(
                    field,
                    SetupIssueKind::Invalid,
                    Some(config.dump.host_path()),
                )
                .with_detail(error),
            );
            return;
        }
    };

    match &config.dump {
        DumpDraft::Unpacked {
            content_dir,
            update_dir,
            aoc_dir,
            ..
        } => {
            if let Some(base) = content_dir.as_deref() {
                read_resource(
                    reader.source().get_base_file_data(Path::new(CONTENT_TEST)),
                    SetupField::Base,
                    base,
                    report,
                );
                if platform == Platform::Switch {
                    read_resource(
                        fs::read(base.join(UPDATE_TEST)).map_err(Into::into),
                        SetupField::Base,
                        base,
                        report,
                    );
                }
            }
            if platform == Platform::WiiU
                && let Some(update) = update_dir.as_deref()
            {
                read_resource(
                    reader.source().get_update_file_data(Path::new(UPDATE_TEST)),
                    SetupField::Update,
                    update,
                    report,
                );
            }
            if let Some(dlc) = aoc_dir
                .as_deref()
                .filter(|path| !path.as_os_str().is_empty())
            {
                read_resource(
                    reader.source().get_aoc_file_data(Path::new(AOC_TEST)),
                    SetupField::Dlc,
                    dlc,
                    report,
                );
            }
        }
        DumpDraft::ZArchive {
            host_path, aoc_dir, ..
        } => {
            read_resource(
                reader.source().get_base_file_data(Path::new(CONTENT_TEST)),
                SetupField::Wua,
                host_path,
                report,
            );
            read_resource(
                reader.source().get_update_file_data(Path::new(UPDATE_TEST)),
                SetupField::Wua,
                host_path,
                report,
            );
            if aoc_dir.is_some() {
                read_resource(
                    reader.source().get_aoc_file_data(Path::new(AOC_TEST)),
                    SetupField::Dlc,
                    host_path,
                    report,
                );
            }
        }
        DumpDraft::Packages { base, dlc, .. } => {
            read_resource(
                reader.source().get_base_file_data(Path::new(CONTENT_TEST)),
                SetupField::Base,
                base,
                report,
            );
            read_resource(
                reader.source().get_base_file_data(Path::new(UPDATE_TEST)),
                SetupField::Update,
                base,
                report,
            );
            if !dlc.is_empty() {
                read_resource(
                    reader.source().get_aoc_file_data(Path::new(AOC_TEST)),
                    SetupField::Dlc,
                    base,
                    report,
                );
            }
        }
    }

    report.languages = Language::iter()
        .filter(|language| {
            reader
                .source()
                .file_exists(language.bootup_path().as_str().as_ref())
        })
        .copied()
        .collect();
    if !report.languages.contains(&config.language) {
        report.issues.push(
            SetupIssue::new(
                SetupField::Language,
                SetupIssueKind::LanguageUnavailable,
                Some(config.dump.host_path()),
            )
            .with_detail(config.language.to_str()),
        );
    }
}

fn require_path(path: Option<&Path>, field: SetupField, report: &mut SetupReport) {
    match path {
        None => {
            report
                .issues
                .push(SetupIssue::new(field, SetupIssueKind::Required, None))
        }
        Some(path) if path.as_os_str().is_empty() => {
            report
                .issues
                .push(SetupIssue::new(field, SetupIssueKind::Required, Some(path)));
        }
        Some(path) if !path.exists() => {
            report
                .issues
                .push(SetupIssue::new(field, SetupIssueKind::NotFound, Some(path)));
        }
        _ => {}
    }
}

fn read_resource(
    result: uk_reader::Result<Vec<u8>>,
    field: SetupField,
    path: &Path,
    report: &mut SetupReport,
) {
    if let Err(error) = result {
        report
            .issues
            .push(SetupIssue::new(field, SetupIssueKind::Invalid, Some(path)).with_detail(error));
    }
}

fn inspect_path_overlaps(draft: &SettingsDraft, config: &PlatformDraft, report: &mut SetupReport) {
    if draft.storage_dir.as_os_str().is_empty() {
        return;
    }
    let storage = normalized_path(&draft.storage_dir);
    let output = &config.deploy_config.output;
    if !output.as_os_str().is_empty() && paths_overlap(&storage, &normalized_path(output)) {
        report.issues.push(
            SetupIssue::new(
                SetupField::DeployOutput,
                SetupIssueKind::PathOverlap,
                Some(output),
            )
            .with_detail(format!(
                "Deployment output overlaps UKMM storage at {}",
                draft.storage_dir.display()
            )),
        );
    }
    let dump_paths: Vec<&Path> = match &config.dump {
        DumpDraft::Unpacked {
            content_dir,
            update_dir,
            aoc_dir,
            ..
        } => {
            [content_dir, update_dir, aoc_dir]
                .into_iter()
                .flatten()
                .map(PathBuf::as_path)
                .filter(|path| !path.as_os_str().is_empty())
                .collect()
        }
        DumpDraft::ZArchive { .. } | DumpDraft::Packages { .. } => Vec::new(),
    };
    for dump in dump_paths {
        let dump = normalized_path(dump);
        if paths_overlap(&storage, &dump) {
            report.issues.push(
                SetupIssue::new(
                    SetupField::Storage,
                    SetupIssueKind::PathOverlap,
                    Some(&draft.storage_dir),
                )
                .with_detail(format!(
                    "UKMM storage overlaps game dump at {}",
                    dump.display()
                )),
            );
        }
        if !output.as_os_str().is_empty() && paths_overlap(&normalized_path(output), &dump) {
            report.issues.push(
                SetupIssue::new(
                    SetupField::DeployOutput,
                    SetupIssueKind::PathOverlap,
                    Some(output),
                )
                .with_detail(format!(
                    "Deployment output overlaps game dump at {}",
                    dump.display()
                )),
            );
        }
    }
}

fn normalized_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut clean = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other.as_os_str()),
        }
    }
    fs::canonicalize(&clean).unwrap_or(clean)
}

fn paths_overlap(left: &Path, right: &Path) -> bool {
    left.starts_with(right) || right.starts_with(left)
}

fn probe_name(kind: &str) -> String {
    format!(
        ".ukmm-setup-{}-{}-{kind}",
        std::process::id(),
        PROBE_ID.fetch_add(1, Ordering::Relaxed)
    )
}

fn probe_directory(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|error| error.to_string())?;
    if !path.is_dir() {
        return Err("The selected path is not a directory".into());
    }
    let probe = path.join(probe_name("write"));
    let result = (|| -> Result<(), String> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
            .map_err(|error| error.to_string())?;
        file.write_all(b"UKMM setup probe")
            .map_err(|error| error.to_string())?;
        drop(file);
        fs::remove_file(&probe).map_err(|error| error.to_string())?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&probe);
    }
    result
}

fn probe_hard_link(storage: &Path, output: &Path) -> Result<(), String> {
    let source = storage.join(probe_name("link-source"));
    let destination = output.join(probe_name("link-destination"));
    fs::write(&source, b"UKMM hard-link probe").map_err(|error| error.to_string())?;
    let result = fs::hard_link(&source, &destination).map_err(|error| error.to_string());
    let _ = fs::remove_file(&source);
    let _ = fs::remove_file(&destination);
    result
}

fn probe_symlink(storage: &Path, output: &Path) -> Result<(), String> {
    let source = storage.join(probe_name("link-source"));
    let destination = output.join(probe_name("link-destination"));
    fs::create_dir(&source).map_err(|error| error.to_string())?;
    let result = create_symlink(&destination, &source).map_err(|error| error.to_string());
    let _ = remove_symlink(&destination);
    let _ = fs::remove_dir(&source);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::PlatformDraft;

    fn fake_dump(root: &Path, platform: Platform, dlc: bool) -> (PathBuf, PathBuf) {
        let base = root.join("base");
        let update = root.join("update");
        fs::create_dir_all(base.join("Map/MainField/A-1")).expect("create fixture map directory");
        fs::write(base.join(CONTENT_TEST), b"base resource").expect("write fixture base resource");
        fs::create_dir_all(base.join("Actor/Pack")).expect("create fixture base actor directory");
        fs::write(base.join(UPDATE_TEST), b"update resource")
            .expect("write update resource in fixture base");
        let language = base.join(Language::USen.bootup_path().as_str());
        let parent = language
            .parent()
            .expect("fixture language file must have a parent directory");
        fs::create_dir_all(parent).expect("create fixture language directory");
        fs::write(language, b"language").expect("write fixture language resource");
        if platform == Platform::WiiU {
            fs::create_dir_all(update.join("Actor/Pack"))
                .expect("create fixture Wii U update actor directory");
            fs::write(update.join(UPDATE_TEST), b"update resource")
                .expect("write fixture Wii U update resource");
        }
        let dlc_dir = if dlc {
            let path = root.join("dlc");
            fs::create_dir_all(path.join("Pack")).expect("create fixture DLC pack directory");
            fs::write(path.join(AOC_TEST), b"dlc resource").expect("write fixture DLC resource");
            Some(path)
        } else {
            None
        };
        (base, dlc_dir.unwrap_or_else(|| root.join("no-dlc")))
    }

    fn draft(root: &Path, platform: Platform, dlc: bool) -> SettingsDraft {
        let (base, dlc) = fake_dump(root, platform, dlc);
        let dump = if platform == Platform::WiiU {
            DumpDraft::Unpacked {
                host_path:   root.to_path_buf(),
                content_dir: Some(base),
                update_dir:  Some(root.join("update")),
                aoc_dir:     dlc.exists().then_some(dlc),
            }
        } else {
            DumpDraft::Unpacked {
                host_path:   root.to_path_buf(),
                content_dir: Some(base),
                update_dir:  None,
                aoc_dir:     dlc.exists().then_some(dlc),
            }
        };
        SettingsDraft {
            current_mode: platform,
            system_7z: true,
            storage_dir: root.join("storage"),
            check_updates: uk_manager::settings::UpdatePreference::Stable,
            show_changelog: true,
            wiiu: (platform == Platform::WiiU).then(|| {
                PlatformDraft {
                    language: Language::USen,
                    profile: "Default".into(),
                    dump: dump.clone(),
                    deploy_config: uk_manager::settings::DeployConfig {
                        output: root.join("output"),
                        method: DeployMethod::Copy,
                        ..Default::default()
                    },
                }
            }),
            switch: (platform == Platform::Switch).then(|| {
                PlatformDraft {
                    language: Language::USen,
                    profile: "Default".into(),
                    dump,
                    deploy_config: uk_manager::settings::DeployConfig {
                        output: root.join("output"),
                        method: DeployMethod::Copy,
                        ..Default::default()
                    },
                }
            }),
        }
    }

    #[test]
    fn a_package_dump_is_ready_and_checks_keys() {
        let dir = tempfile::tempdir().expect("create temporary setup fixture directory");
        let fixture = uk_testkit::switch::switch_packages(dir.path());
        let mut draft = draft(dir.path(), Platform::Switch, false);
        let switch = draft
            .switch
            .as_mut()
            .expect("Switch draft in setup fixture");
        switch.dump = DumpDraft::Packages {
            base:    fixture.base_xci.clone(),
            updates: vec![fixture.update_nsp.clone()],
            dlc:     vec![fixture.dlc_nsp.clone()],
            keys:    fixture.keys.clone(),
        };
        let report = inspect_setup(&draft);
        assert!(report.is_ready(), "{report:?}");
        assert!(report.languages.contains(&Language::USen));

        let switch = draft
            .switch
            .as_mut()
            .expect("Switch draft in setup fixture");
        if let DumpDraft::Packages { keys, .. } = &mut switch.dump {
            *keys = dir.path().join("missing.keys");
        }
        let report = inspect_setup(&draft);
        assert!(
            report
                .issues_for(SetupField::Keys)
                .any(|issue| issue.kind == SetupIssueKind::NotFound),
            "{report:?}"
        );
    }

    #[test]
    fn a_complete_switch_dump_is_ready() {
        let dir = tempfile::tempdir().expect("create temporary setup fixture directory");
        let draft = draft(dir.path(), Platform::Switch, false);
        let report = inspect_setup(&draft);
        assert!(report.is_ready(), "{report:?}");
        assert!(report.languages.contains(&Language::USen));
        let report = probe_setup(&draft);
        assert!(report.is_ready(), "{report:?}");
    }

    #[test]
    fn a_complete_wiiu_dump_is_ready() {
        let dir = tempfile::tempdir().expect("create temporary setup fixture directory");
        let draft = draft(dir.path(), Platform::WiiU, false);
        let report = inspect_setup(&draft);
        assert!(report.is_ready(), "{report:?}");
        let report = probe_setup(&draft);
        assert!(report.is_ready(), "{report:?}");
    }

    #[test]
    fn a_hard_link_probe_uses_the_real_deployment_paths() {
        let dir = tempfile::tempdir().expect("create temporary setup fixture directory");
        let mut draft = draft(dir.path(), Platform::Switch, false);
        let switch = draft
            .switch
            .as_mut()
            .expect("Switch draft in setup fixture");
        switch.deploy_config.method = DeployMethod::HardLink;
        let report = probe_setup(&draft);
        assert!(report.is_ready(), "{report:?}");
    }

    #[test]
    fn multiple_platforms_are_checked_independently() {
        let dir = tempfile::tempdir().expect("create temporary setup fixture directory");
        let wiiu = draft(&dir.path().join("wiiu"), Platform::WiiU, false);
        let mut draft = draft(&dir.path().join("switch"), Platform::Switch, false);
        draft.wiiu = wiiu.wiiu;
        draft.storage_dir = dir.path().join("storage");
        let reports = probe_platforms(&draft, &[Platform::WiiU, Platform::Switch]);
        assert_eq!(reports.len(), 2);
        assert!(
            reports
                .iter()
                .all(|(platform, report)| report.platform == Some(*platform) && report.is_ready()),
            "{reports:?}"
        );
    }

    #[test]
    fn an_optional_dlc_folder_must_be_valid_when_supplied() {
        let dir = tempfile::tempdir().expect("create temporary setup fixture directory");
        let draft = draft(dir.path(), Platform::Switch, true);
        let switch = draft
            .switch
            .as_ref()
            .expect("Switch draft in setup fixture");
        let dlc = match &switch.dump {
            DumpDraft::Unpacked { aoc_dir, .. } => aoc_dir.as_deref(),
            _ => None,
        }
        .expect("Switch DLC fixture must use an unpacked dump with a DLC directory");
        fs::remove_file(dlc.join(AOC_TEST))
            .expect("remove DLC resource from unpacked dump fixture");
        let report = inspect_setup(&draft);
        assert!(
            report
                .issues_for(SetupField::Dlc)
                .any(|issue| issue.kind == SetupIssueKind::Invalid),
            "{report:?}"
        );
    }

    #[test]
    fn an_unavailable_game_language_is_reported() {
        let dir = tempfile::tempdir().expect("create temporary setup fixture directory");
        let mut draft = draft(dir.path(), Platform::Switch, false);
        let switch = draft
            .switch
            .as_mut()
            .expect("Switch draft in setup fixture");
        switch.language = Language::JPja;
        let report = inspect_setup(&draft);
        assert!(
            report
                .issues_for(SetupField::Language)
                .any(|issue| issue.kind == SetupIssueKind::LanguageUnavailable),
            "{report:?}"
        );
    }

    #[test]
    fn wua_is_rejected_for_switch() {
        let dir = tempfile::tempdir().expect("create temporary setup fixture directory");
        let mut draft = draft(dir.path(), Platform::Switch, false);
        let switch = draft
            .switch
            .as_mut()
            .expect("Switch draft in setup fixture");
        switch.dump = DumpDraft::ZArchive {
            content_dir: dir.path().join("content"),
            update_dir:  dir.path().join("update"),
            aoc_dir:     None,
            host_path:   dir.path().join("game.wua"),
        };
        let report = inspect_setup(&draft);
        assert!(
            report
                .issues_for(SetupField::Wua)
                .any(|issue| issue.kind == SetupIssueKind::Unsupported),
            "{report:?}"
        );
    }

    #[test]
    fn overlapping_storage_and_output_are_rejected() {
        let dir = tempfile::tempdir().expect("create temporary setup fixture directory");
        let mut draft = draft(dir.path(), Platform::Switch, false);
        draft.storage_dir = dir.path().join("output");
        let report = inspect_setup(&draft);
        assert!(
            report
                .issues_for(SetupField::DeployOutput)
                .any(|issue| issue.kind == SetupIssueKind::PathOverlap),
            "{report:?}"
        );
    }
}
