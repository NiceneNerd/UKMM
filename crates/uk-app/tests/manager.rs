//! These tests use a temporary config directory through `Settings::load_from` and
//! `Manager::init_with`, never the user's config.

use fs_err as fs;
use uk_manager::{core::Manager, settings::Settings};

fn temp_manager() -> (tempfile::TempDir, Manager) {
    let dir = tempfile::tempdir().expect("create temporary manager directory");
    let settings = Settings::load_from(&dir.path().join("config").join("settings.yml"));
    let core = Manager::init_with(settings).expect("initialize manager with temporary settings");
    (dir, core)
}

#[test]
fn init_with_creates_profile_in_temp_storage() {
    let (dir, core) = temp_manager();
    let storage = dir.path().join("config").join("data");
    assert!(storage.join("wiiu/profiles/Default/profile.yml").exists());
    assert!(core.settings().profiles_dir().starts_with(&storage));
    assert!(core.settings().mods_dir().starts_with(&storage));
}

#[test]
fn settings_save_goes_to_temp_file_not_real_config() {
    let (dir, core) = temp_manager();
    let settings_file = dir.path().join("config").join("settings.yml");
    core.settings_mut().last_version = Some("9.9.9".into());
    core.settings().save().expect("save temporary settings");
    let reloaded = Settings::read(&settings_file).expect("reload the saved test settings");
    assert_eq!(reloaded.last_version.as_deref(), Some("9.9.9"));
    // The internal file path must not appear in the serialized format.
    let raw = fs::read_to_string(&settings_file).expect("read the serialized test settings");
    assert!(!raw.contains("file_path"));
}

#[test]
fn reload_keeps_custom_file_path() {
    let (dir, core) = temp_manager();
    let settings_file = dir.path().join("config").join("settings.yml");
    core.settings_mut().last_version = Some("1.2.3".into());
    core.settings()
        .save()
        .expect("save settings before reloading");
    core.settings_mut().reload();
    assert_eq!(core.settings().last_version.as_deref(), Some("1.2.3"));
    assert_eq!(core.settings().file_path(), settings_file.as_path());
}

/// Without a configured dump, a re-merge fails with typed context and leaves the user's config
/// untouched.
#[test]
fn remerge_without_dump_fails_with_clear_error() {
    let (_dir, core) = temp_manager();
    let err = uk_app::apply_changes(&core, vec![], None)
        .expect_err("remerge must fail without a configured dump");
    let msg = format!("{err:?}");
    assert!(msg.contains("No dump available"), "unexpected error: {msg}");
}
