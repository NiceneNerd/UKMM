use std::{
    path::{Path, PathBuf},
    sync::{LazyLock, atomic::AtomicBool},
};

use anyhow_ext::Context;
use parking_lot::{MappedRwLockReadGuard, RwLock, RwLockReadGuard};
pub use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

pub fn copy_dir<T: AsRef<Path>, U: AsRef<Path>>(src: T, dst: U) -> anyhow_ext::Result<()> {
    for p in jwalk::WalkDir::new(&src) {
        let from = p?.path();
        let to = dst.as_ref().join(from.strip_prefix(&src)?);
        if from.is_dir() && !to.exists() {
            std::fs::create_dir(to)?;
        } else if from.is_file() {
            std::fs::copy(from, to)?;
        }
    }
    Ok(())
}

/// Copies a file over another without ever leaving the destination
/// half-written: the copy lands in a sibling temp file that is renamed over
/// the destination only once it is complete.
pub fn atomic_copy(src: impl AsRef<Path>, dst: impl AsRef<Path>) -> anyhow_ext::Result<()> {
    let src = src.as_ref();
    let dst = dst.as_ref();
    let temp = dst.with_file_name(format!(
        ".{}.ukmm-tmp",
        dst.file_name().unwrap_or_default().to_string_lossy()
    ));
    let result = fs_err::copy(src, &temp).and_then(|_| fs_err::rename(&temp, dst));
    if result.is_err() {
        // Leave the destination as it was.
        let _ = fs_err::remove_file(&temp);
    }
    result.with_context(|| format!("Failed to copy {} to {}", src.display(), dst.display()))
}

pub fn hardlink_dir<T: AsRef<Path>, U: AsRef<Path>>(src: T, dst: U) -> anyhow_ext::Result<()> {
    for p in jwalk::WalkDir::new(&src) {
        let from = p?.path();
        let to = dst.as_ref().join(from.strip_prefix(&src)?);
        if from.is_dir() && !to.exists() {
            std::fs::create_dir(to)?;
        } else if from.is_file() {
            std::fs::hard_link(from, to)?;
        }
    }
    Ok(())
}

pub fn remove_dir_all(dir: impl AsRef<Path>) -> anyhow_ext::Result<()> {
    fn inner(dir: &Path) -> anyhow_ext::Result<()> {
        #[cfg(windows)]
        remove_dir_all::remove_dir_all(dir).with_context(|| dir.to_string_lossy().to_string())?;
        #[cfg(not(windows))]
        fs_err::remove_dir_all(dir)?;
        Ok(())
    }
    inner(dir.as_ref())
}

#[inline(always)]
pub fn is_symlink(link: &Path) -> bool {
    #[cfg(windows)]
    {
        junction::exists(link).unwrap_or(false) || link.is_symlink()
    }
    #[cfg(unix)]
    {
        link.is_symlink()
    }
}

#[inline(always)]
pub fn is_symlink_to(link: &Path, dest: &Path) -> bool {
    #[cfg(windows)]
    {
        (junction::exists(link).unwrap_or(false)
            && junction::get_target(link).expect("Path does not exist") == dest)
            || (link.is_symlink() && link.read_link().expect("Path does not exist") == dest)
    }
    #[cfg(unix)]
    {
        link.is_symlink() && link.read_link().expect("Path does not exist") == dest
    }
}

#[inline(always)]
pub fn create_symlink(link: &Path, target: &Path) -> anyhow_ext::Result<()> {
    #[cfg(windows)]
    junction::create(target, link).or_else(|_| std::os::windows::fs::symlink_dir(target, link))?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).with_context(|| {
        format!(
            "Failed to symlink {} to {}",
            target.display(),
            link.display()
        )
    })?;
    Ok(())
}

#[inline(always)]
pub fn remove_symlink(link: impl AsRef<Path>) -> anyhow_ext::Result<()> {
    fn inner(link: &Path) -> anyhow_ext::Result<()> {
        #[cfg(windows)]
        fs_err::remove_dir(link)?;
        #[cfg(not(windows))]
        fs_err::remove_file(link)?;
        Ok(())
    }
    inner(link.as_ref())
}

static TEMP_FS: LazyLock<RwLock<HashSet<PathBuf>>> =
    LazyLock::new(|| RwLock::new(HashSet::default()));

#[allow(clippy::unwrap_used)]
pub fn get_temp_folder() -> MappedRwLockReadGuard<'static, PathBuf> {
    let temp = tempfile::tempdir().unwrap().keep();
    TEMP_FS.write().insert(temp.clone());
    RwLockReadGuard::map(TEMP_FS.read(), |tmps| unsafe {
        tmps.get(&temp).unwrap_unchecked()
    })
}

#[allow(clippy::unwrap_used)]
pub fn get_temp_file() -> MappedRwLockReadGuard<'static, PathBuf> {
    let temp = tempfile::NamedTempFile::new().unwrap().keep().unwrap().1;
    TEMP_FS.write().insert(temp.clone());
    RwLockReadGuard::map(TEMP_FS.read(), |tmps| unsafe {
        tmps.get(&temp).unwrap_unchecked()
    })
}

pub fn clear_temp() {
    TEMP_FS.write().drain().for_each(|tmp| {
        if tmp.is_file() {
            fs_err::remove_file(tmp).unwrap_or(());
        } else {
            remove_dir_all(tmp).unwrap_or(());
        }
    });
}

