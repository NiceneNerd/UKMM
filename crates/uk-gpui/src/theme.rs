//! The GPUI frontend's themes.
//!
//! **Fluent Dark** is the default, and **Sheikah Slate** is modelled on the
//! Sheikah Slate from Breath of the Wild. **System** maps the desktop's
//! palette to the same GPUI Kit tokens. The workbench keeps its layout, font
//! stack and backdrop controls under every theme.
//!
//! The font stack is the other half of the theme: GPUI resolves an explicit
//! fallback *chain* per family (egui picked a fallback face per codepoint), so
//! the UI font is "Noto Sans" with the bundled JP/KR/SC faces as fallbacks.

use gpui_kit::{
    App, BackgroundExecutor, Font, FontFallbacks, Global, Hsla, Rgba, Subscription, Task, Window,
    WindowAppearance,
    component::theme::{Theme, ThemeMode, ThemeToken},
    font, rgb,
};
use native_theme_gpui::{
    Mapped,
    native_theme::{
        self, Color, ResolvedTheme, Scheme, Theme as NativeTheme, watch::ThemeSubscription,
    },
    to_hsla,
};

use crate::backdrop;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    FluentDark,
    SheikahSlate,
    System,
}

impl Kind {
    /// Every theme, in the order the picker lists them.
    pub const ALL: [Kind; 3] = [Kind::FluentDark, Kind::SheikahSlate, Kind::System];

