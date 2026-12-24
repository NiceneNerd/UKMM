//! Headless session tests. Each test gets a temp config and no game dump, except where it builds
//! a synthetic one.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use uk_content::prelude::Endian;
use uk_manager::{
    core::Manager,
    settings::{DeployConfig, DeployLayout, DeployMethod, PlatformSettings, Settings},
};
use uk_mod::{
    ExclusiveOptionGroup, Manifest, Meta, ModOption, ModOptionGroup, ModPlatform, OptionGroup,
    pack::ModPacker,
};

use crate::{
    error::AppError,
    order::move_ids,
    profile::ProfileName,
    session::{Command, Event, Inspection, ModEntry, ModId, Session, Snapshot},
    view::{Sort, filter_entries, load_index_of, sort_entries},
};

// ---------------------------------------------------------------- fixtures

/// Mod metadata plus the files the fixture writes.
struct Fixture {
    meta: Meta,
    files: Vec<String>,
    options: Vec<ModOption>,
    /// Writes the mod without its option manifests, as a mod whose option
    /// folders were stripped would look.
    missing_option_manifests: bool,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let mut meta = Meta::blank(ModPlatform::Universal);
        meta.name = name.into();
        Self {
            meta,
            files: vec![],
            options: vec![],
            missing_option_manifests: false,
        }
    }

    fn with_file(mut self, file: &str) -> Self {
        self.files.push(file.into());
        self
    }

    fn with_platform(mut self, platform: ModPlatform) -> Self {
        self.meta.platform = platform;
        self
    }

    fn with_version(mut self, version: &str) -> Self {
        self.meta.version = version.into();
        self
    }

    fn with_masters(mut self, hash: usize, name: &str, version: &str) -> Self {
        self.meta
            .masters
            .insert(hash, (name.into(), version.into()));
        self
    }

    /// Writes a required exclusive group holding a single option.
    fn with_required_option(mut self, group: &str, option: &str) -> Self {
        let opt = ModOption {
            name: option.into(),
            description: Default::default(),
            path: PathBuf::from(format!("{group}/{option}")),
            requires: vec![],
        };
        self.options.push(opt.clone());
        self.meta
            .options
            .push(OptionGroup::Exclusive(ExclusiveOptionGroup {
                name: group.into(),
                description: Default::default(),
                required: true,
                default: None,
                options: vec![opt],
            }));
        self
    }

    /// Writes the mod without the option manifests, as a mod whose option
    /// folders were stripped would look.
    fn without_option_manifests(mut self) -> Self {
        self.missing_option_manifests = true;
        self
    }

    /// Writes the mod as a UKMM zip.
    fn write(self, dir: &Path, file_name: &str) -> PathBuf {
        // Build the manifest through YAML so its string types match the mod format.
        let mut manifest_yaml = String::from("content:\n");
        for file in &self.files {
            manifest_yaml.push_str(&format!("  - {file}\n"));
        }
        manifest_yaml.push_str("aoc: []\n");
        let manifest: Manifest =
            uk_util::yaml::from_str(&manifest_yaml).expect("parse fixture manifest YAML");
        let path = dir.join(file_name);
        let mut zip =
            zip::ZipWriter::new(std::fs::File::create(&path).expect("create fixture mod zip"));
        let opts = zip::write::SimpleFileOptions::default();
        for (entry, body) in [
            (
                "meta.yml",
                uk_util::yaml::to_string(&self.meta).expect("serialize fixture metadata"),
            ),
            (
                "manifest.yml",
                uk_util::yaml::to_string(&manifest).expect("serialize fixture manifest"),
            ),
        ] {
            zip.start_file(entry, opts)
                .expect("start fixture metadata or manifest entry");
            zip.write_all(body.as_bytes())
                .expect("write fixture metadata or manifest entry");
        }
        for file in &self.files {
            zip.start_file(file.as_str(), opts)
                .expect("start fixture content entry");
            zip.write_all(b"test content")
                .expect("write fixture content entry");
        }
        for option in &self.options {
            if self.missing_option_manifests {
                continue;
            }
            let entry = option.manifest_path();
            zip.start_file(
                entry
                    .to_str()
                    .expect("fixture option manifest path is UTF-8"),
                opts,
            )
            .expect("start fixture option manifest entry");
            zip.write_all(
                uk_util::yaml::to_string(&Manifest::default())
                    .expect("serialize empty fixture option manifest")
                    .as_bytes(),
            )
            .expect("write fixture option manifest entry");
        }
        zip.finish().expect("finish fixture mod zip");
        path
    }
}

/// A mod with content files and no metadata.
fn legacy_zip(dir: &Path, file_name: &str) -> PathBuf {
    let path = dir.join(file_name);
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).expect("create legacy mod zip"));
    let opts = zip::write::SimpleFileOptions::default();
    zip.start_file("content/legacy.txt", opts)
        .expect("start legacy content entry");
    zip.write_all(b"legacy")
        .expect("write legacy content entry");
    zip.finish().expect("finish legacy mod zip");
    path
}

fn temp_session() -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().expect("create temporary session directory");
    let settings = Settings::load_from(&dir.path().join("config").join("settings.yml"));
    // Save once so `Reload` reads this temp file instead of the user's config.
    settings
        .read()
        .save()
        .expect("save temporary session settings");
    let core = Manager::init_with(settings).expect("initialize manager with temporary settings");
    let session = Session::open(Arc::new(core)).expect("open temporary session");
    (dir, session)
}

// ----------------------------------------------------------------- helpers

fn option_session(dir: &tempfile::TempDir) -> (PathBuf, PathBuf, Session) {
    let dump = uk_testkit::DumpBuilder::new(dir.path().join("dump"), Endian::Big)
        .with_base_file("Map/MainField/A-1/A-1.00_Clustering.sblwp", [0_u8; 20])
        .with_base_file("Map/MainField/A-1/A-1.01_Clustering.sblwp", [0_u8; 20])
        .build()
        .reader();

    let source = dir.path().join("option-mod-src");
    let base = source.join("content/base.txt");
    std::fs::create_dir_all(
        base.parent()
            .expect("base fixture file has a parent directory"),
    )
    .expect("create base content directory");
    std::fs::write(&base, b"base").expect("write base content fixture");
    for (name, byte) in [("a", 0xA0_u8), ("b", 0xB0_u8)] {
        let file = source
            .join("options")
            .join(name)
            .join("content/Map/MainField/A-1")
            .join(if name == "a" {
                "A-1.00_Clustering.blwp"
            } else {
                "A-1.01_Clustering.blwp"
            });
        std::fs::create_dir_all(
            file.parent()
                .expect("option fixture file has a parent directory"),
        )
        .expect("create option content directory");
        std::fs::write(file, [byte; 20]).expect("write option content fixture");
    }
    let options = ["a", "b"].map(|name| {
        ModOption {
            name: name.to_uppercase().into(),
            description: Default::default(),
            path: name.into(),
            requires: vec![],
        }
    });
    let mut meta = Meta::blank(ModPlatform::Specific(Endian::Big));
    meta.name = "Option Mod".into();
    meta.options = vec![OptionGroup::Exclusive(ExclusiveOptionGroup {
        name: "Choice".into(),
        description: Default::default(),
        required: true,
        default: Some(options[0].path.clone()),
        options: options.to_vec(),
    })];
    let mod_zip = dir.path().join("option-mod.zip");
    ModPacker::new(&source, &mod_zip, Some(meta), vec![dump.clone()])
        .expect("initialize the option mod packer")
        .pack()
        .expect("pack the option mod fixture");

    let output = dir.path().join("deploy");
    let settings = Settings::load_from(&dir.path().join("config").join("settings.yml"));
    {
        let mut settings = settings.write();
        settings.wiiu_config = Some(PlatformSettings {
            language: uk_content::constants::Language::USen,
            profile: "Default".into(),
            dump,
            deploy_config: Some(DeployConfig {
                output: output.clone(),
                method: DeployMethod::Copy,
                auto: true,
                cemu_rules: false,
                executable: None,
                layout: DeployLayout::WithoutName,
            }),
        });
        settings.save().expect("save option mod session settings");
    }
    let core = Manager::init_with(settings).expect("initialize manager for the option mod test");
    let session = Session::open(Arc::new(core)).expect("open option mod session");
    (mod_zip, output, session)
}

