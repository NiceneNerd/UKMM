//! Probe 6: renders mod descriptions and changelogs with GPUI Kit's `TextView`.

use gpui_kit::component::text::TextView;
use gpui_kit::prelude::*;
use gpui_kit::{Context, IntoElement, Render, Window, div};

pub struct MarkdownProbe {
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

/// Sample containing the Markdown constructs used by mod descriptions and changelogs.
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
