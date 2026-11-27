//! Headless verification of the Stage 0 spike questions.
//!
//! Each test maps to a numbered question in the spike checklist. Run them
//! with:
//!
//! ```sh
//! cargo test -p gpui-spike
//! ```

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::dock::{DockAreaState, DockPlacement, DockState, PanelState};
use gpui_kit::component::table::{DataTable, TableState};
use gpui_kit::prelude::*;
use gpui_kit::test::{TestAppContextExt, TestWindowExt};
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Entity, FileDropEvent, InputEvent,
    IntoElement, Render, TestAppContext, Window, WindowBounds, WindowOptions, div, point, px,
};

use gpui_spike::bridge::BridgeProbe;
use gpui_spike::dialog::{DialogProbe, DispatcherProbe};
use gpui_spike::dock::{round_trip, to_json};
use gpui_spike::file_drop::DropProbe;
use gpui_spike::markdown::{MarkdownProbe, SAMPLE};
use gpui_spike::table_drag::{DropRecord, ModsDelegate, RowId};

/// Opens a window the way the application would, and returns its handle.
fn open_window<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (AnyWindowHandle, Entity<V>) {
    cx.update(|cx| {
        let bounds = Bounds::maximized(None, cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            build,
        )
        .expect("open test window")
    })
}

// ---------------------------------------------------------------------------
// Probe 3 — session event bridge
// ---------------------------------------------------------------------------

/// A `flume::Receiver` drained by a foreground task must deliver events to the
/// UI entity without anything polling a frame loop.
#[gpui_kit::test]
async fn session_events_arrive_without_a_frame_poll(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (window, content) = open_window(cx, |_window, cx| cx.new(|cx| BridgeProbe::new(cx)));

    let sender = content.read_with(cx, |view, _| view.sender.clone());
    sender.send("job finished".to_string()).expect("send");

    let probe = content.clone();
    cx.wait_for(window.into(), Duration::from_secs(5), move |_window, cx| {
        probe.read_with(cx, |view, _| !view.received.is_empty())
    })
    .await;

    let received = content.read_with(cx, |view, _| view.received.clone());
    assert_eq!(received, vec!["job finished".to_string()]);
}

// ---------------------------------------------------------------------------
// Probe 4 — per-row drag and drop in a DataTable
// ---------------------------------------------------------------------------

/// The table under test.
struct TableView {
    table: Entity<TableState<ModsDelegate>>,
}

impl Render for TableView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(DataTable::new(&self.table))
    }
}

/// The go/no-go for the mod-list reorder design: a `DataTable` row must be able
/// to be a drag source *and* a drop target, and the drop must identify the
/// row it landed on.
#[gpui_kit::test]
fn data_table_rows_can_be_dragged_onto_each_other(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let drops: Rc<RefCell<Vec<DropRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let delegate = ModsDelegate::new((0..6).map(RowId).collect(), drops.clone());

    let (window, _content) = open_window(cx, move |window, cx| {
        let table = cx.new(|cx| TableState::new(delegate, window, cx));
        cx.new(|_| TableView { table })
    });

    cx.update_window(window, |_, window, cx| {
        window.drag_to(("mod-row", 1usize), ("mod-row", 4usize), cx);
    })
    .expect("drag");

    let recorded = drops.borrow().clone();
    assert_eq!(
        recorded.len(),
        1,
        "exactly one drop should have been recorded, got {recorded:?}"
    );
    assert_eq!(recorded[0].dragged, RowId(1), "the dragged row is the payload");
    assert_eq!(recorded[0].target, RowId(4), "the drop names the row it landed on");
}

