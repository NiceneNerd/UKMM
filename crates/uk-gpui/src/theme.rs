//! The Sheikah theme.
//!
//! The EGUI frontend had eleven themes; the one UKMM shipped with is
//! "Sheikah Slate". The palette is ported here onto GPUI Kit's theme tokens
//! so the new frontend keeps the app's identity.
//!
//! The font stack is the other half of the theme: GPUI resolves an explicit
//! fallback *chain* per family (egui picked a fallback face per codepoint), so
//! the UI font is "Noto Sans" with the bundled JP/KR/SC faces as fallbacks.

use gpui_kit::{
    App, Font, FontFallbacks, Hsla,
    component::theme::{Theme, ThemeMode},
    font, rgb,
};

/// The palette of the EGUI frontend's "Sheikah Slate" theme.
///
/// The original values were kept almost literally, which made the new
/// frontend read as a flat, uniformly blue-gray sheet. The palette below
/// keeps Sheikah's cool identity while separating the page, card, and control
/// surfaces and giving the accent enough saturation to guide the eye.
mod palette {
    /// The window and page background.
    pub const BACKGROUND: u32 = 0x14171B;
    /// Card surfaces: settings sections, side panels, dialog bodies.
    pub const SURFACE: u32 = 0x20252B;
    /// Raised controls and command bars.
    pub const SURFACE_ALT: u32 = 0x2A3138;
    /// Hover state for neutral surfaces.
    pub const SURFACE_HOVER: u32 = 0x38434D;
    /// Widget borders and separators.
    pub const BORDER: u32 = 0x343C46;
    /// The default text color.
    pub const FOREGROUND: u32 = 0xE3EAF0;
    /// Secondary text.
    pub const MUTED: u32 = 0xA7B4C0;
    /// The text color on accent backgrounds.
    pub const BRIGHT: u32 = 0xF4F9FC;
    /// The accent color (hover, selection, focus).
    pub const ACCENT: u32 = 0x35A7D4;
    /// The accent color while hovered.
    pub const ACCENT_HOVER: u32 = 0x4CB6DE;
    /// The accent color at rest.
    pub const ACCENT_DARK: u32 = 0x1E6788;
    /// The accent color while pressed.
    pub const ACCENT_DEEP: u32 = 0x16465C;
    /// The darkest background (text inputs).
    pub const DEEP: u32 = 0x0C1116;
    /// The selection color.
    pub const SELECTION: u32 = 0x245B76;
    /// Successful state.
    pub const SUCCESS: u32 = 0x48C78E;
    /// Warning state.
    pub const WARNING: u32 = 0xE3B341;
    /// Error state.
    pub const DANGER: u32 = 0xF06A6A;
}

/// The font UKMM's UI uses: the bundled Latin Noto Sans with the bundled CJK
/// faces as fallbacks.
///
/// The fallback order matches the EGUI frontend's proportional stack
/// (`NotoSC, NotoKR, NotoJP, Noto, System`).
pub fn ui_font() -> Font {
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(vec![
            "Noto Sans SC".to_string(),
            "Noto Sans KR".to_string(),
            "Noto Sans JP".to_string(),
        ])),
        ..font("Noto Sans")
    }
}

