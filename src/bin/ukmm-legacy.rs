//! Binary for the EGUI frontend, for machines without a working Vulkan driver.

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
