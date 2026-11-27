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
    Bounds, Context, Entity, IntoElement, Render, Subscription, Window, WindowBounds,
    WindowOptions, component::theme::Theme, div, point, prelude::*, px, size,
};
use uk_app::Session;

use crate::{
    language::LanguagePicker,
    localization::Localizer,
    session::SessionView,
    settings::{SettingsUi, SettingsUiEvent},
    state::{self, UiState},
    theme,
};

/// The window's initial size.
const WIDTH: f32 = 980.;
const HEIGHT: f32 = 780.;

/// The smallest the window may be.
const MIN_WIDTH: f32 = 720.;
const MIN_HEIGHT: f32 = 520.;

/// The options for the Settings window.
pub fn window_options() -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(120.), px(80.)),
            size(px(WIDTH), px(HEIGHT)),
        ))),
        window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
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
    /// The current interface font scale.
    pub font_scale: f32,
    /// The file the persisted frontend state lives in.
    pub state_path: PathBuf,
}

/// The root view of the standalone Settings window.
pub struct SettingsWindow {
    /// The settings form.
    settings: Entity<SettingsUi>,
    /// The localized strings shared with the main window.
    localizer: Entity<Localizer>,
    /// The file the persisted frontend state lives in.
    state_path: PathBuf,
    /// Keeps the panel's font-scale events and language changes flowing.
    _subscriptions: Vec<Subscription>,
}

impl SettingsWindow {
    /// Builds the window's root view around a fresh Settings panel.
    pub fn new(shared: SharedFrontend, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = cx.new(|cx| {
            SettingsUi::new(
                shared.view,
                shared.localizer.clone(),
                shared.session,
                shared.language.clone(),
                shared.font_scale,
                window,
                cx,
            )
        });
        // Persist a changed font scale exactly like the main window does.
        let scale_sub = cx.subscribe(&settings, |this, _, event, cx| {
            let SettingsUiEvent::FontScale(scale) = event;
            theme::apply_font_scale(*scale, cx);
            this.persist(|ui| ui.font_scale = *scale);
            cx.notify();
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
            _subscriptions: vec![scale_sub, lang_sub, loc_sub],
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
            .bg(theme.tokens.background)
            .text_color(theme.foreground)
            .font(theme::ui_font())
            .child(self.settings.clone())
    }
}
