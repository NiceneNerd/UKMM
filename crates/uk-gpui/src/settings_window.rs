//! The standalone Settings window.
//!
//! Settings live in their own window — opened from the toolbar's gear button
//! or the Window menu — instead of competing with the workbench dock for
//! space. The window owns its own [`SettingsUi`] entity (input focus handles
//! are per-window), but shares the session view, localizer, language picker,
//! and state file with the main window, so a change in either is visible in
//! both.

use std::{path::PathBuf, sync::Arc};

use gpui_kit::{
    Bounds, Context, Entity, EventEmitter, IntoElement, Render, Subscription, Window, WindowBounds,
    WindowOptions, component::theme::Theme, div, point, prelude::*, px, size,
};
use uk_app::Session;

use crate::{
    backdrop,
    language::LanguagePicker,
    localization::Localizer,
    session::SessionView,
    settings::{FrontendSettings, SettingsUi, SettingsUiEvent},
    state::{self, UiState},
    theme,
};

/// The window's initial size.
const WIDTH: f32 = 980.;
const HEIGHT: f32 = 780.;

/// The smallest the window may be.
///
/// The panel reflows for a narrow window: the rows stack their control under
/// the label, and the navigation becomes a strip of tabs.
const MIN_WIDTH: f32 = 420.;
const MIN_HEIGHT: f32 = 480.;

/// The options for the Settings window.
pub fn window_options() -> WindowOptions {
    WindowOptions {
        // The same application id as the main window, so both windows group
        // under the one desktop entry.
        app_id: Some(crate::startup::APP_ID.to_string()),
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(120.), px(80.)),
            size(px(WIDTH), px(HEIGHT)),
        ))),
        window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
        // The same frosted backdrop the main window asks for.
        window_background: backdrop::appearance(),
        ..Default::default()
    }
}

/// The shared frontend handles a standalone Settings window needs.
pub struct SharedFrontend {
    /// The main window's session view.
    pub view: Entity<SessionView>,
    /// The shared localizer.
    pub localizer: Entity<Localizer>,
    /// The shared session.
    pub session: Arc<Session>,
    /// The shared interface-language picker.
    pub language: Entity<LanguagePicker>,
    /// The frontend-only settings the panel starts from.
    pub frontend: FrontendSettings,
    /// The file the persisted frontend state lives in.
    pub state_path: PathBuf,
}

/// Changes the Settings window made to the frontend's own settings.
#[derive(Debug, Clone, Copy)]
pub enum SettingsWindowEvent {
    /// The frontend-only settings changed.
    Frontend(FrontendSettings),
}

/// The root view of the standalone Settings window.
pub struct SettingsWindow {
    /// The settings form.
    settings: Entity<SettingsUi>,
    /// The localized strings shared with the main window.
    localizer: Entity<Localizer>,
    /// The file the persisted frontend state lives in.
    state_path: PathBuf,
    /// The frontend-only settings the window is editing.
    frontend: FrontendSettings,
    /// Keeps the panel's font-scale events and language changes flowing.
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsWindowEvent> for SettingsWindow {}

impl SettingsWindow {
    /// Builds the window's root view around a fresh Settings panel.
    pub fn new(shared: SharedFrontend, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let frontend = shared.frontend;
        let settings = cx.new(|cx| {
            SettingsUi::new(
                shared.view,
                shared.localizer.clone(),
                shared.session,
                shared.language.clone(),
                frontend,
                window,
                cx,
            )
        });
        // One handler for every change the panel reports. The font scale,
        // theme, and language persist at once; the opacity is applied on
        // every change but written to the state file only when the slider is
        // released, so a drag does not sync the file on every step.
        let settings_sub = cx.subscribe(&settings, |this, _, event, cx| {
            match event {
                SettingsUiEvent::FontScale(scale) => {
                    theme::apply_font_scale(*scale, cx);
                    this.persist(|ui| ui.font_scale = *scale);
                    this.frontend.font_scale = *scale;
                    cx.emit(SettingsWindowEvent::Frontend(this.frontend));
                    cx.notify();
                }
                SettingsUiEvent::WindowOpacity(opacity) => {
                    theme::apply_window_opacity(*opacity, cx);
                    this.frontend.window_opacity = *opacity;
                    cx.emit(SettingsWindowEvent::Frontend(this.frontend));
                    cx.notify();
                }
                SettingsUiEvent::WindowOpacityCommitted(opacity) => {
                    this.persist(|ui| ui.window_opacity = *opacity);
                }
                SettingsUiEvent::Theme(kind) => {
                    // A new theme repaints the whole application, in every
                    // window, and the state file keeps the choice.
                    theme::apply(
                        *kind,
                        this.frontend.font_scale,
                        this.frontend.window_opacity,
                        cx,
                    );
                    this.persist(|ui| ui.theme = kind.name().to_string());
                    this.frontend.theme = *kind;
                    cx.emit(SettingsWindowEvent::Frontend(this.frontend));
                    cx.notify();
                }
            }
        });
        // Follow the shared language picker, updating the shared localizer
        // and the state file (the main window mirrors this in reverse).
        let lang_sub = cx.observe(&shared.language, |this, picker, cx| {
            let lang = picker.read(cx).lang();
            this.localizer
                .update(cx, |localizer, cx| localizer.set_lang(lang, cx));
            this.persist(|ui| ui.lang = lang);
            cx.notify();
        });
        let loc_sub = cx.observe(&shared.localizer, |_, _, cx| cx.notify());
        Self {
            settings,
            localizer: shared.localizer,
            state_path: shared.state_path,
            frontend,
            _subscriptions: vec![settings_sub, lang_sub, loc_sub],
        }
    }

    /// Applies `change` to the persisted frontend state and saves it.
    fn persist(&self, change: impl FnOnce(&mut UiState)) {
        let mut ui = state::load_from(&self.state_path);
        change(&mut ui);
        if let Err(error) = state::save_to(&self.state_path, &ui) {
            log::error!("Failed to save the UI state from the Settings window: {error:#}");
        }
    }

    /// The settings form hosted by this window.
    pub fn settings(&self) -> &Entity<SettingsUi> {
        &self.settings
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        div()
            .size_full()
            .relative()
            // The one wash of the window's ground: the window Root paints
            // `tokens.background`, which stays transparent (see
            // `theme::apply_window_opacity`), so this root paints the wash
            // exactly once.
            .bg(theme::ground_wash(cx))
            .text_color(theme.foreground)
            .font(theme::ui_font())
            // The Sheikah Slate's ground carries a faint grid, under the
            // window's wash.
            .when_some(theme::current(cx).grid(), |this, color| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .id("settings-ground-grid")
                        .child(crate::design::grid(color).w_full().h_full()),
                )
            })
            .child(self.settings.clone())
    }
}
