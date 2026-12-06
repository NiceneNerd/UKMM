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

const WIDTH: f32 = 980.;
const HEIGHT: f32 = 780.;

const MIN_WIDTH: f32 = 420.;
const MIN_HEIGHT: f32 = 480.;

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
        window_background: backdrop::appearance(),
        ..Default::default()
    }
}

pub struct SharedFrontend {
    pub view: Entity<SessionView>,
    pub localizer: Entity<Localizer>,
    pub session: Arc<Session>,
    pub language: Entity<LanguagePicker>,
    pub frontend: FrontendSettings,
    pub state_path: PathBuf,
}

#[derive(Debug, Clone, Copy)]
pub enum SettingsWindowEvent {
    Frontend(FrontendSettings),
}

pub struct SettingsWindow {
    settings: Entity<SettingsUi>,
    localizer: Entity<Localizer>,
    state_path: PathBuf,
    frontend: FrontendSettings,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsWindowEvent> for SettingsWindow {}

impl SettingsWindow {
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

    fn persist(&self, change: impl FnOnce(&mut UiState)) {
        let mut ui = state::load_from(&self.state_path);
        change(&mut ui);
        if let Err(error) = state::save_to(&self.state_path, &ui) {
            log::error!("Failed to save the UI state from the Settings window: {error:#}");
        }
    }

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
