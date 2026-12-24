//! The Settings panel edits a frontend-owned [`SettingsDraft`]. The domain
//! session validates and saves it through [`Command::SaveSettings`], so the
//! panel never mutates the core settings directly.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::{
    AnyElement, AnyWindowHandle, ClickEvent, Context, ElementId, Entity, EventEmitter, Focusable,
    Hsla, IntoElement, Render, SharedString, Subscription, Task, TestSupportExt, Window,
    base::Selectable,
    component::{
        Disableable, WindowExt,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        popover::Popover,
        slider::{Slider, SliderEvent, SliderState, SliderValue},
        switch::Switch,
        theme::Theme,
    },
    div,
    prelude::*,
    px,
};
use rustc_hash::FxHashMap;
use uk_app::{
    Command, Session,
    model::{DeployLayout, DeployMethod, Language, Platform, UpdatePreference},
    settings::{DumpDraft, PlatformDraft, SettingsDraft},
};
use uk_localization::LocLang;

use crate::{
    backdrop, design,
    language::LanguagePicker,
    localization::{Localizer, format_message},
    session::{SessionView, dispatch_command, submit_deferred_command},
    theme,
    theme::Kind as ThemeKind,
};

/// Below this width, rows stack their controls under their labels.
const NARROW_WIDTH: f32 = 860.;

