//! The Install panel.
//!
//! This is the GPUI replacement for the legacy custom file browser. The
//! browser keeps its directory and history in the shared session view so the
//! root application can persist it with the rest of the frontend state.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::{
    ClickEvent, Context, Entity, FocusHandle, IntoElement, Render, Subscription, Task,
    TestSupportExt, Window,
    component::{
        Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        theme::Theme,
    },
    div,
    prelude::*,
    px, uniform_list,
};
use uk_app::{Command, Session};

use crate::{
    design,
    localization::{Localizer, file_picker_labels},
    session::{SessionView, dispatch_command, submit_deferred_command},
};

/// The height of one browser row. Rows are dense so a folder listing scans
/// vertically like a conventional file browser, not a stack of buttons.
const ROW_HEIGHT: f32 = 28.;

/// The Install panel's frontend state.
pub struct InstallUi {
    /// The shared session view and persisted browser state.
    view: Entity<SessionView>,
    /// The localized strings shared with the workbench.
    localizer: Entity<Localizer>,
    /// The domain session.
    session: Arc<Session>,
    /// The editable current path.
    path_input: Entity<InputState>,
    /// The keyboard focus used by the browser's list navigation.
    focus: FocusHandle,
    /// The supported files and directories in the current path.
    entries: Vec<PathBuf>,
    /// The path represented by `entries`.
    loaded_path: PathBuf,
    /// The selected browser row.
    selected: Option<PathBuf>,
    /// Keeps the panel synchronized with the shared state and path input.
    _observers: Vec<Subscription>,
    /// Keeps native picker tasks alive.
    _tasks: Vec<Task<()>>,
}