/// Dispatches `cmd` and returns the events up to its `JobDone`.
fn run(
    session: &Session,
    rx: &flume::Receiver<Event>,
    cmd: Command,
) -> (Vec<Event>, Result<(), AppError>) {
    let job = session.dispatch(cmd);
    let mut events = vec![];
    loop {
        let event = rx
            .recv_timeout(Duration::from_secs(30))
            .expect("session event");
        let done = matches!(&event, Event::JobDone { job: j, .. } if *j == job);
        events.push(event);
        if done {
            break;
        }
    }
    let result = events
        .iter()
        .find_map(|event| {
            match event {
                Event::JobDone { result, .. } => Some(result.clone()),
                _ => None,
            }
        })
        .expect("JobDone event");
    (events, result)
}

fn inspections(events: &[Event]) -> Vec<&Inspection> {
    events
        .iter()
        .filter_map(|event| {
            match event {
                Event::Inspection(inspection) => Some(inspection),
                _ => None,
            }
        })
        .collect()
}

fn ready_candidate(events: &[Event]) -> crate::session::InstallCandidate {
    inspections(events)
        .iter()
        .find_map(|inspection| {
            match inspection {
                Inspection::Ready(candidate) => Some(candidate.clone()),
                _ => None,
            }
        })
        .expect("Ready inspection")
}

/// Opens and installs a mod, returning its id.
fn install(session: &Session, rx: &flume::Receiver<Event>, path: &Path) -> ModId {
    let (events, result) = run(session, rx, Command::Open {
        path: path.to_path_buf(),
        meta: None,
    });
    result.expect("open succeeds");
    let candidate = ready_candidate(&events);
    let (events, result) = run(session, rx, Command::Install(candidate));
    result.expect("install succeeds");
    events
        .iter()
        .find_map(|event| {
            match event {
                Event::Installed { id } => Some(*id),
                _ => None,
            }
        })
        .expect("Installed event")
}

#[test]
fn installed_archives_with_the_same_filename_have_separate_cache_entries() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let first_dir = dir.path().join("first");
    let second_dir = dir.path().join("second");
    std::fs::create_dir_all(&first_dir).expect("create first source directory");
    std::fs::create_dir_all(&second_dir).expect("create second source directory");
    let first = Fixture::new("First").write(&first_dir, "mod.zip");
    let second = Fixture::new("Second").write(&second_dir, "mod.zip");
    let first_bytes = std::fs::read(&first).expect("read first source");
    let second_bytes = std::fs::read(&second).expect("read second source");

    let first_id = install(&session, &rx, &first);
    let second_id = install(&session, &rx, &second);
    let manifest = std::fs::read_to_string(session.core().settings().cache_dir().join("mods.yml"))
        .expect("read cache manifest");
    let cache: uk_manager::preinstall::PreinstallCache =
        uk_util::yaml::from_str(&manifest).expect("parse cache manifest");
    assert_eq!(
        std::fs::read(cache.get(first_id.0).expect("first cached archive")).expect("read first"),
        first_bytes
    );
    assert_eq!(
        std::fs::read(cache.get(second_id.0).expect("second cached archive")).expect("read second"),
        second_bytes
    );
}

#[test]
fn reinstall_uses_the_cached_archive_and_preserves_options_state_and_order() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let source = Fixture::new("Option Mod")
        .with_required_option("group", "a")
        .write(dir.path(), "option.zip");
    let original = std::fs::read(&source).expect("read source archive");
    let (events, result) = run(&session, &rx, Command::Open {
        path: source.clone(),
        meta: None,
    });
    result.expect("open option mod");
    let prompt = inspections(&events)
        .into_iter()
        .find_map(|inspection| {
            match inspection {
                Inspection::NeedsOptions(prompt) => Some(prompt.clone()),
                _ => None,
            }
        })
        .expect("option prompt");
    let pick = prompt.groups()[0].options()[0].clone();
    let candidate = prompt.resolve(vec![pick.clone()]).expect("valid option");
    let (events, result) = run(&session, &rx, Command::Install(candidate));
    result.expect("install option mod");
    let id = events
        .iter()
        .find_map(|event| {
            match event {
                Event::Installed { id } => Some(*id),
                _ => None,
            }
        })
        .expect("installed id");
    let other = Fixture::new("Other").write(dir.path(), "other.zip");
    let other_id = install(&session, &rx, &other);
    run(&session, &rx, Command::SetEnabled {
        ids:     vec![id],
        enabled: false,
    })
    .1
    .expect("disable mod");
    std::fs::remove_file(&source).expect("remove original source");

    let (_, result) = run(&session, &rx, Command::Reinstall(id));
    result.expect("reinstall from cached archive");
    let snap = snapshot(&session);
    assert_eq!(
        snap.entries
            .iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>(),
        vec![id, other_id]
    );
    assert!(!snap.entries[0].enabled);
    assert_eq!(snap.entries[0].options, vec![pick]);
    assert_eq!(
        std::fs::read(&snap.entries[0].path).expect("read installed archive"),
        original
    );
}

#[test]
fn reinstall_with_a_missing_cached_archive_leaves_the_mod_installed() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let source = Fixture::new("Mod").write(dir.path(), "mod.zip");
    let id = install(&session, &rx, &source);
    let cache_dir = session.core().settings().cache_dir();
    let manifest = std::fs::read_to_string(cache_dir.join("mods.yml")).expect("cache manifest");
    let cache: uk_manager::preinstall::PreinstallCache =
        uk_util::yaml::from_str(&manifest).expect("parse cache manifest");
    std::fs::remove_file(cache.get(id.0).expect("cached archive")).expect("remove cache entry");

    let (_, result) = run(&session, &rx, Command::Reinstall(id));
    assert!(result.is_err(), "missing cache entry must be reported");
    assert_eq!(snapshot(&session).entries[0].id, id);
    assert!(snapshot(&session).entries[0].path.is_file());
}

#[test]
fn inspecting_an_update_does_not_replace_the_installed_mods_cached_original() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let source = Fixture::new("Mod")
        .with_file("content/old.txt")
        .write(dir.path(), "old.zip");
    let original = std::fs::read(&source).expect("read original archive");
    let id = install(&session, &rx, &source);
    let update = Fixture::new("Mod")
        .with_file("content/new.txt")
        .write(dir.path(), "new.zip");

    run(&session, &rx, Command::UpdateFromPath {
        id,
        path: update,
        meta: None,
    })
    .1
    .expect("inspect update without installing");
    let manifest = std::fs::read_to_string(session.core().settings().cache_dir().join("mods.yml"))
        .expect("cache manifest");
    let cache: uk_manager::preinstall::PreinstallCache =
        uk_util::yaml::from_str(&manifest).expect("parse cache manifest");
    assert_eq!(
        std::fs::read(cache.get(id.0).expect("cached archive")).expect("read cache"),
        original
    );
}