pub struct SettingsUi {
    view: Entity<SessionView>,
    localizer: Entity<Localizer>,
    session: Arc<Session>,
    language: Entity<LanguagePicker>,
    draft: SettingsDraft,
    page: SettingsPage,
    font_scale: f32,
    scale_input: Entity<InputState>,
    window_opacity: f32,
    opacity_slider: Entity<SliderState>,
    theme: ThemeKind,
    theme_menu_open: bool,
    language_menu_open: bool,
    window_handle: AnyWindowHandle,
    path_inputs: FxHashMap<PickerTarget, Entity<InputState>>,
    pending_path_sync: bool,
    /// Caches the window width used by the row helpers.
    narrow: bool,
    _tasks: Vec<Task<()>>,
    _observers: Vec<Subscription>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsPage {
    General,
    WiiU,
    Switch,
}

#[derive(Debug, Clone, Copy)]
pub struct FrontendSettings {
    pub font_scale: f32,
    pub window_opacity: f32,
    pub theme: ThemeKind,
}

#[derive(Debug, Clone, Copy)]
pub enum SettingsUiEvent {
    FontScale(f32),
    /// Emitted while dragging; applied immediately, persisted only on commit.
    WindowOpacity(f32),
    /// The final value after the opacity slider is released.
    WindowOpacityCommitted(f32),
    Theme(ThemeKind),
}

impl SettingsUi {
    pub fn new(
        view: Entity<SessionView>,
        localizer: Entity<Localizer>,
        session: Arc<Session>,
        language: Entity<LanguagePicker>,
        frontend: FrontendSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = draft_from_settings(&session);
        let language_observer = cx.observe(&language, |_, _, cx| cx.notify());
        let localizer_observer = cx.observe(&localizer, |_, _, cx| cx.notify());
        let mut observers = vec![language_observer, localizer_observer];
        let font_scale = frontend.font_scale;
        let scale_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(format!("{:.1}", font_scale.clamp(0.1, 2.0)))
        });
        let scale_subscription = cx.subscribe(&scale_input, |this, input, event, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let Ok(scale) = input.read(cx).value().trim().parse::<f32>() else {
                return;
            };
            this.set_font_scale(scale, cx);
        });
        observers.push(scale_subscription);
        let window_opacity = frontend.window_opacity.clamp(0.0, 1.0);
        // Without a frosted backdrop the theme forces opaque surfaces, so the
        // slider shows the effective value instead of one the window cannot
        // honor.
        let opacity_supported = backdrop::available();
        let shown_opacity = if opacity_supported {
            window_opacity
        } else {
            1.0
        };
        let opacity_slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(1.)
                .step(0.05)
                .default_value(shown_opacity)
        });
        let opacity_subscription = cx.subscribe(&opacity_slider, |this, _slider, event, cx| {
            let (value, commit) = match event {
                SliderEvent::Change(SliderValue::Single(value)) => (*value, false),
                SliderEvent::Release(SliderValue::Single(value)) => (*value, true),
                _ => return,
            };
            this.set_window_opacity(value, commit, cx);
        });
        observers.push(opacity_subscription);
        let mut path_inputs = FxHashMap::default();
        for target in PickerTarget::ALL {
            let value = path_text(&draft, target);
            let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
            let subscribed = input.clone();
            let subscription = cx.subscribe(&input, move |this, _, event, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let value = subscribed.read(cx).value().to_string();
                this.set_path_text(target, value, cx);
            });
            path_inputs.insert(target, input);
            observers.push(subscription);
        }
        cx.notify();
        Self {
            view,
            localizer,
            session,
            language,
            draft,
            page: SettingsPage::General,
            font_scale: font_scale.clamp(0.1, 2.0),
            scale_input,
            window_opacity,
            opacity_slider,
            theme: frontend.theme,
            theme_menu_open: false,
            language_menu_open: false,
            window_handle: window.window_handle(),
            path_inputs,
            pending_path_sync: false,
            narrow: false,
            _tasks: Vec::new(),
            _observers: observers,
        }
    }

    pub fn font_scale(&self) -> f32 {
        self.font_scale
    }

    pub fn window_opacity(&self) -> f32 {
        self.window_opacity
    }

    pub fn theme(&self) -> ThemeKind {
        self.theme
    }

    pub fn opacity_slider(&self) -> &Entity<SliderState> {
        &self.opacity_slider
    }

    pub fn reset_from_core(&mut self, cx: &mut Context<Self>) {
        self.draft = draft_from_settings(&self.session);
        self.pending_path_sync = true;
        cx.notify();
    }

    pub fn finish_save(&mut self, cx: &mut Context<Self>) {
        self.reset_from_core(cx);
    }

    fn dispatch(&self, command: Command, cx: &mut Context<Self>) -> bool {
        if self.view.read(cx).is_busy() {
            return false;
        }
        let view = self.view.clone();
        let session = self.session.clone();
        dispatch_command(&view, &session, command, cx).is_ok_and(|job| job.is_some())
    }

    fn pick_path(
        &mut self,
        target: PickerTarget,
        title: SharedString,
        folder: bool,
        cx: &mut Context<Self>,
    ) {
        if self.view.read(cx).is_busy() {
            return;
        }
        let title = title.to_string();
        let multi = matches!(
            target,
            PickerTarget::DumpUpdates(_) | PickerTarget::DumpDlcs(_)
        );
        let package_base = matches!(target, PickerTarget::DumpContent(platform)
        if matches!(
            platform_draft_ref(&self.draft, platform).map(|c| &c.dump),
            Some(DumpDraft::Packages { .. })
        ));
        let task = cx.spawn(async move |weak, cx| {
            let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
            if multi {
                dialog = dialog.add_filter("NSP", &["nsp"]);
            } else if matches!(target, PickerTarget::DumpKeys(_)) {
                dialog = dialog.add_filter("Switch keys", &["keys"]);
            } else if package_base {
                dialog = dialog.add_filter("Switch package", &["nsp", "xci"]);
            }
            if multi {
                let Some(selected) = dialog.pick_files().await else {
                    return;
                };
                let paths = selected
                    .into_iter()
                    .map(|file| file.path().to_path_buf())
                    .collect();
                let Ok(()) = weak.update(cx, |this, cx| this.apply_picked_paths(target, paths, cx))
                else {
                    return;
                };
                return;
            }
            let selected = if folder {
                dialog.pick_folder().await
            } else {
                dialog.pick_file().await
            };
            let Some(selected) = selected else {
                return;
            };
            let path = selected.path().to_path_buf();
            let Ok(()) = weak.update(cx, |this, cx| this.apply_picked_path(target, path, cx))
            else {
                return;
            };
        });
        self._tasks.push(task);
    }

    fn apply_picked_path(&mut self, target: PickerTarget, path: PathBuf, cx: &mut Context<Self>) {
        self.apply_picked_paths(target, vec![path], cx);
    }

    fn apply_picked_paths(
        &mut self,
        target: PickerTarget,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let value = if matches!(
            target,
            PickerTarget::DumpUpdates(_) | PickerTarget::DumpDlcs(_)
        ) {
            join_package_paths(&paths)
        } else {
            paths
                .first()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        self.set_path_text(target, value, cx);
        self.pending_path_sync = true;
        cx.notify();
    }

    fn set_path_text(&mut self, target: PickerTarget, value: String, cx: &mut Context<Self>) {
        set_draft_path(&mut self.draft, target, value);
        cx.notify();
    }

    fn sync_path_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pending_path_sync {
            return;
        }
        self.pending_path_sync = false;
        let values = self
            .path_inputs
            .keys()
            .map(|target| (*target, path_text(&self.draft, *target)))
            .collect::<Vec<_>>();
        for (target, value) in values {
            let Some(input) = self.path_inputs.get(&target).cloned() else {
                continue;
            };
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    fn import_cemu(&mut self, cx: &mut Context<Self>) {
        if self.view.read(cx).is_busy() {
            return;
        }
        let title = self
            .localizer
            .read(cx)
            .get("Settings_SelectFolder_Cemu")
            .to_string();
        let window_handle = self.window_handle;
        let task = cx.spawn(async move |weak, cx| {
            let Some(selected) = rfd::AsyncFileDialog::new()
                .set_title(title)
                .pick_folder()
                .await
            else {
                return;
            };
            let path = selected.path().to_path_buf();
            let modal_open = cx
                .update_window(window_handle, |_, window, cx| window.has_active_dialog(cx))
                .unwrap_or(true);
            let Ok(()) = weak.update(cx, |this, cx| {
                this.import_cemu_path(path, modal_open, cx);
            }) else {
                return;
            };
        });
        self._tasks.push(task);
    }

    fn import_cemu_path(&mut self, path: PathBuf, modal_open: bool, cx: &mut Context<Self>) {
        let command = Command::ImportCemu(path);
        let view = self.view.clone();
        let session = self.session.clone();
        let _ = submit_deferred_command(&view, &session, command, modal_open, cx);
    }

    fn set_font_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        // `f32::from_str` accepts "NaN" and "inf", and neither rounding nor
        // `clamp` rejects them: a non-finite scale would poison every window's
        // font size.
        if !scale.is_finite() {
            return;
        }
        let scale = (scale * 10.).round() / 10.;
        let scale = scale.clamp(0.1, 2.0);
        if (scale - self.font_scale).abs() < f32::EPSILON {
            return;
        }
        self.font_scale = scale;
        cx.emit(SettingsUiEvent::FontScale(self.font_scale));
        cx.notify();
    }

    /// A drag emits `Change` per step and one final `Release`: the visual value
    /// follows every `Change`, but only the `Release` commits it, so a drag
    /// does not fsync the state file on every 5% step.
    fn set_window_opacity(&mut self, opacity: f32, commit: bool, cx: &mut Context<Self>) {
        if !opacity.is_finite() {
            return;
        }
        let opacity = (opacity * 20.).round() / 20.;
        let opacity = opacity.clamp(0.0, 1.0);
        if (opacity - self.window_opacity).abs() >= f32::EPSILON {
            self.window_opacity = opacity;
            cx.emit(SettingsUiEvent::WindowOpacity(opacity));
            cx.notify();
        }
        if commit {
            cx.emit(SettingsUiEvent::WindowOpacityCommitted(self.window_opacity));
        }
    }

    fn set_theme(&mut self, theme: ThemeKind, cx: &mut Context<Self>) {
        if theme == self.theme {
            return;
        }
        self.theme = theme;
        cx.emit(SettingsUiEvent::Theme(self.theme));
        cx.notify();
    }

    fn set_language(&self, lang: LocLang, cx: &mut Context<Self>) {
        self.language
            .update(cx, |picker, cx| picker.set_lang(lang, cx));
        cx.notify();
    }

    fn render_language_menu(
        &self,
        current: LocLang,
        description: SharedString,
        panel: &Entity<Self>,
    ) -> AnyElement {
        let open = self.language_menu_open;
        let toggle_panel = panel.clone();
        // The popover owns the open state; a handler on the trigger would
        // toggle it a second time and close the menu again.
        let trigger = Button::new("settings-language-trigger")
            .label(current.to_str())
            .dropdown_caret(true)
            .tooltip(description)
            .selected(open);
        Popover::new("settings-language-popup")
            .anchor(gpui_kit::Anchor::BottomLeft)
            .appearance(true)
            .overlay_closable(true)
            .open(open)
            .on_open_change(move |is_open, _, cx| {
                toggle_panel.update(cx, |this, cx| {
                    this.language_menu_open = *is_open;
                    cx.notify();
                });
            })
            .trigger(trigger)
            .content({
                let panel = panel.clone();
                move |_, _, cx| {
                    let theme = Theme::global(cx);
                    div()
                        .flex()
                        .flex_col()
                        .min_w(px(180.))
                        .children(LocLang::iter().enumerate().map(|(index, lang)| {
                            Button::new(("settings-language", index))
                                .label(lang.to_str())
                                .ghost()
                                .selected(*lang == current)
                                .on_click(settings_click(&panel, move |this, cx| {
                                    this.language_menu_open = false;
                                    this.set_language(*lang, cx);
                                }))
                        }))
                        .bg(theme.tokens.popover)
                }
            })
            .into_any_element()
    }

    fn render_theme_menu(&self, label: SharedString, panel: &Entity<Self>) -> AnyElement {
        let open = self.theme_menu_open;
        let current = self.theme;
        let toggle_panel = panel.clone();
        let localizer = self.localizer.clone();
        // As with the language menu, the popover owns the open state.
        let trigger = Button::new("settings-theme-trigger")
            .label(label)
            .dropdown_caret(true)
            .selected(open);
        Popover::new("settings-theme-popup")
            .anchor(gpui_kit::Anchor::BottomLeft)
            .appearance(true)
            .overlay_closable(true)
            .open(open)
            .on_open_change(move |is_open, _, cx| {
                toggle_panel.update(cx, |this, cx| {
                    this.theme_menu_open = *is_open;
                    cx.notify();
                });
            })
            .trigger(trigger)
            .content({
                let panel = panel.clone();
                move |_, _, cx| {
                    let theme = Theme::global(cx);
                    let localizer = localizer.read(cx);
                    div()
                        .flex()
                        .flex_col()
                        .min_w(px(180.))
                        .children(ThemeKind::ALL.into_iter().enumerate().map(|(index, kind)| {
                            Button::new(("settings-theme-option", index))
                                .label(localizer.get(kind.localization_key()))
                                .ghost()
                                .selected(kind == current)
                                .on_click(settings_click(&panel, move |this, cx| {
                                    this.theme_menu_open = false;
                                    this.set_theme(kind, cx);
                                }))
                        }))
                        .bg(theme.tokens.popover)
                }
            })
            .into_any_element()
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.view.read(cx).is_busy() {
            return;
        }
        let saved = self.session.core().settings().clone();
        if !self.draft.differs_from(&saved) {
            return;
        }
        self.dispatch(Command::SaveSettings(self.draft.clone()), cx);
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.reset_from_core(cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_path_control(
        &self,
        target: PickerTarget,
        input_id: impl Into<ElementId>,
        picker_id: impl Into<ElementId>,
        label: SharedString,
        title: SharedString,
        browse_label: SharedString,
        _description: SharedString,
        folder: bool,
        disabled: bool,
        warning: Option<PathWarning>,
        panel: &Entity<Self>,
        _muted_foreground: Hsla,
    ) -> AnyElement {
        let Some(input) = self.path_inputs.get(&target) else {
            return div().into_any_element();
        };
        let input = Input::new(input)
            .id(input_id)
            .w_full()
            .aria_label(label.clone())
            .disabled(disabled);
        let panel = panel.clone();
        let picker = Button::new(picker_id)
            .label(browse_label)
            .disabled(disabled)
            .on_click(settings_click(&panel, move |this, cx| {
                this.pick_path(target, title.clone(), folder, cx);
            }));
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(input)
                    .child(picker),
            )
            .when_some(warning, |this, warning| {
                this.child(
                    div()
                        .id(warning.id)
                        .test_support()
                        .text_size(px(12.))
                        .text_color(warning.color)
                        .child(warning.text),
                )
            })
            .into_any_element()
    }

    fn setting_row(
        &self,
        theme: &Theme,
        label: impl Into<SharedString>,
        description: Option<SharedString>,
        control: impl IntoElement,
    ) -> gpui_kit::Div {
        if self.narrow {
            design::setting_row_stacked(theme, label, description, control)
        } else {
            design::setting_row(theme, label, description, control)
        }
    }

    fn render_nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Theme::global(cx);
        let localizer = self.localizer.read(cx);
        let panel = cx.entity();
        let entries = [
            (
                SettingsPage::General,
                "settings-nav-general",
                localizer.get("Settings_General"),
            ),
            (
                SettingsPage::WiiU,
                "settings-nav-wiiu",
                localizer.get("Settings_Config_WiiU"),
            ),
            (
                SettingsPage::Switch,
                "settings-nav-nx",
                localizer.get("Settings_Config_NX"),
            ),
        ];
        div()
            .id("settings-nav")
            .test_support()
            .when_else(
                self.narrow,
                |this| {
                    this.w_full()
                        .flex()
                        // The strip wraps instead of clipping, so a longer
                        // translation takes a second row.
                        .flex_row()
                        .flex_wrap()
                        .gap_1()
                        .p_2()
                        .border_b_1()
                        .border_color(ui.border)
                        .bg(ui.secondary)
                },
                |this| {
                    this.w(px(190.))
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2()
                        .border_r_1()
                        .border_color(ui.border)
                        .bg(ui.secondary)
                },
            )
            .children(entries.into_iter().map(|(page, id, label)| {
                let selected = self.page == page;
                // Sheikah Slate marks the current page: a rule under the tab
                // strip, a bracket beside the sidebar entry.
                let marked = selected && theme::current(cx) == ThemeKind::SheikahSlate;
                let button = Button::new(id)
                    .label(label)
                    .ghost()
                    .compact()
                    .selected(selected)
                    .on_click(settings_click(&panel, move |this, cx| {
                        this.page = page;
                        cx.notify();
                    }));
                let button = if self.narrow {
                    button
                } else {
                    button.w_full().justify_start()
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .when(!self.narrow, |this| this.w_full())
                    .when(!self.narrow && marked, |this| {
                        this.border_l_2().border_color(ui.accent)
                    })
                    .child(button)
                    .when(self.narrow && marked, |this| {
                        this.child(design::tab_underline(cx))
                    })
            }))
    }

    #[allow(clippy::large_unopt_stack_frames)]
    fn render_general(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Theme::global(cx);
        let localizer = self.localizer.read(cx);
        let general = localizer.get("Settings_General");
        let migrate = localizer.get("Settings_Migrate");
        let one_click = localizer.get("Settings_OneClick");
        let one_click_desc = localizer.get("Settings_OneClick_Desc");
        let theme_label = localizer.get("Settings_Theme");
        let theme_desc = localizer.get("Settings_Theme_Desc");
        let theme_name = localizer.get(self.theme.localization_key());
        let language = localizer.get("Settings_Language");
        let language_desc = localizer.get("Settings_Language_Desc");
        let zoom = localizer.get("Settings_Zoom");
        let zoom_desc = localizer.get("Settings_Zoom_Description");
        let zoom_decrease = localizer.get("Settings_UI_Scale_Decrease");
        let zoom_increase = localizer.get("Settings_UI_Scale_Increase");
        let opacity_label = localizer.get("Settings_Window_Opacity");
        let opacity_desc = localizer.get("Settings_Window_Opacity_Description");
        let opacity_unsupported = localizer.get("Settings_Window_Opacity_Unsupported");
        let opacity_supported = backdrop::available();
        let mode = localizer.get("Settings_Mode");
        let mode_desc = localizer.get("Settings_Mode_Desc");
        let wiiu = localizer.get("Settings_Mode_WiiU");
        let switch = localizer.get("Settings_Mode_Switch");
        let storage = localizer.get("Settings_Storage");
        let storage_desc = localizer.get("Settings_Storage_Desc");
        let browse = localizer.get("Settings_Browse");
        let system_7z = localizer.get("Settings_Sys7z");
        let system_7z_desc = localizer.get("Settings_Sys7z_Desc");
        let update = localizer.get("Settings_Update");
        let update_desc = localizer.get("Settings_Update_Desc");
        let update_options = [
            (
                "settings-update-none",
                localizer.get("Settings_Update_None"),
                UpdatePreference::None,
            ),
            (
                "settings-update-stable",
                localizer.get("Settings_Update_Stable"),
                UpdatePreference::Stable,
            ),
            (
                "settings-update-beta",
                localizer.get("Settings_Update_Beta"),
                UpdatePreference::Beta,
            ),
        ];
        let changelog = localizer.get("Settings_Changelog");
        let changelog_desc = localizer.get("Settings_Changelog_Desc");
        let current_mode = self.draft.current_mode;
        let current_lang = self.language.read(cx).lang();
        let font_scale = self.font_scale;
        let zoom_value = format_message(localizer.get("Settings_UI_Scale_Value"), &[(
            "value",
            format!("{font_scale:.1}"),
        )]);
        // Without a frosted backdrop the theme forces opaque surfaces, so the
        // readout shows the effective opacity.
        let effective_opacity = if backdrop::available() {
            self.window_opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let opacity_percent = format!("{:.0}%", (effective_opacity * 100.).round());
        let opacity_value = format_message(localizer.get("Settings_Window_Opacity_Value"), &[(
            "value",
            opacity_percent.clone(),
        )]);
        let panel = cx.entity();

        let section = if self.narrow {
            design::section_compact(ui, general, cx)
        } else {
            design::section(ui, general, cx)
        };
        section
            .id("settings-general")
            .test_support()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("settings-migrate")
                            .label(migrate)
                            .on_click(settings_click(&panel, move |this, cx| {
                                this.dispatch(Command::MigrateBcml, cx);
                            })),
                    )
                    .child(
                        Button::new("settings-register-oneclick")
                            .label(one_click)
                            .tooltip(one_click_desc)
                            .on_click(settings_click(&panel, move |this, cx| {
                                this.dispatch(Command::RegisterUrlHandler, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .id("settings-theme")
                    .test_support()
                    .w_full()
                    .child(self.setting_row(
                        ui,
                        theme_label,
                        Some(theme_desc),
                        self.render_theme_menu(theme_name, &panel),
                    )),
            )
            .child(
                div()
                    .id("settings-ui-language")
                    .test_support()
                    .w_full()
                    .child(self.setting_row(
                        ui,
                        language,
                        Some(language_desc.clone()),
                        self.render_language_menu(current_lang, language_desc.clone(), &panel),
                    )),
            )
            .child(
                div().id("settings-zoom").test_support().w_full().child(
                    self.setting_row(
                        ui,
                        zoom,
                        Some(zoom_desc.clone()),
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("settings-zoom-decrement")
                                    .label("-")
                                    .accessibility_label(zoom_decrease)
                                    .compact()
                                    .on_click(settings_click(&panel, move |this, cx| {
                                        this.set_font_scale(font_scale - 0.1, cx);
                                    })),
                            )
                            .child(
                                Input::new(&self.scale_input)
                                    .id("settings-zoom-value")
                                    .w(px(64.))
                                    .h(px(30.))
                                    .aria_label(zoom_value),
                            )
                            .child(
                                Button::new("settings-zoom-increment")
                                    .label("+")
                                    .accessibility_label(zoom_increase)
                                    .compact()
                                    .on_click(settings_click(&panel, move |this, cx| {
                                        this.set_font_scale(font_scale + 0.1, cx);
                                    })),
                            ),
                    ),
                ),
            )
            .child(
                div()
                    .id("settings-window-opacity")
                    .test_support()
                    .w_full()
                    .child(
                        self.setting_row(
                            ui,
                            opacity_label,
                            Some(opacity_desc.clone()),
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .id("settings-window-opacity-slider")
                                        .test_support()
                                        .when_else(
                                            self.narrow,
                                            |this| this.w_full(),
                                            |this| this.w(px(180.)),
                                        )
                                        .child(
                                            Slider::new(&self.opacity_slider)
                                                // There is nothing to slide
                                                // without a frosted backdrop.
                                                .disabled(!opacity_supported)
                                                .accessibility_label(opacity_value),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("settings-window-opacity-value")
                                        .test_support()
                                        .text_color(ui.foreground)
                                        .child(opacity_percent),
                                ),
                        ),
                    )
                    .when(!opacity_supported, |this| {
                        this.child(
                            div()
                                .id("settings-window-opacity-unsupported")
                                .test_support()
                                .text_xs()
                                .text_color(ui.muted_foreground)
                                .child(opacity_unsupported),
                        )
                    }),
            )
            .child(
                div().id("settings-mode").test_support().w_full().child(
                    self.setting_row(
                        ui,
                        mode,
                        Some(mode_desc.clone()),
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Button::new("settings-mode-wiiu")
                                    .label(wiiu)
                                    .selected(current_mode == Platform::WiiU)
                                    .tooltip(mode_desc.clone())
                                    .on_click(settings_click(&panel, move |this, cx| {
                                        this.draft.current_mode = Platform::WiiU;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("settings-mode-switch")
                                    .label(switch)
                                    .selected(current_mode == Platform::Switch)
                                    .tooltip(mode_desc.clone())
                                    .on_click(settings_click(&panel, move |this, cx| {
                                        this.draft.current_mode = Platform::Switch;
                                        cx.notify();
                                    })),
                            ),
                    ),
                ),
            )
            .child(
                div()
                    .id("settings-storage")
                    .test_support()
                    .w_full()
                    .child(self.setting_row(
                        ui,
                        storage.clone(),
                        Some(storage_desc.clone()),
                        self.render_path_control(
                            PickerTarget::Storage,
                            "settings-storage-input",
                            "settings-storage-picker",
                            storage.clone(),
                            storage.clone(),
                            browse.clone(),
                            storage_desc.clone(),
                            true,
                            false,
                            None,
                            &panel,
                            ui.muted_foreground,
                        ),
                    )),
            )
            .child(
                div()
                    .id("settings-system-7z")
                    .test_support()
                    .w_full()
                    .child(
                        self.setting_row(
                            ui,
                            system_7z.clone(),
                            Some(system_7z_desc.clone()),
                            Switch::new("settings-system-7z-toggle")
                                .checked(self.draft.system_7z)
                                .tooltip(system_7z_desc)
                                .accessibility_label(system_7z)
                                .on_change(settings_change(&panel, |this, checked, cx| {
                                    this.draft.system_7z = checked;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
            .child(
                div().id("settings-update").test_support().w_full().child(
                    self.setting_row(
                        ui,
                        update,
                        Some(update_desc),
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .children(update_options.into_iter().map(|(id, label, preference)| {
                                Button::new(id)
                                    .label(label)
                                    .selected(self.draft.check_updates == preference)
                                    .on_click(settings_click(&panel, move |this, cx| {
                                        this.draft.check_updates = preference.clone();
                                        cx.notify();
                                    }))
                            })),
                    ),
                ),
            )
            .child(
                div()
                    .id("settings-show-changelog")
                    .test_support()
                    .w_full()
                    .child(
                        self.setting_row(
                            ui,
                            changelog.clone(),
                            Some(changelog_desc.clone()),
                            Switch::new("settings-show-changelog-toggle")
                                .checked(self.draft.show_changelog)
                                .tooltip(changelog_desc)
                                .accessibility_label(changelog)
                                .on_change(settings_change(&panel, |this, checked, cx| {
                                    this.draft.show_changelog = checked;
                                    cx.notify();
                                })),
                        ),
                    ),
            )
    }

    #[allow(clippy::large_unopt_stack_frames)]
    fn render_platform(
        &self,
        platform: Platform,
        config: PlatformDraft,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ui = Theme::global(cx);
        let localizer = self.localizer.read(cx);
        let platform_index = match platform {
            Platform::WiiU => 0usize,
            Platform::Switch => 1usize,
        };
        let base_label = localizer.get(match platform {
            Platform::WiiU => "Settings_Platform_Dump_WiiU_Base",
            Platform::Switch => "Settings_Platform_Dump_NX_Base",
        });
        let update_label = localizer.get("Settings_Platform_Dump_Update");
        let wua_label = localizer.get("Settings_Platform_Dump_WUA");
        let dlc_label = localizer.get("Settings_Platform_Dump_DLC");
        let keys_label = localizer.get("Settings_Platform_Dump_Keys");
        let problems = dump_problems(
            &config,
            platform,
            &base_label,
            &update_label,
            &dlc_label,
            &wua_label,
            &keys_label,
        );
        let (status_label, status_color, status_id): (SharedString, Hsla, ElementId) =
            if problems.is_empty() {
                (
                    localizer.get("Settings_Dump_Status_OK"),
                    ui.success,
                    ("settings-dump-status-ok", platform_index).into(),
                )
            } else {
                (
                    format_message(localizer.get("Settings_Dump_Status_Missing"), &[(
                        "items",
                        problems.join(", "),
                    )])
                    .into(),
                    ui.warning,
                    ("settings-dump-status-missing", platform_index).into(),
                )
            };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .id(("settings-dump-status", platform_index))
                    .test_support()
                    .w_full()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id(status_id)
                            .test_support()
                            .child(design::pill(status_label, status_color)),
                    ),
            )
            .child(self.render_platform_section(platform, config, cx))
    }

    #[allow(clippy::large_unopt_stack_frames)]
    fn render_platform_section(
        &self,
        platform: Platform,
        config: PlatformDraft,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ui = Theme::global(cx);
        let localizer = self.localizer.read(cx);
        let section = localizer.get(match platform {
            Platform::WiiU => "Settings_Config_WiiU",
            Platform::Switch => "Settings_Config_NX",
        });
        let import_cemu = localizer.get("Settings_Config_WiiU_ImportCemu");
        let language = localizer.get("Settings_Platform_Language");
        let language_desc = localizer.get("Settings_Platform_Language_Desc");
        let dump_type = localizer.get("Settings_Platform_Dump_Type");
        let dump_type_desc = localizer.get("Settings_Platform_Dump_Type_Desc");
        let unpacked = localizer.get("Settings_Platform_Dump_Type_Unpacked");
        let wua = localizer.get("Settings_Platform_Dump_Type_WUA");
        let packages = localizer.get("Settings_Platform_Dump_Type_Packages");
        let package_base_label = localizer.get("Settings_Platform_Dump_Packages_Base");
        let package_update_label = localizer.get("Settings_Platform_Dump_Packages_Update");
        let package_dlc_label = localizer.get("Settings_Platform_Dump_Packages_DLC");
        let package_base_desc = localizer.get("Settings_Platform_Dump_Packages_Base_Desc");
        let package_update_desc = localizer.get("Settings_Platform_Dump_Packages_Update_Desc");
        let package_dlc_desc = localizer.get("Settings_Platform_Dump_Packages_DLC_Desc");
        let keys_label = localizer.get("Settings_Platform_Dump_Keys");
        let keys_desc = localizer.get("Settings_Platform_Dump_Keys_Desc");
        let base = localizer.get(match platform {
            Platform::WiiU => "Settings_Platform_Dump_WiiU_Base",
            Platform::Switch => "Settings_Platform_Dump_NX_Base",
        });
        let base_desc = localizer.get(match platform {
            Platform::WiiU => "Settings_Platform_Dump_WiiU_Base_Desc",
            Platform::Switch => "Settings_Platform_Dump_NX_Base_Desc",
        });
        let update = localizer.get("Settings_Platform_Dump_Update");
        let update_desc = localizer.get("Settings_Platform_Dump_Update_Desc");
        let dlc = localizer.get("Settings_Platform_Dump_DLC");
        let dlc_desc = localizer.get(match platform {
            Platform::WiiU => "Settings_Platform_Dump_DLC_WiiU_Desc",
            Platform::Switch => "Settings_Platform_Dump_DLC_NX_Desc",
        });
        let wua_path = localizer.get("Settings_Platform_Dump_WUA");
        let wua_desc = localizer.get("Settings_Platform_Dump_WUA_Desc");
        let browse = localizer.get("Settings_Browse");
        let deployment = localizer.get("Settings_Platform_Deploy");
        let method = localizer.get("Settings_Platform_Deploy_Method");
        let method_desc = localizer.get("Settings_Platform_Deploy_Method_Desc");
        let layout = localizer.get("Settings_Platform_Deploy_Layout");
        let layout_desc = localizer.get(match platform {
            Platform::WiiU => "Settings_Platform_Deploy_Layout_WiiU_Desc",
            Platform::Switch => "Settings_Platform_Deploy_Layout_NX_Desc",
        });
        let without_name = localizer.get(match platform {
            Platform::WiiU => "Settings_Platform_Deploy_Layout_WiiU_WithoutName",
            Platform::Switch => "Settings_Platform_Deploy_Layout_NX_WithoutName",
        });
        let with_name = localizer.get(match platform {
            Platform::WiiU => "Settings_Platform_Deploy_Layout_WiiU_WithName",
            Platform::Switch => "Settings_Platform_Deploy_Layout_NX_WithName",
        });
        let auto = localizer.get("Settings_Platform_Deploy_Auto");
        let auto_desc = localizer.get("Settings_Platform_Deploy_Auto_Desc");
        let rules = localizer.get("Settings_Platform_Deploy_Rules");
        let rules_desc = localizer.get("Settings_Platform_Deploy_Rules_Desc");
        let output = localizer.get("Settings_Platform_Deploy_Output");
        let output_desc = localizer.get("Settings_Platform_Deploy_Output_Desc");
        let emulator = localizer.get("Settings_Platform_Deploy_Emu");
        let emulator_desc = localizer.get("Settings_Platform_Deploy_Emu_Desc");

        let panel = cx.entity();
        let section_id = match platform {
            Platform::WiiU => "settings-wiiu",
            Platform::Switch => "settings-nx",
        };
        let platform_index = match platform {
            Platform::WiiU => 0usize,
            Platform::Switch => 1usize,
        };

        let card = if self.narrow {
            design::section_compact(ui, section, cx)
        } else {
            design::section(ui, section, cx)
        };
        card.id(section_id)
            .test_support()
            .when(platform == Platform::WiiU, |this| {
                this.child(
                    div().w_full().flex().gap_2().child(
                        Button::new("settings-import-cemu")
                            .label(import_cemu)
                            .on_click(settings_click(&panel, move |this, cx| {
                                this.import_cemu(cx);
                            })),
                    ),
                )
            })
            .child(
                div()
                    .id(("settings-game-language", platform_index))
                    .test_support()
                    .w_full()
                    .child(self.setting_row(
                        ui,
                        language,
                        Some(language_desc.clone()),
                        div().flex().flex_wrap().gap_1().children(
                            Language::iter().enumerate().map(|(index, lang)| {
                                let panel = panel.clone();
                                Button::new(("settings-game-language-option", index))
                                    .label(lang.to_str())
                                    .compact()
                                    .selected(*lang == config.language)
                                    .tooltip(language_desc.clone())
                                    .on_click(settings_click(&panel, move |this, cx| {
                                        this.draft.platform_draft_mut(platform).language = *lang;
                                        cx.notify();
                                    }))
                            }),
                        ),
                    )),
            )
            .child(
                div()
                    .id(("settings-dump", platform_index))
                    .test_support()
                    .w_full()
                    .child(
                        self.setting_row(
                            ui,
                            dump_type,
                            Some(dump_type_desc.clone()),
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .child(
                                    Button::new(("settings-dump-unpacked", platform_index))
                                        .label(unpacked)
                                        .selected(matches!(config.dump, DumpDraft::Unpacked { .. }))
                                        .tooltip(dump_type_desc.clone())
                                        .on_click(settings_click(&panel, move |this, cx| {
                                            this.set_dump_type(platform, DumpType::Unpacked, cx);
                                        })),
                                )
                                .child(
                                    Button::new(("settings-dump-wua", platform_index))
                                        .label(wua)
                                        .selected(matches!(config.dump, DumpDraft::ZArchive { .. }))
                                        .tooltip(dump_type_desc.clone())
                                        .on_click(settings_click(&panel, move |this, cx| {
                                            this.set_dump_type(platform, DumpType::ZArchive, cx);
                                        })),
                                )
                                .when(platform == Platform::Switch, |this| {
                                    this.child(
                                        Button::new(("settings-dump-packages", platform_index))
                                            .label(packages)
                                            .selected(matches!(
                                                config.dump,
                                                DumpDraft::Packages { .. }
                                            ))
                                            .tooltip(dump_type_desc.clone())
                                            .on_click(settings_click(&panel, move |this, cx| {
                                                this.set_dump_type(
                                                    platform,
                                                    DumpType::Packages,
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        ),
                    ),
            )
            .when(matches!(config.dump, DumpDraft::Unpacked { .. }), |this| {
                this.child(
                    div()
                        .id(("settings-dump-base", platform_index))
                        .test_support()
                        .w_full()
                        .child(self.setting_row(
                            ui,
                            base.clone(),
                            Some(base_desc.clone()),
                            self.render_path_control(
                                PickerTarget::DumpContent(platform),
                                ("settings-dump-base-input", platform_index),
                                ("settings-dump-base-picker", platform_index),
                                base.clone(),
                                base.clone(),
                                browse.clone(),
                                base_desc.clone(),
                                true,
                                false,
                                dump_warning(
                                    dump_content_path(&config),
                                    ("settings-dump-base-warning", platform_index),
                                    localizer,
                                    ui.warning,
                                ),
                                &panel,
                                ui.muted_foreground,
                            ),
                        )),
                )
                .when(
                    platform == Platform::WiiU && matches!(config.dump, DumpDraft::Unpacked { .. }),
                    |this| {
                        this.child(
                            div()
                                .id("settings-dump-update")
                                .test_support()
                                .w_full()
                                .child(self.setting_row(
                                    ui,
                                    update.clone(),
                                    Some(update_desc.clone()),
                                    self.render_path_control(
                                        PickerTarget::DumpUpdate(platform),
                                        ("settings-dump-update-input", platform_index),
                                        "settings-dump-update-picker",
                                        update.clone(),
                                        update.clone(),
                                        browse.clone(),
                                        update_desc.clone(),
                                        true,
                                        false,
                                        dump_warning(
                                            dump_update_path(&config),
                                            "settings-dump-update-warning",
                                            localizer,
                                            ui.warning,
                                        ),
                                        &panel,
                                        ui.muted_foreground,
                                    ),
                                )),
                        )
                    },
                )
                .child(
                    div()
                        .id(("settings-dump-dlc", platform_index))
                        .test_support()
                        .w_full()
                        .child(self.setting_row(
                            ui,
                            dlc.clone(),
                            Some(dlc_desc.clone()),
                            self.render_path_control(
                                PickerTarget::DumpDlc(platform),
                                ("settings-dump-dlc-input", platform_index),
                                ("settings-dump-dlc-picker", platform_index),
                                dlc.clone(),
                                dlc.clone(),
                                browse.clone(),
                                dlc_desc.clone(),
                                true,
                                false,
                                // The DLC folder is optional; only warn when it
                                // is set but missing.
                                optional_path_warning(
                                    dump_dlc_path(&config),
                                    ("settings-dump-dlc-warning", platform_index),
                                    localizer,
                                    ui.warning,
                                ),
                                &panel,
                                ui.muted_foreground,
                            ),
                        )),
                )
            })
            .when(matches!(config.dump, DumpDraft::ZArchive { .. }), |this| {
                this.child(
                    div()
                        .id(("settings-dump-wua-path", platform_index))
                        .test_support()
                        .w_full()
                        .child(self.setting_row(
                            ui,
                            wua_path.clone(),
                            Some(wua_desc.clone()),
                            self.render_path_control(
                                PickerTarget::DumpWua(platform),
                                ("settings-dump-wua-input", platform_index),
                                ("settings-dump-wua-picker", platform_index),
                                wua_path.clone(),
                                wua_path.clone(),
                                browse.clone(),
                                wua_desc.clone(),
                                false,
                                false,
                                dump_warning(
                                    dump_wua_path(&config),
                                    ("settings-dump-wua-warning", platform_index),
                                    localizer,
                                    ui.warning,
                                ),
                                &panel,
                                ui.muted_foreground,
                            ),
                        )),
                )
            })
            .when(matches!(config.dump, DumpDraft::Packages { .. }), |this| {
                let (package_updates, package_dlcs, package_keys) = match &config.dump {
                    DumpDraft::Packages {
                        updates, dlc, keys, ..
                    } => (updates.clone(), dlc.clone(), keys.clone()),
                    _ => (Vec::new(), Vec::new(), PathBuf::new()),
                };
                this.child(
                    div()
                        .id(("settings-dump-package-base", platform_index))
                        .test_support()
                        .w_full()
                        .child(self.setting_row(
                            ui,
                            package_base_label.clone(),
                            Some(package_base_desc.clone()),
                            self.render_path_control(
                                PickerTarget::DumpContent(platform),
                                ("settings-dump-package-base-input", platform_index),
                                ("settings-dump-package-base-picker", platform_index),
                                package_base_label.clone(),
                                package_base_label.clone(),
                                browse.clone(),
                                package_base_desc.clone(),
                                false,
                                false,
                                dump_warning(
                                    dump_content_path(&config),
                                    ("settings-dump-package-base-warning", platform_index),
                                    localizer,
                                    ui.warning,
                                ),
                                &panel,
                                ui.muted_foreground,
                            ),
                        )),
                )
                .child(
                    div()
                        .id(("settings-dump-package-updates", platform_index))
                        .test_support()
                        .w_full()
                        .child(self.setting_row(
                            ui,
                            package_update_label.clone(),
                            Some(package_update_desc.clone()),
                            self.render_path_control(
                                PickerTarget::DumpUpdates(platform),
                                ("settings-dump-package-updates-input", platform_index),
                                ("settings-dump-package-updates-picker", platform_index),
                                package_update_label.clone(),
                                package_update_label.clone(),
                                browse.clone(),
                                package_update_desc.clone(),
                                false,
                                false,
                                package_list_warning(
                                    &package_updates,
                                    ("settings-dump-package-updates-warning", platform_index),
                                    localizer,
                                    ui.warning,
                                ),
                                &panel,
                                ui.muted_foreground,
                            ),
                        )),
                )
                .child(
                    div()
                        .id(("settings-dump-package-dlc", platform_index))
                        .test_support()
                        .w_full()
                        .child(self.setting_row(
                            ui,
                            package_dlc_label.clone(),
                            Some(package_dlc_desc.clone()),
                            self.render_path_control(
                                PickerTarget::DumpDlcs(platform),
                                ("settings-dump-package-dlc-input", platform_index),
                                ("settings-dump-package-dlc-picker", platform_index),
                                package_dlc_label.clone(),
                                package_dlc_label.clone(),
                                browse.clone(),
                                package_dlc_desc.clone(),
                                false,
                                false,
                                package_list_warning(
                                    &package_dlcs,
                                    ("settings-dump-package-dlc-warning", platform_index),
                                    localizer,
                                    ui.warning,
                                ),
                                &panel,
                                ui.muted_foreground,
                            ),
                        )),
                )
                .child(
                    div()
                        .id(("settings-dump-package-keys", platform_index))
                        .test_support()
                        .w_full()
                        .child(self.setting_row(
                            ui,
                            keys_label.clone(),
                            Some(keys_desc.clone()),
                            self.render_path_control(
                                PickerTarget::DumpKeys(platform),
                                ("settings-dump-package-keys-input", platform_index),
                                ("settings-dump-package-keys-picker", platform_index),
                                keys_label.clone(),
                                keys_label.clone(),
                                browse.clone(),
                                keys_desc.clone(),
                                false,
                                false,
                                dump_warning(
                                    Some(&package_keys),
                                    ("settings-dump-package-keys-warning", platform_index),
                                    localizer,
                                    ui.warning,
                                ),
                                &panel,
                                ui.muted_foreground,
                            ),
                        )),
                )
            })
            .child(
                div()
                    .id(("settings-deploy", platform_index))
                    .test_support()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(design::section_header(ui, deployment))
                    .child(
                        div()
                            .id(("settings-deploy-method", platform_index))
                            .test_support()
                            .w_full()
                            .child(
                                self.setting_row(
                                    ui,
                                    method,
                                    Some(method_desc.clone()),
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .child(
                                            Button::new((
                                                "settings-deploy-method-copy",
                                                platform_index,
                                            ))
                                            .label(
                                                localizer
                                                    .get("Settings_Platform_Deploy_Method_Copy"),
                                            )
                                            .selected(
                                                config.deploy_config.method == DeployMethod::Copy,
                                            )
                                            .tooltip(method_desc.clone())
                                            .on_click(settings_click(&panel, move |this, cx| {
                                                this.draft
                                                    .platform_draft_mut(platform)
                                                    .deploy_config
                                                    .method = DeployMethod::Copy;
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            Button::new((
                                                "settings-deploy-method-hardlink",
                                                platform_index,
                                            ))
                                            .label(
                                                localizer.get(
                                                    "Settings_Platform_Deploy_Method_HardLink",
                                                ),
                                            )
                                            .selected(
                                                config.deploy_config.method
                                                    == DeployMethod::HardLink,
                                            )
                                            .tooltip(method_desc.clone())
                                            .on_click(settings_click(&panel, move |this, cx| {
                                                this.draft
                                                    .platform_draft_mut(platform)
                                                    .deploy_config
                                                    .method = DeployMethod::HardLink;
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            Button::new((
                                                "settings-deploy-method-symlink",
                                                platform_index,
                                            ))
                                            .label(
                                                localizer
                                                    .get("Settings_Platform_Deploy_Method_Symlink"),
                                            )
                                            .selected(
                                                config.deploy_config.method
                                                    == DeployMethod::Symlink,
                                            )
                                            .tooltip(method_desc.clone())
                                            .on_click(settings_click(&panel, move |this, cx| {
                                                this.draft
                                                    .platform_draft_mut(platform)
                                                    .deploy_config
                                                    .method = DeployMethod::Symlink;
                                                cx.notify();
                                            })),
                                        ),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .id(("settings-deploy-layout", platform_index))
                            .test_support()
                            .w_full()
                            .child(
                                self.setting_row(
                                    ui,
                                    layout,
                                    Some(layout_desc.clone()),
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap_1()
                                        .child(
                                            Button::new((
                                                "settings-deploy-layout-without",
                                                platform_index,
                                            ))
                                            .label(without_name)
                                            .selected(
                                                config.deploy_config.layout
                                                    == DeployLayout::WithoutName,
                                            )
                                            .tooltip(layout_desc.clone())
                                            .on_click(settings_click(&panel, move |this, cx| {
                                                this.draft
                                                    .platform_draft_mut(platform)
                                                    .deploy_config
                                                    .layout = DeployLayout::WithoutName;
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            Button::new((
                                                "settings-deploy-layout-with",
                                                platform_index,
                                            ))
                                            .label(with_name)
                                            .selected(
                                                config.deploy_config.layout
                                                    == DeployLayout::WithName,
                                            )
                                            .tooltip(layout_desc.clone())
                                            .on_click(settings_click(&panel, move |this, cx| {
                                                this.draft
                                                    .platform_draft_mut(platform)
                                                    .deploy_config
                                                    .layout = DeployLayout::WithName;
                                                cx.notify();
                                            })),
                                        ),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .id(("settings-deploy-auto", platform_index))
                            .test_support()
                            .w_full()
                            .child(
                                self.setting_row(
                                    ui,
                                    auto.clone(),
                                    Some(auto_desc.clone()),
                                    Switch::new(("settings-deploy-auto-toggle", platform_index))
                                        .checked(config.deploy_config.auto)
                                        .tooltip(auto_desc.clone())
                                        .accessibility_label(auto.clone())
                                        .on_change(settings_change(&panel, {
                                            move |this, checked, cx| {
                                                let config =
                                                    this.draft.platform_draft_mut(platform);
                                                config.deploy_config.auto = checked;
                                                cx.notify();
                                            }
                                        })),
                                ),
                            ),
                    )
                    .when(platform == Platform::WiiU, |this| {
                        this.child(
                            div()
                                .id("settings-deploy-rules")
                                .test_support()
                                .w_full()
                                .child(
                                    self.setting_row(
                                        ui,
                                        rules.clone(),
                                        Some(rules_desc.clone()),
                                        Switch::new("settings-deploy-rules-toggle")
                                            .checked(config.deploy_config.cemu_rules)
                                            .tooltip(rules_desc.clone())
                                            .accessibility_label(rules.clone())
                                            .on_change(settings_change(
                                                &panel,
                                                move |this, checked, cx| {
                                                    let config =
                                                        this.draft.platform_draft_mut(platform);
                                                    config.deploy_config.cemu_rules = checked;
                                                    cx.notify();
                                                },
                                            )),
                                    ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id(("settings-deploy-output", platform_index))
                            .test_support()
                            .w_full()
                            .child(self.setting_row(
                                ui,
                                output.clone(),
                                Some(output_desc.clone()),
                                self.render_path_control(
                                    PickerTarget::DeployOutput(platform),
                                    ("settings-deploy-output-input", platform_index),
                                    ("settings-deploy-output-picker", platform_index),
                                    output.clone(),
                                    output.clone(),
                                    browse.clone(),
                                    output_desc.clone(),
                                    true,
                                    false,
                                    None,
                                    &panel,
                                    ui.muted_foreground,
                                ),
                            )),
                    )
                    .child(
                        div()
                            .id(("settings-deploy-emulator", platform_index))
                            .test_support()
                            .w_full()
                            .child(self.setting_row(
                                ui,
                                emulator.clone(),
                                Some(emulator_desc.clone()),
                                self.render_path_control(
                                    PickerTarget::Emulator(platform),
                                    ("settings-deploy-emulator-input", platform_index),
                                    ("settings-deploy-emulator-picker", platform_index),
                                    emulator.clone(),
                                    emulator.clone(),
                                    browse.clone(),
                                    emulator_desc.clone(),
                                    false,
                                    false,
                                    None,
                                    &panel,
                                    ui.muted_foreground,
                                ),
                            )),
                    ),
            )
    }

    fn set_dump_type(&mut self, platform: Platform, kind: DumpType, cx: &mut Context<Self>) {
        let config = self.draft.platform_draft_mut(platform);
        config.dump = match kind {
            DumpType::ZArchive => {
                DumpDraft::ZArchive {
                    content_dir: Default::default(),
                    update_dir:  Default::default(),
                    aoc_dir:     None,
                    host_path:   Default::default(),
                }
            }
            DumpType::Unpacked => {
                DumpDraft::Unpacked {
                    host_path:   Default::default(),
                    content_dir: None,
                    update_dir:  None,
                    aoc_dir:     None,
                }
            }
            DumpType::Packages => {
                DumpDraft::Packages {
                    base:    Default::default(),
                    updates: Default::default(),
                    dlc:     Default::default(),
                    keys:    Default::default(),
                }
            }
        };
        cx.notify();
    }
}

impl EventEmitter<SettingsUiEvent> for SettingsUi {}

impl Render for SettingsUi {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_path_inputs(window, cx);
        // A narrow window cannot hold a label column beside its controls, so
        // the rows stack and the navigation becomes a strip of tabs.
        self.narrow = window.viewport_size().width < px(NARROW_WIDTH);
        // Keep the stepper's text in step with the value when the change came
        // from the −/+ buttons; leave it alone while the user is typing.
        let input_focused = self
            .scale_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        if !input_focused {
            let scale_text = format!("{:.1}", self.font_scale);
            if self.scale_input.read(cx).value() != scale_text {
                self.scale_input.update(cx, |input, cx| {
                    input.set_value(scale_text, window, cx);
                });
            }
        }
        let saved = self.session.core().settings().clone();
        let changed = self.draft.differs_from(&saved);
        let busy = self.view.read(cx).is_busy();
        let disabled = busy || window.has_active_dialog(cx);
        let ui = Theme::global(cx).clone();
        let danger = ui.danger;
        let localizer = self.localizer.read(cx);
        let save = localizer.get("Generic_Save");
        let reset = localizer.get("Generic_Reset");
        let unsaved = localizer.get("Settings_Unsaved");
        let wiiu = self.draft.platform_draft_mut(Platform::WiiU).clone();
        let switch = self.draft.platform_draft_mut(Platform::Switch).clone();
        let panel = cx.entity();
        let page_content: AnyElement = match self.page {
            SettingsPage::General => self.render_general(cx).into_any_element(),
            SettingsPage::WiiU => {
                self.render_platform(Platform::WiiU, wiiu, cx)
                    .into_any_element()
            }
            SettingsPage::Switch => {
                self.render_platform(Platform::Switch, switch, cx)
                    .into_any_element()
            }
        };

        div()
            .id("settings-panel")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .id("settings-body")
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    // A narrow window puts the navigation above the page.
                    .when(self.narrow, |this| this.flex_col())
                    .child(self.render_nav(cx))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .child(design::scroll_area(
                                "settings-content",
                                design::content(self.narrow).child(page_content),
                                window,
                                cx,
                            )),
                    ),
            )
            .child(
                div()
                    .id("settings-actions")
                    .test_support()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .bg(ui.secondary)
                    .border_t_1()
                    .border_color(ui.border)
                    .when_else(self.narrow, |this| this.px_3(), |this| this.px_5())
                    .py_3()
                    .child(div().flex_1())
                    .when(changed, |this| {
                        this.child(
                            div()
                                .id("settings-unsaved")
                                .test_support()
                                .child(design::pill(unsaved, danger)),
                        )
                    })
                    .child(
                        Button::new("settings-reset")
                            .label(reset)
                            .disabled(disabled || !changed)
                            .on_click(settings_click(&panel, move |this, cx| {
                                this.reset(cx);
                            })),
                    )
                    .child(
                        Button::new("settings-save")
                            .label(save)
                            .primary()
                            .disabled(disabled || !changed)
                            .on_click(settings_click(&panel, move |this, cx| {
                                this.save(cx);
                            })),
                    ),
            )
    }
}

fn settings_change<F>(
    panel: &Entity<SettingsUi>,
    action: F,
) -> impl Fn(&bool, &mut Window, &mut gpui_kit::App) + 'static
where
    F: Fn(&mut SettingsUi, bool, &mut Context<SettingsUi>) + 'static,
{
    let panel = panel.clone();
    move |checked, window, cx| {
        if window.has_active_dialog(cx) {
            return;
        }
        panel.update(cx, |settings, cx| action(settings, *checked, cx))
    }
}

fn settings_click<F>(
    panel: &Entity<SettingsUi>,
    action: F,
) -> impl Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static
where
    F: Fn(&mut SettingsUi, &mut Context<SettingsUi>) + 'static,
{
    let panel = panel.clone();
    move |_, window, cx| {
        if window.has_active_dialog(cx) {
            return;
        }
        panel.update(cx, |settings, cx| action(settings, cx))
    }
}

struct PathWarning {
    id:    ElementId,
    text:  SharedString,
    color: Hsla,
}

fn path_ok(path: Option<&Path>) -> bool {
    path.is_some_and(|path| !path.as_os_str().is_empty() && path.exists())
}

/// The warning for a dump path row: required when empty or missing on disk.
fn dump_path_warning(path: Option<&Path>, localizer: &Localizer) -> Option<SharedString> {
    match path {
        None => Some(localizer.get("Settings_Path_Required")),
        Some(path) if path.as_os_str().is_empty() => Some(localizer.get("Settings_Path_Required")),
        Some(path) if !path.exists() => Some(localizer.get("Settings_Path_NotFound")),
        _ => None,
    }
}

fn dump_warning(
    path: Option<&Path>,
    id: impl Into<ElementId>,
    localizer: &Localizer,
    color: Hsla,
) -> Option<PathWarning> {
    dump_path_warning(path, localizer).map(|text| {
        PathWarning {
            id: id.into(),
            text,
            color,
        }
    })
}

/// The warning for an optional path row: only when it is set but missing.
fn optional_path_warning(
    path: Option<&Path>,
    id: impl Into<ElementId>,
    localizer: &Localizer,
    color: Hsla,
) -> Option<PathWarning> {
    match path {
        Some(path) if !path.as_os_str().is_empty() && !path.exists() => {
            Some(PathWarning {
                id: id.into(),
                text: localizer.get("Settings_Path_NotFound"),
                color,
            })
        }
        _ => None,
    }
}

fn dump_content_path(config: &PlatformDraft) -> Option<&Path> {
    match &config.dump {
        DumpDraft::Unpacked { content_dir, .. } => content_dir.as_deref(),
        DumpDraft::ZArchive { content_dir, .. } => Some(content_dir),
        DumpDraft::Packages { base, .. } => Some(base),
    }
}

fn dump_update_path(config: &PlatformDraft) -> Option<&Path> {
    match &config.dump {
        DumpDraft::Unpacked { update_dir, .. } => update_dir.as_deref(),
        DumpDraft::ZArchive { update_dir, .. } => Some(update_dir),
        DumpDraft::Packages { .. } => None,
    }
}

fn dump_dlc_path(config: &PlatformDraft) -> Option<&Path> {
    match &config.dump {
        DumpDraft::Unpacked { aoc_dir, .. } => aoc_dir.as_deref(),
        DumpDraft::ZArchive { aoc_dir, .. } => aoc_dir.as_deref(),
        DumpDraft::Packages { .. } => None,
    }
}

fn dump_wua_path(config: &PlatformDraft) -> Option<&Path> {
    match &config.dump {
        DumpDraft::Unpacked { .. } => None,
        DumpDraft::ZArchive { host_path, .. } => Some(host_path),
        DumpDraft::Packages { .. } => None,
    }
}

fn package_list_warning(
    paths: &[PathBuf],
    id: impl Into<ElementId>,
    localizer: &Localizer,
    color: Hsla,
) -> Option<PathWarning> {
    paths
        .iter()
        .any(|path| path.as_os_str().is_empty() || !path.exists())
        .then(|| {
            PathWarning {
                id: id.into(),
                text: localizer.get("Settings_Path_NotFound"),
                color,
            }
        })
}

fn dump_problems(
    config: &PlatformDraft,
    platform: Platform,
    base: &SharedString,
    update: &SharedString,
    dlc_label: &SharedString,
    wua: &SharedString,
    keys: &SharedString,
) -> Vec<SharedString> {
    let mut missing = Vec::new();
    match &config.dump {
        DumpDraft::Unpacked {
            content_dir,
            update_dir,
            ..
        } => {
            if !path_ok(content_dir.as_deref()) {
                missing.push(base.clone());
            }
            if platform == Platform::WiiU && !path_ok(update_dir.as_deref()) {
                missing.push(update.clone());
            }
        }
        DumpDraft::ZArchive { host_path, .. } => {
            if !path_ok(Some(host_path)) {
                missing.push(wua.clone());
            }
        }
        DumpDraft::Packages {
            base: package_base,
            updates,
            dlc,
            keys: package_keys,
        } => {
            if !path_ok(Some(package_base)) {
                missing.push(base.clone());
            }
            if !path_ok(Some(package_keys)) {
                missing.push(keys.clone());
            }
            if updates.iter().any(|path| !path.exists()) {
                missing.push(update.clone());
            }
            if dlc.iter().any(|path| !path.exists()) {
                missing.push(dlc_label.clone());
            }
        }
    }
    missing
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DumpType {
    Unpacked,
    ZArchive,
    Packages,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum PickerTarget {
    Storage,
    DumpContent(Platform),
    DumpUpdate(Platform),
    DumpUpdates(Platform),
    DumpDlc(Platform),
    DumpDlcs(Platform),
    DumpWua(Platform),
    DumpKeys(Platform),
    DeployOutput(Platform),
    Emulator(Platform),
}

impl PickerTarget {
    pub(crate) const ALL: [Self; 16] = [
        Self::Storage,
        Self::DumpContent(Platform::WiiU),
        Self::DumpUpdate(Platform::WiiU),
        Self::DumpDlc(Platform::WiiU),
        Self::DumpWua(Platform::WiiU),
        Self::DeployOutput(Platform::WiiU),
        Self::Emulator(Platform::WiiU),
        Self::DumpContent(Platform::Switch),
        Self::DumpUpdate(Platform::Switch),
        Self::DumpUpdates(Platform::Switch),
        Self::DumpDlc(Platform::Switch),
        Self::DumpDlcs(Platform::Switch),
        Self::DumpWua(Platform::Switch),
        Self::DumpKeys(Platform::Switch),
        Self::DeployOutput(Platform::Switch),
        Self::Emulator(Platform::Switch),
    ];
}

pub(crate) fn draft_from_settings(session: &Session) -> SettingsDraft {
    let settings = session.core().settings().clone();
    match SettingsDraft::try_from_settings(&settings) {
        Ok(draft) => draft,
        Err(error) => {
            log::error!("Failed to decode saved settings for editing: {error}");
            SettingsDraft {
                current_mode: settings.current_mode,
                system_7z: settings.system_7z,
                storage_dir: settings.storage_dir.clone(),
                check_updates: settings.check_updates.clone(),
                show_changelog: settings.show_changelog,
                wiiu: None,
                switch: None,
            }
        }
    }
}

fn split_package_paths(value: &str) -> Vec<PathBuf> {
    value
        .split(';')
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .collect()
}

fn join_package_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join("; ")
}

pub(crate) fn set_draft_path(draft: &mut SettingsDraft, target: PickerTarget, value: String) {
    let value = value.trim().to_string();
    match target {
        PickerTarget::Storage => draft.storage_dir = PathBuf::from(&value),
        PickerTarget::DumpContent(platform) => {
            let config = draft.platform_draft_mut(platform);
            match &mut config.dump {
                DumpDraft::Unpacked {
                    host_path,
                    content_dir,
                    ..
                } => {
                    *host_path = "/".into();
                    *content_dir = (!value.is_empty()).then(|| PathBuf::from(&value));
                }
                DumpDraft::ZArchive { content_dir, .. } => *content_dir = PathBuf::from(value),
                DumpDraft::Packages { base, .. } => *base = PathBuf::from(value),
            }
        }
        PickerTarget::DumpUpdate(platform) => {
            let config = draft.platform_draft_mut(platform);
            match &mut config.dump {
                DumpDraft::Unpacked {
                    host_path,
                    update_dir,
                    ..
                } => {
                    *host_path = "/".into();
                    *update_dir = (!value.is_empty()).then(|| PathBuf::from(&value));
                }
                DumpDraft::ZArchive { update_dir, .. } => *update_dir = PathBuf::from(value),
                DumpDraft::Packages { .. } => {}
            }
        }
        PickerTarget::DumpUpdates(platform) => {
            if let DumpDraft::Packages { updates, .. } =
                &mut draft.platform_draft_mut(platform).dump
            {
                *updates = split_package_paths(&value);
            }
        }
        PickerTarget::DumpDlc(platform) => {
            let config = draft.platform_draft_mut(platform);
            match &mut config.dump {
                DumpDraft::Unpacked {
                    host_path, aoc_dir, ..
                } => {
                    *host_path = "/".into();
                    *aoc_dir = (!value.is_empty()).then(|| PathBuf::from(&value));
                }
                DumpDraft::ZArchive { aoc_dir, .. } => {
                    *aoc_dir = (!value.is_empty()).then(|| PathBuf::from(value));
                }
                DumpDraft::Packages { .. } => {}
            }
        }
        PickerTarget::DumpDlcs(platform) => {
            if let DumpDraft::Packages { dlc, .. } = &mut draft.platform_draft_mut(platform).dump {
                *dlc = split_package_paths(&value);
            }
        }
        PickerTarget::DumpWua(platform) => {
            let config = draft.platform_draft_mut(platform);
            match &mut config.dump {
                DumpDraft::Unpacked { .. } => {}
                DumpDraft::ZArchive { host_path, .. } => *host_path = PathBuf::from(value),
                DumpDraft::Packages { .. } => {}
            }
        }
        PickerTarget::DumpKeys(platform) => {
            if let DumpDraft::Packages { keys, .. } = &mut draft.platform_draft_mut(platform).dump {
                *keys = PathBuf::from(value);
            }
        }
        PickerTarget::DeployOutput(platform) => {
            draft.platform_draft_mut(platform).deploy_config.output = PathBuf::from(value);
        }
        PickerTarget::Emulator(platform) => {
            draft.platform_draft_mut(platform).deploy_config.executable =
                (!value.is_empty()).then_some(value);
        }
    }
}

pub(crate) fn path_text(draft: &SettingsDraft, target: PickerTarget) -> String {
    match target {
        PickerTarget::Storage => draft.storage_dir.display().to_string(),
        PickerTarget::DumpContent(platform) => {
            let Some(config) = platform_draft_ref(draft, platform) else {
                return String::new();
            };
            match &config.dump {
                DumpDraft::Unpacked { content_dir, .. } => {
                    optional_path_text(content_dir.as_deref())
                }
                DumpDraft::ZArchive { content_dir, .. } => content_dir.display().to_string(),
                DumpDraft::Packages { base, .. } => base.display().to_string(),
            }
        }
        PickerTarget::DumpUpdate(platform) => {
            let Some(config) = platform_draft_ref(draft, platform) else {
                return String::new();
            };
            match &config.dump {
                DumpDraft::Unpacked { update_dir, .. } => optional_path_text(update_dir.as_deref()),
                DumpDraft::ZArchive { update_dir, .. } => update_dir.display().to_string(),
                DumpDraft::Packages { .. } => String::new(),
            }
        }
        PickerTarget::DumpUpdates(platform) => {
            let Some(config) = platform_draft_ref(draft, platform) else {
                return String::new();
            };
            match &config.dump {
                DumpDraft::Packages { updates, .. } => join_package_paths(updates),
                _ => String::new(),
            }
        }
        PickerTarget::DumpDlc(platform) => {
            let Some(config) = platform_draft_ref(draft, platform) else {
                return String::new();
            };
            match &config.dump {
                DumpDraft::Unpacked { aoc_dir, .. } => optional_path_text(aoc_dir.as_deref()),
                DumpDraft::ZArchive { aoc_dir, .. } => optional_path_text(aoc_dir.as_deref()),
                DumpDraft::Packages { .. } => String::new(),
            }
        }
        PickerTarget::DumpDlcs(platform) => {
            let Some(config) = platform_draft_ref(draft, platform) else {
                return String::new();
            };
            match &config.dump {
                DumpDraft::Packages { dlc, .. } => join_package_paths(dlc),
                _ => String::new(),
            }
        }
        PickerTarget::DumpWua(platform) => {
            let Some(config) = platform_draft_ref(draft, platform) else {
                return String::new();
            };
            match &config.dump {
                DumpDraft::Unpacked { .. } => String::new(),
                DumpDraft::ZArchive { host_path, .. } => host_path.display().to_string(),
                DumpDraft::Packages { .. } => String::new(),
            }
        }
        PickerTarget::DumpKeys(platform) => {
            let Some(config) = platform_draft_ref(draft, platform) else {
                return String::new();
            };
            match &config.dump {
                DumpDraft::Packages { keys, .. } => keys.display().to_string(),
                _ => String::new(),
            }
        }
        PickerTarget::DeployOutput(platform) => {
            platform_draft_ref(draft, platform)
                .map(|config| config.deploy_config.output.display().to_string())
                .unwrap_or_default()
        }
        PickerTarget::Emulator(platform) => {
            platform_draft_ref(draft, platform)
                .and_then(|config| config.deploy_config.executable.clone())
                .unwrap_or_default()
        }
    }
}

pub(crate) fn platform_draft_ref(
    draft: &SettingsDraft,
    platform: Platform,
) -> Option<&PlatformDraft> {
    match platform {
        Platform::WiiU => draft.wiiu.as_ref(),
        Platform::Switch => draft.switch.as_ref(),
    }
}

fn optional_path_text(path: Option<&Path>) -> String {
    path.map(|path| path.display().to_string())
        .unwrap_or_default()
}
