//! Probe 12 — finding the system UI font without a native dependency.
//!
//! `uk-ui` uses `font-loader` to locate the OS UI font (Segoe UI, Lucida
//! Grande, Ubuntu). `font-loader` pulls in `servo-fontconfig-sys`, which
//! links `freetype-sys 0.10`; GPUI pulls in `zed-font-kit`, which links
//! `freetype-sys 0.20`. Both crates declare `links = "freetype"`, so cargo
//! refuses to resolve them into the same graph.
//!
//! `fontdb` is pure Rust — it reads fontconfig on Linux and uses the OS font
//! APIs on macOS and Windows — so it can do the same job with no native
//! library at all.

/// The OS UI font family UKMM looks for, per platform.
pub fn ui_font_family() -> &'static str {
    if cfg!(windows) {
        "Segoe UI"
    } else if cfg!(target_os = "macos") {
        "Lucida Grande"
    } else {
        "Ubuntu"
    }
}

/// Finds the bytes of a system font file for `family`.
///
/// Returns `None` when the family is not installed, which is the same
/// behaviour `font-loader` had: the caller falls back to the bundled faces.
pub fn system_font_bytes(family: &str) -> Option<Vec<u8>> {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    system_font_bytes_in(&db, family)
}

/// The same lookup against an already-loaded database.
pub fn system_font_bytes_in(db: &fontdb::Database, family: &str) -> Option<Vec<u8>> {
    let query = fontdb::Query {
        families: &[fontdb::Family::Name(family)],
        ..Default::default()
    };
    let id = db.query(&query)?;
    db.with_face_data(id, |data, index| data[index as usize..].to_vec())
}

/// The same lookup, asking for the bold face of `family`.
pub fn system_font_bytes_bold(family: &str) -> Option<Vec<u8>> {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    let query = fontdb::Query {
        families: &[fontdb::Family::Name(family)],
        weight: fontdb::Weight::BOLD,
        ..Default::default()
    };
    let id = db.query(&query)?;
    db.with_face_data(id, |data, index| data[index as usize..].to_vec())
}
