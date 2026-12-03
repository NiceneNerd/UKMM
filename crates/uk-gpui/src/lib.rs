//! The GPUI Kit frontend.
//!
//! This crate is the view layer over [`uk_app`]: it owns no mod state, it
//! dispatches [`uk_app::Command`]s and renders the
//! [`uk_app::Snapshot`]s and [`uk_app::Event`]s that come back.
//!
//! - [`app`] — the root entity and its `Render` impl.
//! - [`session`] — the bridge from `uk-app`'s flume event stream to GPUI.
//! - [`state`] — the persisted per-frontend state (`ui-gpui.json`).
//! - [`assets`] — font registration.
//! - [`logging`] — the `tracing` subscriber, the `log` bridge, the log buffer.
//! - [`localization`] — the `SharedString` cache over `uk-localization`.
//! - [`language`] — the language picker.
//! - [`theme`] — the Fluent Dark and Sheikah Slate themes.
//! - [`backdrop`] — the frosted backdrop the window asks the compositor for.
//! - [`startup`] — the application and its window.

pub mod about;
pub mod actions;
pub mod app;
pub mod assets;
pub mod backdrop;
pub mod changelog;
pub mod deploy;
pub mod design;
pub mod info;
pub mod install;
pub mod language;
pub mod localization;
pub mod log_panel;
pub mod logging;
pub mod modal_error;
pub mod modal_meta;
pub mod modal_options;
pub mod mods;
pub mod package;
pub mod package_editor;
pub mod panels;
pub mod restart;
pub mod session;
pub mod settings;
pub mod settings_window;
pub mod setup;
pub mod shell;
pub mod startup;
pub mod state;
pub mod theme;

use anyhow_ext::Result;
use flume::Receiver;
use uk_app::host::oneclick::IpcMessage;

/// Runs the GPUI frontend.
///
/// The mode override selects the active platform for this session only.
pub fn main(ipc: Receiver<IpcMessage>, mode: Option<uk_app::model::Platform>) -> Result<()> {
    logging::init();
    log::info!("Started ukmm (GPUI frontend)");
    startup::run(ipc, mode)
}