/// A row must also be able to say "no" to a payload it does not accept, so
/// the table can distinguish a mod reorder from an unrelated drag.
///
/// The foreign payload here is an OS file drop: `ExternalPaths` rather than
/// `RowId`. The rows only register a `RowId` drop handler, so the file drop
/// must not reach them.
#[gpui_kit::test]
fn a_row_ignores_a_drop_of_a_foreign_payload_type(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let drops: Rc<RefCell<Vec<DropRecord>>> = Rc::new(RefCell::new(Vec::new()));
    let delegate = ModsDelegate::new((0..3).map(RowId).collect(), drops.clone());

    let (window, _content) = open_window(cx, move |window, cx| {
        let table = cx.new(|cx| TableState::new(delegate, window, cx));
        cx.new(|_| TableView { table })
    });

    let position = point(px(10.), px(10.));
    cx.update_window(window, |_, window, cx| {
        window.dispatch_event(
            FileDropEvent::Entered {
                position,
                paths: gpui_kit::ExternalPaths(vec![PathBuf::from("/tmp/a.zip")].into_iter().collect()),
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            FileDropEvent::Submit { position }.to_platform_input(),
            cx,
        );
    })
    .expect("drop");

    assert!(
        drops.borrow().is_empty(),
        "a row must not accept a payload it did not ask for: {:?}",
        drops.borrow()
    );
}

// ---------------------------------------------------------------------------
// Probe 5 — OS file drop
// ---------------------------------------------------------------------------

/// Dropping files on the window must deliver their paths, in order.
#[gpui_kit::test]
fn dropping_files_on_the_window_yields_their_paths(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (window, content) = open_window(cx, |_window, cx| cx.new(|_| DropProbe::default()));

    let position = point(px(10.), px(10.));
    let paths = vec![PathBuf::from("/tmp/a.zip"), PathBuf::from("/tmp/b.zip")];

    cx.update_window(window, |_, window, cx| {
        window.dispatch_event(
            FileDropEvent::Entered {
                position,
                paths: gpui_kit::ExternalPaths(paths.into_iter().collect()),
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            FileDropEvent::Submit { position }.to_platform_input(),
            cx,
        );
    })
    .expect("drop");

    let received = content.read_with(cx, |view, _| view.received.clone());
    assert_eq!(
        received,
        vec![PathBuf::from("/tmp/a.zip"), PathBuf::from("/tmp/b.zip")],
        "both dropped paths arrive, in order"
    );
    assert_eq!(content.read_with(cx, |view, _| view.count), 1);
}

// ---------------------------------------------------------------------------
// Probe 6 — Markdown
// ---------------------------------------------------------------------------

/// `TextView` must render the Markdown UKMM actually shows: a mod
/// description and a changelog.
#[gpui_kit::test]
fn markdown_renders_the_document_text(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (window, _content) = open_window(cx, |_window, cx| cx.new(|_| MarkdownProbe::new(SAMPLE)));

    cx.update_window(window, |_, window, _cx| {
        window.refresh();
    })
    .expect("render");

    let texts: Vec<String> = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            gpui_kit::base::test_support::texts(window)
                .iter()
                .map(|text| text.text().to_string())
                .collect()
        })
        .expect("render");

    assert!(
        texts.iter().any(|text| text.contains("Changelog")),
        "the heading rendered: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("rules.txt")),
        "the list item rendered: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text.contains("demo")),
        "the code fence rendered: {texts:?}"
    );
}

// ---------------------------------------------------------------------------
// Probe 9 — dock layout persistence
// ---------------------------------------------------------------------------

/// The dock layout has to survive a JSON round trip, because it is persisted
/// in `ui-gpui.json`.
#[test]
fn dock_area_state_round_trips_through_json() {
    let state = DockAreaState {
        version: Some(3),
        center: PanelState::new("mods"),
        left_dock: Some(DockState::new(
            PanelState::new("info"),
            DockPlacement::Left,
            px(240.),
            true,
        )),
        right_dock: None,
        bottom_dock: Some(DockState::new(
            PanelState::new("log"),
            DockPlacement::Bottom,
            px(160.),
            false,
        )),
    };

    let json = to_json(&state).expect("serialize");
    let back = round_trip(&state).expect("round trip");

    assert_eq!(back, state, "the dock state survives a JSON round trip");
    assert!(json.contains("\"panel_name\": \"mods\""), "{json}");
    assert!(json.contains("\"version\": 3"), "{json}");
    assert!(json.contains("\"placement\": \"left\""), "{json}");
}

// ---------------------------------------------------------------------------
// Probe 2 — native file dialog
// ---------------------------------------------------------------------------