    /// The theme's English name, as the state file spells it.
    pub fn name(self) -> &'static str {
        match self {
            Kind::FluentDark => "Fluent Dark",
            Kind::SheikahSlate => "Sheikah Slate",
            Kind::System => "System",
        }
    }

    pub fn localization_key(self) -> &'static str {
        match self {
            Kind::FluentDark => "Settings_Theme_Fluent_Dark",
            Kind::SheikahSlate => "Settings_Theme_Sheikah_Slate",
            Kind::System => "Settings_Theme_System",
        }
    }

    /// The theme a persisted name refers to.
    ///
    /// A name this build does not know falls back to the default theme: a
    /// state file written by another build still opens.
    pub fn from_name(name: &str) -> Kind {
        match name {
            "Sheikah Slate" => Kind::SheikahSlate,
            "System" => Kind::System,
            _ => Kind::FluentDark,
        }
    }

    /// System falls back to the Fluent palette if it can't be mapped.
    pub fn palette(self) -> Palette {
        match self {
            Kind::FluentDark | Kind::System => FLUENT,
            Kind::SheikahSlate => SHEIKAH,
        }
    }

    pub fn radius(self) -> f32 {
        match self {
            Kind::FluentDark | Kind::System => 6.,
            Kind::SheikahSlate => 2.,
        }
    }

    pub fn radius_lg(self) -> f32 {
        match self {
            Kind::FluentDark | Kind::System => 10.,
            Kind::SheikahSlate => 4.,
        }
    }

    /// The Sheikah ground grid's color, or `None` for the other themes.
    pub fn grid(self) -> Option<Hsla> {
        match self {
            Kind::FluentDark | Kind::System => None,
            Kind::SheikahSlate => Some(color(0x1B4766)),
        }
    }

    /// The theme's single blue ramp for selection and data colors.
    fn blues(self) -> Blues {
        match self {
            Kind::FluentDark | Kind::System => FLUENT_BLUES,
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

/// Stores the active theme and its app-specific styling.
pub struct CurrentTheme {
    kind:   Kind,
    accent: Option<Hsla>,
}

impl Global for CurrentTheme {}

/// The theme the application is currently using.
///
/// A theme that was never applied reads as the default one.
pub fn current(cx: &App) -> Kind {
    cx.try_global::<CurrentTheme>()
        .map(|current| current.kind)
        .unwrap_or(Kind::FluentDark)
}

/// The accent for UKMM's own labels and selection indicators. Under System, the toolkit's
/// `Theme::accent` is a hover fill, which can be translucent or too faint for text.
pub(crate) fn accent(cx: &App) -> Hsla {
    cx.try_global::<CurrentTheme>()
        .and_then(|current| current.accent)
        .unwrap_or_else(|| Theme::global(cx).accent)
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

/// Applies a bundled palette and repaints every window. The workbench handles System separately.
pub fn apply(kind: Kind, scale: f32, opacity: f32, cx: &mut App) {
    apply_palette(kind, None, scale, opacity, cx);
}

pub(crate) fn apply_system(system: Option<SystemPalette>, scale: f32, opacity: f32, cx: &mut App) {
    apply_palette(Kind::System, system, scale, opacity, cx);
}

pub(crate) struct SystemPalette {
    theme:  Theme,
    accent: Hsla,
}

impl SystemPalette {
    pub(crate) fn preset(appearance: WindowAppearance) -> Option<Self> {
        let native = NativeTheme::for_current_platform();
        let resolved = native.resolve(&native.context().clone().with_scheme(scheme(appearance)));
        Self::map(&resolved)
            .map_err(|error| {
                log::warn!("Could not map the platform theme; using Fluent Dark: {error}")
            })
            .ok()
    }

    fn from_read(
        read: native_theme::Result<NativeTheme>,
        appearance: WindowAppearance,
    ) -> Option<Self> {
        match read {
            Ok(native) => {
                // Some Linux desktops return a preset rather than a live snapshot. Use the
                // window's current scheme even if it was reported before System was selected.
                let resolved = if native.system_overrides().is_some() {
                    native.resolve_current()
                } else {
                    native.resolve(&native.context().clone().with_scheme(scheme(appearance)))
                };
                match Self::map(&resolved) {
                    Ok(palette) => return Some(palette),
                    Err(error) => log::warn!("Could not map the system theme: {error}"),
                }
            }
            Err(error) => log::debug!("Could not read the system theme: {error}"),
        }
        Self::preset(appearance)
    }

    fn map(resolved: &ResolvedTheme) -> Mapped<Self> {
        let mut theme = native_theme_gpui::to_theme(resolved)?;
        let background = srgb(theme.colors.background.alpha(1.));
        let colors = &mut theme.colors;
        // A platform can intend these fills to blend with a solid window (e.g. WinUI's faint
        // white overlay). Do that blending here so our window-opacity slider only affects the
        // ground.
        for surface in [
            &mut colors.muted,
            &mut colors.secondary,
            &mut colors.secondary_hover,
            &mut colors.secondary_active,
            &mut colors.button,
            &mut colors.button_hover,
            &mut colors.button_active,
            &mut colors.button_secondary,
            &mut colors.button_secondary_hover,
            &mut colors.button_secondary_active,
        ] {
            if surface.a < 1. {
                *surface = to_hsla(srgb(*surface).composite_over(background));
            }
        }
        theme.tokens = (*colors).into();
        // Prefer the actual system accent for app text, then the platform's link color, then its
        // regular text. Badges and selected filenames use the accent over a 16% tint of itself.
        let surfaces = [background, srgb(theme.muted), srgb(theme.secondary)];
        let accent = [
            to_hsla(resolved.colors.accent.fill),
            theme.link,
            theme.foreground,
        ]
        .into_iter()
        .map(|color| color.alpha(1.))
        .find(|&color| {
            let ink = srgb(color);
            let tint = Color { a: 0.16, ..ink };
            surfaces
                .iter()
                .all(|&surface| ink.contrast_ratio(tint.composite_over(surface)) >= 4.5)
        })
        .unwrap_or_else(|| theme.foreground.alpha(1.));
        Ok(Self { theme, accent })
    }
}

fn srgb(color: Hsla) -> Color {
    let Rgba { r, g, b, a } = Rgba::from(color);
    Color::new(r, g, b, a)
}

/// The main window owns these for as long as System is selected. Dropping the task cancels any
/// pending palette update, including the result of a read that was already running.
pub(crate) struct SystemThemeWatch {
    _updates:    Task<()>,
    _appearance: Subscription,
}

impl SystemThemeWatch {
    pub(crate) fn start(
        window: &mut Window,
        cx: &mut App,
        apply: impl Fn(Option<SystemPalette>, &mut App) + 'static,
    ) -> Self {
        // One pending refresh is enough: each read fetches the whole theme and scheme anew.
        let (changed, changes) = flume::bounded(1);
        let from_appearance = changed.clone();
        let appearance = window.observe_window_appearance(move |_, _| {
            let _ = from_appearance.try_send(());
        });
        let background = cx.background_executor().clone();
        let updates = window.spawn(cx, async move |cx| {
            #[cfg(not(target_os = "linux"))]
            let _watcher = watch_native_theme(changed);
            let mut native = read_system(&background).await;
            #[cfg(target_os = "linux")]
            // Read first to identify the portal backend. Hold the task (and its eventual
            // subscription) without waiting for the D-Bus watcher to start.
            let _watcher = background.spawn(async move { watch_native_theme(changed) });
            loop {
                let applied = cx.update(|window, cx| {
                    apply(SystemPalette::from_read(native, window.appearance()), cx);
                });
                if applied.is_err() || changes.recv_async().await.is_err() {
                    break;
                }
                native = read_system(&background).await;
            }
        });
        Self {
            _updates:    updates,
            _appearance: appearance,
        }
    }
}

async fn read_system(background: &BackgroundExecutor) -> native_theme::Result<NativeTheme> {
    let read = async {
        // Fetch a fresh snapshot, including changes made while System wasn't selected.
        native_theme::detect::invalidate_caches();
        NativeTheme::from_system()
    };
    #[cfg(target_os = "linux")]
    {
        // The portal and gsettings have separate timeouts; don't wait for either in the UI.
        background.spawn(read).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = background;
        // In particular, the AppKit reader belongs on the main thread.
        read.await
    }
}

fn watch_native_theme(changed: flume::Sender<()>) -> Option<ThemeSubscription> {
    native_theme::watch::on_theme_change(move |_| {
        let _ = changed.try_send(());
    })
    .map_err(|error| log::debug!("Watching the window appearance instead of the OS theme: {error}"))
    .ok()
}

fn scheme(appearance: WindowAppearance) -> Scheme {
    match ThemeMode::from(appearance) {
        ThemeMode::Light => Scheme::Light,
        ThemeMode::Dark => Scheme::Dark,
    }
}

fn apply_palette(
    kind: Kind,
    system: Option<SystemPalette>,
    scale: f32,
    opacity: f32,
    cx: &mut App,
) {
    // Keep the user's choice even if the System palette could not be mapped.
    cx.set_global(CurrentTheme {
        kind,
        accent: system.as_ref().map(|system| system.accent),
    });
    // Reload even if the mode is unchanged. The built-in palettes only paint some fields, so a
    // switch from System Dark must start from a clean GPUI Kit palette too.
    let mode = system
        .as_ref()
        .map_or(ThemeMode::Dark, |system| system.theme.mode);
    Theme::change(mode, None, cx);

    if let Some(SystemPalette { theme: system, .. }) = system {
        Theme::update(cx, |theme| {
            theme.colors = system.colors;
            theme.tokens = system.tokens;
            theme.radius = system.radius;
            theme.radius_lg = system.radius_lg;
            theme.font_family = "Noto Sans".into();
        });
    } else {
        apply_builtin_palette(kind, cx);
    }
    apply_window_opacity(opacity, cx);
    apply_font_scale(scale, cx);
}

fn apply_builtin_palette(kind: Kind, cx: &mut App) {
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
}

/// Sets the ground wash's alpha. Ground-level fills stay transparent because Root and dock
/// tab groups would otherwise paint a second wash. Platforms without a backdrop force opacity
/// to 1.0.
pub fn apply_window_opacity(opacity: f32, cx: &mut App) {
    // `clamp` passes NaN through, and a NaN alpha would break every wash, so
    // a non-finite value is refused and the current surfaces stay as they are.
    if !opacity.is_finite() {
        return;
    }
    let opacity = if backdrop::available() {
        opacity.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let background = Theme::global(cx).colors.background;
    let clear = background.alpha(0.);
    cx.set_global(GroundWash(background.alpha(opacity)));
    Theme::update(cx, |theme| {
        // The Root and dock paint the renderable token. In light mode Input also reads its
        // solid color; keep that opaque so text fields don't inherit the backdrop wash.
        let solid = if theme.is_dark() {
            clear
        } else {
            background.alpha(1.)
        };
        theme.tokens.background = ThemeToken::new(solid, clear.into());
        let colors = &mut theme.colors;
        colors.background = solid;
        colors.sidebar = clear;
        colors.list = clear;
        colors.tab = clear;
        colors.tab_bar = clear;
        colors.title_bar = clear;
        colors.status_bar = clear;
        // The table sits on the same ground, so it leaves the wash to the
        // root view as well; only its alternating rows keep a faint tint.
        colors.table = clear;
        colors.table_even = colors.muted.alpha(0.25 * opacity);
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
    use native_theme_gpui::native_theme::{Preset, ThemeContext};

    use super::*;

    #[gpui_kit::test]
    fn the_system_palette_keeps_the_single_wash_and_user_font_scale(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let preset = NativeTheme::preset(Preset::Adwaita);
        for (context, mode) in [
            (ThemeContext::light(), ThemeMode::Light),
            (ThemeContext::dark(), ThemeMode::Dark),
        ] {
            let mapped =
                SystemPalette::map(&preset.resolve(&context)).expect("map a bundled theme");
            let (background, hover, foreground) = (
                mapped.theme.background,
                mapped.theme.accent,
                mapped.theme.foreground,
            );
            cx.update(|cx| apply_system(Some(mapped), 1.25, 0.5, cx));
            cx.update(|cx| {
                let theme = Theme::global(cx);
                assert_eq!(current(cx), Kind::System);
                assert_eq!(theme.mode, mode);
                assert_eq!(theme.tokens.accent.color, hover);
                assert_eq!(theme.tokens.foreground.color, foreground);
                assert_eq!(theme.font_size, px(17. * 1.25));
                assert_eq!(theme.font_family.as_ref(), "Noto Sans");
                assert_eq!(
                    theme.tokens.background.background,
                    background.alpha(0.).into()
                );
                assert_eq!(theme.tokens.table.background, background.alpha(0.).into());
                assert_eq!(crate::design::modal_bg(theme), background.alpha(1.));
                if mode == ThemeMode::Light {
                    assert_eq!(theme.input_background(), background.alpha(1.));
                }
            });

            cx.update(|cx| apply_window_opacity(0.75, cx));
            cx.update(|cx| {
                let alpha = if backdrop::available() { 0.75 } else { 1. };
                let theme = Theme::global(cx);
                assert_eq!(ground_wash(cx), background.alpha(alpha));
                assert_eq!(
                    theme.tokens.background.background,
                    background.alpha(0.).into()
                );
                assert_eq!(theme.font_size, px(17. * 1.25));
            });
        }
    }

    #[gpui_kit::test]
    fn switching_away_from_system_restores_each_builtin_palette(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let native = NativeTheme::preset(Preset::Windows11).resolve(&ThemeContext::dark());
        for kind in [Kind::FluentDark, Kind::SheikahSlate] {
            cx.update(|cx| apply(kind, 1., 0.5, cx));
            let before = cx.update(|cx| Theme::global(cx).tokens);
            let mapped = SystemPalette::map(&native).expect("map a bundled theme");
            cx.update(|cx| apply_system(Some(mapped), 1., 0.5, cx));
            cx.update(|cx| apply(kind, 1., 0.5, cx));
            assert_eq!(cx.update(|cx| Theme::global(cx).tokens), before);
        }
    }

    #[gpui_kit::test]
    fn the_system_accent_is_readable_without_changing_menu_hover(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for (preset, context) in [
            (Preset::Adwaita, ThemeContext::light()),
            (Preset::Windows11, ThemeContext::dark()),
        ] {
            let native = NativeTheme::preset(preset).resolve(&context);
            let raw = native_theme_gpui::to_theme(&native).expect("map the palette");
            let mapped = SystemPalette::map(&native).expect("map the system palette");
            cx.update(|cx| apply_system(Some(mapped), 1., 0.5, cx));
            cx.update(|cx| {
                let theme = Theme::global(cx);
                assert_eq!(theme.tokens.accent.color, raw.accent);
                let ink = srgb(accent(cx));
                assert_eq!(ink.a, 1.);
                assert_ne!(accent(cx), raw.accent);
                for surface in [raw.background.alpha(1.), theme.secondary, theme.muted] {
                    let tinted = Color { a: 0.16, ..ink }.composite_over(srgb(surface));
                    assert!(ink.contrast_ratio(tinted) >= 4.5);
                }
                // These surfaces should not blend with the desktop when the ground is translucent.
                assert_eq!(theme.secondary.a, 1.);
                assert_eq!(theme.button.a, 1.);
                assert_eq!(theme.button_hover.a, 1.);
                assert_eq!(theme.muted.a, 1.);
            });
        }
    }

    #[test]
    fn a_readerless_theme_starts_in_the_current_window_scheme() {
        let native = NativeTheme::preset(Preset::Adwaita);
        assert_eq!(native.context().scheme, Scheme::Light);
        let palette = SystemPalette::from_read(Ok(native), WindowAppearance::Dark)
            .expect("map the preset in the fallback scheme");
        assert_eq!(palette.theme.mode, ThemeMode::Dark);
    }

    #[gpui_kit::test]
    fn the_fallback_does_not_replace_the_system_preference(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| apply_palette(Kind::System, None, 1., 0.5, cx));
        cx.update(|cx| {
            assert_eq!(current(cx), Kind::System);
            assert_eq!(Theme::global(cx).accent, color(FLUENT.accent));
        });
    }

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
