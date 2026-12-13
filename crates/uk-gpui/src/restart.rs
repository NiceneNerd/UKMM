//! Restart handoff for the GPUI frontend.
//!
//! A replacement must wait for the previous frontend to release the local IPC
//! endpoint, so the root startup path treats this environment marker as a
//! replacement rather than as a second instance.

use std::ffi::OsString;

use anyhow_ext::{Context, Result};

/// Environment marker read by the root IPC startup path.
///
/// Keep in sync with `ukmm::ipc::REPLACEMENT_ENV`. The value is duplicated
/// because `uk-app` must stay independent of the frontends, while the root
/// binary already depends on this crate.
pub const REPLACEMENT_ENV: &str = "UKMM_IPC_REPLACEMENT";

/// Spawns the replacement frontend, stripping the `.bak` extension the
/// self-updater leaves behind. On Unix it runs in its own process group.
pub fn spawn_replacement() -> Result<()> {
    let mut executable = std::env::current_exe().context("Failed to locate the UKMM executable")?;
    if executable
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.contains("bak"))
    {
        executable.set_extension("");
    }

    let mut command = std::process::Command::new(executable);
    if portable_enabled(std::env::args_os()) {
        command.arg("--portable");
    }
    command.env(REPLACEMENT_ENV, "1");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.spawn().context("Failed to restart UKMM")?;
    Ok(())
}

fn portable_enabled(args: impl IntoIterator<Item = OsString>) -> bool {
    args.into_iter().any(|arg| arg == "--portable")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_mode_is_propagated_to_the_replacement() {
        assert!(portable_enabled([
            OsString::from("ukmm"),
            OsString::from("--portable"),
        ]));
        assert!(!portable_enabled([OsString::from("ukmm")]));
        assert!(!portable_enabled([
            OsString::from("ukmm"),
            OsString::from("--portable-other"),
        ]));
    }
}