#[test]
fn a_cached_archive_can_be_registered_under_a_new_mod_id() {
    let (dir, session) = temp_session();
    let source = Fixture::new("Mod").write(dir.path(), "mod.zip");
    let cached = session
        .core()
        .with_preinstall_cache(|cache| {
            cache.insert(1, source)?;
            Ok(cache.get(1).cloned().expect("cached source"))
        })
        .expect("cache original");
    let original = std::fs::read(&cached).expect("read cached source");
    session
        .core()
        .with_preinstall_cache(|cache| {
            cache.insert(2, cached.clone())?;
            Ok(())
        })
        .expect("register cached source under new id");
    session
        .core()
        .with_preinstall_cache(|cache| {
            assert_eq!(
                std::fs::read(cache.get(2).expect("new id")).expect("read new id"),
                original
            );
            Ok(())
        })
        .expect("read cache");
    let replacement_dir = dir.path().join("replacement");
    std::fs::create_dir_all(&replacement_dir).expect("replacement directory");
    let replacement = Fixture::new("Replacement").write(&replacement_dir, "mod.zip");
    session
        .core()
        .with_preinstall_cache(|cache| {
            cache.insert(1, replacement)?;
            assert_eq!(
                std::fs::read(cache.get(2).expect("new id")).expect("read new id"),
                original
            );
            Ok(())
        })
        .expect("keep the new id's original archive");
}

#[test]
fn an_unavailable_cache_does_not_block_installation() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let source = Fixture::new("Mod").write(dir.path(), "mod.zip");
    let cache_dir = session.core().settings().cache_dir();
    std::fs::create_dir_all(cache_dir.parent().expect("cache parent")).expect("storage parent");
    std::fs::write(&cache_dir, b"not a directory").expect("block cache directory");
    let id = install(&session, &rx, &source);
    assert_eq!(snapshot(&session).entries[0].id, id);
}

#[test]
fn a_bnp_reinstalls_from_its_original_archive() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let dump = uk_testkit::DumpBuilder::new(dir.path().join("dump"), Endian::Big)
        .build()
        .reader();
    let settings = Settings::load_from(&dir.path().join("config/settings.yml"));
    settings.write().wiiu_config = Some(PlatformSettings {
        language: uk_content::constants::Language::USen,
        profile: "Default".into(),
        dump,
        deploy_config: None,
    });
    let session =
        Session::open(Arc::new(Manager::init_with(settings).expect("manager"))).expect("session");
    let rx = session.subscribe();
    let archive = dir.path().join("original.bnp");
    let mut writer = sevenz_rust::SevenZWriter::create(&archive).expect("BNP archive");
    for (index, (name, data)) in [
        (
            "info.json",
            r#"{"name":"BNP Cache Test","desc":"test","version":"1.0.0","platform":"wiiu"}"#,
        ),
        ("content/CacheTest/example.txt", "example mod data"),
    ]
    .into_iter()
    .enumerate()
    {
        let file = dir.path().join(format!("entry-{index}"));
        std::fs::write(&file, data).expect("write BNP entry");
        writer
            .push_archive_entry(
                sevenz_rust::SevenZArchiveEntry::from_path(&file, name.to_string()),
                Some(std::fs::File::open(&file).expect("open BNP entry")),
            )
            .expect("add BNP entry");
    }
    writer.finish().expect("finish BNP");
    let original = std::fs::read(&archive).expect("read BNP");
    let id = install(&session, &rx, &archive);
    std::fs::remove_file(&archive).expect("remove original BNP");

    run(&session, &rx, Command::Reinstall(id))
        .1
        .expect("reinstall BNP");
    let manifest = std::fs::read_to_string(session.core().settings().cache_dir().join("mods.yml"))
        .expect("cache manifest");
    let cache: uk_manager::preinstall::PreinstallCache =
        uk_util::yaml::from_str(&manifest).expect("parse cache manifest");
    assert_eq!(
        std::fs::read(cache.get(id.0).expect("cached BNP")).expect("read cached BNP"),
        original
    );
    assert_eq!(
        snapshot(&session).entries[0].meta.name.as_str(),
        "BNP Cache Test"
    );
}

fn profile_file(session: &Session, profile: &str) -> PathBuf {
    session
        .core()
        .settings()
        .profiles_dir()
        .join(profile)
        .join("profile.yml")
}

fn snapshot(session: &Session) -> Arc<Snapshot> {
    session.snapshot()
}

// ------------------------------------------------------------------- tests

#[test]
fn install_publishes_the_mod_and_stages_its_files() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let path = Fixture::new("Test Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "mod.zip");

    let id = install(&session, &rx, &path);

    let snap = snapshot(&session);
    assert_eq!(snap.entries.len(), 1);
    assert_eq!(snap.entries[0].id, id);
    assert_eq!(snap.entries[0].meta.name, "Test Mod");
    assert!(snap.entries[0].enabled);
    assert_eq!(snap.pending.files(), 1);
    assert!(snap.busy.is_none());
    assert!(profile_file(&session, "Default").exists());
}

#[test]
fn set_enabled_flips_the_entry_and_saves_the_profile() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let path = Fixture::new("Test Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "mod.zip");
    let id = install(&session, &rx, &path);

    let revision = snapshot(&session).revision;
    let (_, result) = run(&session, &rx, Command::SetEnabled {
        ids:     vec![id],
        enabled: false,
    });
    result.expect("set enabled succeeds");

    let snap = snapshot(&session);
    assert_eq!(snap.revision, revision + 1);
    assert!(!snap.entries[0].enabled);
    // The profile on disk is saved immediately.
    let saved = std::fs::read_to_string(profile_file(&session, "Default"))
        .expect("read the saved Default profile");
    assert!(saved.contains("enabled: false"), "profile.yml: {saved}");
}

#[test]
fn move_to_changes_the_load_order_and_saves_it() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let first = Fixture::new("First")
        .with_file("content/a.txt")
        .write(dir.path(), "first.zip");
    let second = Fixture::new("Second")
        .with_file("content/b.txt")
        .write(dir.path(), "second.zip");
    let first_id = install(&session, &rx, &first);
    let second_id = install(&session, &rx, &second);

    let (_, result) = run(&session, &rx, Command::MoveTo {
        ids:   vec![second_id],
        index: 0,
    });
    result.expect("move succeeds");

    let snap = snapshot(&session);
    assert_eq!(snap.entries[0].id, second_id);
    assert_eq!(snap.entries[1].id, first_id);
    let saved = std::fs::read_to_string(profile_file(&session, "Default"))
        .expect("read the saved Default profile");
    let profile: uk_manager::mods::Profile =
        uk_util::yaml::from_str(&saved).expect("parse the saved Default profile");
    assert_eq!(
        profile.load_order().clone(),
        vec![second_id.0, first_id.0],
        "profile.yml: {saved}"
    );
}

#[test]
fn apply_without_a_dump_fails_and_keeps_the_pending_files() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let path = Fixture::new("Test Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "mod.zip");
    install(&session, &rx, &path);
    assert_eq!(snapshot(&session).pending.files(), 1);

    let (_, result) = run(&session, &rx, Command::Apply);
    let error = result.expect_err("apply without a dump fails");
    assert!(matches!(error, AppError::Other(_)), "{error:?}");
    // A failed merge must not drop the staged files.
    assert_eq!(snapshot(&session).pending.files(), 1);
}

#[test]
fn cancel_pending_drops_the_staged_files() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let path = Fixture::new("Test Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "mod.zip");
    install(&session, &rx, &path);

    let (_, result) = run(&session, &rx, Command::CancelPending);
    result.expect("cancel succeeds");
    assert_eq!(snapshot(&session).pending.files(), 0);
}

