//! The GPUI frontend's themes: Fluent, Material, Sheikah Slate and Windows 9x.
//!
//! **Fluent Dark** is the default. **Fluent Light** and the two **Material**
//! themes paint the same workbench from a light or a Material 3 palette.
//! **Sheikah Slate** is modelled on the Sheikah Slate from Breath of the Wild,
//! and **Windows 9x** is the classic silver-and-navy desktop look.
//! **System** maps the desktop's palette to the same GPUI Kit tokens. Every
//! theme keeps the workbench's layout, font stack and backdrop controls.
//!
//! The font stack is the other half of the theme: GPUI resolves an explicit
//! fallback *chain* per family (egui picked a fallback face per codepoint), so
//! each theme names a system family with the platform's CJK faces behind it.
//! No font data is embedded; a missing family falls through to the next one.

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
    FluentLight,
    MaterialLight,
    MaterialDark,
    SheikahSlate,
    Windows9x,
    System,
}

impl Kind {
    /// Every theme, in the order the picker lists them.
    pub const ALL: [Kind; 7] = [
        Kind::FluentDark,
        Kind::FluentLight,
        Kind::MaterialLight,
        Kind::MaterialDark,
        Kind::SheikahSlate,
        Kind::Windows9x,
        Kind::System,
    ];

