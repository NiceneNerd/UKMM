//! The persisted per-frontend state.
//!
//! The GPUI frontend keeps its own file (`ui-gpui.json`) next to the EGUI
//! frontend's (`ui-egui.json`), so the two never overwrite each other.
//!
//! When the file does not exist yet, the language is seeded from the older
//! state files: the EGUI frontend's `ui-egui.json` (the per-frontend files
//! are newer than the shared `ui.json` v2), then that shared `ui.json`, and
//! finally the v1 `lang` field in `settings.yml`. Everything else starts at
//! its default.

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use anyhow_ext::{Context, Result};
use gpui_kit::component::dock::DockAreaState;
use serde::{Deserialize, Serialize};
use uk_app::{model::Settings, view::Sort};
use uk_localization::LocLang;

use crate::{backdrop, theme::Kind as ThemeKind};

/// The frontend's persisted state.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    /// The name of the GPUI Kit theme.
    pub theme: String,
    /// The UI language.
    pub lang: LocLang,
    /// The font scale, where 1.0 is the default size.
    pub font_scale: f32,
    /// How opaque the window's surfaces are, where 1.0 is fully opaque.
    pub window_opacity: f32,
    /// How the mod list is sorted.
    pub list_sort: Sort,
    /// Whether the mod list is sorted in descending order.
    pub list_descending: bool,
    /// The persisted widths of the Mods table's columns.
    pub column_widths: Vec<f32>,
    /// Whether the log panel is open.
    ///
    /// Kept in the file for compatibility with older state files; the dock also
    /// persists closed panel names separately (see `closed_panels`).
    pub show_log: bool,
    /// Stable panel names that are closed in the workbench.
    pub closed_panels: Vec<String>,
    /// The persisted workbench dock layout.
    pub dock: DockAreaState,
    /// The Install panel's current directory.
    pub install_path: PathBuf,
    /// The Install panel's directory history.
    pub install_history: Vec<PathBuf>,
    /// The Install panel's path input.
    pub install_path_input: String,
}

impl UiState {
    /// Keeps the legacy log flag and the closed-panel list in sync.
    ///
    /// Older files have `show_log` but no `closed_panels`, so a closed log
    /// migrates into the list; newer files keep the two representations
    /// consistent.
    fn reconcile_log_visibility(&mut self) {
        let log_is_closed = self.closed_panels.iter().any(|name| name == "log");
        if log_is_closed {
            // The panel list is the source of truth. This also repairs files
            // written by older builds whose compatibility flag was stale.
            self.show_log = false;
        } else if !self.show_log {
            // Older files only have the compatibility flag.
            self.closed_panels.push("log".to_string());
        }
    }

    /// Records a panel's open state in both persisted representations.
    pub fn set_panel_open(&mut self, id: &str, open: bool) {
        if open {
            self.closed_panels.retain(|name| name != id);
        } else if !self.closed_panels.iter().any(|name| name == id) {
            self.closed_panels.push(id.to_string());
        }
        if id == "log" {
            self.show_log = open;
        }
    }

    /// The theme the frontend paints with.
    ///
    /// The file holds the theme's name, so a build that knows another theme
    /// still opens: an unknown name falls back to the default one.
    pub fn theme(&self) -> ThemeKind {
        ThemeKind::from_name(&self.theme)
    }
}

impl Default for UiState {
    fn default() -> Self {
        let install_path = default_install_path();
        Self {
            theme: "Fluent Dark".to_string(),
            lang: LocLang::English,
            font_scale: 1.0,
            window_opacity: backdrop::DEFAULT_OPACITY,
            list_sort: Sort::Priority,
            list_descending: false,
            column_widths: Vec::new(),
            show_log: true,
            closed_panels: Vec::new(),
            dock: DockAreaState::default(),
            install_path_input: install_path.display().to_string(),
            install_path,
            install_history: Vec::new(),
        }
    }
}

