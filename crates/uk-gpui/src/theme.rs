//! The GPUI frontend's themes.
//!
//! Two themes ship: **Fluent Dark**, the default, and **Sheikah Slate**,
//! modelled on the Sheikah Slate from Breath of the Wild. Both paint the same
//! set of GPUI Kit tokens, so every panel reads the same either way — only
//! the colors, the corner radius, and the ornaments differ.
//!
//! The font stack is the other half of the theme: GPUI resolves an explicit
//! fallback *chain* per family (egui picked a fallback face per codepoint), so
//! the UI font is "Noto Sans" with the bundled JP/KR/SC faces as fallbacks.

use gpui_kit::{
    App, Font, FontFallbacks, Global, Hsla,
    component::theme::{Theme, ThemeMode},
    font, rgb,
};

use crate::backdrop;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    FluentDark,
    SheikahSlate,
}

impl Kind {
    /// Every theme, in the order the picker lists them.
    pub const ALL: [Kind; 2] = [Kind::FluentDark, Kind::SheikahSlate];

    /// The theme's English name, as the state file spells it.
    pub fn name(self) -> &'static str {
        match self {
            Kind::FluentDark => "Fluent Dark",
            Kind::SheikahSlate => "Sheikah Slate",
        }
    }

    pub fn localization_key(self) -> &'static str {
        match self {
            Kind::FluentDark => "Settings_Theme_Fluent_Dark",
            Kind::SheikahSlate => "Settings_Theme_Sheikah_Slate",
        }
    }

    /// The theme a persisted name refers to.
    ///
    /// A name this build does not know falls back to the default theme: a
    /// state file written by another build still opens.
    pub fn from_name(name: &str) -> Kind {
        match name {
            "Sheikah Slate" => Kind::SheikahSlate,
            _ => Kind::FluentDark,
        }
    }

    pub fn palette(self) -> Palette {
        match self {
            Kind::FluentDark => FLUENT,
            Kind::SheikahSlate => SHEIKAH,
        }
    }

    pub fn radius(self) -> f32 {
        match self {
            Kind::FluentDark => 6.,
            Kind::SheikahSlate => 2.,
        }
    }

    pub fn radius_lg(self) -> f32 {
        match self {
            Kind::FluentDark => 10.,
            Kind::SheikahSlate => 4.,
        }
    }

    /// The Sheikah ground grid's color, or `None` for Fluent.
    pub fn grid(self) -> Option<Hsla> {
        match self {
            Kind::FluentDark => None,
            Kind::SheikahSlate => Some(color(0x1B4766)),
        }
    }

    /// The theme's single blue ramp for selection and data colors.
    fn blues(self) -> Blues {
        match self {
            Kind::FluentDark => FLUENT_BLUES,
            Kind::SheikahSlate => SHEIKAH_BLUES,
        }
    }
}

/// `0xRRGGBB` values for one theme.
pub struct Palette {
    pub background: u32,
    pub surface: u32,
    pub surface_alt: u32,
    pub surface_hover: u32,
    pub border: u32,
    pub foreground: u32,
    pub muted: u32,
    pub bright: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_dark: u32,
    pub accent_deep: u32,
    pub deep: u32,
    pub selection: u32,
    pub success: u32,
    pub warning: u32,
    pub danger: u32,
}

/// Fluent's muted accent frames content; `FLUENT_BLUES` supplies the saturated
/// selection and data colors.
const FLUENT: Palette = Palette {
    background: 0x14171B,
    surface: 0x20252B,
    surface_alt: 0x2A3138,
    surface_hover: 0x38434D,
    border: 0x343C46,
    foreground: 0xE3EAF0,
    muted: 0xA7B4C0,
    bright: 0xF4F9FC,
    accent: 0x2CA0D1,
    accent_hover: 0x44B0DD,
    accent_dark: 0x1D6785,
    accent_deep: 0x17495E,
    deep: 0x0C1116,
    // The ramp's 800 step: dark enough that body text stays readable over it,
    // vivid enough to read as a selection rather than a shadow.
    selection: 0x04719E,
    success: 0x48C78E,
    warning: 0xE3B341,
    danger: 0xF06A6A,
};

