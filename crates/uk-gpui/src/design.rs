//! The shared visual language of the GPUI workbench.
//!
//! The layout borrows its hierarchy from desktop mod managers such as Mod
//! Organizer 2 and from Fluent/WinUI: calm neutral surfaces, one clear accent
//! color for actions and selection, and cards that group related controls.
//! Keeping those primitives here stops every panel from inventing its own
//! spacing, radii, and accent treatment.

use gpui_kit::{Div, FontWeight, Hsla, SharedString, component::theme::Theme, div, prelude::*, px};

/// The widest a settings or form column is allowed to grow.
///
/// Wide windows used to stretch every input across the entire dock, which made
/// the forms read as thin strips of controls. Capping the column keeps the
/// line lengths comfortable and leaves the page with deliberate margins.
pub const CONTENT_WIDTH: f32 = 960.;

/// A raised card surface.
pub fn card(theme: &Theme) -> Div {
    div()
        .bg(theme.muted)
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .shadow_sm()
}

/// A section heading with a short accent rule.
///
/// The rule gives each group a stable visual anchor without spending a full
/// band of saturated color on it.
pub fn section_header(theme: &Theme, title: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(div().w(px(2.5)).h(px(10.)).rounded_full().bg(theme.accent))
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(title.into()),
        )
}

/// A titled card that groups related controls.
pub fn section(theme: &Theme, title: impl Into<SharedString>) -> Div {
    card(theme)
        .p_4()
        .flex()
        .flex_col()
        .gap_3()
        .child(section_header(theme, title))
}

/// The width of the wide page column.
pub const WIDE_CONTENT_WIDTH: f32 = 1200.;

/// A wide centered column, for forms that need the horizontal room.
pub fn content_wide(theme: &Theme) -> Div {
    div()
        .w_full()
        .max_w(px(WIDE_CONTENT_WIDTH))
        .mx_auto()
        .flex()
        .flex_col()
        .gap_4()
        .px_6()
        .py_5()
        .bg(theme.tokens.background)
}

/// A labelled form field with the label above the control.
///
/// The settings screen uses wide label/control rows; a form wants the
/// opposite, so several fields fit in one row.
pub fn field(theme: &Theme, label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div()
        .flex_1()
        .min_w(px(220.))
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(label.into()),
        )
        .child(control)
}

/// A compact status pill, used for counts and state summaries.
pub fn pill(_theme: &Theme, label: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .px_2()
        .py(px(2.))
        .rounded_full()
        .bg(color.alpha(0.16))
        .text_color(color)
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label.into())
}

/// A raised command bar used above lists and editors.
pub fn command_bar(theme: &Theme) -> Div {
    div()
        .bg(theme.secondary)
        .border_b_1()
        .border_color(theme.border)
}

/// A centered page column with comfortable margins.
pub fn content(theme: &Theme) -> Div {
    div()
        .w_full()
        .max_w(px(CONTENT_WIDTH))
        .mx_auto()
        .flex()
        .flex_col()
        .gap_4()
        .px_5()
        .py_5()
        .bg(theme.tokens.background)
}

/// A subdued empty state used when a panel has nothing to show.
pub fn empty_state(theme: &Theme, message: impl Into<SharedString>) -> Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p_8()
        .child(
            div()
                .max_w(px(420.))
                .rounded_md()
                .bg(theme.muted)
                .border_1()
                .border_color(theme.border)
                .px_6()
                .py_5()
                .text_color(theme.muted_foreground)
                .text_size(px(15.))
                .text_center()
                .child(message.into()),
        )
}

/// The width reserved for the label + description column of a settings row.
///
/// Wide enough that descriptions wrap at a comfortable reading width instead
/// of a narrow strip; the control column takes the remaining width.
pub const SETTING_LABEL_WIDTH: f32 = 320.;

/// A settings row: a bold label with a muted description below it, beside its
/// control.
///
/// WinUI-style label/control rows make long settings pages scannable. The
/// control column stays flexible so path fields can still grow, and aligns
/// with the label's first line rather than the bottom of a long description.
pub fn setting_row(
    theme: &Theme,
    label: impl Into<SharedString>,
    description: Option<SharedString>,
    control: impl IntoElement,
) -> Div {
    div()
        .w_full()
        .flex()
        .items_start()
        .gap_4()
        .py_2()
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .w(px(SETTING_LABEL_WIDTH))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(label.into()),
                )
                .when_some(description, |this, description| {
                    this.child(
                        div()
                            .text_color(theme.muted_foreground)
                            .text_size(px(13.))
                            .child(description),
                    )
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_start()
                .gap_2()
                .child(control),
        )
}
