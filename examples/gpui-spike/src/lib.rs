//! Stage 0 feasibility probes for the GPUI Kit frontend.
//!
//! Every probe is answerable without a display server, so the whole spike can
//! run headlessly in CI. The results are written up in `docs/gpui-spike.md`.
//!
//! | Module | Question |
//! | --- | --- |
//! | [`bridge`] | 3 — can a `flume` receiver drive the UI without a frame poll? |
//! | [`table_drag`] | 4 — can `DataTable` rows host drag sources and drop targets? |
//! | [`file_drop`] | 5 — does a window-level drop deliver `ExternalPaths`? |
//! | [`markdown`] | 6 — does `TextView` render Markdown? |
//! | [`dock`] | 9 — does `DockAreaState` round-trip through serde? |
//! | [`dialog`] | 2 — does `rfd`'s async dialog leave the dispatcher running? |
//! | [`fonts`] | 7 — do the Noto faces register and shape CJK? |
//! | [`system_font`] | 12 — can the system UI font be found without native deps? |

pub mod bridge;
pub mod cjk;
pub mod dialog;
pub mod dock;
pub mod file_drop;
pub mod fonts;
pub mod markdown;
pub mod system_font;
pub mod table_drag;
