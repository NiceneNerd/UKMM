//! Probe 2 — native file dialogs.
//!
//! GPUI Kit has no native file dialog, so UKMM keeps `rfd`. The EGUI frontend
//! calls `rfd::FileDialog`, which blocks the thread until the user answers;
//! under GPUI that would freeze the window. The async API is the answer, but
//! only if the GPUI dispatcher keeps running while the dialog is open.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::{Context, IntoElement, Render, Task, Window, div};

/// A repeating ticker, used to prove the foreground executor keeps making
/// progress while something else is pending.
pub struct DispatcherProbe {
    /// The number of ticks so far.
    pub ticks: Rc<Cell<usize>>,
    _task: Task<()>,
}

impl DispatcherProbe {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let ticks = Rc::new(Cell::new(0));
        let task = cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(10)).await;
                let Ok(()) = weak.update(cx, |view, _cx| {
                    view.ticks.set(view.ticks.get() + 1);
                }) else {
                    break;
                };
            }
        });
        Self { ticks, _task: task }
    }
}

impl Render for DispatcherProbe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().id("dispatcher").size_full()
    }
}

/// Opens the real `rfd` async file dialog and records how it ended.
///
/// `rfd`'s async API reports "cancelled" and "failed" the same way — a
/// `None` — so the probe records the path when one was chosen.
pub struct DialogProbe {
    /// `None` until the dialog resolves; the inner `None` means no file.
    pub outcome: Rc<RefCell<Option<Option<PathBuf>>>>,
    _task: Task<()>,
}

impl DialogProbe {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let outcome = Rc::new(RefCell::new(None));
        let sink = outcome.clone();
        let task = cx.spawn(async move |weak, cx| {
            let result = rfd::AsyncFileDialog::new()
                .add_filter("Mods", &["zip", "bnp", "rar", "7z"])
                .pick_file()
                .await
                .map(|file| file.path().to_path_buf());
            let Ok(()) = weak.update(cx, |_view, _cx| {
                *sink.borrow_mut() = Some(result);
            }) else {
                return;
            };
        });
        Self { outcome, _task: task }
    }

    /// Whether the dialog has resolved yet.
    pub fn is_resolved(&self) -> bool {
        self.outcome.borrow().is_some()
    }
}

impl Render for DialogProbe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().id("dialog").size_full()
    }
}
