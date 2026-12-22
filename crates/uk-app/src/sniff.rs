use std::{io::BufReader, path::Path};

use anyhow::Context;
use fs_err as fs;

/// Folder names that mark an archive or directory as a BotW mod.
const MOD_ROOTS: &[&str] = &["content", "aoc", "01007EF00011E000", "01007EF00011F001"];

/// BNP archives also keep their logs at the root.
const BNP_ROOTS: &[&str] = &[
    "content",
    "aoc",
    "01007EF00011E000",
    "01007EF00011F001",
    "logs",
];

/// Matches any `/`-separated segment of `name` against `roots`. This catches explicit directory
/// entries (`content/`), files inside them written without directory entries (`content/a.txt`),
/// and nested roots (`MyMod/content/...`).
fn has_root_segment(name: &str, roots: &[&str]) -> bool {
    name.split('/').any(|seg| roots.contains(&seg))
}

/// Matches the final `/`-separated segment of `name` against `file`.
fn has_file_segment(name: &str, file: &str) -> bool {
    name.rsplit('/').next() == Some(file)
}

pub fn is_probably_a_bnp(path: &Path) -> bool {
    match path
        .extension()
        .and_then(|e| e.to_str().map(|e| e.to_lowercase()))
        .unwrap_or_default()
        .as_str()
    {
        "" => {
            let is_a_mod = BNP_ROOTS.iter().any(|&root| path.join(root).exists());
            let has_meta = path.join("info.json").exists() || path.join("rules.txt").exists();
            is_a_mod && has_meta
        }
        "bnp" => sevenz_is_bnp(path, false),
        "7z" => sevenz_is_bnp(path, true),
        "json" => {
            let is_a_mod = BNP_ROOTS.iter().any(|&root| {
                path.parent()
                    .map(|p| p.join(root).exists())
                    .unwrap_or(false)
            });
            let has_meta = path.file_name().map(|f| f == "info.json").unwrap_or(false);
            is_a_mod && has_meta
        }
        _ => false,
    }
}

/// Checks whether the 7z archive has the BNP layout and metadata. When `require_bnp_marker` is
/// true, the archive must also have a BNP-only marker (`logs/` or `info.json`), so a legacy mod
/// archive named `.7z` stays on the legacy converter path.
fn sevenz_is_bnp(path: &Path, require_bnp_marker: bool) -> bool {
    let Ok(sz) = sevenz_rust::Archive::open(path) else {
        return false;
    };
    let mut is_a_mod = false;
    let mut has_meta = false;
    let mut has_marker = false;
    for entry in sz.files.iter() {
        is_a_mod = is_a_mod || has_root_segment(&entry.name, BNP_ROOTS);
        has_meta = has_meta
            || has_file_segment(&entry.name, "info.json")
            || has_file_segment(&entry.name, "rules.txt");
        has_marker = has_marker
            || has_root_segment(&entry.name, &["logs"])
            || has_file_segment(&entry.name, "info.json");
        if is_a_mod && has_meta && (!require_bnp_marker || has_marker) {
            return true;
        }
    }
    false
}