/// Applies the Sheikah theme to the application.
pub fn apply(cx: &mut App) {
    // Switching the mode loads the registered theme for that mode, which
    // replaces every color and font. So the mode comes first, and the
    // palette goes on top of it in a second edit.
    Theme::update(cx, |theme| {
        theme.mode = ThemeMode::Dark;
    });

    Theme::update(cx, |theme| {
        theme.font_family = "Noto Sans".into();
        theme.font_size = gpui_kit::px(17.);
        theme.mono_font_size = gpui_kit::px(13.5);
        theme.radius = gpui_kit::px(6.);
        theme.radius_lg = gpui_kit::px(10.);
        theme.shadow = true;
        theme.focus_ring = true;

        let background = color(palette::BACKGROUND);
        let surface = color(palette::SURFACE);
        let surface_alt = color(palette::SURFACE_ALT);
        let surface_hover = color(palette::SURFACE_HOVER);
        let border = color(palette::BORDER);
        let foreground = color(palette::FOREGROUND);
        let muted = color(palette::MUTED);
        let bright = color(palette::BRIGHT);
        let accent = color(palette::ACCENT);
        let accent_hover = color(palette::ACCENT_HOVER);
        let accent_dark = color(palette::ACCENT_DARK);
        let accent_deep = color(palette::ACCENT_DEEP);
        let deep = color(palette::DEEP);

        let colors = &mut theme.colors;
        colors.background = background;
        colors.foreground = foreground;
        colors.border = border;
        colors.accent = accent;
        colors.accent_foreground = bright;

        colors.primary = accent;
        colors.primary_hover = accent_hover;
        colors.primary_active = accent_deep;
        colors.primary_foreground = bright;

        colors.secondary = surface_alt;
        colors.secondary_hover = surface_hover;
        colors.secondary_active = accent_dark;
        colors.secondary_foreground = bright;

        // Neutral buttons keep the accent meaningful: only the primary action
        // in a group is painted cyan.
        colors.button = surface_alt;
        colors.button_hover = surface_hover;
        colors.button_active = accent_dark;
        colors.button_foreground = bright;
        colors.button_primary = accent;
        colors.button_primary_hover = accent_hover;
        colors.button_primary_active = accent_deep;
        colors.button_primary_foreground = bright;

        colors.input = deep;
        colors.muted = surface;
        colors.muted_foreground = muted;
        colors.popover = surface_alt;
        colors.popover_foreground = foreground;
        colors.sidebar = background;
        colors.sidebar_border = border;
        colors.sidebar_foreground = foreground;
        colors.sidebar_accent = accent;

        colors.list = background;
        colors.list_hover = surface;
        colors.list_active = accent_dark;
        colors.list_even = surface;
        colors.list_head = surface_alt;

        colors.table = background;
        colors.table_hover = surface;
        colors.table_active = accent_dark;
        colors.table_active_border = accent;
        colors.table_even = surface;
        colors.table_head = surface_alt;
        colors.table_head_foreground = bright;
        colors.table_row_border = border;

        colors.tab = background;
        colors.tab_foreground = muted;
        colors.tab_active = accent_dark;
        colors.tab_active_foreground = bright;
        colors.tab_bar = background;

        colors.title_bar = surface_alt;
        colors.title_bar_border = border;
        colors.status_bar = background;
        colors.status_bar_border = border;
        colors.selection = color(palette::SELECTION);
        colors.link = accent_hover;
        colors.ring = accent;
        colors.drop_target = accent;
        colors.drag_border = accent;

        colors.success = color(palette::SUCCESS);
        colors.success_foreground = bright;
        colors.warning = color(palette::WARNING);
        colors.warning_foreground = color(palette::BACKGROUND);
        colors.danger = color(palette::DANGER);
        colors.danger_foreground = bright;
        colors.info = accent;
        colors.info_foreground = bright;

        colors.switch = surface_alt;
        colors.switch_thumb = accent;
        colors.scrollbar = border;
        colors.scrollbar_thumb = muted.alpha(0.55);
        colors.scrollbar_thumb_hover = muted;
        colors.overlay = background.alpha(0.72);
        colors.progress_bar = accent_dark;
        colors.group_box = surface;
        colors.group_box_foreground = foreground;
        colors.description_list_label = surface_alt;
        colors.description_list_label_foreground = foreground;
        colors.tab_bar_segmented = surface_alt;
    });
}

/// Applies the persisted interface font scale.
///
/// The scale changes the base and monospace font sizes while leaving the
/// Sheikah palette untouched.
pub fn apply_font_scale(scale: f32, cx: &mut App) {
    let scale = scale.clamp(0.1, 2.0);
    Theme::update(cx, |theme| {
        theme.font_size = gpui_kit::px(17. * scale);
        theme.mono_font_size = gpui_kit::px(13.5 * scale);
    });
}

/// Converts a `0xRRGGBB` literal into a theme color.
fn color(hex: u32) -> Hsla {
    Hsla::from(rgb(hex))
}
