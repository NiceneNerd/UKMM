//! The shared visual language of the GPUI workbench.
//!
//! The layout borrows its hierarchy from desktop mod managers such as Mod
//! Organizer 2 and from Fluent/WinUI: calm neutral surfaces, one clear accent
//! color for actions and selection, and cards that group related controls.
//! Keeping those primitives here stops every panel from inventing its own
//! spacing, radii, and accent treatment.

use gpui_kit::{
    App, BorderStyle, Bounds, Canvas, Corners, Div, Edges, ElementId, FontWeight, Hsla,
    IntoElement, Pixels, ScrollHandle, SharedString, TestSupportExt, Window,
    base::{Scrollbar, ScrollbarMode},
    canvas,
    component::theme::Theme,
    div, hsla, point,
    prelude::*,
    px, size, svg,
};

/// The widest a settings or form column is allowed to grow.
///
/// Wide windows used to stretch every input across the entire dock, which made
/// the forms read as thin strips of controls. Capping the column keeps the
/// line lengths comfortable and leaves the page with deliberate margins.
pub const CONTENT_WIDTH: f32 = 960.;

/// The size of one cell of the Sheikah Slate ground's grid.
const GRID_CELL: f32 = 20.;

/// A faint square grid painted on the ground behind the chrome.
///
/// The grid belongs to the Sheikah Slate's cartography. It sits on the
/// ground, under every surface that washes it, so no text ever has to share
/// a line with it.
pub fn grid(color: Hsla) -> Canvas<(usize, usize)> {
    canvas(
        move |bounds, _window, _cx| {
            let step = px(GRID_CELL);
            let columns = (bounds.size.width / step).ceil() as usize;
            let rows = (bounds.size.height / step).ceil() as usize;
            (columns, rows)
        },
        move |bounds, (columns, rows), window, _cx| {
            let step = px(GRID_CELL);
            for column in 0..=columns {
                let x = bounds.left() + step * column as f32;
                window.paint_quad(line(
                    Bounds::new(point(x, bounds.top()), size(px(1.), bounds.size.height)),
                    color,
                ));
            }
            for row in 0..=rows {
                let y = bounds.top() + step * row as f32;
                window.paint_quad(line(
                    Bounds::new(point(bounds.left(), y), size(bounds.size.width, px(1.))),
                    color,
                ));
            }
        },
    )
}

/// A one-pixel line, painted as a quad.
fn line(bounds: Bounds<Pixels>, color: Hsla) -> gpui_kit::PaintQuad {
    gpui_kit::quad(
        bounds,
        Corners::default(),
        color,
        Edges::default(),
        hsla(0., 0., 0., 0.),
        BorderStyle::Solid,
    )
}

/// A raised card surface.
pub fn card(theme: &Theme) -> Div {
    div()
        .bg(theme.muted)
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .shadow_sm()
}

/// An opaque background for modal dialogs.
///
/// Dialogs sit on top of the translucent panel wash (which lets the frosted
/// backdrop show through), so they must paint an opaque surface of their own.
/// `theme.colors.background` carries the window opacity alpha; this forces it
/// back to 1.0.
pub fn modal_bg(theme: &Theme) -> Hsla {
    theme.colors.background.alpha(1.0)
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
    section_with(theme, title, false)
}

/// A titled card with tighter padding, for narrow windows.
pub fn section_compact(theme: &Theme, title: impl Into<SharedString>) -> Div {
    section_with(theme, title, true)
}

/// A titled card that groups related controls.
///
/// A compact card trims its padding, so a narrow window spends its width on
/// the controls rather than on the frame around them.
fn section_with(theme: &Theme, title: impl Into<SharedString>, compact: bool) -> Div {
    let padding = if compact { px(12.) } else { px(16.) };
    card(theme)
        .p(padding)
        .flex()
        .flex_col()
        .gap_3()
        .child(section_header(theme, title))
}

/// The width of the wide page column.
pub const WIDE_CONTENT_WIDTH: f32 = 1200.;