pub fn is_probably_a_mod_and_has_meta(path: &Path) -> (bool, bool) {
    if path
        .file_name()
        .unwrap_or_default()
        .to_str()
        .unwrap_or_default()
        == "rules.txt"
    {
        return (true, true);
    }
    if path.is_dir() {
        let is_a_mod = MOD_ROOTS.iter().any(|&root| path.join(root).exists());
        let has_meta = path.join("rules.txt").exists();
        return (is_a_mod, has_meta);
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str().map(|e| e.to_lowercase()))
        .unwrap_or_default();
    if ext != "zip" && ext != "7z" && ext != "rar" {
        (false, false)
    } else if ext == "rar" {
        match rars::ArchiveReader::read_path(path) {
            Ok(archive) => {
                let mut is_a_mod = false;
                let mut has_meta = false;
                for member in archive.members() {
                    let filename = member.meta.name_lossy().replace('\\', "/");
                    is_a_mod = is_a_mod || has_root_segment(&filename, MOD_ROOTS);
                    has_meta = has_meta || has_file_segment(&filename, "rules.txt");
                    if is_a_mod && has_meta {
                        break;
                    }
                }
                (is_a_mod, has_meta)
            }
            Err(_) => (false, false),
        }
    } else if ext == "7z" {
        match sevenz_rust::Archive::open(path) {
            Ok(sz) => {
                let mut is_a_mod = false;
                let mut has_meta = false;
                for entry in sz.files.iter() {
                    is_a_mod = is_a_mod || has_root_segment(&entry.name, MOD_ROOTS);
                    has_meta = has_meta || has_file_segment(&entry.name, "rules.txt");
                    if is_a_mod && has_meta {
                        break;
                    }
                }
                (is_a_mod, has_meta)
            }
            Err(_) => (false, false),
        }
    } else {
        match fs::File::open(path)
            .context("")
            .and_then(|f| zip::ZipArchive::new(BufReader::new(f)).context(""))
        {
            Ok(zip) => {
                let mut is_a_mod = false;
                let mut has_meta = false;
                for name in zip.file_names().filter_map(Result::ok) {
                    log::info!("Checking file: {}", name);
                    is_a_mod = is_a_mod || has_root_segment(&name, MOD_ROOTS);
                    has_meta = has_meta || has_file_segment(&name, "rules.txt");
                    if is_a_mod && has_meta {
                        break;
                    }
                }
                (is_a_mod, has_meta)
            }
            Err(_) => (false, false),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn touch(path: &Path) {
        let parent = path
            .parent()
            .expect("fixture file must have a parent directory");
        fs::create_dir_all(parent).expect("create parent directory for fixture file");
        fs::write(path, b"").expect("write empty fixture file");
    }

    #[test]
    fn rules_txt_is_a_mod_with_meta() {
        assert_eq!(
            is_probably_a_mod_and_has_meta(Path::new("anywhere/rules.txt")),
            (true, true)
        );
    }

    #[test]
    fn directory_mods_are_classified_by_contents() {
        let dir = tempfile::tempdir().expect("create temporary mod fixture directory");
        assert_eq!(is_probably_a_mod_and_has_meta(dir.path()), (false, false));
        touch(&dir.path().join("content/a.txt"));
        assert_eq!(is_probably_a_mod_and_has_meta(dir.path()), (true, false));
        touch(&dir.path().join("rules.txt"));
        assert_eq!(is_probably_a_mod_and_has_meta(dir.path()), (true, true));
    }

    fn zip_with_entries(dir: &Path, dirs: &[&str], files: &[&str]) -> std::path::PathBuf {
        let path = dir.join("m.zip");
        let mut zip =
            zip::ZipWriter::new(std::fs::File::create(&path).expect("create ZIP fixture"));
        let opts = zip::write::SimpleFileOptions::default();
        for name in dirs {
            zip.add_directory(*name, opts)
                .expect("add directory to ZIP fixture");
        }
        for name in files {
            zip.start_file(*name, opts)
                .expect("start file in ZIP fixture");
            zip.write_all(b"x").expect("write ZIP fixture entry");
        }
        zip.finish().expect("finish ZIP fixture");
        path
    }

    #[test]
    fn zip_mods_are_classified_by_entries() {
        let dir = tempfile::tempdir().expect("create temporary mod fixture directory");
        let path = zip_with_entries(dir.path(), &["content/"], &["content/a.txt", "rules.txt"]);
        assert_eq!(is_probably_a_mod_and_has_meta(&path), (true, true));
    }

    /// Archives written without directory entries are still detected, because matching looks at
    /// any path segment.
    #[test]
    fn zip_mods_without_directory_entries_are_detected() {
        let dir = tempfile::tempdir().expect("create temporary mod fixture directory");
        let path = zip_with_entries(dir.path(), &[], &["content/a.txt", "rules.txt"]);
        assert_eq!(is_probably_a_mod_and_has_meta(&path), (true, true));
    }

    #[test]
    fn zip_mods_with_nested_root_are_detected() {
        let dir = tempfile::tempdir().expect("create temporary mod fixture directory");
        let path = zip_with_entries(dir.path(), &["MyMod/content/"], &["MyMod/rules.txt"]);
        assert_eq!(is_probably_a_mod_and_has_meta(&path), (true, true));
    }

    #[test]
    fn similarly_named_files_are_not_roots() {
        let dir = tempfile::tempdir().expect("create temporary mod fixture directory");
        let path = zip_with_entries(dir.path(), &[], &["mycontent/a.txt", "xrules.txt"]);
        assert_eq!(is_probably_a_mod_and_has_meta(&path), (false, false));
    }

    fn sz_with_entries(dir: &Path, name: &str, entries: &[(&str, &str)]) -> std::path::PathBuf {
        let path = dir.join(name);
        let mut sz = sevenz_rust::SevenZWriter::create(&path).expect("create 7z fixture");
        for (entry, body) in entries {
            let src = dir.join("sz_src.tmp");
            std::fs::write(&src, body.as_bytes()).expect("write source file for 7z fixture");
            let file = std::fs::File::open(&src).expect("open source file for 7z fixture");
            sz.push_archive_entry(
                sevenz_rust::SevenZArchiveEntry::from_path(&src, entry.to_string()),
                Some(file),
            )
            .expect("add entry to 7z fixture");
        }
        sz.finish().expect("finish 7z fixture");
        path
    }

    #[test]
    fn bnp_7z_archives_are_detected() {
        let dir = tempfile::tempdir().expect("create temporary mod fixture directory");
        let path = sz_with_entries(dir.path(), "mod.bnp", &[
            ("content/Pack/foo.pack", "x"),
            ("info.json", "{}"),
        ]);
        assert!(is_probably_a_bnp(&path));
        assert_eq!(is_probably_a_mod_and_has_meta(&path), (false, false));
    }

    #[test]
    fn older_bnps_with_rules_and_only_logs_are_detected() {
        let dir = tempfile::tempdir().expect("create temporary mod fixture directory");
        let path = sz_with_entries(dir.path(), "mod.bnp", &[
            ("logs/texts_USen.yml", "x"),
            ("rules.txt", "x"),
        ]);
        assert!(is_probably_a_bnp(&path));

        let directory = dir.path().join("directory");
        touch(&directory.join("logs/texts_USen.yml"));
        touch(&directory.join("rules.txt"));
        assert!(is_probably_a_bnp(&directory));
    }

    #[test]
    fn sevenz_older_bnp_with_logs_is_detected() {
        let dir = tempfile::tempdir().expect("create temporary mod fixture directory");
        let path = sz_with_entries(dir.path(), "mod.7z", &[
            ("content/Pack/Bootup.pack", "x"),
            ("logs/deepmerge.yml", "x"),
            ("rules.txt", "x"),
        ]);
        assert!(is_probably_a_bnp(&path));
    }

    #[test]
    fn sevenz_bnp_with_info_json_is_detected() {
        let dir = tempfile::tempdir().expect("create temporary mod fixture directory");
        let path = sz_with_entries(dir.path(), "mod.7z", &[
            ("content/Pack/Bootup.pack", "x"),
            ("info.json", "{}"),
        ]);
        assert!(is_probably_a_bnp(&path));
    }

    #[test]
    fn sevenz_mod_archives_are_detected_without_directory_entries() {
        let dir = tempfile::tempdir().expect("create temporary mod fixture directory");
        let path = sz_with_entries(dir.path(), "mod.7z", &[
            ("content/a.txt", "x"),
            ("rules.txt", "x"),
        ]);
        assert_eq!(is_probably_a_mod_and_has_meta(&path), (true, true));
        assert!(!is_probably_a_bnp(&path));
    }

    #[test]
    fn non_7z_bnp_is_not_detected() {
        let dir = tempfile::tempdir().expect("create temporary mod fixture directory");
        let path = dir.path().join("fake.bnp");
        std::fs::write(&path, b"definitely not a 7z archive").expect("write invalid BNP fixture");
        assert!(!is_probably_a_bnp(&path));
    }

    #[test]
    fn unsupported_extensions_are_not_mods() {
        assert_eq!(
            is_probably_a_mod_and_has_meta(Path::new("m.exe")),
            (false, false)
        );
        assert!(!is_probably_a_bnp(Path::new("m.exe")));
    }

    #[test]
    fn rar_archives_are_classified_by_entries() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rars");
        for name in ["mod-rar50.rar", "mod-rar30-solid.rar"] {
            let path = fixtures.join(name);
            assert_eq!(
                is_probably_a_mod_and_has_meta(&path),
                (true, true),
                "failed to inspect {name}"
            );
        }
    }

    #[test]
    fn bnp_directory_needs_info_json() {
        let dir = tempfile::tempdir().expect("create temporary mod fixture directory");
        touch(&dir.path().join("content/a.txt"));
        assert!(!is_probably_a_bnp(dir.path()));
        touch(&dir.path().join("info.json"));
        assert!(is_probably_a_bnp(dir.path()));
    }
}