impl InstallUi {
    /// Builds the Install panel state.
    pub fn new(
        view: Entity<SessionView>,
        localizer: Entity<Localizer>,
        session: Arc<Session>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let path_input = view.read(cx).install_path_input().to_string();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(path_input.clone())
                .placeholder(path_input)
        });
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);

        let input_subscription = cx.subscribe(&input, |this, _, event, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            this.path_input_changed(cx);
        });
        let view_observer = cx.observe(&view, |this, _, cx| this.refresh(cx));
        let localizer_observer = cx.observe(&localizer, |_, _, cx| cx.notify());

        let mut install = Self {
            view,
            localizer,
            session,
            path_input: input,
            focus,
            entries: Vec::new(),
            loaded_path: PathBuf::new(),
            selected: None,
            _observers: vec![input_subscription, view_observer, localizer_observer],
            _tasks: Vec::new(),
        };
        install.refresh(cx);
        install
    }

    /// Reloads the current directory when the shared path changes.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let path = self.view.read(cx).install_path().clone();
        if path == self.loaded_path {
            return;
        }
        self.entries = load_entries(&path);
        self.loaded_path = path;
        self.selected = None;
        cx.notify();
    }

    /// Handles a path typed into the path field.
    fn path_input_changed(&mut self, cx: &mut Context<Self>) {
        let value = self.path_input.read(cx).value().to_string();
        let view = self.view.clone();
        view.update(cx, |view, cx| {
            view.set_install_path_input(value.clone(), cx)
        });

        let path = PathBuf::from(value);
        if path.is_dir() && path != *self.view.read(cx).install_path() {
            self.navigate(path, Navigation::Forward, cx);
        }
    }

    /// Moves to the parent directory.
    fn go_up(&mut self, cx: &mut Context<Self>) {
        let path = self.view.read(cx).install_path().clone();
        let Some(parent) = path.parent() else {
            return;
        };
        self.navigate(parent.to_path_buf(), Navigation::Forward, cx);
    }

    /// Returns to the previous directory.
    fn go_back(&mut self, cx: &mut Context<Self>) {
        let path = {
            let view = self.view.read(cx);
            view.install_history().last().cloned()
        };
        let Some(path) = path else {
            return;
        };
        self.navigate(path, Navigation::Back, cx);
    }

    /// Reloads the current directory without changing its history.
    fn refresh_current(&mut self, cx: &mut Context<Self>) {
        let path = self.view.read(cx).install_path().clone();
        self.entries = load_entries(&path);
        self.loaded_path = path;
        self.selected = None;
        cx.notify();
    }

    /// Changes the browser's current directory.
    fn navigate(&mut self, path: PathBuf, navigation: Navigation, cx: &mut Context<Self>) {
        if !path.is_dir() {
            return;
        }
        let (current, mut history) = {
            let view = self.view.read(cx);
            (view.install_path().clone(), view.install_history().to_vec())
        };
        match navigation {
            Navigation::Forward => {
                if current != path {
                    history.push(current);
                }
            }
            Navigation::Back => {
                history.pop();
            }
        }
        let path_input = path.display().to_string();
        let view = self.view.clone();
        view.update(cx, |view, cx| {
            view.set_install_browser(path, history, path_input, cx);
        });
        self.refresh(cx);
    }

    /// Selects a browser row.
    fn select(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.selected.as_ref() == Some(&path) {
            return;
        }
        self.selected = Some(path);
        cx.notify();
    }

    /// Opens a directory or dispatches the selected mod for inspection.
    fn activate(&mut self, path: PathBuf, modal_open: bool, cx: &mut Context<Self>) {
        if path.is_dir() {
            self.navigate(path, Navigation::Forward, cx);
            return;
        }
        if self.view.read(cx).is_busy() || modal_open {
            return;
        }
        let view = self.view.clone();
        let session = self.session.clone();
        let _ = dispatch_command(&view, &session, Command::Open { path, meta: None }, cx);
    }

    /// Handles arrow-key and Enter navigation in the browser list.
    fn handle_key_down(
        &mut self,
        event: &gpui_kit::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let key = event.keystroke.key.as_str();
        match key {
            "up" | "down" => {
                if self.entries.is_empty() {
                    return;
                }
                let current = self
                    .selected
                    .as_ref()
                    .and_then(|selected| self.entries.iter().position(|entry| entry == selected));
                let target = match (key, current) {
                    ("down", Some(current)) => (current + 1).min(self.entries.len() - 1),
                    ("down", None) => 0,
                    ("up", Some(current)) => current.saturating_sub(1),
                    ("up", None) => 0,
                    _ => return,
                };
                self.selected = Some(self.entries[target].clone());
                cx.notify();
                cx.stop_propagation();
            }
            "enter" => {
                let Some(path) = self.selected.clone() else {
                    return;
                };
                self.activate(path, false, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    /// Opens the native multi-file picker.
    fn pick_native_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.view.read(cx).is_busy() || window.has_active_dialog(cx) {
            return;
        }
        let title = self.localizer.read(cx).get("Mod_Select_Title").to_string();
        let filters = file_picker_labels(self.localizer.read(cx));
        let window_handle = window.window_handle();
        let task = cx.spawn(async move |weak, cx| {
            let dialog = rfd::AsyncFileDialog::new()
                .set_title(title)
                .add_filter(filters.any_mod.clone(), &["zip", "rar", "7z", "bnp", "txt"])
                .add_filter(filters.ukmm_mod.clone(), &["zip"])
                .add_filter(filters.bcml_mod.clone(), &["bnp"])
                .add_filter(filters.legacy_mod.clone(), &["zip", "rar", "7z", "txt"])
                .add_filter(filters.all_files.clone(), &["*"]);
            let Some(paths) = dialog.pick_files().await else {
                return;
            };
            let paths = paths
                .iter()
                .map(|path| path.path().to_path_buf())
                .collect::<Vec<_>>();
            let modal_open = cx
                .update_window(window_handle, |_, window, cx| window.has_active_dialog(cx))
                .unwrap_or(true);
            let Ok(()) = weak.update(cx, |this, cx| this.open_native_paths(paths, modal_open, cx))
            else {
                return;
            };
        });
        self._tasks.push(task);
    }

    /// Sends the paths chosen in the native picker to the session.
    fn open_native_paths(&mut self, paths: Vec<PathBuf>, modal_open: bool, cx: &mut Context<Self>) {
        let Some(command) = command_for_paths(paths) else {
            return;
        };
        let view = self.view.clone();
        let session = self.session.clone();
        let _ = submit_deferred_command(&view, &session, command, modal_open, cx);
        cx.notify();
    }

    /// Renders the browser's navigation toolbar.
    fn render_toolbar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let localizer = self.localizer.read(cx);
        let open_label = localizer.get("Menu_File_Open");
        let up_label = localizer.get("FilePicker_Up");
        let back_label = localizer.get("FilePicker_Back");
        let refresh_label = localizer.get("FilePicker_Refresh");
        let path_label = localizer.get("Install_Path");
        let busy = self.view.read(cx).is_busy();
        let disabled = busy || window.has_active_dialog(cx);
        let this = cx.entity();
        let open = this.clone();
        let up = this.clone();
        let back = this.clone();
        let refresh = this.clone();

        design::command_bar(&ui)
            .id("install-toolbar")
            .w_full()
            .h(px(40.))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .child(
                Button::new("install-open")
                    .icon(Icon::from(gpui_kit::assets::IconName::FolderOpen))
                    .tooltip(open_label.clone())
                    .accessibility_label(open_label)
                    .primary()
                    .small()
                    .disabled(disabled)
                    .on_click(move |_, window, cx| {
                        open.update(cx, |this, cx| this.pick_native_files(window, cx));
                    }),
            )
            .child(
                Button::new("install-up")
                    .icon(Icon::from(gpui_kit::assets::IconName::ArrowUp))
                    .tooltip(up_label.clone())
                    .accessibility_label(up_label)
                    .small()
                    .disabled(disabled)
                    .on_click(move |_, _, cx| {
                        up.update(cx, |this, cx| this.go_up(cx));
                    }),
            )
            .child(
                Button::new("install-back")
                    .icon(Icon::from(gpui_kit::assets::IconName::ArrowLeft))
                    .tooltip(back_label.clone())
                    .accessibility_label(back_label)
                    .small()
                    .disabled(disabled)
                    .on_click(move |_, _, cx| {
                        back.update(cx, |this, cx| this.go_back(cx));
                    }),
            )
            .child(
                Button::new("install-refresh")
                    .icon(Icon::from(gpui_kit::assets::IconName::RefreshCw))
                    .tooltip(refresh_label.clone())
                    .accessibility_label(refresh_label)
                    .small()
                    .disabled(disabled)
                    .on_click(move |_, _, cx| {
                        refresh.update(cx, |this, cx| this.refresh_current(cx));
                    }),
            )
            .child(
                Input::new(&self.path_input)
                    .id("install-path")
                    .flex_1()
                    .h(px(28.))
                    .aria_label(path_label),
            )
    }
}

impl Render for InstallUi {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let entries = self.entries.clone();
        let selected = self.selected.clone();
        let this = cx.entity();
        let list = uniform_list("install-list", entries.len(), move |range, _, cx| {
            let ui = Theme::global(cx).clone();
            range
                .filter_map(|index| {
                    let path = entries.get(index)?.clone();
                    let is_dir = path.is_dir();
                    let name = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or_default()
                        .to_string();
                    let icon = if is_dir {
                        gpui_kit::assets::IconName::Folder
                    } else {
                        gpui_kit::assets::IconName::FileArchive
                    };
                    let is_selected = selected.as_ref() == Some(&path);
                    let this = this.clone();
                    Some(
                        // A purpose-built file row: left-aligned icon + name,
                        // no per-row border, one selection highlight. Single
                        // click selects, double click opens — matching the
                        // browser's actual interaction model.
                        div()
                            .id(("install-entry", index))
                            .test_support()
                            .w_full()
                            .h(px(ROW_HEIGHT))
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .rounded_sm()
                            .when(is_selected, |row| {
                                row.bg(ui.accent.alpha(0.16)).text_color(ui.accent)
                            })
                            .when(!is_selected, |row| row.hover(|style| style.bg(ui.muted)))
                            .on_click(move |event: &ClickEvent, window, cx| {
                                let double_click = event.click_count() >= 2;
                                let modal_open = window.has_active_dialog(cx);
                                let path = path.clone();
                                let this = this.clone();
                                this.update(cx, |this, cx| {
                                    this.select(path.clone(), cx);
                                    if double_click {
                                        this.activate(path, modal_open, cx);
                                    }
                                });
                                let focus = this.read(cx).focus.clone();
                                focus.focus(window, cx);
                            })
                            .child(Icon::from(icon).size(px(15.)).text_color(if is_selected {
                                ui.accent
                            } else {
                                ui.muted_foreground
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .child(name),
                            ),
                    )
                })
                .collect::<Vec<_>>()
        })
        .size_full();

        div()
            .id("install-panel")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .bg(ui.tokens.background)
            .child(self.render_toolbar(window, cx))
            .child(
                div()
                    .id("install-browser")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .m_2()
                    .rounded_md()
                    .border_1()
                    .border_color(ui.border)
                    .bg(ui.tokens.background)
                    .overflow_hidden()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::handle_key_down))
                    .child(list),
            )
    }
}