pub static USE_SZ: AtomicBool = AtomicBool::new(true);

/// Downloads the image a mod's `info.json`/`rules.txt` points at when that
/// reference is a URL, saving it in the mod root so the packer embeds it.
pub fn fetch_remote_meta_image(source_dir: &Path) {
    let Some(reference) = uk_mod::pack::meta_image_ref(source_dir) else {
        return;
    };
    if !reference.starts_with("http") {
        return;
    }
    match download_image(&reference) {
        Ok((name, data)) => {
            if let Err(error) = fs_err::write(source_dir.join(&name), &data) {
                log::warn!("Could not save the mod image {name}: {error}");
            }
        }
        Err(error) => log::warn!("Could not download the mod image {reference}: {error}"),
    }
}

/// Fetches an image, returning the file name to save it under and its bytes.
fn download_image(url: &str) -> anyhow_ext::Result<(String, Vec<u8>)> {
    use std::io::Write;

    const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
    const LIMIT: usize = 16 * 1024 * 1024;

    /// Stops the download instead of buffering an oversized image.
    struct Capped {
        buf:   Vec<u8>,
        limit: usize,
    }
    impl Write for Capped {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if self.buf.len() + data.len() > self.limit {
                return Err(std::io::Error::other("the image is too large"));
            }
            self.buf.extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let uri = url.try_into()?;
    let mut request = http_req::request::Request::new(&uri);
    request
        .header("User-Agent", "UKMM")
        .method(http_req::request::Method::GET)
        .timeout(TIMEOUT)
        .redirect_policy(http_req::request::RedirectPolicy::Limit(5));

    let mut body = Capped {
        buf:   Vec::new(),
        limit: LIMIT,
    };
    request
        .send(&mut body)
        .context("HTTP request failed")
        .and_then(|response| {
            if response.status_code().is_success() {
                Ok(())
            } else {
                anyhow_ext::bail!("HTTP status {}", response.status_code())
            }
        })?;

    let extension = image_extension(&body.buf).context("the download is not a supported image")?;
    // The packer looks the file up by the name the meta file uses, so keep
    // that name when it has a usable extension.
    let name = uk_mod::pack::image_file_name(url)
        .filter(|name| {
            Path::new(name)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| {
                    matches!(
                        e.to_ascii_lowercase().as_str(),
                        "jpg" | "jpeg" | "png" | "svg"
                    )
                })
        })
        .map(|name| name.to_string())
        .unwrap_or_else(|| format!("thumb.{extension}"));
    Ok((name, body.buf))
}

/// The image format of some bytes, by signature.
fn image_extension(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG") {
        Some("png")
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else {
        let head = String::from_utf8_lossy(&data[..data.len().min(512)]).to_lowercase();
        head.contains("<svg").then_some("svg")
    }
}

pub fn extract_7z(file: &Path, folder: &Path) -> anyhow_ext::Result<()> {
    static SZ_EXISTS: LazyLock<bool> = LazyLock::new(|| {
        match std::process::Command::new("7z")
            .stdout(std::process::Stdio::null())
            .spawn()
        {
            Ok(_) => {
                log::trace!("7z found");
                true
            }
            Err(_) => {
                log::trace!("7z not found");
                false
            }
        }
    });

    if *SZ_EXISTS && USE_SZ.load(std::sync::atomic::Ordering::Relaxed) {
        let output = std::process::Command::new("7z")
            .arg("x")
            .arg(file)
            .arg(format!("-o{}", folder.display()))
            .output()?;
        if !output.stderr.is_empty() {
            anyhow_ext::bail!("{}", String::from_utf8_lossy(&output.stderr))
        } else {
            Ok(())
        }
    } else {
        Ok(sevenz_rust::decompress_file(file, folder)?)
    }
}

#[cfg(test)]
mod atomic_copy_tests {
    use super::*;

    #[test]
    fn a_failed_copy_leaves_the_destination_untouched() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let destination = directory.path().join("mod.zip");
        fs_err::write(&destination, b"the old mod").expect("write the destination");

        let error = atomic_copy(directory.path().join("missing.zip"), &destination)
            .expect_err("copying a missing file must fail");
        assert!(format!("{error:?}").contains("missing.zip"), "{error:?}");
        assert_eq!(
            fs_err::read(&destination).expect("read the destination"),
            b"the old mod".to_vec(),
            "the destination must keep its contents"
        );
        assert_eq!(
            fs_err::read_dir(directory.path())
                .expect("read the directory")
                .count(),
            1,
            "no temp file must be left behind"
        );
    }

    #[test]
    fn a_successful_copy_replaces_the_destination() {
        let directory = tempfile::tempdir().expect("create a temporary directory");
        let source = directory.path().join("new.zip");
        let destination = directory.path().join("mod.zip");
        fs_err::write(&source, b"the new mod").expect("write the source");
        fs_err::write(&destination, b"the old mod").expect("write the destination");

        atomic_copy(&source, &destination).expect("copy the file");
        assert_eq!(
            fs_err::read(&destination).expect("read the destination"),
            b"the new mod".to_vec()
        );
        assert_eq!(
            fs_err::read_dir(directory.path())
                .expect("read the directory")
                .count(),
            2,
            "no temp file must be left behind"
        );
    }
}
