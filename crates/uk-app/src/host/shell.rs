//! Opens paths and URLs, launches the emulator, and restarts the app after a
//! self-update.

use std::{path::Path, time::Duration};

use anyhow_ext::{Context, Result};

/// Opens a path with the OS default handler and ignores launch failures.
pub fn open_path(path: impl AsRef<Path>) {
    let _ = open::that(path.as_ref());
}

/// Opens a URL in the default browser and ignores launch failures.
pub fn open_url(url: &str) {
    let _ = open::that(url);
}

/// Launches the configured emulator on a worker thread. After one second, a
/// non-zero exit becomes an error; a running child keeps running.
pub fn launch_emulator(command: &str) -> Result<()> {
    let mut iter = shlex::split(&command.replace('\\', "/"))
        .unwrap_or_default()
        .into_iter();
    let (cmd, args) = (
        iter.next().context("Empty emulator command")?,
        iter.collect::<Vec<_>>(),
    );
    let mut child = std::process::Command::new(cmd)
        .args(args)
        .spawn()
        .context("Failed to open emulator")?;
    std::thread::sleep(Duration::from_secs(1));
    match child.try_wait() {
        Ok(Some(status)) => {
            if !status.success() {
                anyhow_ext::bail!("Emulator exited with non-zero exit status {status}");
            }
        }
        Ok(None) => {}
        Err(e) => {
            return Err(
                anyhow_ext::Error::from(e).context("There was an error running the emulator")
            );
        }
    }
    Ok(())
}

/// Spawns the current executable without a `.bak` extension. On Unix, the child
/// gets its own process group. The caller closes its window after this returns.
pub fn restart() -> Result<()> {
    let mut exe = std::env::current_exe()?;
    if exe
        .extension()
        .and_then(|x| x.to_str())
        .is_some_and(|ext| ext.contains("bak"))
    {
        exe.set_extension("");
    }
    let mut command = std::process::Command::new(exe);
    #[cfg(unix)]
    {
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
    }
    command.spawn().context("Failed to restart UKMM")?;
    Ok(())
}
