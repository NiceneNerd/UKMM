//! The frosted backdrop the window asks the platform for.
//!
//! GPUI's [`WindowBackgroundAppearance::Blurred`] hands the window's
//! backdrop to the platform: macOS puts a `NSVisualEffectView` behind the
//! content, Windows draws its acrylic backdrop, and Wayland compositors blur
//! through `ext-background-effect-v1` (COSMIC's Frosted Glass) or the older
//! KDE blur protocol. The platform owns the effect — the app only says
//! *where* to blur, and paints its own surfaces translucent enough to let it
//! through.

use gpui_kit::WindowBackgroundAppearance;

/// The default opacity of the window's surfaces.
pub const DEFAULT_OPACITY: f32 = 0.5;

/// Whether the platform can blur behind a window.
///
/// macOS and Windows have native backdrop effects. X11 has no equivalent: a
/// window there would only turn translucent, with no blur to show, so it
/// stays opaque.
///
/// Wayland is not one thing: GPUI only blurs when the compositor advertises
/// `ext-background-effect-v1` or the KDE blur protocol, and with neither
/// global a "blurred" window is just translucent — the desktop would show
/// through the panels with nothing behind the text. So a Wayland session
/// counts as blur-capable only when its desktop environment is one known to
/// implement one of those protocols (COSMIC, KDE Plasma).
#[cfg(target_os = "linux")]
pub fn available() -> bool {
    let environment = gpui_kit::GraphicalEnvironment::detect();
    environment
        .wayland_display
        .as_ref()
        .is_some_and(|display| !display.is_empty() && compositor_blurs())
}

/// Whether the platform can blur behind a window.
///
/// macOS and Windows always have their native backdrop effects.
#[cfg(not(target_os = "linux"))]
pub fn available() -> bool {
    true
}

/// Whether the Wayland compositor the session runs on implements a blur
/// protocol, judging by the desktop environment it announces.
#[cfg(target_os = "linux")]
fn compositor_blurs() -> bool {
    compositor_blurs_from(
        std::env::var_os("XDG_CURRENT_DESKTOP"),
        std::env::var_os("KDE_FULL_SESSION"),
    )
}

/// The pure core of [`compositor_blurs`], with the environment as parameters
/// so a test can cover compositors without setting process-wide variables.
#[cfg(target_os = "linux")]
fn compositor_blurs_from(
    desktop: Option<std::ffi::OsString>,
    kde_full_session: Option<std::ffi::OsString>,
) -> bool {
    let desktop = desktop.unwrap_or_default().to_string_lossy().to_uppercase();
    // COSMIC implements ext-background-effect-v1; KDE Plasma implements the
    // KDE blur protocol (and ext-background-effect-v1 since Plasma 6.7).
    desktop.contains("COSMIC")
        || desktop.contains("KDE")
        || kde_full_session.as_deref() == Some(std::ffi::OsStr::new("true"))
}

/// The background appearance a window asks for.
pub fn appearance() -> WindowBackgroundAppearance {
    if available() {
        WindowBackgroundAppearance::Blurred
    } else {
        WindowBackgroundAppearance::Opaque
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::ffi::OsString;

    use super::*;

    #[test]
    fn only_blur_capable_compositors_count_as_available() {
        let cosmic = Some(OsString::from("COSMIC"));
        let kde = Some(OsString::from("KDE"));
        assert!(compositor_blurs_from(cosmic.clone(), None));
        assert!(compositor_blurs_from(kde.clone(), None));
        assert!(compositor_blurs_from(None, Some(OsString::from("true"))));
        assert!(compositor_blurs_from(Some(OsString::from("ubuntu:GNOME")), None) == false);
        assert!(compositor_blurs_from(None, None) == false);
        assert!(compositor_blurs_from(Some(OsString::from("sway")), None) == false);
        assert!(compositor_blurs_from(None, Some(OsString::from("false"))) == false);
    }
}
