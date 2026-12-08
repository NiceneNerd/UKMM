//! Registration of the `bcml:` URL scheme so the OS can forward GameBanana
//! one-click links to UKMM.

#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::env;
#[cfg(target_os = "linux")]
use std::process::Command;

#[cfg(any(target_os = "linux", target_os = "windows"))]
use anyhow_ext::Context;
use anyhow_ext::Result;
#[cfg(target_os = "linux")]
use fs_err as fs;
#[cfg(target_os = "windows")]
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_READ},
};

pub fn register_url_handler() -> Result<()> {
    #[cfg(target_os = "windows")]
    win_create_handler()?;
    #[cfg(target_os = "linux")]
    linux_create_handler()?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn linux_create_handler() -> Result<()> {
    let home_dir = dirs2::home_dir().context("Failed to find home directory")?;
    let applications_dir = home_dir.join(".local/share/applications");
    let schema_file = applications_dir.join("ukmm.desktop");

    if schema_file.exists() {
        return Ok(());
    }

    let desktop = format!(
        "[Desktop Entry]
Type=Application
Name=UKMM
Comment=Starts U-King Mod Manager
Exec={} %u
StartupNotify=false
MimeType=x-scheme-handler/bcml;",
        env::current_exe()
            .context("Failed to locate the UKMM executable")?
            .display()
    );

    fs::create_dir_all(&applications_dir).context("Failed to create desktop entry directory")?;
    fs::write(&schema_file, desktop.trim()).context("Failed to write desktop entry")?;
    Command::new("xdg-mime")
        .arg("default")
        .arg(&schema_file)
        .arg("x-scheme-handler/bcml")
        .status()
        .context("Failed to execute xdg-mime command")?;
    Command::new("update-desktop-database")
        .arg(&applications_dir)
        .status()
        .context("Failed to update desktop files database")?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn win_create_handler() -> Result<()> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let bcml_key = hkcu
        .create_subkey("Software\\Classes\\bcml")
        .context("Failed to create or open bcml registry key")?;
    let exe = env::current_exe().context("Failed to locate the UKMM executable")?;
    let exec_path = exe.to_string_lossy();

    let command_key_path = "Software\\Classes\\bcml\\shell\\open\\command";
    match hkcu.open_subkey_with_flags(command_key_path, KEY_READ) {
        Ok(okey) => {
            let value: String = okey.get_value("").context("Failed to get registry value")?;
            if !value.contains(exec_path.as_ref()) {
                set_windows_registry(&bcml_key.0, &exec_path)?;
            }
        }
        Err(_) => {
            set_windows_registry(&bcml_key.0, &exec_path)?;
        }
    }

    Ok(())
}

#[cfg(target_os = "windows")]
fn set_windows_registry(bcml_key: &RegKey, exec_path: &str) -> Result<()> {
    bcml_key
        .set_value("URL Protocol", &"")
        .context("Failed to set URL Protocol")?;
    let shell_open_key = bcml_key
        .create_subkey("shell\\open\\command")
        .context("Failed to create shell\\open\\command subkey")?;
    shell_open_key
        .0
        .set_value("", &format!(r#"{} "%1""#, exec_path))
        .context("Failed to set command value")?;
    Ok(())
}
