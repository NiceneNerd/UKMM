//! The Noto faces UKMM ships.
//!
//! The faces live in their own crate so that both frontends can use them
//! without embedding a second copy: the legacy EGUI frontend registers them
//! with egui, the GPUI frontend registers them with GPUI's text system, and
//! the release build ships both frontends in one binary.
//!
//! The font data is deflate-compressed at build time by `include-flate` and
//! inflated on first use, which keeps the shipped binary about 20 MiB smaller
//! than the raw TrueType files.

use std::borrow::Cow;

use include_flate::flate;

flate!(pub static NOTO_SANS_REGULAR: [u8] from "fonts/NotoSans-Regular.ttf");
flate!(pub static NOTO_SANS_BOLD: [u8] from "fonts/NotoSans-Bold.ttf");
flate!(pub static NOTO_SANS_JP_REGULAR: [u8] from "fonts/NotoSansJP-Regular.ttf");
flate!(pub static NOTO_SANS_JP_BOLD: [u8] from "fonts/NotoSansJP-Bold.ttf");
flate!(pub static NOTO_SANS_KR_REGULAR: [u8] from "fonts/NotoSansKR-Regular.ttf");
flate!(pub static NOTO_SANS_KR_BOLD: [u8] from "fonts/NotoSansKR-Bold.ttf");
flate!(pub static NOTO_SANS_SC_REGULAR: [u8] from "fonts/NotoSansSC-Regular.ttf");
flate!(pub static NOTO_SANS_SC_BOLD: [u8] from "fonts/NotoSansSC-Bold.ttf");
flate!(pub static NOTO_SANS_ARABIC_REGULAR: [u8] from "fonts/NotoSansArabic-Regular.ttf");
flate!(pub static NOTO_SANS_ARABIC_BOLD: [u8] from "fonts/NotoSansArabic-Bold.ttf");

/// Every bundled face, in the order the frontends register them.
///
/// The bytes are inflated lazily, the first time this is called.
pub fn faces() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(NOTO_SANS_REGULAR.as_slice()),
        Cow::Borrowed(NOTO_SANS_BOLD.as_slice()),
        Cow::Borrowed(NOTO_SANS_JP_REGULAR.as_slice()),
        Cow::Borrowed(NOTO_SANS_JP_BOLD.as_slice()),
        Cow::Borrowed(NOTO_SANS_KR_REGULAR.as_slice()),
        Cow::Borrowed(NOTO_SANS_KR_BOLD.as_slice()),
        Cow::Borrowed(NOTO_SANS_SC_REGULAR.as_slice()),
        Cow::Borrowed(NOTO_SANS_SC_BOLD.as_slice()),
        Cow::Borrowed(NOTO_SANS_ARABIC_REGULAR.as_slice()),
        Cow::Borrowed(NOTO_SANS_ARABIC_BOLD.as_slice()),
    ]
}

/// The family names of the bundled faces, in the same order as [`faces`].
///
/// GPUI resolves a fallback *chain* per family, so the frontend needs the
/// names to build one.
pub const FAMILY_NAMES: [&str; 10] = [
    "Noto Sans",
    "Noto Sans",
    "Noto Sans JP",
    "Noto Sans JP",
    "Noto Sans KR",
    "Noto Sans KR",
    "Noto Sans SC",
    "Noto Sans SC",
    "Noto Sans Arabic",
    "Noto Sans Arabic",
];
