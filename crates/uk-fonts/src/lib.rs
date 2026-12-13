//! Shared Noto font data for the EGUI and GPUI frontends.
//!
//! `include-flate` compresses the font data at build time and inflates it on first use.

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

/// Family names in the same order as [`faces`], for GPUI's fallback chain.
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
