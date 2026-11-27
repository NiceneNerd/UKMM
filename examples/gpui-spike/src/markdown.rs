//! Probe 6 — Markdown rendering.
//!
//! `egui_commonmark` is used in exactly two places in UKMM: the mod
//! description (`src/gui/info.rs`) and the changelog (`src/gui/modals.rs`).
//! GPUI Kit's replacement is `TextView`, which parses Markdown itself.

use gpui_kit::component::text::TextView;
use gpui_kit::prelude::*;
use gpui_kit::{Context, IntoElement, Render, Window, div};

/// Renders a Markdown document.
pub struct MarkdownProbe {
    /// The Markdown source.
    pub source: String,
}

impl MarkdownProbe {
    pub fn new(source: impl Into<String>) -> Self {
        Self { source: source.into() }
    }
}

impl Render for MarkdownProbe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("markdown")
            .size_full()
            .child(TextView::markdown("markdown", self.source.clone()))
    }
}

/// A representative Markdown document: headings, emphasis, a link, a list,
/// a code fence and a table — the shapes UKMM actually renders.
pub const SAMPLE: &str = "\
# Changelog

## 0.17.3

- Fixed the *deploy* path on Wii U
- Added `rules.txt` support

See [the repository](https://github.com/NiceneNerd/UKMM) for details.

```toml
[package]
name = \"demo\"
```

| Mod | Version |
| --- | ------- |
| Example | 1.0.0 |
";
