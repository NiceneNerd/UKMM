//! Probe 3 — the session event bridge.
//!
//! `uk-app` publishes events on a `flume::Receiver`. The EGUI frontend drains
//! that channel once per frame and calls `request_repaint()`. GPUI has no
//! frame loop to poll from, so the bridge has to be a foreground task that
//! awaits the channel and pokes the UI entity when something arrives.

use gpui_kit::prelude::*;
use gpui_kit::{Context, IntoElement, Render, Task, Window, div};

/// Receives events on a flume channel and pushes them into the UI entity.
pub struct BridgeProbe {
    /// The sender half, so a test (or the IPC thread) can feed the channel.
    pub sender: flume::Sender<String>,
    /// Everything the bridge has delivered so far.
    pub received: Vec<String>,
    /// Held so the task is not cancelled when the constructor returns.
    _task: Task<()>,
}

impl BridgeProbe {
    /// Starts the bridge.
    ///
    /// `cx.spawn` runs the drain loop on GPUI's foreground executor, so
    /// `flume::Receiver::recv_async` is awaited there directly — no polling,
    /// no per-frame drain, and `cx.notify()` is what schedules the repaint.
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (sender, receiver) = flume::unbounded::<String>();
        let task = cx.spawn(async move |weak, cx| {
            while let Ok(message) = receiver.recv_async().await {
                let Ok(()) = weak.update(cx, |view, cx| {
                    view.received.push(message);
                    cx.notify();
                }) else {
                    break;
                };
            }
        });
        Self { sender, received: Vec::new(), _task: task }
    }

    /// The number of events delivered so far.
    pub fn len(&self) -> usize {
        self.received.len()
    }

    /// Whether the bridge has delivered nothing yet.
    pub fn is_empty(&self) -> bool {
        self.received.is_empty()
    }
}

impl Render for BridgeProbe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().id("bridge").size_full()
    }
}
