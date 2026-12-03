//! The About dialog.

use gpui_kit::{
    App, Entity, FontWeight, IntoElement, Role, TestSupportExt, Window,
    component::{
        WindowExt,
        button::{Button, ButtonVariants},
        dialog::DialogFooter,
        theme::Theme,
    },
    div,
    prelude::*,
    px,
};
use uk_app::host::shell;

use crate::{
    design,
    localization::{Localizer, format_message},
};

/// Opens the About dialog.
pub fn show(localizer: &Entity<Localizer>, window: &mut Window, cx: &mut App) {
    let title = localizer.read(cx).get("Menu_Help_About");
    let app_name = localizer.read(cx).get("About_App_Name");
    let gui_label = localizer.read(cx).get("Menu_Help_About_GUI");
    let version_label = localizer.read(cx).get("Info_Version");
    let ok = localizer.read(cx).get("Generic_OK");
    let github_label = localizer.read(cx).get("About_GitHub");
    let gpui_link = localizer.read(cx).get("About_Gpui_Link");
    let attribution = localizer.read(cx).get("About_Attribution");
    let version = format!("{version_label} {}", env!("CARGO_PKG_VERSION"));
    let copyright = format_message(localizer.read(cx).get("About_Copyright"), &[(
        "year",
        current_year().to_string(),
    )]);
    let muted = gpui_kit::component::theme::Theme::global(cx).muted_foreground;

    window.open_dialog(cx, move |dialog, _, cx| {
        let theme = Theme::global(cx);
        dialog
            .title(title.clone())
            .w(px(440.))
            .centered()
            .bg(design::modal_bg(theme))
            .child(
                div()
                    .id("about-dialog-content")
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .test_support()
                    .role(Role::Group)
                    .aria_label(title.clone())
                    .child(div().font_weight(FontWeight::BOLD).child(app_name.clone()))
                    .child(div().child(copyright.clone()))
                    .child(div().child(version.clone()))
                    .child(link_row(
                        github_label.clone(),
                        "https://github.com/NiceneNerd/UKMM",
                        "about-github-link",
                    ))
                    .child(link_row(gui_label.clone(), &gpui_link, "about-gpui-link"))
                    .child(div().text_color(muted).child(attribution.clone())),
            )
            .footer(
                DialogFooter::new().child(Button::new("about-ok").label(ok.clone()).on_click(
                    |_, window, cx| {
                        window.close_dialog(cx);
                    },
                )),
            )
    });
}

/// Builds one label-and-link row for the About dialog.
fn link_row(
    label: impl Into<gpui_kit::SharedString>,
    text: &str,
    id: &'static str,
) -> impl IntoElement {
    let label = label.into();
    let url = match id {
        "about-github-link" => "https://github.com/NiceneNerd/UKMM",
        _ => "https://github.com/longbridge/gpui-kit",
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(div().w(px(90.)).child(label))
        .child(
            Button::new(id)
                .label(text.to_string())
                .ghost()
                .compact()
                .on_click(move |_, _, _| {
                    shell::open_url(url);
                }),
        )
}

/// The current UTC year.
fn current_year() -> i64 {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    year_from_unix_days(seconds.div_euclid(86_400))
}

/// Converts Unix days to a Gregorian calendar year.
///
/// This is the civil-calendar conversion from Howard Hinnant's `chrono`
/// algorithm, adapted to return only the year.
fn year_from_unix_days(days: i64) -> i64 {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let month = month_index + if month_index < 10 { 3 } else { -9 };
    year + i64::from(month <= 2)
}

#[cfg(test)]
mod tests {
    use super::year_from_unix_days;

    #[test]
    fn unix_days_convert_to_the_expected_gregorian_year() {
        assert_eq!(year_from_unix_days(0), 1970);
        assert_eq!(year_from_unix_days(19_723), 2024);
        assert_eq!(year_from_unix_days(19_783), 2024);
        assert_eq!(year_from_unix_days(20_089), 2025);
        assert_eq!(year_from_unix_days(20_454), 2026);
    }
}
