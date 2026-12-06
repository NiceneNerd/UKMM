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

pub const DEFAULT_OPACITY: f32 = 0.5;

/// X11 cannot blur, so it stays opaque. On Wayland, GPUI needs
/// `ext-background-effect-v1` or the KDE blur protocol; without one, a blurred
/// window would only show the desktop through translucent panels. We therefore
/// recognize compositors known to implement either protocol (COSMIC, KDE).
#[cfg(target_os = "linux")]
pub fn available() -> bool {
    let environment = gpui_kit::GraphicalEnvironment::detect();
    environment
        .wayland_display
        .as_ref()
        .is_some_and(|display| !display.is_empty() && compositor_blurs())
}

#[cfg(not(target_os = "linux"))]
pub fn available() -> bool {
    true
}

/// Detects a blur-capable Wayland compositor from its desktop environment.
#[cfg(target_os = "linux")]
fn compositor_blurs() -> bool {
    compositor_blurs_from(
        std::env::var_os("XDG_CURRENT_DESKTOP"),
        std::env::var_os("KDE_FULL_SESSION"),
    )
}

/// Separated from environment lookup for tests.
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
        assert!(!compositor_blurs_from(
            Some(OsString::from("ubuntu:GNOME")),
            None
        ));
        assert!(!compositor_blurs_from(None, None));
        assert!(!compositor_blurs_from(Some(OsString::from("sway")), None));
        assert!(!compositor_blurs_from(None, Some(OsString::from("false"))));
    }
}
