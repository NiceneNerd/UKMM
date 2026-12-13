//! Probe 7: registers the bundled Noto faces with GPUI's text system.
//!
//! Registration must finish before the first frame so GPUI can shape Latin and CJK text.

use std::borrow::Cow;

use gpui_kit::App;

pub const NOTO_SANS_REGULAR: &[u8] =
    include_bytes!("../../../crates/uk-ui/fonts/NotoSans-Regular.ttf");
pub const NOTO_SANS_BOLD: &[u8] = include_bytes!("../../../crates/uk-ui/fonts/NotoSans-Bold.ttf");
pub const NOTO_SANS_JP_REGULAR: &[u8] =
    include_bytes!("../../../crates/uk-ui/fonts/NotoSansJP-Regular.ttf");
pub const NOTO_SANS_JP_BOLD: &[u8] =
    include_bytes!("../../../crates/uk-ui/fonts/NotoSansJP-Bold.ttf");
pub const NOTO_SANS_KR_REGULAR: &[u8] =
    include_bytes!("../../../crates/uk-ui/fonts/NotoSansKR-Regular.ttf");
pub const NOTO_SANS_KR_BOLD: &[u8] =
    include_bytes!("../../../crates/uk-ui/fonts/NotoSansKR-Bold.ttf");
pub const NOTO_SANS_SC_REGULAR: &[u8] =
    include_bytes!("../../../crates/uk-ui/fonts/NotoSansSC-Regular.ttf");
pub const NOTO_SANS_SC_BOLD: &[u8] =
    include_bytes!("../../../crates/uk-ui/fonts/NotoSansSC-Bold.ttf");

pub fn all_faces() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(NOTO_SANS_REGULAR),
        Cow::Borrowed(NOTO_SANS_BOLD),
        Cow::Borrowed(NOTO_SANS_JP_REGULAR),
        Cow::Borrowed(NOTO_SANS_JP_BOLD),
        Cow::Borrowed(NOTO_SANS_KR_REGULAR),
        Cow::Borrowed(NOTO_SANS_KR_BOLD),
        Cow::Borrowed(NOTO_SANS_SC_REGULAR),
        Cow::Borrowed(NOTO_SANS_SC_BOLD),
    ]
}

pub fn register(cx: &mut App) -> Result<(), String> {
    cx.text_system().add_fonts(all_faces()).map_err(|e| e.to_string())
}
