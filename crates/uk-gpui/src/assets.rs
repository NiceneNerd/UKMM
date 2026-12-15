//! The app's asset source: GPUI Kit's icons plus the extra ones this crate uses.
//!
//! Fonts come from the system, so there is no font registration here.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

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