#[test]
fn uninstall_removes_the_mod_and_saves_the_profile() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let path = Fixture::new("Test Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "mod.zip");
    let id = install(&session, &rx, &path);

    let (events, result) = run(&session, &rx, Command::Uninstall(vec![id]));
    result.expect("uninstall succeeds");
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::Removed { ids } if ids == &vec![id]))
    );
    assert!(snapshot(&session).entries.is_empty());
    let saved = std::fs::read_to_string(profile_file(&session, "Default"))
        .expect("read the saved Default profile");
    assert!(!saved.contains("Test Mod"), "profile.yml: {saved}");
}

#[test]
fn open_reports_a_mod_without_metadata() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let path = legacy_zip(dir.path(), "legacy.zip");

    let (events, result) = run(&session, &rx, Command::Open {
        path: path.clone(),
        meta: None,
    });
    result.expect("open succeeds");
    let inspection = inspections(&events);
    assert!(
        inspection.iter().any(|i| {
            matches!(
                i,
                Inspection::NeedsMeta { path: p, .. } if p == &path
            )
        }),
        "expected NeedsMeta, got {inspection:?}"
    );
}

#[test]
fn open_reports_a_mod_for_the_wrong_platform() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let path = Fixture::new("Switch Mod")
        .with_platform(ModPlatform::Specific(Endian::Little))
        .write(dir.path(), "switch.zip");

    let (events, result) = run(&session, &rx, Command::Open {
        path: path.clone(),
        meta: None,
    });
    result.expect("open succeeds");
    let inspection = inspections(&events);
    assert!(
        inspection.iter().any(|i| matches!(
            i,
            Inspection::WrongPlatform { mod_is, current } if mod_is == "Switch" && current == "Wii U"
        )),
        "expected WrongPlatform, got {inspection:?}"
    );
}

#[test]
fn open_reports_missing_master_mods_without_blocking() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let path = Fixture::new("Dependent Mod")
        .with_masters(4242, "Master Mod", "1.0.0")
        .write(dir.path(), "dependent.zip");

    let (events, result) = run(&session, &rx, Command::Open {
        path: path.clone(),
        meta: None,
    });
    result.expect("open succeeds");
    let inspection = inspections(&events);
    assert!(
        inspection.iter().any(|i| {
            matches!(
                i,
                Inspection::MissingMasters(masters)
                    if masters.len() == 1 && masters[0].name == "Master Mod"
            )
        }),
        "expected MissingMasters, got {inspection:?}"
    );
    // Missing masters are advisory and the install still proceeds.
    assert!(
        inspection.iter().any(|i| matches!(i, Inspection::Ready(_))),
        "expected Ready, got {inspection:?}"
    );
}

#[test]
fn options_prompt_gates_required_groups() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let path = Fixture::new("Optional Mod")
        .with_required_option("group", "a")
        .write(dir.path(), "optional.zip");

    let (events, result) = run(&session, &rx, Command::Open {
        path: path.clone(),
        meta: None,
    });
    result.expect("open succeeds");
    let prompt = inspections(&events)
        .iter()
        .find_map(|inspection| {
            match inspection {
                Inspection::NeedsOptions(prompt) => Some(prompt.clone()),
                _ => None,
            }
        })
        .expect("NeedsOptions inspection");
    assert_eq!(prompt.groups().len(), 1);

    // Resolving without a pick must be refused.
    assert!(prompt.clone().resolve(vec![]).is_none());

    let pick = prompt.groups()[0].options()[0].clone();
    let candidate = prompt
        .clone()
        .resolve(vec![pick])
        .expect("required group is satisfied");
    let (_, result) = run(&session, &rx, Command::Install(candidate));
    result.expect("install succeeds");
    assert_eq!(snapshot(&session).entries.len(), 1);
}

/// A batch must not fail on a mod that needs option picks: it emits the prompt, and resolving the
/// prompt installs the mod afterwards.
#[test]
fn an_install_whose_option_manifest_is_missing_fails_naming_the_option() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let path = Fixture::new("Option Mod")
        .with_required_option("group", "a")
        .without_option_manifests()
        .write(dir.path(), "option.zip");

    let (events, result) = run(&session, &rx, Command::Open {
        path: path.clone(),
        meta: None,
    });
    result.expect("open succeeds");
    let prompt = inspections(&events)
        .iter()
        .find_map(|inspection| {
            match inspection {
                Inspection::NeedsOptions(prompt) => Some(prompt.clone()),
                _ => None,
            }
        })
        .expect("NeedsOptions inspection");
    let pick = prompt.groups()[0].options()[0].clone();
    let candidate = prompt
        .clone()
        .resolve(vec![pick])
        .expect("required group is satisfied");

    let (_, result) = run(&session, &rx, Command::Install(candidate));
    let error = result.expect_err("a missing option manifest must fail the install");
    assert!(
        format!("{error:?}").contains("group"),
        "the error must name the option: {error:?}"
    );
    assert!(
        snapshot(&session).entries.is_empty(),
        "the mod must not be installed"
    );
}

#[test]
fn install_batch_prompts_for_options_instead_of_failing() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let plain = Fixture::new("Plain Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "plain.zip");
    let choice = Fixture::new("Choice Mod")
        .with_required_option("mode", "fast")
        .with_required_option("speed", "faster")
        .write(dir.path(), "choice.zip");

    let (events, result) = run(&session, &rx, Command::InstallBatch {
        paths:   vec![plain, choice],
        replace: None,
    });
    result.expect("a mod needing options must not fail the batch");
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Installed { .. }))
            .count(),
        1,
        "the plain mod installs immediately"
    );

    let prompts = inspections(&events)
        .into_iter()
        .filter_map(|inspection| {
            match inspection {
                Inspection::NeedsOptions(prompt) => Some(prompt.clone()),
                _ => None,
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(prompts.len(), 1, "the option mod asks for one prompt");
    let prompt = &prompts[0];
    let picks = prompt
        .groups()
        .iter()
        .map(|group| group.options()[0].clone())
        .collect::<Vec<_>>();
    let candidate = prompt
        .clone()
        .resolve(picks)
        .expect("the required groups are satisfied");
    let (_, result) = run(&session, &rx, Command::Install(candidate));
    result.expect("the deferred install succeeds");
    assert_eq!(snapshot(&session).entries.len(), 2);
    assert!(snapshot(&session).busy.is_none());
}

#[test]
fn changing_options_deletes_the_previous_options_files() {
    let dir = tempfile::tempdir().expect("create temporary directory for the option mod test");
    let (mod_zip, output, session) = option_session(&dir);
    let rx = session.subscribe();

    let (events, result) = run(&session, &rx, Command::Open {
        path: mod_zip,
        meta: None,
    });
    result.expect("open succeeds");
    let prompt = inspections(&events)
        .iter()
        .find_map(|inspection| {
            match inspection {
                Inspection::NeedsOptions(prompt) => Some(prompt.clone()),
                _ => None,
            }
        })
        .expect("NeedsOptions inspection");
    let old_pick = prompt.groups()[0].options()[0].clone();
    let new_pick = prompt.groups()[0].options()[1].clone();
    let candidate = prompt
        .resolve(vec![old_pick])
        .expect("required group is met");
    let (events, result) = run(&session, &rx, Command::Install(candidate));
    result.expect("install succeeds");
    let id = events
        .iter()
        .find_map(|event| {
            match event {
                Event::Installed { id } => Some(*id),
                _ => None,
            }
        })
        .expect("Installed event");

    let (_, result) = run(&session, &rx, Command::Apply);
    result.expect("apply succeeds");
    let old_file = output.join("content/Map/MainField/A-1/A-1.00_Clustering.blwp");
    let new_file = output.join("content/Map/MainField/A-1/A-1.01_Clustering.blwp");
    assert!(
        old_file.exists(),
        "the first option's file was not deployed"
    );

    let (_, result) = run(&session, &rx, Command::SetOptions {
        id,
        picks: vec![new_pick],
    });
    result.expect("set options succeeds");
    let pending = &snapshot(&session).pending.manifest;
    assert!(
        pending
            .content_files
            .contains("Map/MainField/A-1/A-1.00_Clustering.blwp"),
        "staged pending is missing the old option's file: {pending:?}"
    );
    assert!(
        pending
            .content_files
            .contains("Map/MainField/A-1/A-1.01_Clustering.blwp"),
        "staged pending is missing the new option's file: {pending:?}"
    );

    let (_, result) = run(&session, &rx, Command::Apply);
    result.expect("apply succeeds");
    assert!(
        !old_file.exists(),
        "the disabled option's file is still deployed"
    );
    assert!(new_file.exists(), "the new option's file was not deployed");
}

#[test]
fn install_batch_reports_progress_and_aggregates_failures() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let good = Fixture::new("Good Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "good.zip");
    let junk = dir.path().join("junk.zip");
    std::fs::write(&junk, b"not a zip file").expect("write invalid zip fixture for batch install");

    let (events, result) = run(&session, &rx, Command::InstallBatch {
        paths:   vec![good.clone(), junk.clone()],
        replace: None,
    });
    // The good mod was installed; only the junk file failed.
    assert!(result.is_err(), "the junk file must fail the batch");
    let installed = events
        .iter()
        .filter(|event| matches!(event, Event::Installed { .. }))
        .count();
    assert_eq!(installed, 1);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::Progress { .. })),
        "the batch must report progress"
    );
    // The batch finished and released the session.
    assert_eq!(snapshot(&session).installing, 0);
    assert!(snapshot(&session).busy.is_none());
    assert_eq!(snapshot(&session).entries.len(), 1);
}

