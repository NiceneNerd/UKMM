//! Startup: the application, its window, and its first frame.
//!
//! Everything here runs before the first frame, so it is the one place that
//! can still change global state safely: the text system gets the bundled
//! faces, the theme gets its palette, and the window gets its size.

use std::{cell::RefCell, rc::Rc};

use anyhow_ext::Result;
use flume::Receiver;
use gpui_kit::{App, Bounds, WindowBounds, WindowOptions, point, px, size};
use uk_app::{host::oneclick::IpcMessage, model::Platform};

use crate::{assets, backdrop, session::Bridge, shell, state, theme};

/// The window's title.
const TITLE: &str = "U-King Mod Manager";

/// The window's initial size.
const WIDTH: f32 = 1360.;
const HEIGHT: f32 = 860.;

/// The smallest the window may be.
const MIN_WIDTH: f32 = 960.;
const MIN_HEIGHT: f32 = 600.;

/// Opens the application and its window.
///
/// The mode override selects the active platform for this session only.
///
/// The call blocks until the window closes.
pub fn run(ipc: Receiver<IpcMessage>, mode: Option<Platform>) -> Result<()> {
    // `Application::run` has no way to report an error, so the failure is
    // carried out of the callback and returned here.
    let failure: Rc<RefCell<Option<anyhow_ext::Error>>> = Rc::new(RefCell::new(None));

    // `with_assets` installs GPUI Kit's embedded Lucide SVG source; without it
    // every `Icon` in the toolbar and the Install browser renders blank.
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run({
            let failure = failure.clone();
            move |cx: &mut App| {
                gpui_kit::init(cx);
                assets::register_fonts(cx);
                // The persisted theme is applied once the state is known; this
                // gives the window a palette to open with.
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

/// The application id the window reports to the desktop.
///
/// Matches `packaging/linux/ukmm.desktop`, so Wayland compositors can pair the
/// window with its desktop entry (icon, name) instead of a generic one.
pub const APP_ID: &str = "ukmm";

/// The window's options.
fn window_options() -> WindowOptions {
    WindowOptions {
        app_id: Some(APP_ID.to_string()),
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(80.), px(60.)),
            size(px(WIDTH), px(HEIGHT)),
        ))),
        window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
        // Ask the compositor for a frosted backdrop. On Wayland this is
        // `ext-background-effect-v1` (COSMIC's Frosted Glass) with the older
        // KDE blur protocol as a fallback. The theme paints its surfaces
        // translucent so the effect is visible through them.
        window_background: backdrop::appearance(),
        ..Default::default()
    }
}