/// Fluent's selection/data ramp, lightest first. The accent is separate.
const FLUENT_BLUES: Blues = Blues {
    chart: [0x98D3EB, 0x51BEEC, 0x0DADF0, 0x0688BE, 0x025173],
    active_border: 0x089BD8,
    highlight: 0x51BEEC,
    drag: 0x0688BE,
};

/// Sheikah's navy ground, cyan live color, stone borders, and amber selection.
const SHEIKAH: Palette = Palette {
    background: 0x0A1624,
    surface: 0x0F2236,
    surface_alt: 0x132B41,
    surface_hover: 0x1C3C57,
    border: 0x7A6544,
    foreground: 0xD6F3FF,
    muted: 0x7FA8BF,
    bright: 0xEAFBFF,
    accent: 0x38D4FF,
    accent_hover: 0x6FE3FF,
    accent_dark: 0x1C7F9E,
    accent_deep: 0x11485C,
    deep: 0x060F17,
    selection: 0x123F52,
    success: 0x35E8B9,
    warning: 0xF5B83D,
    danger: 0xFF6B6B,
};

/// Sheikah's cyan selection/data ramp, lightest first.
const SHEIKAH_BLUES: Blues = Blues {
    chart: [0xA8E9FF, 0x6FDCFF, 0x38D4FF, 0x1AA8D6, 0x0B6E96],
    active_border: 0x2FC3EE,
    highlight: 0x7FE4FF,
    drag: 0x1AA8D6,
};

/// One blue ramp keeps charts, selection, drag indicators, and highlights on
/// the same hue.
struct Blues {
    /// The five chart colors, lightest first.
    chart: [u32; 5],
    active_border: u32,
    highlight: u32,
    drag: u32,
}

/// Stores the active theme so its non-token ornaments remain available.
pub struct CurrentTheme(Kind);

impl Global for CurrentTheme {}

/// The theme the application is currently using.
///
/// A theme that was never applied reads as the default one.
pub fn current(cx: &App) -> Kind {
    cx.try_global::<CurrentTheme>()
        .map(|current| current.0)
        .unwrap_or(Kind::FluentDark)
}

/// The one translucent ground wash. Root and dock tokens stay transparent so
/// their surfaces cannot stack a second wash over this one.
pub struct GroundWash(Hsla);

impl Global for GroundWash {}

