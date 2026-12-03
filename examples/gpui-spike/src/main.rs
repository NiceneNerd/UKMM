//! The Stage 0 spike's native app.
//!
//! Run it on a machine with a display to exercise the parts that cannot be
//! answered headlessly: opening a real window, a real file dialog, and an
//! OS-level file drop.
//!
//! ```sh
//! cargo run -p gpui-spike
//! ```

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, IntoElement, Render, Window, WindowOptions, div, px, rgb,
};

use gpui_spike::cjk::{SAMPLE as CJK_SAMPLE, ui_font};
use gpui_spike::markdown::{MarkdownProbe, SAMPLE};
use gpui_spike::table_drag::{DropRecord, ModsDelegate, RowId};

/// The rows shown in the drag-and-drop table.
fn demo_rows() -> Vec<RowId> {
    (0..8).map(|i| RowId(i)).collect()
}

struct SpikeApp {
    table: Entity<TableState<ModsDelegate>>,
    markdown: Entity<MarkdownProbe>,
    drops: Rc<RefCell<Vec<DropRecord>>>,
    dropped: Rc<RefCell<Vec<PathBuf>>>,
    status: Rc<RefCell<String>>,
}

impl Render for SpikeApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let drops = self.drops.clone();
        let dropped = self.dropped.clone();
        let status = self.status.clone();

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            // Probe 5: a window-level drop of external files.
            .on_drop(cx.listener(move |view, paths: &gpui_kit::ExternalPaths, _window, _cx| {
                *view.dropped.borrow_mut() = paths.paths().to_vec();
            }))
            .child(
                div()
                    .h(px(300.))
                    .border_1()
                    .border_color(rgb(0x444444))
                    // Probe 4: per-row drag and drop.
                    .child(DataTable::new(&self.table)),
            )
            .child(
                div()
                    .h(px(140.))
                    .border_1()
                    .border_color(rgb(0x444444))
                    // Probe 6: Markdown.
                    .child(self.markdown.clone()),
            )
            // Probe 7b: CJK shaping through the Noto fallback chain.
            .child(
                div()
                    .id("cjk")
                    .font(ui_font())
                    .child(CJK_SAMPLE),
            )
            .child(
                gpui_kit::component::button::Button::new("open-file-dialog")
                    .label("Open file dialog (probe 2)")
                    .on_click(cx.listener(move |view, _event, _window, cx| {
                        let status = view.status.clone();
                        cx.spawn(async move |weak, cx| {
                            let picked = rfd::AsyncFileDialog::new()
                                .add_filter("Mods", &["zip", "bnp", "rar", "7z"])
                                .pick_file()
                                .await;
                            let _ = weak.update(cx, |view, _cx| {
                                *view.status.borrow_mut() = match picked {
                                    Some(file) => format!("picked {}", file.path().display()),
                                    None => "cancelled".to_string(),
                                };
                            });
                        })
                        .detach();
                        let _ = &status;
                    })),
            )
            .child(div().id("status").h(px(20.)).child(status.borrow().clone()))
            .child(div().id("drops").h(px(20.)).child(format!("drops: {:?}", drops.borrow())))
            .child(
                div()
                    .id("dropped")
                    .h(px(20.))
                    .child(format!("dropped: {:?}", dropped.borrow())),
            )
    }
}

fn main() {
    // GPUI Kit installs no logging subscriber of its own, so the application
    // owns one. `RUST_LOG=info` then shows the graphics backend it picked.
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    gpui_kit::application().run(|cx: &mut App| {
        gpui_kit::init(cx);

        // Probe 7: the Noto faces have to be registered before the first frame.
        if let Err(error) = gpui_spike::fonts::register(cx) {
            eprintln!("font registration failed: {error}");
        }
        let names = cx.text_system().all_font_names();
        eprintln!(
            "text system knows {} fonts; bundled Noto faces: {:?}",
            names.len(),
            names.iter().filter(|name| name.contains("Noto")).collect::<Vec<_>>()
        );

        let drops = Rc::new(RefCell::new(Vec::new()));
        let delegate = ModsDelegate::new(demo_rows(), drops.clone());

        gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
            let table = cx.new(|cx| TableState::new(delegate, window, cx));
            let markdown = cx.new(|_| MarkdownProbe::new(SAMPLE));
            cx.new(|_| SpikeApp {
                table,
                markdown,
                drops,
                dropped: Rc::new(RefCell::new(Vec::new())),
                status: Rc::new(RefCell::new("idle".to_string())),
            })
        })
        .expect("failed to open the spike window");
    });
}
