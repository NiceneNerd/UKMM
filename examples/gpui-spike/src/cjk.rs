//! Probe 7b: CJK fallback with the bundled Noto faces.
//!
//! GPUI resolves an explicit fallback chain per family, unlike egui's per-codepoint fallback.

use gpui_kit::{Font, FontFallbacks, font};

pub fn ui_font() -> Font {
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(vec![
            "Noto Sans JP".to_string(),
            "Noto Sans KR".to_string(),
            "Noto Sans SC".to_string(),
        ])),
        ..font("Noto Sans")
    }
}

/// Sample text covering Japanese, Korean, and Simplified Chinese.
pub const SAMPLE: &str = "日本語 한국어 中文 — こんにちは世界";