/// A wide centered column, for forms that need the horizontal room.
///
/// The column does not paint a background of its own: the panel that hosts
/// it does, and a second wash would hide the frosted backdrop.
pub fn content_wide() -> Div {
    div()
        .w_full()
        .max_w(px(WIDE_CONTENT_WIDTH))
        .mx_auto()
        .flex()
        .flex_col()
        .gap_4()
        .px_6()
        .py_5()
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
pub fn pill(label: impl Into<SharedString>, color: Hsla) -> Div {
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

/// The diamond that marks the active tab.
///
/// The Sheikah Slate marks what is live with a small diamond, so the active
/// tab reads at a glance even in a strip of quiet labels.
const DIAMOND: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8" viewBox="0 0 8 8"><path d="M4 0L8 4L4 8L0 4Z" fill="currentColor"/></svg>"#;

/// The diamond pip that marks the active tab.
pub fn tab_pip(theme: &Theme) -> impl IntoElement {
    svg().data(DIAMOND).size(px(6.)).text_color(theme.accent)
}

/// The underline that marks the active tab.
pub fn tab_underline(theme: &Theme) -> Div {
    div().h(px(2.)).w_full().bg(theme.accent)
}

/// A raised command bar used above lists and editors.
pub fn command_bar(theme: &Theme) -> Div {
    div()
        .bg(theme.secondary)
        .border_b_1()
        .border_color(theme.border)
}

/// A centered page column with comfortable margins.
///
/// The column does not paint a background of its own: the panel that hosts
/// it does, and a second wash would hide the frosted backdrop.
///
/// A compact column trims the margins, which a narrow window needs: every
/// pixel of margin is a pixel the controls cannot use.
pub fn content(compact: bool) -> Div {
    let margin = if compact { px(12.) } else { px(20.) };
    div()
        .w_full()
        .max_w(px(CONTENT_WIDTH))
        .mx_auto()
        .flex()
        .flex_col()
        .gap_4()
        .px(margin)
        .py(margin)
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
                .rounded(theme.radius)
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

/// The id of a scroll region's scrollbar.
///
/// The scrollbar hangs off the region's own id, so a caller that needs to
/// find it can build the same id.
pub fn scrollbar_id(id: impl Into<ElementId>) -> ElementId {
    (id.into(), "scrollbar").into()
}

/// A scroll region with a scrollbar that fades in when the region is used.
///
/// The region fills the space it is given and scrolls when its content is
/// taller than that.
///
/// A region that scrolls without a scrollbar reads like text that was cut off:
/// the reader has no way to tell that there is more of it. The scrollbar only
/// appears when the content is taller than the region, so a region that fits
/// stays clean. While there is something to scroll, the thumb fades in when
/// the pointer is over the region or the region is being scrolled, and fades
/// away once the region is left alone — an idle panel stays clean, and a
/// panel that is cut off says so the moment the reader reaches for it.
///
/// The scrollbar is drawn over the region's right edge, so the content should
/// keep a little room for it.
pub fn scroll_area(
    id: impl Into<ElementId>,
    content: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    scroll_area_sized(id, None, content, window, cx)
}

/// A scroll region that never grows past `max_h`, for a strip inside a larger
/// panel rather than a whole panel.
///
/// Behaves like [`scroll_area`], except the region's height is capped at
/// `max_h` instead of filling the parent: the root follows the (capped)
/// area's height, so the scrollbar overlay covers exactly the visible strip.
pub fn scroll_area_max_h(
    id: impl Into<ElementId>,
    max_h: f32,
    content: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    scroll_area_sized(id, Some(px(max_h)), content, window, cx)
}

fn scroll_area_sized(
    id: impl Into<ElementId>,
    max_h: Option<Pixels>,
    content: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let id = id.into();
    // The scroll handle is the region's own state: it holds the offset from
    // one frame to the next and tells the scrollbar how much content there is
    // to scroll through.
    let handle: ScrollHandle = window
        .use_keyed_state(id.clone(), cx, |_, _| ScrollHandle::default())
        .read(cx)
        .clone();
    let scrollbar_id = scrollbar_id(id.clone());

    let mut area = div()
        .id(id)
        .track_scroll(&handle)
        .overflow_y_scroll()
        .w_full()
        .child(content)
        .test_support();
    let mut root = div().relative().w_full();
    if let Some(max_h) = max_h {
        area = area.max_h(max_h);
    } else {
        area = area.size_full();
        root = root.size_full();
    }

    // The scrollbar is a **sibling** of the scrolling area, not a child of
    // it. A child of the scrolling area is carried along with the content as
    // it scrolls: the track would slide out of view and the thumb would drift
    // away from the place the scroll offset says it belongs at.
    let overlay = div()
        .id(scrollbar_id)
        .test_support()
        .absolute()
        .inset_0()
        .child(
            Scrollbar::vertical(&handle)
                // Hover mode: the thumb fades in while the pointer is over the
                // region or the region scrolls, and fades out once the region
                // is left idle. The fade itself is the theme's scrollbar
                // motion (300 ms in, 500 ms out after a 2 s hold), not
                // something this region choreographs.
                .mode(ScrollbarMode::Hover)
                .viewport_from_layout(),
        );

    // The root holds the area and the overlay. Its height follows the area's,
    // so the overlay covers the area and nothing else.
    root.child(area).child(overlay)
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

/// A settings row for a narrow window: the label and description sit above
/// the control, which then takes the whole width.
///
/// Beside a label, a control column is a strip of a few dozen pixels: a path
/// field is unusable there. Stacked, the same control gets the full width of
/// the page.
pub fn setting_row_stacked(
    theme: &Theme,
    label: impl Into<SharedString>,
    description: Option<SharedString>,
    control: impl IntoElement,
) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .py_2()
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .w_full()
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
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .items_start()
                .gap_2()
                .child(control),
        )
}
