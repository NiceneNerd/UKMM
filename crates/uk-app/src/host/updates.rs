//! Update checking and self-update installation against GitHub releases.

use std::path::{Path, PathBuf};

use anyhow_ext::{Context, Result};
use serde::{Deserialize, Serialize};
use uk_manager::{
    core::Manager,
    settings::UpdatePreference,
    util::{get_temp_file, get_temp_folder},
};

use crate::{
    error::AppError,
    host::http::{API_TIMEOUT, http_get, http_get_with_timeout},
};

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct VersionAsset {
    pub name: String,
    pub browser_download_url: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct VersionResponse {
    pub body: String,
    pub name: String,
    pub tag_name: String,
    pub prerelease: bool,
    pub assets: Vec<VersionAsset>,
}

impl VersionResponse {
    pub fn description(&self) -> String {
        format!(
            "# Release {} Notes\n\n**{}**\n\n{}",
            self.tag_name, self.name, self.body
        )
    }
}

/// What the frontend should do after checking for releases.
#[derive(Debug)]
pub enum ReleaseCheck {
    /// A newer release exists; offer it to the user.
    OfferUpdate(VersionResponse),
    /// We are ahead of the newest release; show its changelog.
    Changelog(String),
    /// Nothing to do (up to date, or the check failed).
    None,
}

/// Fetches the GitHub releases and compares them against the running version
/// and the user's update preference. Network/parse failures yield
/// [`ReleaseCheck::None`], never an error.
pub fn check_releases(core: &Manager) -> ReleaseCheck {
    let url = "https://api.github.com/repos/NiceneNerd/UKMM/releases?per_page=10";
    // Small API call: never let a stuck request hold the session worker.
    let mut releases = match http_get_with_timeout(url, API_TIMEOUT).and_then(|bytes| {
        serde_json::from_slice::<Vec<VersionResponse>>(&bytes)
            .context("Failed to parse GitHub response")
    }) {
        Ok(releases) => releases,
        Err(e) => {
            log::warn!("{:?}", e);
            return ReleaseCheck::None;
        }
    };
    let Ok(current_semver) = lenient_semver::parse(env!("CARGO_PKG_VERSION")) else {
        return ReleaseCheck::None;
    };
    let betas = core.settings().check_updates == UpdatePreference::Beta
        || lenient_semver::parse("1.0.0").is_ok_and(|v| current_semver < v);
    releases.retain(|r| !r.prerelease || betas);
    if let Some((release, release_ver)) = releases.first().and_then(|r| {
        lenient_semver::parse(r.tag_name.trim_start_matches('v'))
            .ok()
            .map(|v| (r, v))
    }) {
        match release_ver.cmp(&current_semver) {
            std::cmp::Ordering::Greater => ReleaseCheck::OfferUpdate(release.clone()),
            std::cmp::Ordering::Less => ReleaseCheck::Changelog(release.description()),
            std::cmp::Ordering::Equal => ReleaseCheck::None,
        }
    } else {
        ReleaseCheck::None
    }
}

/// What the frontend should do after installing an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdatePlan {
    /// The executable was swapped; restart the app.
    Restart,
}

/// Downloads the platform asset of `version` and swaps it in place of the
/// running executable (the old one is kept as `<exe>.bak`).
pub fn install_update(version: VersionResponse) -> Result<UpdatePlan> {
    log::info!("Updating... UKMM will restart when complete");
    #[cfg(target_os = "windows")]
    let asset_name = "ukmm-x86_64-pc-windows-msvc.zip";
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let asset_name = "ukmm-aarch64-apple-darwin.tar.xz";
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    let asset_name = "ukmm-x86_64-apple-darwin.tar.xz";
    #[cfg(target_os = "linux")]
    let asset_name = "ukmm-x86_64-unknown-linux-gnu.tar.xz";
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    let asset_name = "";
    let asset = version
        .assets
        .iter()
        .find(|asset| asset.name == asset_name)
        .ok_or(AppError::UpdateUnavailable)?;
    let data = http_get(&asset.browser_download_url)?;
    let archive = get_temp_file();
    fs_err::write(archive.as_path(), data)?;
    let exe = std::env::current_exe()?;
    install_update_archive(&exe, archive.as_path())?;
    Ok(UpdatePlan::Restart)
}

/// Extracts the release archive and installs the binary matching `exe`.
///
/// The replacement is staged beside the live executable so the final rename
/// stays on one filesystem. If that final step fails, the previous executable
/// is restored before the error is returned.
fn install_update_archive(exe: &Path, archive: &Path) -> Result<()> {
    let extracted = extract_update_binary(archive, exe)?;
    let staged = stage_replacement(exe, &extracted)?;
    let result = replace_executable(exe, &staged);
    if result.is_err() {
        let _ = fs_err::remove_file(staged);
    }
    result
}