#[test]
fn every_dispatched_command_finishes_with_a_job_done_event() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let path = Fixture::new("Test Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "mod.zip");
    let id = install(&session, &rx, &path);

    // Dispatch without waiting, so commands queue behind each other.
    for enabled in [false, true, false] {
        session.dispatch(Command::SetEnabled {
            ids: vec![id],
            enabled,
        });
    }
    session.dispatch(Command::CancelPending);

    let mut done = 0;
    let deadline = Duration::from_secs(30);
    while done < 4 {
        let event = rx.recv_timeout(deadline).expect("session event");
        if matches!(event, Event::JobDone { .. }) {
            done += 1;
        }
    }
    assert_eq!(done, 4);
}

#[test]
fn profiles_keep_their_own_pending_files() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let other = ProfileName::parse("Other").expect("valid Other profile name");

    let (_, result) = run(&session, &rx, Command::CreateProfile(other.clone()));
    result.expect("create profile succeeds");
    // A new profile starts empty instead of falling back to another profile's files.
    assert_eq!(snapshot(&session).profile, other);
    assert_eq!(snapshot(&session).pending.files(), 0);
    assert!(snapshot(&session).entries.is_empty());

    let path = Fixture::new("Test Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "mod.zip");
    let id = install(&session, &rx, &path);
    assert_eq!(snapshot(&session).pending.files(), 1);

    // Switching back restores the first profile's state.
    let (_, result) = run(
        &session,
        &rx,
        Command::SwitchProfile(ProfileName::parse("Default").expect("valid Default profile name")),
    );
    result.expect("switch succeeds");
    assert_eq!(snapshot(&session).profile.as_str(), "Default");
    assert!(snapshot(&session).entries.is_empty());
    assert_eq!(snapshot(&session).pending.files(), 0);

    // Each profile keeps its own staged files.
    let (_, result) = run(&session, &rx, Command::SwitchProfile(other.clone()));
    result.expect("switch succeeds");
    assert_eq!(snapshot(&session).entries.len(), 1);
    assert_eq!(snapshot(&session).pending.files(), 1);
    assert_eq!(snapshot(&session).entries[0].id, id);
}

#[test]
fn add_to_profile_saves_the_target_profile() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let other = ProfileName::parse("Other").expect("valid Other profile name");
    let path = Fixture::new("Test Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "mod.zip");
    let id = install(&session, &rx, &path);

    let (_, result) = run(&session, &rx, Command::CreateProfile(other.clone()));
    result.expect("create profile succeeds");
    // Back to the profile that holds the mod.
    let (_, result) = run(
        &session,
        &rx,
        Command::SwitchProfile(ProfileName::parse("Default").expect("valid Default profile name")),
    );
    result.expect("switch succeeds");
    let (_, result) = run(&session, &rx, Command::AddToProfile {
        ids:     vec![id],
        profile: other.clone(),
    });
    result.expect("add to profile succeeds");

    // The target profile was saved immediately.
    let saved = std::fs::read_to_string(profile_file(&session, "Other"))
        .expect("read the saved Other profile");
    assert!(saved.contains("Test Mod"), "profile.yml: {saved}");
}

#[test]
fn adding_a_mod_to_another_profile_keeps_its_options() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let other = ProfileName::parse("Other").expect("valid Other profile name");
    let path = Fixture::new("Test Mod")
        .with_required_option("group", "a")
        .with_file("content/a.txt")
        .write(dir.path(), "mod.zip");

    let (events, result) = run(&session, &rx, Command::Open {
        path: path.clone(),
        meta: None,
    });
    result.expect("open succeeds");
    let prompt = inspections(&events)
        .iter()
        .find_map(|inspection| {
            match inspection {
                Inspection::NeedsOptions(prompt) => Some(prompt.clone()),
                _ => None,
            }
        })
        .expect("NeedsOptions inspection");
    let pick = prompt.groups()[0].options()[0].clone();
    let candidate = prompt
        .resolve(vec![pick.clone()])
        .expect("required group is met");
    let (events, result) = run(&session, &rx, Command::Install(candidate));
    result.expect("install succeeds");
    let id = events
        .iter()
        .find_map(|event| {
            match event {
                Event::Installed { id } => Some(*id),
                _ => None,
            }
        })
        .expect("Installed event");

    let (_, result) = run(&session, &rx, Command::CreateProfile(other.clone()));
    result.expect("create profile succeeds");
    let (_, result) = run(
        &session,
        &rx,
        Command::SwitchProfile(ProfileName::parse("Default").expect("valid Default profile name")),
    );
    result.expect("switch succeeds");
    let (_, result) = run(&session, &rx, Command::AddToProfile {
        ids:     vec![id],
        profile: other.clone(),
    });
    result.expect("add to profile succeeds");

    let (_, result) = run(&session, &rx, Command::SwitchProfile(other.clone()));
    result.expect("switch succeeds");
    let entries = &snapshot(&session).entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, id);
    assert_eq!(entries[0].options, vec![pick]);
}

#[test]
fn adding_a_mod_to_another_profile_keeps_its_state() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let other = ProfileName::parse("Other").expect("valid Other profile name");
    let path = Fixture::new("Test Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "mod.zip");
    let id = install(&session, &rx, &path);

    let (_, result) = run(&session, &rx, Command::SetEnabled {
        ids:     vec![id],
        enabled: false,
    });
    result.expect("disable succeeds");

    let (_, result) = run(&session, &rx, Command::CreateProfile(other.clone()));
    result.expect("create profile succeeds");
    let (_, result) = run(
        &session,
        &rx,
        Command::SwitchProfile(ProfileName::parse("Default").expect("valid Default profile name")),
    );
    result.expect("switch succeeds");
    let (_, result) = run(&session, &rx, Command::AddToProfile {
        ids:     vec![id],
        profile: other.clone(),
    });
    result.expect("add to profile succeeds");
    // Adding it again is not an error.
    let (_, result) = run(&session, &rx, Command::AddToProfile {
        ids:     vec![id],
        profile: other.clone(),
    });
    result.expect("add to profile succeeds");

    let (_, result) = run(&session, &rx, Command::SwitchProfile(other.clone()));
    result.expect("switch succeeds");
    let entries = &snapshot(&session).entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].id, id);
    assert!(!entries[0].enabled, "the mod should still be disabled");
}

