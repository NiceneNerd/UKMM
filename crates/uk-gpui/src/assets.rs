//! Font registration.
//!
//! GPUI needs the raw font data before the first frame, so the faces are
//! registered during application startup rather than from a view.

use std::borrow::Cow;

use gpui_kit::{App, AssetSource, Result, SharedString};

// Icons this crate uses that gpui-kit's default `Assets` bundle omits.
gpui_kit::assets::icon_assets!(ExtraIcons, [FileArchive, CircleQuestionMark]);

/// The app's asset source: the extra icons first, then gpui-kit's defaults.
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(data) = ExtraIcons.load(path)? {
            return Ok(Some(data));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut entries = ExtraIcons.list(path)?;
        entries.extend(gpui_kit::assets::Assets.list(path)?);
        Ok(entries)
    }
}

/// Registers the bundled Noto faces; `uk-fonts` inflates them lazily.
pub fn register_fonts(cx: &mut App) {
    let faces = uk_fonts::faces();
    if let Err(error) = cx.text_system().add_fonts(faces) {
        log::error!("Failed to register the bundled fonts: {error}");
        return;
    }

    // Verify that the text system registered every family the UI references.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_extra_and_default_icons() {
        let source = AppAssets;
        for path in [
            "icons/file-archive.svg",
            "icons/circle-question-mark.svg",
            "icons/settings.svg",
        ] {
            let data = source
                .load(path)
                .unwrap_or_else(|e| panic!("{path}: {e}"))
                .unwrap_or_else(|| panic!("{path} not found"));
            assert!(
                data.starts_with(b"<svg") || data.starts_with(b"<?xml"),
                "{path}"
            );
        }
        assert!(
            source
                .list("icons/file-")
                .unwrap()
                .contains(&"icons/file-archive.svg".into())
        );
    }
}
