//! Probe 5: receives window-level OS file drops as `ExternalPaths`.

use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::{Context, ExternalPaths, IntoElement, Render, Window, div};

#[derive(Default)]
pub struct DropProbe {
    pub received: Vec<PathBuf>,
    pub count: usize,
}

impl Render for DropProbe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("drop-zone")
            .size_full()
            .on_drop(cx.listener(|view, paths: &ExternalPaths, _window, _cx| {
                view.received = paths.paths().to_vec();
                view.count += 1;
            }))
    }
}