#[test]
fn update_from_path_saves_the_profile() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let old = Fixture::new("Test Mod")
        .with_version("1.0.0")
        .with_file("content/a.txt")
        .write(dir.path(), "old.zip");
    let id = install(&session, &rx, &old);

    let new = Fixture::new("Test Mod")
        .with_version("2.0.0")
        .with_file("content/a.txt")
        .write(dir.path(), "new.zip");
    let (events, result) = run(&session, &rx, Command::UpdateFromPath {
        id,
        path: new.clone(),
        meta: None,
    });
    result.expect("update succeeds");
    let candidate = ready_candidate(&events);
    assert_eq!(candidate.replace_target(), Some(id));
    let (_, result) = run(&session, &rx, Command::Install(candidate));
    result.expect("update install succeeds");

    // The replacement was saved immediately.
    let saved = std::fs::read_to_string(profile_file(&session, "Default"))
        .expect("read the saved Default profile");
    assert!(saved.contains("2.0.0"), "profile.yml: {saved}");
    assert_eq!(snapshot(&session).entries[0].meta.version, "2.0.0");
}

#[test]
fn renaming_a_profile_moves_its_directory_and_pending_files() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let path = Fixture::new("Test Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "mod.zip");
    install(&session, &rx, &path);

    let (_, result) = run(&session, &rx, Command::RenameProfile {
        from: ProfileName::parse("Default").expect("valid Default profile name"),
        to:   ProfileName::parse("Renamed").expect("valid Renamed profile name"),
    });
    result.expect("rename succeeds");

    let profiles_dir = session.core().settings().profiles_dir();
    assert!(profiles_dir.join("Renamed").is_dir());
    assert!(!profiles_dir.join("Default").exists());
    assert_eq!(snapshot(&session).profile.as_str(), "Renamed");
    assert_eq!(snapshot(&session).pending.files(), 1);
}

#[test]
fn the_active_profile_cannot_be_deleted() {
    let (_dir, session) = temp_session();
    let rx = session.subscribe();
    let (_, result) = run(
        &session,
        &rx,
        Command::DeleteProfile(ProfileName::parse("Default").expect("valid Default profile name")),
    );
    let error = result.expect_err("deleting the active profile fails");
    assert!(error.to_string().contains("active profile"), "{error}");
    assert!(
        session
            .core()
            .settings()
            .profiles_dir()
            .join("Default")
            .is_dir()
    );
}

#[test]
fn deleting_a_profile_removes_its_directory() {
    let (_dir, session) = temp_session();
    let rx = session.subscribe();
    let other = ProfileName::parse("Other").expect("valid Other profile name");
    let (_, result) = run(&session, &rx, Command::CreateProfile(other.clone()));
    result.expect("create profile succeeds");
    // Switch away so the profile is no longer active.
    let (_, result) = run(
        &session,
        &rx,
        Command::SwitchProfile(ProfileName::parse("Default").expect("valid Default profile name")),
    );
    result.expect("switch succeeds");
    let (_, result) = run(&session, &rx, Command::DeleteProfile(other));
    result.expect("delete succeeds");
    assert!(
        !session
            .core()
            .settings()
            .profiles_dir()
            .join("Other")
            .exists()
    );
}

#[test]
fn deleting_a_profile_removes_orphaned_mod_files() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let mod_zip = Fixture::new("Orphan Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "orphan.zip");
    let id = install(&session, &rx, &mod_zip);
    // The core sanitises the stored file name.
    let stored = std::fs::read_dir(session.core().settings().mods_dir())
        .expect("read the installed mods directory")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.extension().is_some_and(|e| e == "zip"))
        .expect("mod file stored");
    assert!(stored.exists(), "mod file stored at {}", stored.display());

    // Copy the mod into another profile, then delete that profile. The file stays because the
    // active profile still uses it.
    let other = ProfileName::parse("Other").expect("valid Other profile name");
    let (_, result) = run(&session, &rx, Command::CreateProfile(other.clone()));
    result.expect("create profile succeeds");
    let (_, result) = run(&session, &rx, Command::SwitchProfile(other.clone()));
    result.expect("switch succeeds");
    let (_, result) = run(
        &session,
        &rx,
        Command::SwitchProfile(ProfileName::parse("Default").expect("valid Default profile name")),
    );
    result.expect("switch back succeeds");
    let (_, result) = run(&session, &rx, Command::AddToProfile {
        ids:     vec![id],
        profile: other.clone(),
    });
    result.expect("add to profile succeeds");
    let (_, result) = run(&session, &rx, Command::DeleteProfile(other));
    result.expect("delete succeeds");
    assert!(stored.exists(), "still used by the active profile");

    // Uninstall from the active profile and delete the last profile that referenced the mod, which
    // leaves the file orphaned.
    let other2 = ProfileName::parse("Other2").expect("valid Other2 profile name");
    let (_, result) = run(&session, &rx, Command::CreateProfile(other2.clone()));
    result.expect("create second profile succeeds");
    let (_, result) = run(&session, &rx, Command::SwitchProfile(other2.clone()));
    result.expect("switch succeeds");
    let (_, result) = run(
        &session,
        &rx,
        Command::SwitchProfile(ProfileName::parse("Default").expect("valid Default profile name")),
    );
    result.expect("switch back succeeds");
    let (_, result) = run(&session, &rx, Command::AddToProfile {
        ids:     vec![id],
        profile: other2.clone(),
    });
    result.expect("add to second profile succeeds");
    let (_, result) = run(&session, &rx, Command::Uninstall(vec![id]));
    result.expect("uninstall succeeds");
    assert!(stored.exists(), "Other2 still references the file");
    let (_, result) = run(&session, &rx, Command::DeleteProfile(other2));
    result.expect("delete succeeds");
    assert!(!stored.exists(), "orphaned mod file removed");
}

#[test]
fn one_click_job_has_a_proper_busy_lifecycle() {
    let (_dir, session) = temp_session();
    let rx = session.subscribe();
    // An empty URL fails before any network access. The job lifecycle still has to run:
    // JobStarted, then JobDone(Err), with `busy` cleared afterwards.
    let (events, result) = run(&session, &rx, Command::OneClick(String::new()));
    assert!(result.is_err());
    assert!(events.iter().any(|e| matches!(e, Event::JobStarted(_))));
    let snap = snapshot(&session);
    assert!(snap.busy.is_none());
    assert!(snap.progress.is_none());
}

#[test]
fn reload_keeps_session_state_consistent() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let mod_zip = Fixture::new("Reload Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "reload.zip");
    let id = install(&session, &rx, &mod_zip);

    let (events, result) = run(&session, &rx, Command::Reload);
    result.expect("reload succeeds");
    assert!(events.iter().any(|e| matches!(e, Event::SettingsChanged)));
    assert!(events.iter().any(|e| matches!(e, Event::ProfilesChanged)));
    let snap = snapshot(&session);
    assert_eq!(snap.entries.len(), 1);
    assert_eq!(snap.entries[0].id, id);
    assert_eq!(snap.profile.as_str(), "Default");
}