/// Maps the native picker's result to the matching session command.
///
/// One selected file gets the full inspection flow. Multiple files use the
/// batch path, which installs their default options without opening a prompt
/// for each one.
pub(crate) fn command_for_paths(paths: Vec<PathBuf>) -> Option<Command> {
    match paths.as_slice() {
        [path] => {
            Some(Command::Open {
                path: path.clone(),
                meta: None,
            })
        }
        [] => None,
        paths => {
            Some(Command::InstallBatch {
                paths:   paths.to_vec(),
                replace: None,
            })
        }
    }
}

/// How a directory navigation changes the browser history.
#[derive(Debug, Clone, Copy)]
enum Navigation {
    /// Push the current directory onto the history.
    Forward,
    /// Pop the previous directory from the history.
    Back,
}

/// Lists the directories and supported mod files in `path`.
fn load_entries(path: &Path) -> Vec<PathBuf> {
    let Ok(dir_entries) = fs_err::read_dir(path) else {
        return Vec::new();
    };
    let mut entries = dir_entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let filename = entry.file_name().to_string_lossy().to_lowercase();
            let extension = path
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or("")
                .to_lowercase();
            let supported = matches!(extension.as_str(), "zip" | "rar" | "7z" | "bnp")
                || matches!(filename.as_str(), "rules.txt" | "info.json")
                || path.is_dir();
            (supported && !filename.starts_with('.')).then_some(path)
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| {
        let left_dir = left.is_dir();
        let right_dir = right.is_dir();
        if left_dir != right_dir {
            right_dir.cmp(&left_dir)
        } else {
            left.file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("")
                .to_lowercase()
                .cmp(
                    &right
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("")
                        .to_lowercase(),
                )
        }
    });
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_lists_supported_files_and_directories_first() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::create_dir(dir.path().join("Zulu")).expect("create directory");
        std::fs::write(dir.path().join("alpha.zip"), []).expect("write zip");
        std::fs::write(dir.path().join("rules.txt"), []).expect("write rules");
        std::fs::write(dir.path().join("info.json"), []).expect("write info");
        std::fs::write(dir.path().join("ignored.txt"), []).expect("write ignored");
        std::fs::write(dir.path().join(".hidden.zip"), []).expect("write hidden");

        let entries = load_entries(dir.path());
        let names = entries
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["Zulu", "alpha.zip", "info.json", "rules.txt"]);
    }

    #[test]
    fn a_missing_directory_has_no_entries() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert!(load_entries(&dir.path().join("missing")).is_empty());
    }

    #[test]
    fn one_native_path_uses_the_inspection_flow() {
        let path = PathBuf::from("/mods/one.zip");
        let Some(Command::Open { path: opened, meta }) = command_for_paths(vec![path.clone()])
        else {
            panic!("one path should dispatch Open");
        };
        assert_eq!(opened, path);
        assert!(meta.is_none());
    }

    #[test]
    fn multiple_native_paths_use_the_batch_flow() {
        let paths = vec![
            PathBuf::from("/mods/one.zip"),
            PathBuf::from("/mods/two.zip"),
        ];
        let Some(Command::InstallBatch {
            paths: installed,
            replace,
        }) = command_for_paths(paths.clone())
        else {
            panic!("multiple paths should dispatch InstallBatch");
        };
        assert_eq!(installed, paths);
        assert!(replace.is_none());
    }

    #[test]
    fn an_empty_native_selection_does_nothing() {
        assert!(command_for_paths(Vec::new()).is_none());
    }
}
