//! Probe 12: system UI font lookup with `fontdb`.
//!
//! `font-loader` and GPUI link incompatible `freetype-sys` versions. Both declare
//! `links = "freetype"`, so Cargo rejects them in the same dependency graph.

pub fn ui_font_family() -> &'static str {
    if cfg!(windows) {
        "Segoe UI"
    } else if cfg!(target_os = "macos") {
        "Lucida Grande"
    } else {
        "Ubuntu"
    }
}

/// Returns `None` when `family` is not installed; callers then use the bundled faces.
pub fn system_font_bytes(family: &str) -> Option<Vec<u8>> {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    system_font_bytes_in(&db, family)
}

pub fn system_font_bytes_in(db: &fontdb::Database, family: &str) -> Option<Vec<u8>> {
    let query = fontdb::Query {
        families: &[fontdb::Family::Name(family)],
        ..Default::default()
    };
    let id = db.query(&query)?;
    db.with_face_data(id, |data, index| data[index as usize..].to_vec())
}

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
