//! The legacy EGUI frontend, as its own binary.
//!
//! `ukmm-legacy` always runs the EGUI frontend, so a machine without a
//! working Vulkan driver can still use UKMM while the GPUI frontend is the
//! default.

#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use mimalloc::MiMalloc;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

use anyhow_ext::Result;

include!(concat!(env!("OUT_DIR"), "/build_info.rs"));

#[path = "../gui/mod.rs"]
mod gui;
#[path = "../logger.rs"]
mod logger;

fn main() -> Result<()> {
    ukmm::startup::run(|ipc, mode| gui::main(ipc, mode).map_err(|e| anyhow_ext::anyhow!("{e}")))
}
