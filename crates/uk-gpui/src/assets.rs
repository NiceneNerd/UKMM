//! Font registration.
//!
//! GPUI needs the raw font data *before* the first frame, so the faces are
//! registered in application startup rather than in a view.

use gpui_kit::App;

/// Registers the eight bundled Noto faces with GPUI's text system.
///
/// The faces are deflate-compressed in the binary and inflated on first use
/// (see `uk-fonts`), which keeps the shipped binary about 20 MiB smaller than
/// the raw TrueType files.
pub fn register_fonts(cx: &mut App) {
    let faces = uk_fonts::faces();
    if let Err(error) = cx.text_system().add_fonts(faces) {
        log::error!("Failed to register the bundled fonts: {error}");
        return;
    }

    // The bundled faces must be the ones the UI asks for by name, so check
    // that the text system really knows them.
    let installed = cx.text_system().all_font_names();
    let mut missing = Vec::new();
    for family in uk_fonts::FAMILY_NAMES {
        if !installed.iter().any(|name| name == family) && !missing.contains(&family) {
            missing.push(family);
        }
    }
    if missing.is_empty() {
        log::info!("Registered the bundled Noto faces with the GPUI text system");
    } else {
        log::error!(
            "The GPUI text system did not register the bundled font families: {}",
            missing.join(", ")
        );
    }
}