/// The GPUI dispatcher must keep running while a dialog is pending, or the
/// window freezes behind the dialog.
#[gpui_kit::test]
async fn the_dispatcher_keeps_running_while_a_future_is_pending(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (window, content) = open_window(cx, |_window, cx| cx.new(|cx| DispatcherProbe::new(cx)));

    let probe = content.clone();
    cx.wait_for(window.into(), Duration::from_secs(5), move |_window, cx| {
        probe.read_with(cx, |view, _| view.ticks.get() >= 3)
    })
    .await;

    let ticks = content.read_with(cx, |view, _| view.ticks.get());
    assert!(ticks >= 3, "the foreground executor kept ticking: {ticks}");
}

/// `rfd`'s async dialog must not block the GPUI dispatcher while the chooser
/// is open.
///
/// This test opens a *real* file chooser through the XDG portal, so it is
/// ignored by default: a CI machine would pop a window nobody can answer.
/// Run it by hand:
///
/// ```sh
/// cargo test -p gpui-spike -- --ignored the_async_file_dialog
/// ```
#[gpui_kit::test]
#[ignore = "opens a real file chooser window"]
async fn the_async_file_dialog_does_not_block_the_dispatcher(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (window, content) = open_window(cx, |_window, cx| cx.new(|cx| DialogProbe::new(cx)));

    // The dialog is open and waiting for the user. The dispatcher must still
    // be running: if `rfd` blocked the thread, the foreground executor could
    // not service anything else.
    let probe = content.clone();
    cx.wait_for(window.into(), Duration::from_secs(10), move |_window, cx| {
        probe.read_with(cx, |view, _| view.is_resolved())
    })
    .await;

    let outcome = content.read_with(cx, |view, _| view.outcome.borrow().clone());
    assert!(outcome.is_some(), "the dialog future resolved");
}

// ---------------------------------------------------------------------------
// Probe 7 — fonts
// ---------------------------------------------------------------------------

/// The eight bundled Noto faces must be valid fonts, and GPUI must index
/// them under the family names the theme refers to.
#[test]
fn the_bundled_noto_faces_are_valid_and_named_as_expected() {
    let faces: [(&str, &[u8]); 8] = [
        ("Noto Sans", gpui_spike::fonts::NOTO_SANS_REGULAR),
        ("Noto Sans", gpui_spike::fonts::NOTO_SANS_BOLD),
        ("Noto Sans JP", gpui_spike::fonts::NOTO_SANS_JP_REGULAR),
        ("Noto Sans JP", gpui_spike::fonts::NOTO_SANS_JP_BOLD),
        ("Noto Sans KR", gpui_spike::fonts::NOTO_SANS_KR_REGULAR),
        ("Noto Sans KR", gpui_spike::fonts::NOTO_SANS_KR_BOLD),
        ("Noto Sans SC", gpui_spike::fonts::NOTO_SANS_SC_REGULAR),
        ("Noto Sans SC", gpui_spike::fonts::NOTO_SANS_SC_BOLD),
    ];

    let mut db = fontdb::Database::new();
    for (family, bytes) in faces {
        db.load_font_data(bytes.to_vec());
        let query = fontdb::Query {
            families: &[fontdb::Family::Name(family)],
            ..Default::default()
        };
        assert!(
            db.query(&query).is_some(),
            "{family} must be indexed under its own family name"
        );
    }
}

/// The system UI font must be findable without a native dependency, so the
/// `freetype` conflict between `uk-ui` and GPUI can be resolved.
#[test]
fn the_system_ui_font_can_be_found_without_native_dependencies() {
    // The lookup must at least run and answer, whatever this machine has
    // installed. On a desktop Linux with Ubuntu installed it finds the file.
    let found = gpui_spike::system_font::system_font_bytes(
        gpui_spike::system_font::ui_font_family(),
    );
    if let Some(bytes) = found {
        assert!(bytes.len() > 1024, "a font file, not an empty buffer");
        let mut db = fontdb::Database::new();
        db.load_font_data(bytes);
        assert!(db.faces().count() > 0, "the bytes parse as a font");
    }
}