/// Replaces `exe` with `replacement`, restoring `exe` if the second rename
/// fails. The old executable remains beside the new one as `.bak` on success.
fn replace_executable(exe: &Path, replacement: &Path) -> Result<()> {
    let backup = exe.with_extension("bak");
    if backup.exists() {
        fs_err::remove_file(&backup).with_context(|| {
            format!(
                "Failed to remove the old update backup {}",
                backup.display()
            )
        })?;
    }
    fs_err::rename(exe, &backup)
        .with_context(|| format!("Failed to back up the running executable {}", exe.display()))?;

    match fs_err::rename(replacement, exe) {
        Ok(()) => Ok(()),
        Err(error) => {
            let message = format!(
                "Failed to install the replacement executable {}: {error}",
                replacement.display()
            );
            match fs_err::rename(&backup, exe) {
                Ok(()) => {
                    Err(anyhow_ext::anyhow!(
                        "{message}; the previous executable was restored"
                    ))
                }
                Err(rollback) => {
                    Err(anyhow_ext::anyhow!(
                        "{message}; restoring the previous executable also failed: {rollback}"
                    ))
                }
            }
        }
    }
}

/// Copies the extracted binary to a temporary sibling of the live executable.
fn stage_replacement(exe: &Path, extracted: &Path) -> Result<PathBuf> {
    let parent = exe
        .parent()
        .context("The running executable has no parent directory")?;
    let file_name = exe
        .file_name()
        .context("The running executable has no file name")?
        .to_string_lossy();
    let staged = parent.join(format!(".{file_name}.new-{}", std::process::id()));
    if staged.exists() {
        fs_err::remove_file(&staged).with_context(|| {
            format!(
                "Failed to remove the stale update stage {}",
                staged.display()
            )
        })?;
    }
    fs_err::copy(extracted, &staged).with_context(|| {
        format!(
            "Failed to stage the replacement executable {}",
            staged.display()
        )
    })?;
    Ok(staged)
}

/// The release binary corresponding to the currently running frontend.
fn release_binary_name(exe: &Path) -> &'static str {
    if exe.file_stem().and_then(|name| name.to_str()) == Some("ukmm-legacy") {
        "ukmm-legacy"
    } else {
        "ukmm"
    }
}

/// Extracts the release archive and returns the matching binary.
#[cfg(target_os = "windows")]
fn extract_update_binary(archive: &Path, exe: &Path) -> Result<PathBuf> {
    let temp = get_temp_folder();
    let extracted = temp.join("release");
    fs_err::create_dir_all(&extracted)?;
    let mut zip = zip::ZipArchive::new(fs_err::File::open(archive)?)?;
    zip.extract(&extracted)?;
    let name = format!("{}.exe", release_binary_name(exe));
    find_binary(&extracted, &name)
        .with_context(|| format!("The update archive does not contain {name}"))
}

/// Extracts the release archive and returns the matching binary.
#[cfg(not(target_os = "windows"))]
fn extract_update_binary(archive: &Path, exe: &Path) -> Result<PathBuf> {
    let temp = get_temp_folder();
    let extracted = temp.join("release");
    fs_err::create_dir_all(&extracted)?;
    let output = std::process::Command::new("tar")
        .arg("xf")
        .arg(archive)
        .arg("-C")
        .arg(&extracted)
        .output()?;
    if !output.status.success() {
        anyhow_ext::bail!(
            "Failed to extract the update archive: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let name = release_binary_name(exe);
    find_binary(&extracted, name)
        .with_context(|| format!("The update archive does not contain {name}"))
}

/// Finds a file with the requested name below `root`.
fn find_binary(root: &Path, name: &str) -> Option<PathBuf> {
    for entry in fs_err::read_dir(root).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_binary(&path, name) {
                return Some(found);
            }
        } else if path.file_name().and_then(|file_name| file_name.to_str()) == Some(name) {
            return Some(path);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_replacement_restores_the_running_executable() {
        let dir = tempfile::tempdir().expect("temp dir");
        let exe = dir.path().join("ukmm");
        let replacement = dir.path().join("missing");
        fs_err::write(&exe, b"old executable").expect("write old executable");

        let error = replace_executable(&exe, &replacement).expect_err("replacement should fail");
        assert!(
            error
                .to_string()
                .contains("previous executable was restored")
        );
        assert_eq!(
            fs_err::read(&exe).expect("read restored executable"),
            b"old executable"
        );
        assert!(!exe.with_extension("bak").exists());
    }

    #[test]
    fn a_successful_replacement_keeps_the_old_executable_as_a_backup() {
        let dir = tempfile::tempdir().expect("temp dir");
        let exe = dir.path().join("ukmm");
        let replacement = dir.path().join("new");
        fs_err::write(&exe, b"old executable").expect("write old executable");
        fs_err::write(&replacement, b"new executable").expect("write new executable");

        replace_executable(&exe, &replacement).expect("replace executable");
        assert_eq!(
            fs_err::read(&exe).expect("read new executable"),
            b"new executable"
        );
        assert_eq!(
            fs_err::read(exe.with_extension("bak")).expect("read backup"),
            b"old executable"
        );
    }
}