/// Before a theme is applied, this is Fluent's opaque ground.
pub fn ground_wash(cx: &App) -> Hsla {
    cx.try_global::<GroundWash>()
        .map(|wash| wash.0)
        .unwrap_or_else(|| color(Kind::FluentDark.palette().background))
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

/// Applies the palette and repaints every window.
pub fn apply(kind: Kind, scale: f32, opacity: f32, cx: &mut App) {
    // The theme's identity is recorded before anything else, because the
    // washes below read the palette of the theme being applied.
    cx.set_global(CurrentTheme(kind));

    // Switching the mode loads the registered theme for that mode, which
    // replaces every color and font. So the mode comes first, and the
    // palette goes on top of it in a second edit.
    Theme::update(cx, |theme| {
        theme.mode = ThemeMode::Dark;
    });

    Theme::update(cx, |theme| {
        theme.font_family = "Noto Sans".into();
        theme.radius = gpui_kit::px(kind.radius());
        theme.radius_lg = gpui_kit::px(kind.radius_lg());
        theme.shadow = true;
        theme.focus_ring = true;

        let palette = kind.palette();
        let background = color(palette.background);
        let surface = color(palette.surface);
        let surface_alt = color(palette.surface_alt);
        let surface_hover = color(palette.surface_hover);
        let border = color(palette.border);
        let foreground = color(palette.foreground);
        let muted = color(palette.muted);
        let bright = color(palette.bright);
        let accent = color(palette.accent);
        let accent_hover = color(palette.accent_hover);
        let accent_dark = color(palette.accent_dark);
        let accent_deep = color(palette.accent_deep);
        let deep = color(palette.deep);
        let danger = color(palette.danger);

        let colors = &mut theme.colors;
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

        // The destructive button is a tint of the danger color, not a second
        // solid accent: it has to read as a warning without competing with
        // the primary action.
        colors.button_danger = danger.alpha(0.16);
        colors.button_danger_foreground = danger;
        colors.button_danger_hover = danger.alpha(0.26);
        colors.button_danger_active = danger.alpha(0.36);

        colors.input = deep;
        colors.muted = surface;
        colors.muted_foreground = muted;
        colors.popover = surface_alt;
        colors.popover_foreground = foreground;
        colors.sidebar_border = border;
        colors.sidebar_foreground = foreground;
        colors.sidebar_accent = accent;

        colors.list_hover = surface;
        colors.list_active = accent_dark;
        colors.list_even = surface;
        colors.list_head = surface_alt;

        colors.table_hover = surface;
        colors.table_active = accent_dark;
        colors.table_active_border = accent;
        colors.table_head = surface_alt;
        colors.table_head_foreground = bright;
        colors.table_row_border = border;

        colors.tab_foreground = muted;
        colors.tab_active = accent_dark;
        colors.tab_active_foreground = bright;

        colors.title_bar_border = border;
        colors.status_bar_border = border;
        colors.selection = color(palette.selection);
        colors.link = accent_hover;
        colors.ring = accent;

        // Charts, selected rows, drag indicators, and highlighted labels all
        // take a step of the theme's ramp, so they share one hue.
        let blues = kind.blues();
        colors.chart_1 = color(blues.chart[0]);
        colors.chart_2 = color(blues.chart[1]);
        colors.chart_3 = color(blues.chart[2]);
        colors.chart_4 = color(blues.chart[3]);
        colors.chart_5 = color(blues.chart[4]);
        colors.list_active_border = color(blues.active_border);
        colors.table_active_border = color(blues.active_border);
        colors.list_highlight_foreground = color(blues.highlight);
        colors.drag_border = color(blues.drag);
        // The drop target is a wash, not a solid: a solid fill hides whatever
        // is being dropped onto.
        colors.drop_target = color(blues.drag).alpha(0.22);

        colors.success = color(palette.success);
        colors.success_foreground = bright;
        colors.warning = color(palette.warning);
        colors.warning_foreground = color(palette.background);
        colors.danger = danger;
        colors.danger_foreground = bright;
        colors.info = accent;
        colors.info_foreground = bright;

        colors.switch = surface_alt;
        colors.switch_thumb = accent;
        // Hide the track; only the thumb paints over the content's right edge.
        colors.scrollbar = border.alpha(0.);
        colors.scrollbar_thumb = muted.alpha(0.65);
        colors.scrollbar_thumb_hover = muted;
        colors.overlay = background.alpha(0.72);
        colors.progress_bar = accent_dark;
        colors.group_box = surface;
        colors.group_box_foreground = foreground;
        colors.description_list_label = surface_alt;
        colors.description_list_label_foreground = foreground;
        colors.tab_bar_segmented = surface_alt;
    });

    apply_window_opacity(opacity, cx);
    apply_font_scale(scale, cx);
}

/// Sets the ground wash's alpha. Ground-level tokens stay transparent because
/// Root and dock tab groups would otherwise paint a second wash. Cards and
/// controls remain opaque; platforms without a backdrop force opacity to 1.0.
pub fn apply_window_opacity(opacity: f32, cx: &mut App) {
    // `clamp` passes NaN through, and a NaN alpha would break every wash, so
    // a non-finite value is refused and the current surfaces stay as they are.
    if !opacity.is_finite() {
        return;
    }
    let kind = current(cx);
    let palette = kind.palette();
    let opacity = if backdrop::available() {
        opacity.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let background = color(palette.background);
    cx.set_global(GroundWash(background.alpha(opacity)));
    Theme::update(cx, |theme| {
        let clear = background.alpha(0.);
        let colors = &mut theme.colors;
        // The ground-level tokens are painted on top of the root view's wash
        // (the Root surface itself, the dock's tab groups), so they must not
        // add a second wash: they stay transparent and the one wash shows
        // through unchanged.
        colors.background = clear;
        colors.sidebar = clear;
        colors.list = clear;
        colors.tab = clear;
        colors.tab_bar = clear;
        colors.title_bar = clear;
        colors.status_bar = clear;
        // The table sits on the same ground, so it leaves the wash to the
        // root view as well; only its alternating rows keep a faint tint.
        colors.table = clear;
        colors.table_even = color(palette.surface).alpha(0.25 * opacity);
    });
}

/// Scales the base and monospace font sizes. Non-finite values are rejected:
/// `clamp` would pass NaN through and break every window's layout.
pub fn apply_font_scale(scale: f32, cx: &mut App) {
    if !scale.is_finite() {
        return;
    }
    let scale = scale.clamp(0.1, 2.0);
    Theme::update(cx, |theme| {
        theme.font_size = gpui_kit::px(17. * scale);
        theme.mono_font_size = gpui_kit::px(13.5 * scale);
    });
}

fn color(hex: u32) -> Hsla {
    Hsla::from(rgb(hex))
}

#[cfg(test)]
mod tests {
    use gpui_kit::{TestAppContext, px};

    use super::*;

    #[gpui_kit::test]
    fn the_panel_wash_follows_the_opacity(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| apply(Kind::FluentDark, 1., backdrop::DEFAULT_OPACITY, cx));
        let default = cx.update(|cx| ground_wash(cx).a);
        if backdrop::available() {
            assert!(
                (default - backdrop::DEFAULT_OPACITY).abs() < f32::EPSILON,
                "the default wash has to match the default opacity: {default}"
            );
        } else {
            assert_eq!(
                default, 1.,
                "a platform without a backdrop keeps the surfaces opaque"
            );
        }

        cx.update(|cx| apply_window_opacity(0.25, cx));
        let alpha = cx.update(|cx| ground_wash(cx).a);
        let expected = if backdrop::available() { 0.25 } else { 1. };
        assert!(
            (alpha - expected).abs() < f32::EPSILON,
            "the wash has to follow the opacity: {alpha}"
        );
    }

    #[gpui_kit::test]
    fn only_one_wash_carries_the_opacity(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| apply(Kind::FluentDark, 1., 0.5, cx));

        let theme = cx.update(|cx| Theme::global(cx).clone());
        let transparent = [
            ("background", theme.tokens.background.color.a),
            ("sidebar", theme.colors.sidebar.a),
            ("list", theme.colors.list.a),
            ("tab", theme.colors.tab.a),
            ("tab_bar", theme.tokens.tab_bar.color.a),
            ("title_bar", theme.tokens.title_bar.color.a),
            ("status_bar", theme.tokens.status_bar.color.a),
            ("table", theme.tokens.table.color.a),
        ];
        for (name, alpha) in transparent {
            assert_eq!(
                alpha, 0.,
                "{name} must not paint a second wash over the root's: {alpha}"
            );
        }
        assert!(
            cx.update(|cx| ground_wash(cx).a) > 0.,
            "the root view's wash carries the opacity"
        );
    }

    #[gpui_kit::test]
    fn non_finite_scale_and_opacity_are_refused(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| apply(Kind::FluentDark, 1.5, backdrop::DEFAULT_OPACITY, cx));
        let size = cx.update(|cx| Theme::global(cx).font_size);
        assert_eq!(size, px(17. * 1.5), "the 1.5 scale sets the base size");

        cx.update(|cx| apply_font_scale(f32::NAN, cx));
        assert_eq!(
            cx.update(|cx| Theme::global(cx).font_size),
            size,
            "a NaN scale must not change the font size"
        );
        cx.update(|cx| apply_font_scale(f32::INFINITY, cx));
        assert_eq!(
            cx.update(|cx| Theme::global(cx).font_size),
            size,
            "an infinite scale must not change the font size"
        );

        let alpha = cx.update(|cx| ground_wash(cx).a);
        cx.update(|cx| apply_window_opacity(f32::NAN, cx));
        assert_eq!(
            cx.update(|cx| ground_wash(cx).a),
            alpha,
            "a NaN opacity must not change the surface wash"
        );
    }

    #[test]
    fn the_theme_names_round_trip() {
        for kind in Kind::ALL {
            assert_eq!(Kind::from_name(kind.name()), kind);
        }
        assert_eq!(Kind::from_name("Some Other Theme"), Kind::FluentDark);
    }

    #[gpui_kit::test]
    fn the_sheikah_theme_paints_its_own_palette(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| apply(Kind::FluentDark, 1., backdrop::DEFAULT_OPACITY, cx));
        cx.update(|cx| apply(Kind::SheikahSlate, 1., backdrop::DEFAULT_OPACITY, cx));

        let accent = cx.update(|cx| Theme::global(cx).accent);
        assert_eq!(
            accent,
            color(SHEIKAH.accent),
            "the Sheikah theme paints its cyan accent"
        );
        assert_eq!(
            cx.update(|cx| current(cx)),
            Kind::SheikahSlate,
            "the applied theme has to be the current one"
        );
    }

    #[gpui_kit::test]
    fn the_fluent_blues_share_one_hue(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| apply(Kind::FluentDark, 1., backdrop::DEFAULT_OPACITY, cx));

        let colors = cx.update(|cx| Theme::global(cx).colors);
        let (chart_1, chart_2, chart_3, chart_4, chart_5) = (
            colors.chart_1,
            colors.chart_2,
            colors.chart_3,
            colors.chart_4,
            colors.chart_5,
        );
        let selection = colors.selection;
        let active_border = colors.list_active_border;
        let highlight = colors.list_highlight_foreground;
        let drag = colors.drag_border;

        let anchor = color(0x025173);
        assert_eq!(
            chart_5, anchor,
            "the deepest chart series is the ramp's 900"
        );
        assert_eq!(
            selection,
            color(0x04719E),
            "a text selection is the ramp's 800"
        );
        assert_eq!(drag, color(0x0688BE), "a drag indicator is the ramp's 700");
        assert_eq!(
            active_border,
            color(0x089BD8),
            "a selected row's border is the ramp's 600"
        );
        assert_eq!(
            highlight,
            color(0x51BEEC),
            "a highlighted label is the ramp's 300"
        );

        let hues = [
            chart_1,
            chart_2,
            chart_3,
            chart_4,
            chart_5,
            selection,
            active_border,
            highlight,
            drag,
        ];
        for hue in hues.iter().map(|color| color.h) {
            assert!(
                (hue - anchor.h).abs() < 1.,
                "a blue role drifted off the theme's hue: {hue} vs {}",
                anchor.h
            );
        }

        let lightness = [chart_1.l, chart_2.l, chart_3.l, chart_4.l, chart_5.l];
        for pair in lightness.windows(2) {
            assert!(
                pair[0] > pair[1],
                "the chart ramp is not ordered light to dark: {lightness:?}"
            );
        }

        let accent = colors.accent;
        assert!(
            accent.s < selection.s * 0.8,
            "the accent has to stay muted next to the data colors: {} vs {}",
            accent.s,
            selection.s
        );
    }

    #[gpui_kit::test]
    fn the_sheikah_blues_share_one_hue(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| apply(Kind::SheikahSlate, 1., backdrop::DEFAULT_OPACITY, cx));

        let colors = cx.update(|cx| Theme::global(cx).colors);
        let anchor = color(SHEIKAH_BLUES.chart[4]);
        let roles = [
            colors.chart_1,
            colors.chart_2,
            colors.chart_3,
            colors.chart_4,
            colors.chart_5,
            colors.list_active_border,
            colors.table_active_border,
            colors.list_highlight_foreground,
            colors.drag_border,
        ];
        for role in roles {
            assert!(
                (role.h - anchor.h).abs() < 1.,
                "a Sheikah data role drifted off the ramp's hue: {role:?} vs {anchor:?}"
            );
        }
        assert_eq!(colors.drop_target, color(SHEIKAH_BLUES.drag).alpha(0.22));
    }
}