#[test]
fn every_subscriber_sees_every_event() {
    let (dir, session) = temp_session();
    let first = session.subscribe();
    let second = session.subscribe();
    let path = Fixture::new("Test Mod")
        .with_file("content/a.txt")
        .write(dir.path(), "mod.zip");

    let (_, result) = run(&session, &first, Command::Open {
        path: path.clone(),
        meta: None,
    });
    result.expect("open succeeds");

    // Events are broadcast, so the second subscriber sees the same stream.
    let mut events = vec![];
    loop {
        let event = second
            .recv_timeout(Duration::from_secs(30))
            .expect("second subscriber sees the events");
        let done = matches!(event, Event::JobDone { .. });
        events.push(event);
        if done {
            break;
        }
    }
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::Inspection(_))),
        "the second subscriber sees the inspection: {events:?}"
    );
}

#[test]
fn the_snapshot_is_unchanged_while_no_job_runs() {
    let (_dir, session) = temp_session();
    let before = snapshot(&session);
    assert!(before.busy.is_none());
    assert!(before.progress.is_none());
    assert_eq!(before.revision, 0);
    assert_eq!(before.profile.as_str(), "Default");
    assert!(before.entries.is_empty());
    assert!(before.pending.is_empty());
}

#[test]
fn display_rows_map_back_to_load_order_ids() {
    let entries = vec![
        entry(ModId(10), "Charlie", true),
        entry(ModId(20), "Alpha", false),
        entry(ModId(30), "Bravo", true),
    ];
    // Sorting by name gives display order…
    let visible = sort_entries(&entries, Sort::Name, true);
    assert_eq!(visible, vec![ModId(10), ModId(30), ModId(20)]);
    let filtered = filter_entries(&visible, &entries, "a");
    assert_eq!(filtered, visible);
    // Sorting changes only the displayed order; commands still take load-order indices.
    assert_eq!(load_index_of(&entries, ModId(30)), Some(2));
    assert_eq!(load_index_of(&entries, ModId(10)), Some(0));

    // Moving a multi-selection moves exactly those mods.
    let mut order: Vec<ModId> = entries.iter().map(|e| e.id).collect();
    move_ids(&mut order, &[ModId(20), ModId(30)], 0, |id| *id);
    assert_eq!(order, vec![ModId(20), ModId(30), ModId(10)]);
}

#[test]
fn update_from_path_replaces_the_installed_file() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let old = Fixture::new("Test Mod")
        .with_version("1.0.0")
        .with_file("content/a.txt")
        .write(dir.path(), "old.zip");
    let id = install(&session, &rx, &old);

    let new = Fixture::new("Test Mod")
        .with_version("2.0.0")
        .with_file("content/b.txt")
        .write(dir.path(), "new.zip");
    let (events, result) = run(&session, &rx, Command::UpdateFromPath {
        id,
        path: new.clone(),
        meta: None,
    });
    result.expect("update succeeds");
    let candidate = ready_candidate(&events);
    let (_, result) = run(&session, &rx, Command::Install(candidate));
    result.expect("update install succeeds");

    // The installed archive is the new one, not just its metadata.
    let installed = snapshot(&session).entries[0].path.clone();
    assert!(
        zip_entries(&installed)
            .iter()
            .any(|entry| entry == "content/b.txt")
    );
    assert!(
        !zip_entries(&installed)
            .iter()
            .any(|entry| entry == "content/a.txt")
    );
}

#[test]
fn a_replacement_with_a_corrupt_installed_archive_fails_and_keeps_the_old_file() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let old = Fixture::new("Test Mod")
        .with_version("1.0.0")
        .with_file("content/a.txt")
        .write(dir.path(), "old.zip");
    let id = install(&session, &rx, &old);

    let installed_path = session
        .core()
        .with_mod_manager(|manager| manager.get_mod(id.0).expect("installed mod").path);
    std::fs::write(&installed_path, b"not a zip").expect("corrupt the installed archive");

    let new = Fixture::new("Test Mod")
        .with_version("2.0.0")
        .with_file("content/a.txt")
        .write(dir.path(), "new.zip");
    let (events, result) = run(&session, &rx, Command::UpdateFromPath {
        id,
        path: new,
        meta: None,
    });
    result.expect("open the replacement");
    let candidate = ready_candidate(&events);
    let (_, result) = run(&session, &rx, Command::Install(candidate));
    let error = result.expect_err("the replacement must fail");
    assert!(
        format!("{error:?}").contains("Test Mod"),
        "the error must name the mod: {error:?}"
    );
    assert!(
        format!("{error:?}").contains("manifest"),
        "the error must say what failed: {error:?}"
    );
    assert_eq!(
        std::fs::read(&installed_path).expect("read the installed archive"),
        b"not a zip".to_vec(),
        "the installed archive must not be overwritten"
    );
}

#[test]
fn switching_to_a_profile_created_outside_ukmm_works() {
    let (_dir, session) = temp_session();
    let rx = session.subscribe();
    // A profile directory UKMM did not create.
    let profiles_dir = session.core().settings().profiles_dir();
    let outside = profiles_dir.join("Outside");
    std::fs::create_dir_all(&outside).expect("create the external profile directory");
    std::fs::write(
        outside.join("profile.yml"),
        uk_util::yaml::to_string(&uk_manager::mods::Profile::default())
            .expect("serialize the external profile fixture"),
    )
    .expect("write the external profile fixture");

    let (_, result) = run(
        &session,
        &rx,
        Command::SwitchProfile(ProfileName::parse("Outside").expect("valid Outside profile name")),
    );
    result.expect("switch succeeds");
    assert_eq!(snapshot(&session).profile.as_str(), "Outside");
    assert!(snapshot(&session).entries.is_empty());
}

#[test]
fn deleting_a_profile_created_outside_ukmm_works() {
    let (_dir, session) = temp_session();
    let rx = session.subscribe();
    // The core never loaded this profile because it appeared after startup. Deleting it must not
    // panic in `get_profile`.
    let outside = session.core().settings().profiles_dir().join("Outside");
    std::fs::create_dir_all(&outside).expect("create the external profile directory");

    let (_, result) = run(
        &session,
        &rx,
        Command::DeleteProfile(ProfileName::parse("Outside").expect("valid Outside profile name")),
    );
    result.expect("delete succeeds");
    assert!(!outside.exists());
}

#[test]
fn a_panicking_job_yields_job_done_err_and_the_session_survives() {
    let (_dir, session) = temp_session();
    let rx = session.subscribe();
    // A profile directory whose profile.yml cannot be parsed: loading it
    // Loading this profile panics inside the core, and the worker has to contain it.
    let broken = session.core().settings().profiles_dir().join("Broken");
    std::fs::create_dir_all(&broken).expect("create the broken profile directory");
    std::fs::write(broken.join("profile.yml"), "not: [valid")
        .expect("write malformed profile YAML");

    let (events, result) = run(
        &session,
        &rx,
        Command::DeleteProfile(ProfileName::parse("Broken").expect("valid Broken profile name")),
    );
    let error = result.expect_err("panicking job yields JobDone(Err)");
    assert!(matches!(error, AppError::Other(_)), "{error}");
    assert!(events.iter().any(|e| matches!(e, Event::Error(_))));

    // The worker caught the panic: the session still answers commands.
    let (_, result) = run(&session, &rx, Command::CancelPending);
    result.expect("session responsive after a panic");
    assert!(snapshot(&session).busy.is_none());
}

