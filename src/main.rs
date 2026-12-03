#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use mimalloc::MiMalloc;

#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

include!(concat!(env!("OUT_DIR"), "/build_info.rs"));

#[cfg(all(feature = "gui-egui", not(feature = "gui-gpui")))]
mod gui;
#[cfg(all(feature = "gui-egui", not(feature = "gui-gpui")))]
mod logger;

use anyhow_ext::Result;

#[cfg(not(any(feature = "gui-egui", feature = "gui-gpui")))]
compile_error!("at least one GUI frontend feature must be enabled");

fn main() -> Result<()> {
    ukmm::startup::run(|ipc, mode| {
        #[cfg(feature = "gui-gpui")]
        {
            uk_gpui::main(ipc, mode)
        }
        #[cfg(all(feature = "gui-egui", not(feature = "gui-gpui")))]
        {
            gui::main(ipc, mode).map_err(|error| anyhow_ext::anyhow!("{error}"))
        }
    })
}