    /// The theme's English name, as the state file spells it.
    pub fn name(self) -> &'static str {
        match self {
            Kind::FluentDark => "Fluent Dark",
            Kind::FluentLight => "Fluent Light",
            Kind::MaterialLight => "Material Light",
            Kind::MaterialDark => "Material Dark",
            Kind::SheikahSlate => "Sheikah Slate",
            Kind::Windows9x => "Windows 9x",
            Kind::System => "System",
        }
    }

    pub fn localization_key(self) -> &'static str {
        match self {
            Kind::FluentDark => "Settings_Theme_Fluent_Dark",
            Kind::FluentLight => "Settings_Theme_Fluent_Light",
            Kind::MaterialLight => "Settings_Theme_Material_Light",
            Kind::MaterialDark => "Settings_Theme_Material_Dark",
            Kind::SheikahSlate => "Settings_Theme_Sheikah_Slate",
            Kind::Windows9x => "Settings_Theme_Windows_9x",
            Kind::System => "Settings_Theme_System",
        }
    }

    /// A name this build does not know falls back to the default theme, so a
    /// state file written by another build still opens.
    pub fn from_name(name: &str) -> Kind {
        match name {
            "Fluent Light" => Kind::FluentLight,
            "Material Light" => Kind::MaterialLight,
            "Material Dark" => Kind::MaterialDark,
            "Sheikah Slate" => Kind::SheikahSlate,
            "Windows 9x" => Kind::Windows9x,
            "System" => Kind::System,
            _ => Kind::FluentDark,
        }
    }

    /// System falls back to the Fluent palette if it can't be mapped.
    pub fn palette(self) -> Palette {
        match self {
            Kind::FluentDark | Kind::System => FLUENT,
            Kind::FluentLight => FLUENT_LIGHT,
            Kind::MaterialLight => MATERIAL_LIGHT,
            Kind::MaterialDark => MATERIAL_DARK,
            Kind::SheikahSlate => SHEIKAH,
            Kind::Windows9x => WINDOWS_9X,
        }
    }

    /// The system families the theme asks for, in preference order. Nothing is
    /// embedded: the first installed family wins, and the system UI font is
    /// always the last resort.
    pub fn font_candidates(self) -> &'static [&'static str] {
        match self {
            Kind::MaterialLight | Kind::MaterialDark => &["Roboto", ".SystemUIFont"],
            Kind::Windows9x => &["Tahoma", ".SystemUIFont"],
            _ => &[".SystemUIFont"],
        }
    }

    /// The toolkit's mode, loaded before the palette is applied. System takes
    /// the mode from the desktop instead.
    pub fn mode(self) -> ThemeMode {
        match self {
            Kind::FluentDark | Kind::MaterialDark | Kind::SheikahSlate | Kind::System => {
                ThemeMode::Dark
            }
            Kind::FluentLight | Kind::MaterialLight | Kind::Windows9x => ThemeMode::Light,
        }
    }

    /// Whether the theme draws the toolkit's soft shadows.
    pub fn shadow(self) -> bool {
        !matches!(self, Kind::Windows9x)
    }

    pub fn radius(self) -> f32 {
        match self {
            Kind::FluentDark | Kind::FluentLight | Kind::System => 6.,
            Kind::MaterialLight | Kind::MaterialDark => 12.,
            Kind::SheikahSlate => 2.,
            Kind::Windows9x => 0.,
        }
    }

    pub fn radius_lg(self) -> f32 {
        match self {
            Kind::FluentDark | Kind::FluentLight | Kind::System => 10.,
            Kind::MaterialLight | Kind::MaterialDark => 28.,
            Kind::SheikahSlate => 4.,
            Kind::Windows9x => 0.,
        }
    }

    /// The Sheikah ground grid's color, or `None` for the other themes.
    pub fn grid(self) -> Option<Hsla> {
        match self {
            Kind::SheikahSlate => Some(color(0x162832)),
            _ => None,
        }
    }

    /// The theme's selection and data colors.
    fn data(self) -> DataColors {
        match self {
            Kind::FluentDark | Kind::System => FLUENT_DATA,
            Kind::FluentLight => FLUENT_LIGHT_DATA,
            Kind::MaterialLight => MATERIAL_LIGHT_DATA,
            Kind::MaterialDark => MATERIAL_DARK_DATA,
            Kind::SheikahSlate => SHEIKAH_DATA,
            Kind::Windows9x => WINDOWS_9X_DATA,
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
    /// The text on the primary fill.
    pub on_accent: u32,
    /// The text on the secondary fill.
    pub on_secondary: u32,
    /// The text on the active fill.
    pub on_active: u32,
    /// The text on the success fill.
    pub on_success: u32,
    /// The text on the warning fill.
    pub on_warning: u32,
    /// The text on the danger fill.
    pub on_danger: u32,
    pub accent: u32,
    pub accent_hover: u32,
    /// The fill for selected and active controls.
    pub active: u32,
    pub accent_deep: u32,
    /// The input border, and the dark themes' field background.
    pub input: u32,
    pub selection: u32,
    pub progress: u32,
    pub link: u32,
    pub success: u32,
    pub warning: u32,
    pub danger: u32,
}

/// Fluent's muted accent frames content; `FLUENT_DATA` supplies the saturated
/// selection and data colors.
const FLUENT: Palette = Palette {
    background: 0x14171B,
    surface: 0x20252B,
    surface_alt: 0x2A3138,
    surface_hover: 0x38434D,
    border: 0x343C46,
    foreground: 0xE3EAF0,
    muted: 0xA7B4C0,
    on_accent: 0x0C1116,
    on_secondary: 0xF4F9FC,
    on_active: 0xF4F9FC,
    on_success: 0x0C1116,
    on_warning: 0x14171B,
    on_danger: 0x0C1116,
    accent: 0x2CA0D1,
    accent_hover: 0x44B0DD,
    active: 0x1D6785,
    accent_deep: 0x17495E,
    input: 0x0C1116,
    selection: 0x04719E,
    progress: 0x1D6785,
    link: 0x44B0DD,
    success: 0x48C78E,
    warning: 0xE3B341,
    danger: 0xF06A6A,
};

/// Fluent's light palette: the same blue on Windows' light neutral surfaces.
const FLUENT_LIGHT: Palette = Palette {
    background: 0xF3F3F3,
    surface: 0xFFFFFF,
    surface_alt: 0xF6F6F6,
    surface_hover: 0xE9E9E9,
    border: 0xD6D6D6,
    foreground: 0x1B1B1B,
    muted: 0x5C5C5C,
    on_accent: 0xFFFFFF,
    on_secondary: 0x1B1B1B,
    on_active: 0x005494,
    on_success: 0xFFFFFF,
    on_warning: 0x1B1B1B,
    on_danger: 0xFFFFFF,
    accent: 0x0078D4,
    accent_hover: 0x2B88D8,
    active: 0xD0E4F5,
    accent_deep: 0x003E6B,
    input: 0xA6A6A6,
    selection: 0x0078D4,
    progress: 0x0078D4,
    link: 0x0067C0,
    success: 0x107C10,
    warning: 0xEAA300,
    danger: 0xC42B1C,
};

/// Material 3's baseline light scheme, with the surface containers as the
/// panel and field backgrounds.
const MATERIAL_LIGHT: Palette = Palette {
    background: 0xFEF7FF,
    surface: 0xF7F2FA,
    surface_alt: 0xF3EDF7,
    surface_hover: 0xECE6F0,
    border: 0xCAC4D0,
    foreground: 0x1D1B20,
    muted: 0x49454F,
    on_accent: 0xFFFFFF,
    on_secondary: 0x4A4459,
    on_active: 0x21005D,
    on_success: 0xFFFFFF,
    on_warning: 0xFFFFFF,
    on_danger: 0xFFFFFF,
    accent: 0x6750A4,
    accent_hover: 0x8069B4,
    active: 0xEADDFF,
    accent_deep: 0xD0BCFF,
    input: 0x79747E,
    selection: 0x6750A4,
    progress: 0x6750A4,
    link: 0x6750A4,
    success: 0x006C4E,
    warning: 0x974800,
    danger: 0xB3261E,
};

/// Material 3's baseline dark scheme.
const MATERIAL_DARK: Palette = Palette {
    background: 0x141218,
    surface: 0x1D192B,
    surface_alt: 0x211F26,
    surface_hover: 0x2B2930,
    border: 0x49454F,
    foreground: 0xE6E0E9,
    muted: 0xCAC4D0,
    on_accent: 0x381E72,
    on_secondary: 0xE8DEF8,
    on_active: 0xEADDFF,
    on_success: 0x003824,
    on_warning: 0x462A00,
    on_danger: 0x601410,
    accent: 0xD0BCFF,
    accent_hover: 0xEADDFF,
    active: 0x4A4458,
    accent_deep: 0x332D41,
    input: 0x938F99,
    selection: 0x6750A4,
    progress: 0xD0BCFF,
    link: 0xD0BCFF,
    success: 0x8CD6AF,
    warning: 0xFFB95C,
    danger: 0xF2B8B5,
};

/// Sheikah's dark, desaturated ground, cyan live color, and quiet stone borders.
const SHEIKAH: Palette = Palette {
    background: 0x070D12,
    surface: 0x0D181F,
    surface_alt: 0x111F27,
    surface_hover: 0x182B34,
    border: 0x454137,
    foreground: 0xD5E5EA,
    muted: 0x8299A3,
    on_accent: 0x060F17,
    on_secondary: 0xEAFBFF,
    on_active: 0xEAFBFF,
    on_success: 0x060F17,
    on_warning: 0x070D12,
    on_danger: 0x060F17,
    accent: 0x38D4FF,
    accent_hover: 0x6FE3FF,
    active: 0x17414E,
    accent_deep: 0x11485C,
    input: 0x050B0F,
    selection: 0x102F3A,
    progress: 0x17708C,
    link: 0x6FE3FF,
    success: 0x35E8B9,
    warning: 0xF5B83D,
    danger: 0xFF6B6B,
};

/// The classic desktop: silver surfaces, navy selection, and a teal accent.
const WINDOWS_9X: Palette = Palette {
    background: 0xC0C0C0,
    surface: 0xC0C0C0,
    surface_alt: 0xDFDFDF,
    surface_hover: 0xE9E9E9,
    border: 0x808080,
    foreground: 0x000000,
    muted: 0x6A6A6A,
    on_accent: 0xFFFFFF,
    on_secondary: 0x000000,
    on_active: 0x000000,
    on_success: 0xFFFFFF,
    on_warning: 0x000000,
    on_danger: 0xFFFFFF,
    accent: 0x000080,
    accent_hover: 0x1084D0,
    active: 0xDFDFDF,
    accent_deep: 0x000040,
    input: 0x808080,
    selection: 0x000080,
    progress: 0x000080,
    link: 0x0000FF,
    success: 0x008000,
    warning: 0x808000,
    danger: 0xAA0000,
};

/// Fluent's selection/data ramp, lightest first. The accent is separate.
const FLUENT_DATA: DataColors = DataColors {
    chart: [0x98D3EB, 0x51BEEC, 0x0DADF0, 0x0688BE, 0x025173],
    active_border: 0x089BD8,
    highlight: 0x51BEEC,
    drag: 0x0688BE,
};

/// The light counterpart of Fluent's ramp, for the light surfaces.
const FLUENT_LIGHT_DATA: DataColors = DataColors {
    chart: [0x9CD3F5, 0x5FB6E9, 0x2A93D4, 0x0078D4, 0x005494],
    active_border: 0x0078D4,
    highlight: 0x0067C0,
    drag: 0x005494,
};

/// Material's data colors follow its roles: primary, tertiary, success,
/// warning, and the neutral on-surface variant.
const MATERIAL_LIGHT_DATA: DataColors = DataColors {
    chart: [0x6750A4, 0x7D5260, 0x006C4E, 0x974800, 0x625B71],
    active_border: 0x6750A4,
    highlight: 0x6750A4,
    drag: 0xD0BCFF,
};

/// The dark counterpart of Material's roles.
const MATERIAL_DARK_DATA: DataColors = DataColors {
    chart: [0xD0BCFF, 0xEFB8C8, 0x8CD6AF, 0xFFB95C, 0xCAC4D0],
    active_border: 0xD0BCFF,
    highlight: 0xD0BCFF,
    drag: 0x4A4458,
};

/// Sheikah's cyan selection/data ramp, lightest first.
const SHEIKAH_DATA: DataColors = DataColors {
    chart: [0xA8E9FF, 0x6FDCFF, 0x38D4FF, 0x1AA8D6, 0x0B6E96],
    active_border: 0x2FC3EE,
    highlight: 0x7FE4FF,
    drag: 0x1AA8D6,
};

/// The classic desktop's sixteen-color palette, in the order the charts use.
const WINDOWS_9X_DATA: DataColors = DataColors {
    chart: [0x000080, 0x008080, 0x008000, 0x800000, 0x808000],
    active_border: 0x000080,
    highlight: 0x000080,
    drag: 0x000040,
};

/// One ramp keeps charts, selection, drag indicators, and highlights on the
/// same family.
struct DataColors {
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

/// The classic desktop's bevel colors. Other themes draw no frame.
pub(crate) struct ClassicEdges {
    pub highlight: Hsla,
    pub face: Hsla,
    pub shadow: Hsla,
    pub frame: Hsla,
}

pub(crate) fn classic_edges(cx: &App) -> Option<ClassicEdges> {
    (current(cx) == Kind::Windows9x).then(|| {
        ClassicEdges {
            highlight: color(0xFFFFFF),
            face: color(0xDFDFDF),
            shadow: color(0x808080),
            frame: color(0x0A0A0A),
        }
    })
}

/// How a selected row is painted.
#[derive(Clone, Copy)]
pub(crate) enum Selection {
    /// The accent wash and bar; the text keeps its color.
    AccentWash,
    /// A solid fill and a contrasting text color.
    Solid { fill: Hsla, foreground: Hsla },
}

/// The selection treatment for the current theme. Material uses its primary
/// container; the classic desktop uses a solid navy row.
pub(crate) fn selection(cx: &App) -> Selection {
    match current(cx) {
        Kind::MaterialLight => {
            Selection::Solid {
                fill: color(0xEADDFF),
                foreground: color(0x21005D),
            }
        }
        Kind::MaterialDark => {
            Selection::Solid {
                fill: color(0x4A4458),
                foreground: color(0xEADDFF),
            }
        }
        Kind::Windows9x => {
            Selection::Solid {
                fill: color(0x000080),
                foreground: color(0xFFFFFF),
            }
        }
        _ => Selection::AccentWash,
    }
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

/// The first of the theme's candidate families that the text system actually
/// has. GPUI cannot shape text from a family that isn't installed, so a retro
/// name that resolves to nothing must not reach the toolkit's theme.
fn resolve_font_family(kind: Kind, cx: &App) -> gpui_kit::SharedString {
    let installed = cx.text_system().all_font_names();
    kind.font_candidates()
        .iter()
        .find(|name| installed.iter().any(|candidate| candidate == *name))
        .copied()
        .unwrap_or(".SystemUIFont")
        .into()
}

/// The UI font: the theme's system family, with the platform's CJK faces and
/// the system UI font behind it. No faces are embedded; a family the platform
/// doesn't have falls through to the next one.
pub fn ui_font(cx: &App) -> Font {
    let kind = current(cx);
    let family = resolve_font_family(kind, cx);
    let mut fallbacks = Vec::new();
    if kind == Kind::Windows9x {
        fallbacks.push("Tahoma".to_string());
    }
    #[cfg(target_os = "windows")]
    fallbacks.extend(["Microsoft YaHei UI", "Yu Gothic UI", "Malgun Gothic"].map(str::to_string));
    #[cfg(target_os = "macos")]
    fallbacks.extend(["PingFang SC", "Hiragino Sans"].map(str::to_string));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    fallbacks
        .extend(["Noto Sans CJK SC", "Noto Sans CJK JP", "WenQuanYi Zen Hei"].map(str::to_string));
    fallbacks.push(".SystemUIFont".to_string());
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(fallbacks)),
        ..font(family)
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
    let mode = match (&system, kind) {
        (Some(system), _) => system.theme.mode,
        (None, Kind::System) => ThemeMode::Dark,
        (None, kind) => kind.mode(),
    };
    Theme::change(mode, None, cx);

    if let Some(SystemPalette { theme: system, .. }) = system {
        let font_family = resolve_font_family(Kind::System, cx);
        Theme::update(cx, |theme| {
            theme.colors = system.colors;
            theme.tokens = system.tokens;
            theme.radius = system.radius;
            theme.radius_lg = system.radius_lg;
            theme.font_family = font_family;
        });
    } else {
        apply_builtin_palette(kind, cx);
    }
    apply_window_opacity(opacity, cx);
    apply_font_scale(scale, cx);
}

fn apply_builtin_palette(kind: Kind, cx: &mut App) {
    let font_family = resolve_font_family(kind, cx);
    Theme::update(cx, |theme| {
        theme.font_family = font_family;
        theme.radius = gpui_kit::px(kind.radius());
        theme.radius_lg = gpui_kit::px(kind.radius_lg());
        theme.shadow = kind.shadow();
        theme.focus_ring = true;

        let palette = kind.palette();
        let background = color(palette.background);
        let surface = color(palette.surface);
        let surface_alt = color(palette.surface_alt);
        let surface_hover = color(palette.surface_hover);
        let border = color(palette.border);
        let foreground = color(palette.foreground);
        let muted = color(palette.muted);
        let on_accent = color(palette.on_accent);
        let on_secondary = color(palette.on_secondary);
        let on_active = color(palette.on_active);
        let accent = color(palette.accent);
        let accent_hover = color(palette.accent_hover);
        let active = color(palette.active);
        let accent_deep = color(palette.accent_deep);
        let input = color(palette.input);
        let danger = color(palette.danger);

        let colors = &mut theme.colors;
        colors.background = background;
        colors.foreground = foreground;
        colors.border = border;
        colors.accent = accent;
        colors.accent_foreground = on_accent;

        colors.primary = accent;
        colors.primary_hover = accent_hover;
        colors.primary_active = accent_deep;
        colors.primary_foreground = on_accent;

        colors.secondary = surface_alt;
        colors.secondary_hover = surface_hover;
        colors.secondary_active = active;
        colors.secondary_foreground = on_secondary;

        colors.button = surface_alt;
        colors.button_hover = surface_hover;
        colors.button_active = active;
        colors.button_foreground = on_secondary;
        colors.button_primary = accent;
        colors.button_primary_hover = accent_hover;
        colors.button_primary_active = accent_deep;
        colors.button_primary_foreground = on_accent;
        colors.button_secondary = surface_alt;
        colors.button_secondary_hover = surface_hover;
        colors.button_secondary_active = active;
        colors.button_secondary_foreground = on_secondary;

        colors.button_danger = danger.alpha(0.16);
        colors.button_danger_foreground = danger;
        colors.button_danger_hover = danger.alpha(0.26);
        colors.button_danger_active = danger.alpha(0.36);

        colors.input = input;
        colors.muted = surface;
        colors.muted_foreground = muted;
        colors.popover = surface_alt;
        colors.popover_foreground = foreground;
        colors.sidebar_border = border;
        colors.sidebar_foreground = foreground;
        colors.sidebar_accent = accent;

        colors.list_hover = surface;
        colors.list_active = active;
        colors.list_even = surface;
        colors.list_head = surface_alt;

        colors.table_hover = surface;
        colors.table_active = active;
        colors.table_active_border = accent;
        colors.table_head = surface_alt;
        colors.table_head_foreground = foreground;
        colors.table_row_border = border;

        colors.tab_foreground = muted;
        colors.tab_active = active;
        colors.tab_active_foreground = on_active;

        colors.title_bar_border = border;
        colors.status_bar_border = border;
        colors.selection = color(palette.selection);
        colors.link = color(palette.link);
        colors.link_hover = accent_hover;
        colors.link_active = accent;
        colors.ring = accent;

        let data = kind.data();
        colors.chart_1 = color(data.chart[0]);
        colors.chart_2 = color(data.chart[1]);
        colors.chart_3 = color(data.chart[2]);
        colors.chart_4 = color(data.chart[3]);
        colors.chart_5 = color(data.chart[4]);
        colors.list_active_border = color(data.active_border);
        colors.table_active_border = color(data.active_border);
        colors.list_highlight_foreground = color(data.highlight);
        colors.drag_border = color(data.drag);
        // The drop target is a wash, so what is under it stays visible.
        colors.drop_target = color(data.drag).alpha(0.22);

        colors.success = color(palette.success);
        colors.success_foreground = color(palette.on_success);
        colors.warning = color(palette.warning);
        colors.warning_foreground = color(palette.on_warning);
        colors.danger = danger;
        colors.danger_foreground = color(palette.on_danger);
        colors.info = accent;
        colors.info_foreground = on_accent;

        colors.switch = surface_alt;
        colors.switch_thumb = accent;
        // Hide the track; only the thumb paints over the content's right edge.
        colors.scrollbar = border.alpha(0.);
        colors.scrollbar_thumb = muted.alpha(0.65);
        colors.scrollbar_thumb_hover = muted;
        if kind == Kind::Windows9x {
            // The classic scrollbar has a silver track and a button-face thumb.
            colors.scrollbar = color(0xC0C0C0);
            colors.scrollbar_thumb = color(0xDFDFDF);
            colors.scrollbar_thumb_hover = color(0xFFFFFF);
        }
        colors.overlay = background.alpha(0.72);
        colors.progress_bar = color(palette.progress);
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
    // `clamp` passes NaN through, so a non-finite value is refused and the
    // current surfaces stay as they are.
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
    let classic = current(cx) == Kind::Windows9x;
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
        // The classic desktop's list and table are white sunken fields, not a
        // transparent wash over the silver ground.
        colors.list = if classic { color(0xFFFFFF) } else { clear };
        colors.tab = clear;
        colors.tab_bar = clear;
        colors.title_bar = clear;
        colors.status_bar = clear;
        colors.table = if classic { color(0xFFFFFF) } else { clear };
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
                assert_eq!(theme.font_family.as_ref(), ".SystemUIFont");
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
        for kind in Kind::ALL.into_iter().filter(|kind| *kind != Kind::System) {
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
    fn the_sheikah_grid_stays_behind_the_chrome(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| apply(Kind::SheikahSlate, 1., backdrop::DEFAULT_OPACITY, cx));

        let grid = Kind::SheikahSlate.grid().expect("the Sheikah ground grid");
        let ground = color(SHEIKAH.background);
        let contrast = srgb(grid).contrast_ratio(srgb(ground));
        assert!(
            contrast < 1.5,
            "the decorative grid must not compete with the interface: {contrast}"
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
        let anchor = color(SHEIKAH_DATA.chart[4]);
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
        assert_eq!(colors.drop_target, color(SHEIKAH_DATA.drag).alpha(0.22));
    }

    #[gpui_kit::test]
    fn every_theme_loads_the_mode_it_asks_for(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for (kind, mode) in [
            (Kind::FluentDark, ThemeMode::Dark),
            (Kind::FluentLight, ThemeMode::Light),
            (Kind::MaterialLight, ThemeMode::Light),
            (Kind::MaterialDark, ThemeMode::Dark),
            (Kind::SheikahSlate, ThemeMode::Dark),
            (Kind::Windows9x, ThemeMode::Light),
        ] {
            cx.update(|cx| apply(kind, 1., backdrop::DEFAULT_OPACITY, cx));
            assert_eq!(
                cx.update(|cx| Theme::global(cx).mode),
                mode,
                "{kind:?} has to load as a {mode:?} theme"
            );
        }
    }

    #[gpui_kit::test]
    fn the_classic_theme_is_square_and_shadowless(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        cx.update(|cx| apply(Kind::Windows9x, 1., backdrop::DEFAULT_OPACITY, cx));

        let theme = cx.update(|cx| Theme::global(cx).clone());
        assert_eq!(theme.radius, px(0.));
        assert_eq!(theme.radius_lg, px(0.));
        assert!(!theme.shadow, "the classic desktop draws no soft shadows");
        assert_eq!(theme.colors.background, color(WINDOWS_9X.background));
        assert_eq!(theme.colors.accent, color(WINDOWS_9X.accent));
    }

    #[gpui_kit::test]
    fn the_new_themes_use_their_own_shape_and_type(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for kind in [Kind::MaterialLight, Kind::MaterialDark] {
            cx.update(|cx| apply(kind, 1., backdrop::DEFAULT_OPACITY, cx));
            let theme = cx.update(|cx| Theme::global(cx).clone());
            assert_eq!(theme.radius, px(12.), "{kind:?} card radius");
            assert_eq!(theme.radius_lg, px(28.), "{kind:?} dialog radius");
            assert!(
                kind.font_candidates().contains(&theme.font_family.as_ref()),
                "{kind:?} resolved to an unexpected family: {}",
                theme.font_family
            );
        }
        cx.update(|cx| apply(Kind::Windows9x, 1., backdrop::DEFAULT_OPACITY, cx));
        let family = cx.update(|cx| Theme::global(cx).font_family.clone());
        assert!(
            Kind::Windows9x.font_candidates().contains(&family.as_ref()),
            "the classic theme resolved to an unexpected family: {family}"
        );
    }

    #[gpui_kit::test]
    fn solid_selections_have_contrasting_text(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for kind in Kind::ALL.into_iter().filter(|kind| *kind != Kind::System) {
            cx.update(|cx| apply(kind, 1., backdrop::DEFAULT_OPACITY, cx));
            match cx.update(|cx| selection(cx)) {
                Selection::Solid { fill, foreground } => {
                    let ratio = srgb(foreground).contrast_ratio(srgb(fill));
                    assert!(
                        ratio >= 4.5,
                        "{kind:?} selection text is too faint: {ratio}"
                    );
                }
                Selection::AccentWash => {
                    assert!(
                        matches!(
                            kind,
                            Kind::FluentDark | Kind::FluentLight | Kind::SheikahSlate
                        ),
                        "{kind:?} unexpectedly uses the accent wash"
                    )
                }
            }
        }
    }

    #[gpui_kit::test]
    fn only_the_classic_theme_draws_a_frame(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for kind in Kind::ALL {
            cx.update(|cx| apply(kind, 1., backdrop::DEFAULT_OPACITY, cx));
            assert_eq!(
                cx.update(|cx| classic_edges(cx).is_some()),
                kind == Kind::Windows9x,
                "{kind:?} has the wrong classic frame"
            );
        }
    }

    #[gpui_kit::test]
    fn every_theme_keeps_its_text_readable(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for kind in Kind::ALL.into_iter().filter(|kind| *kind != Kind::System) {
            cx.update(|cx| apply(kind, 1., backdrop::DEFAULT_OPACITY, cx));
            let colors = cx.update(|cx| Theme::global(cx).colors);
            let pairs = [
                ("primary", colors.primary, colors.primary_foreground),
                ("secondary", colors.secondary, colors.secondary_foreground),
                ("active", colors.tab_active, colors.tab_active_foreground),
                (
                    "button active",
                    colors.button_active,
                    colors.button_foreground,
                ),
                (
                    "secondary active",
                    colors.secondary_active,
                    colors.secondary_foreground,
                ),
                (
                    "secondary button active",
                    colors.button_secondary_active,
                    colors.button_secondary_foreground,
                ),
                ("list active", colors.list_active, colors.foreground),
                ("table active", colors.table_active, colors.foreground),
                ("success", colors.success, colors.success_foreground),
                ("warning", colors.warning, colors.warning_foreground),
                ("danger", colors.danger, colors.danger_foreground),
                (
                    "table head",
                    colors.table_head,
                    colors.table_head_foreground,
                ),
            ];
            for (name, fill, text) in pairs {
                let ratio = srgb(text).contrast_ratio(srgb(fill));
                assert!(ratio >= 4.5, "{kind:?} {name} text is too faint: {ratio}");
            }
        }
    }
}
