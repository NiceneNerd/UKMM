//! Probe 5 — OS file drop.
//!
//! UKMM opens a mod when a single archive is dropped onto the window and
//! installs a batch when several are. Both paths need the dropped paths at
//! window level, so the probe hangs an `ExternalPaths` drop target off the
//! root of the window.

use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::{Context, ExternalPaths, IntoElement, Render, Window, div};

/// Collects the paths of every file dropped onto it.
#[derive(Default)]
pub struct DropProbe {
    /// The paths from the most recent drop.
    pub received: Vec<PathBuf>,
    /// How many drops have been received.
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
