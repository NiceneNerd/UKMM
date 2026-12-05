pub mod ext;
pub mod icons;
mod paths;
pub mod syntect;
pub mod visuals;
pub use egui;
pub use egui_dock;
pub use egui_extras;
use fontdb::{Database, Family, Query, Stretch, Style, Weight};
pub use paths::PathNode;

pub fn load_fonts(context: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let font_to_try = if cfg!(windows) {
        "Segoe UI".to_owned()
    } else if cfg!(target_os = "macos") {
        "Lucida Grande".to_owned()
    } else {
        std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "font-name"])
            .output()
            .ok()
            .and_then(|o| (!o.stdout.is_empty()).then_some(o))
            .and_then(|o| {
                String::from_utf8(o.stdout)
                    .map(|s| {
                        let last_space = s.rfind(' ').unwrap();
                        s[..last_space].trim_matches('\'').to_string()
                    })
                    .ok()
            })
            .unwrap_or_else(|| "Ubuntu".to_owned())
    };
    let mut database = Database::new();
    database.load_system_fonts();
    if let Some(system_font) = system_font(&database, &font_to_try, Weight::NORMAL) {
        fonts.font_data.insert(
            "System".to_owned(),
            std::sync::Arc::new(egui::FontData::from_owned(system_font)),
        );
    }
    if let Some(system_font) = system_font(&database, &font_to_try, Weight::BOLD)
        .or_else(|| system_font(&database, &format!("{font_to_try} Bold"), Weight::NORMAL))
    {
        fonts.font_data.insert(
            "Bold".to_owned(),
            std::sync::Arc::new(egui::FontData::from_owned(system_font)),
        );
    }
    fonts.font_data.insert(
        "Noto".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            uk_fonts::NOTO_SANS_REGULAR.as_slice(),
        )),
    );
    fonts.font_data.insert(
        "NotoBold".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            uk_fonts::NOTO_SANS_BOLD.as_slice(),
        )),
    );
    fonts.font_data.insert(
        "NotoJP".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            uk_fonts::NOTO_SANS_JP_REGULAR.as_slice(),
        )),
    );
    fonts.font_data.insert(
        "NotoJPBold".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            uk_fonts::NOTO_SANS_JP_BOLD.as_slice(),
        )),
    );
    fonts.font_data.insert(
        "NotoKR".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            uk_fonts::NOTO_SANS_KR_REGULAR.as_slice(),
        )),
    );
    fonts.font_data.insert(
        "NotoKRBold".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            uk_fonts::NOTO_SANS_KR_BOLD.as_slice(),
        )),
    );
    fonts.font_data.insert(
        "NotoSC".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            uk_fonts::NOTO_SANS_SC_REGULAR.as_slice(),
        )),
    );
    fonts.font_data.insert(
        "NotoSCBold".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            uk_fonts::NOTO_SANS_SC_BOLD.as_slice(),
        )),
    );
    fonts.font_data.insert(
        "NotoAR".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            uk_fonts::NOTO_SANS_ARABIC_REGULAR.as_slice(),
        )),
    );
    fonts.font_data.insert(
        "NotoARBold".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(
            uk_fonts::NOTO_SANS_ARABIC_BOLD.as_slice(),
        )),
    );
    if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        ["NotoAR", "NotoSC", "NotoKR", "NotoJP", "Noto", "System"]
            .iter()
            .for_each(|s| {
                family.insert(0, s.to_string());
            });
    }
    fonts
        .families
        .insert(egui::FontFamily::Name("Bold".into()), vec![
            "Bold".to_owned(),
            "NotoBold".to_owned(),
            "NotoJPBold".to_owned(),
            "NotoKRBold".to_owned(),
            "NotoSCBold".to_owned(),
            "NotoARBold".to_owned(),
        ]);
    context.set_fonts(fonts);
}

/// Finds a system font by family and weight.
fn system_font(database: &Database, family: &str, weight: Weight) -> Option<Vec<u8>> {
    let query = Query {
        families: &[Family::Name(family)],
        weight,
        stretch: Stretch::Normal,
        style: Style::Normal,
    };
    let id = database.query(&query)?;
    database.with_face_data(id, |data, _| data.to_vec())
}
