//! Startup: the application, its window, and its first frame.
//!
//! Everything here runs before the first frame, while changing global state is
//! still safe: the text system gets its faces, the theme gets a palette, and
//! the window gets its size.

use std::{cell::RefCell, rc::Rc};

use anyhow_ext::Result;
use flume::Receiver;
use gpui_kit::{App, Bounds, WindowBounds, WindowOptions, point, px, size};
use uk_app::{host::oneclick::IpcMessage, model::Platform};

use crate::{assets, backdrop, session::Bridge, shell, state, theme};

const TITLE: &str = "U-King Mod Manager";

const WIDTH: f32 = 1360.;
const HEIGHT: f32 = 860.;

const MIN_WIDTH: f32 = 960.;
const MIN_HEIGHT: f32 = 600.;

/// Opens the application and blocks until its window closes. `mode` overrides
/// the active platform for this session only.
pub fn run(ipc: Receiver<IpcMessage>, mode: Option<Platform>) -> Result<()> {
    // `Application::run` cannot report an error, so failures travel out
    // through this cell.
    let failure: Rc<RefCell<Option<anyhow_ext::Error>>> = Rc::new(RefCell::new(None));

    // Without GPUI Kit's embedded assets every `Icon` renders blank.
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run({
            let failure = failure.clone();
            move |cx: &mut App| {
                gpui_kit::init(cx);
                assets::register_fonts(cx);
                // A palette to open with; the persisted theme is applied once
                // the state is known.
                theme::apply(theme::Kind::FluentDark, 1., backdrop::DEFAULT_OPACITY, cx);

                let result = Bridge::open(ipc, mode).and_then(|bridge| {
                    let state_path = state::state_file();
                    gpui_kit::open_window(window_options(), cx, move |window, cx| {
                        window.set_window_title(TITLE);
                        shell::open(bridge, state_path, window, cx)
                    })
                    .map(|_| ())
                });
                if let Err(error) = result {
                    *failure.borrow_mut() = Some(error);
                    cx.quit();
                }
            }
        });

    match failure.borrow_mut().take() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// The application id the window reports to the desktop. It matches
/// `packaging/linux/ukmm.desktop`, so Wayland compositors pair the window with
/// its desktop entry rather than a generic one.
pub const APP_ID: &str = "ukmm";

fn window_options() -> WindowOptions {
    WindowOptions {
        app_id: Some(APP_ID.to_string()),
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(80.), px(60.)),
            size(px(WIDTH), px(HEIGHT)),
        ))),
        window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
        // Ask the compositor for a frosted backdrop. The theme keeps its
        // surfaces translucent so the effect shows through.
        window_background: backdrop::appearance(),
        ..Default::default()
    }
}