/// The Install panel's initial directory.
fn default_install_path() -> PathBuf {
    dirs2::download_dir()
        .or_else(dirs2::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The file the state is stored in.
pub fn state_file() -> PathBuf {
    Settings::frontend_state_file("gpui")
}

/// Reads the persisted state, falling back to the defaults.
pub fn load() -> UiState {
    load_from(&state_file())
}

/// Reads the persisted state from `path`, falling back to the defaults.
pub fn load_from(path: &Path) -> UiState {
    let mut state: UiState = fs_err::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    state.reconcile_log_visibility();
    state
}

/// Reads the persisted state, seeding the language from the older state
/// files when `path` does not exist yet.
///
/// `settings_lang` is the v1 language from `settings.yml`, the last fallback.
/// The per-frontend EGUI file (`ui-egui.json`) is newer than the shared
/// `ui.json`, so it wins when both exist.
pub fn load_seeded(path: &Path, settings_lang: LocLang) -> UiState {
    load_seeded_from(
        path,
        settings_lang,
        &Settings::legacy_state_file(),
        &Settings::frontend_state_file("egui"),
    )
}

/// Reads the persisted state, seeding the language from the given legacy
/// files when `path` does not exist yet.
///
/// The paths are parameters so a test can keep them out of the user's config
/// directory. `egui` is the newer per-frontend file; `legacy` is the shared
/// pre-per-frontend `ui.json`.
pub fn load_seeded_from(
    path: &Path,
    settings_lang: LocLang,
    legacy: &Path,
    egui: &Path,
) -> UiState {
    if path.exists() {
        return load_from(path);
    }
    UiState {
        lang: legacy_language(settings_lang, legacy, egui),
        ..Default::default()
    }
}

/// The language from the older state files.
///
/// The EGUI frontend's `ui-egui.json` is the newest of them — the language
/// moved out of the shared `ui.json` (v2) into the per-frontend files — then
/// the shared `ui.json`, and finally the v1 `lang` field in `settings.yml`.
fn legacy_language(settings_lang: LocLang, legacy: &Path, egui: &Path) -> LocLang {
    if let Some(lang) = read_lang(egui) {
        return lang;
    }
    if let Some(lang) = read_lang(legacy) {
        return lang;
    }
    settings_lang
}

/// Reads the `lang` field of a state file, if it has one.
fn read_lang(path: &Path) -> Option<LocLang> {
    let text = fs_err::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let lang = value.get("lang")?.as_str()?;
    serde_json::from_value(serde_json::Value::String(lang.to_string())).ok()
}

/// Writes the state to the frontend's state file.
pub fn save(state: &UiState) -> Result<()> {
    save_to(&state_file(), state)
}

/// Writes the state to `path`.
///
/// The replacement is prepared in the destination directory, flushed to disk,
/// and then renamed over the previous state. A failed write therefore leaves
/// the last complete state file intact instead of truncating it.
pub fn save_to(path: &Path, state: &UiState) -> Result<()> {
    let text =
        serde_json::to_vec_pretty(state).context("Failed to serialize the frontend state")?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    if let Some(parent) = parent {
        fs_err::create_dir_all(parent).with_context(|| {
            format!(
                "Failed to create the frontend state directory {}",
                parent.display()
            )
        })?;
    }

    let mut temporary = tempfile::NamedTempFile::new_in(parent.unwrap_or_else(|| Path::new(".")))
        .context("Failed to create a temporary frontend state file")?;
    temporary
        .write_all(&text)
        .context("Failed to write the temporary frontend state file")?;
    temporary
        .flush()
        .context("Failed to flush the temporary frontend state file")?;
    temporary
        .as_file()
        .sync_all()
        .context("Failed to sync the temporary frontend state file")?;
    temporary
        .persist(path)
        .map_err(|error| error.error)
        .with_context(|| {
            format!(
                "Failed to replace the frontend state file {}",
                path.display()
            )
        })?;

    // Syncing the directory makes the rename durable on Unix. Windows does
    // not permit opening a directory as a file, and `MoveFileExW` already
    // provides the required replacement semantics there.
    #[cfg(unix)]
    if let Some(parent) = parent {
        fs_err::File::open(parent)
            .and_then(|directory| directory.sync_all())
            .with_context(|| {
                format!(
                    "Failed to sync the frontend state directory {}",
                    parent.display()
                )
            })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_existing_state_file_is_replaced_without_leaving_temporary_files() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("ui-gpui.json");
        let mut state = UiState {
            theme: "First".to_string(),
            ..UiState::default()
        };
        save_to(&file, &state).expect("save the initial state");

        state.theme = "Second".to_string();
        save_to(&file, &state).expect("replace the state");

        assert_eq!(load_from(&file).theme, "Second");
        assert_eq!(
            fs_err::read_dir(dir.path())
                .expect("read the state directory")
                .count(),
            1,
            "the atomic state writer left a temporary file behind"
        );
    }

    #[test]
    fn the_persisted_theme_name_selects_the_theme() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("ui-gpui.json");
        fs_err::write(&file, r#"{"theme":"Sheikah Slate"}"#).expect("write the state");
        assert_eq!(
            load_from(&file).theme(),
            ThemeKind::SheikahSlate,
            "the persisted name has to select the theme it names"
        );

        // A name this build does not know still opens, on the default theme.
        fs_err::write(&file, r#"{"theme":"Some Other Theme"}"#).expect("write the state");
        assert_eq!(
            load_from(&file).theme(),
            ThemeKind::FluentDark,
            "an unknown theme name has to fall back to the default"
        );
    }

    #[test]
    fn the_window_opacity_defaults_and_round_trips() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("ui-gpui.json");
        assert_eq!(
            UiState::default().window_opacity,
            backdrop::DEFAULT_OPACITY,
            "the window opacity has to start at the default"
        );

        // A state file written before the setting existed keeps the default.
        fs_err::write(&file, r#"{"theme":"Fluent Dark"}"#).expect("write the state");
        assert_eq!(
            load_from(&file).window_opacity,
            backdrop::DEFAULT_OPACITY,
            "a state file without the setting has to fall back to the default"
        );

        let state = UiState {
            window_opacity: 0.25,
            ..UiState::default()
        };
        save_to(&file, &state).expect("save state");
        assert_eq!(load_from(&file).window_opacity, 0.25);
    }

    #[test]
    fn install_browser_state_round_trips() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("mods");
        let mut state = UiState {
            install_path: path.clone(),
            install_history: vec![dir.path().join("downloads")],
            install_path_input: path.display().to_string(),
            ..UiState::default()
        };
        state.install_history.push(path.clone());

        let file = dir.path().join("ui-gpui.json");
        save_to(&file, &state).expect("save state");
        let loaded = load_from(&file);

        assert_eq!(loaded.install_path, path);
        assert_eq!(loaded.install_history, state.install_history);
        assert_eq!(loaded.install_path_input, state.install_path_input);
    }
}
