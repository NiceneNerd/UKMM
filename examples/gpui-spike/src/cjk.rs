//! Probe 7b — CJK fallback with the bundled Noto faces.
//!
//! UKMM embeds eight Noto faces (Latin regular/bold plus JP, KR and SC
//! regular/bold) and registers them with egui at startup. egui picks a
//! fallback face per codepoint; GPUI instead resolves an explicit fallback
//! chain for a font family, so the frontend has to name the JP/KR/SC faces
//! as fallbacks of the Latin one.

use gpui_kit::{Font, FontFallbacks, font};

/// The font UKMM's UI uses: Latin Noto Sans with the CJK faces as fallbacks.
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

/// The same text in the three CJK scripts UKMM's users run into.
pub const SAMPLE: &str = "日本語 한국어 中文 — こんにちは世界";