#[test]
fn a_background_job_runs_without_setting_busy() {
    let (_dir, session) = temp_session();
    let rx = session.subscribe();
    // A blocking job emits a Progress event because its handler reads `busy`; a background job
    // must not, even when it fails fast.
    let job = session.dispatch_background(Command::OneClick(String::new()));
    let mut saw_progress = false;
    let mut saw_background_start = false;
    let mut saw_foreground_start = false;
    loop {
        let event = rx
            .recv_timeout(Duration::from_secs(30))
            .expect("session event");
        if matches!(&event, Event::Progress { .. }) {
            saw_progress = true;
        }
        if matches!(&event, Event::BackgroundJobStarted(j) if *j == job) {
            saw_background_start = true;
        }
        if matches!(&event, Event::JobStarted(_)) {
            saw_foreground_start = true;
        }
        if matches!(&event, Event::JobDone { job: j, .. } if *j == job) {
            break;
        }
    }
    assert!(
        saw_background_start,
        "background jobs announce their lifecycle"
    );
    assert!(
        !saw_foreground_start,
        "background jobs do not claim foreground busy state"
    );
    assert!(!saw_progress, "background jobs do not report progress");
    assert!(snapshot(&session).busy.is_none());

    // The same command as a blocking job does report progress.
    let (events, result) = run(&session, &rx, Command::OneClick(String::new()));
    assert!(result.is_err());
    assert!(events.iter().any(|e| matches!(e, Event::Progress { .. })));
}

#[test]
fn a_dead_worker_reports_dispatch_failure_instead_of_dropping_the_command() {
    let (_dir, mut session) = temp_session();
    let events = session.subscribe();
    let (dead_tx, dead_rx) = flume::unbounded();
    drop(dead_rx);
    session.tx = dead_tx;

    let error = session
        .try_dispatch(Command::Remerge)
        .expect_err("a disconnected worker must reject the command");
    assert!(matches!(error, AppError::WorkerUnavailable), "{error:?}");

    let job = session.dispatch(Command::Remerge);
    let mut saw_error = false;
    let mut saw_done = false;
    loop {
        let event = events
            .recv_timeout(Duration::from_secs(10))
            .expect("dispatch failure event");
        if matches!(&event, Event::Error(AppError::WorkerUnavailable)) {
            saw_error = true;
        }
        if matches!(&event, Event::JobDone { job: j, result: Err(AppError::WorkerUnavailable) } if *j == job)
        {
            saw_done = true;
        }
        if saw_error && saw_done {
            break;
        }
    }
    assert!(saw_error);
    assert!(saw_done);
}

// ------------------------------------------------------------ settings save

#[test]
fn save_settings_validates_before_saving() {
    let (_dir, session) = temp_session();
    let rx = session.subscribe();
    let core = session.core();
    let old = core.settings().clone();
    let mut draft = crate::settings::SettingsDraft::try_from_settings(&old)
        .expect("build a draft from the saved settings");
    // A broken Switch config (ZArchive pointing nowhere) plus a valid scalar edit must fail the
    // whole save without persisting anything.
    draft.switch = Some(crate::settings::PlatformDraft {
        dump: crate::settings::DumpDraft::ZArchive {
            content_dir: Default::default(),
            update_dir:  Default::default(),
            aoc_dir:     None,
            host_path:   _dir.path().join("missing.wua"),
        },
        ..Default::default()
    });
    draft.system_7z = !old.system_7z;
    let (events, result) = run(&session, &rx, Command::SaveSettings(draft));
    assert!(result.is_err(), "invalid draft must abort the save");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::SettingsSaved { .. })),
        "no SettingsSaved on failure"
    );
    assert_eq!(&*core.settings(), &old, "settings file untouched");
}

#[test]
fn save_settings_roundtrip_and_event() {
    let (_dir, session) = temp_session();
    let rx = session.subscribe();
    let core = session.core();
    let old = core.settings().clone();
    let mut draft = crate::settings::SettingsDraft::try_from_settings(&old)
        .expect("build a draft from the saved settings");
    draft.show_changelog = !old.show_changelog;
    draft.storage_dir = _dir.path().join("storage2");
    let (events, result) = run(&session, &rx, Command::SaveSettings(draft));
    assert!(result.is_ok());
    assert!(events.iter().any(|e| {
        matches!(e, Event::SettingsSaved {
            output_wiped:  false,
            pending_reset: false,
        })
    }));
    let saved = core.settings();
    assert_eq!(saved.show_changelog, !old.show_changelog);
    assert_eq!(saved.storage_dir, _dir.path().join("storage2"));
    assert_eq!(saved.format_version, uk_manager::settings::FORMAT_VERSION);
    // v2 files no longer contain the legacy lang field.
    let text = std::fs::read_to_string(saved.file_path()).expect("read the saved settings YAML");
    assert!(
        !text.contains("lang:"),
        "lang must be omitted in v2: {text}"
    );
}

#[test]
fn save_settings_wipe_failure_aborts_save() {
    let (dir, session) = temp_session();
    let rx = session.subscribe();
    let core = session.core();
    // A valid Wii U config with a fake unpacked dump and a deploy output.
    let dump_root = dir.path().join("dump");
    let content = dump_root.join("content");
    std::fs::create_dir_all(content.join("Map/MainField/A-1"))
        .expect("create synthetic dump content directory");
    std::fs::write(
        content.join("Map/MainField/A-1/A-1.00_Clustering.sblwp"),
        b"",
    )
    .expect("write synthetic dump map file");
    let dump = Arc::new(
        uk_reader::ResourceReader::from_unpacked_dirs(
            Some(&content),
            None::<&Path>,
            None::<&Path>,
            Endian::Big,
        )
        .expect("open synthetic dump for the wipe failure test"),
    );
    let deploy = uk_manager::settings::DeployConfig {
        output: dir.path().join("out"),
        ..Default::default()
    };
    let old = {
        let mut s = core.settings().clone();
        s.wiiu_config = Some(uk_manager::settings::PlatformSettings {
            language: uk_content::constants::Language::USen,
            profile: "Default".into(),
            dump,
            deploy_config: Some(deploy.clone()),
        });
        *core.settings_mut() = s.clone();
        core.settings()
            .save()
            .expect("save the initial deploy settings");
        s
    };
    // The content output path exists as a file, so the wipe's remove_dir_all fails.
    let (wipe_content, _wipe_aoc) = deploy.final_output_paths(Endian::Big);
    std::fs::create_dir_all(
        wipe_content
            .parent()
            .expect("deploy content path has a parent directory"),
    )
    .expect("create the parent directory for the deploy output");
    std::fs::write(&wipe_content, b"not a dir")
        .expect("create a file where the deploy directory should be");
    let mut draft = crate::settings::SettingsDraft::try_from_settings(&old)
        .expect("build a draft from the saved settings");
    draft
        .platform_draft_mut(uk_manager::settings::Platform::WiiU)
        .deploy_config
        .output = dir.path().join("out2");
    let (events, result) = run(&session, &rx, Command::SaveSettings(draft));
    // A failed wipe must abort the save.
    assert!(result.is_err(), "wipe failure must abort the save");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::SettingsSaved { .. })),
        "no SettingsSaved when the wipe failed"
    );
    assert_eq!(
        &*core.settings(),
        &old,
        "settings must not be saved when the wipe failed"
    );
}

/// The names of the files in a zip archive.
fn zip_entries(path: &Path) -> Vec<String> {
    let file = std::fs::File::open(path).expect("open installed mod zip");
    let mut archive = zip::ZipArchive::new(file).expect("read installed mod zip archive");
    (0..archive.len())
        .map(|index| {
            archive
                .by_index(index)
                .expect("read installed mod zip entry")
                .name()
                .expect("installed mod zip entry has a name")
                .to_string()
        })
        .collect()
}

fn entry(id: ModId, name: &str, enabled: bool) -> ModEntry {
    let mut meta = Meta::blank(ModPlatform::Universal);
    meta.name = name.into();
    ModEntry {
        id,
        meta,
        enabled,
        options: vec![],
        path: PathBuf::from(format!("/mods/{name}.zip")),
    }
}
