//! Probe 3: forwards `uk-app` session events to GPUI.
//!
//! A foreground task awaits the `flume::Receiver` and calls `cx.notify()` after each event.

use gpui_kit::prelude::*;
use gpui_kit::{Context, IntoElement, Render, Task, Window, div};

pub struct BridgeProbe {
    pub sender: flume::Sender<String>,
    pub received: Vec<String>,
    /// Keeps the drain loop alive after the constructor returns.
    _task: Task<()>,
}

impl BridgeProbe {
    /// Runs the drain loop on GPUI's foreground executor and schedules a repaint after each event.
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

    pub fn len(&self) -> usize {
        self.received.len()
    }

    pub fn is_empty(&self) -> bool {
        self.received.is_empty()
    }
}

impl Render for BridgeProbe {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().id("bridge").size_full()
    }
}
