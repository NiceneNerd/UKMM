//! The shared visual language of the GPUI workbench: neutral surfaces, one
//! accent color, and the primitives every panel builds from.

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

/// Caps form width so labels and inputs remain readable on wide windows.
pub const CONTENT_WIDTH: f32 = 960.;

const GRID_CELL: f32 = 80.;

/// Paints the Sheikah Slate's faint grid behind all surfaces.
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

pub fn card(theme: &Theme, cx: &App) -> Div {
    let mut card = div()
        .bg(theme.muted)
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .shadow_sm()
        .relative();
    if let Some(frame) = classic_frame(cx, false) {
        card = card.child(frame);
    }
    card
}

/// The classic desktop's two-step bevel: an outer and an inner edge. A raised
/// frame lights the top and left; a sunken field lights the bottom and right.
/// The frame is drawn first, so the content a caller adds later paints over it.
pub(crate) fn classic_frame(cx: &App, sunken: bool) -> Option<Div> {
    let edges = crate::theme::classic_edges(cx)?;
    let (outer_light, outer_dark, inner_light, inner_dark) = if sunken {
        (edges.shadow, edges.highlight, edges.frame, edges.face)
    } else {
        (edges.highlight, edges.frame, edges.face, edges.shadow)
    };
    let line = |color, vertical, offset: f32, end: bool| {
        let line = div().absolute().bg(color);
        match (vertical, end) {
            (true, false) => {
                line.top_0()
                    .bottom_0()
                    .left(px(offset))
                    .w(px(1.))
                    .into_any_element()
            }
            (true, true) => {
                line.top_0()
                    .bottom_0()
                    .right(px(offset))
                    .w(px(1.))
                    .into_any_element()
            }
            (false, false) => {
                line.left_0()
                    .right_0()
                    .top(px(offset))
                    .h(px(1.))
                    .into_any_element()
            }
            (false, true) => {
                line.left_0()
                    .right_0()
                    .bottom(px(offset))
                    .h(px(1.))
                    .into_any_element()
            }
        }
    };
    Some(
        div()
            .absolute()
            .inset_0()
            .child(line(outer_light, true, 0., false))
            .child(line(outer_light, false, 0., false))
            .child(line(outer_dark, true, 0., true))
            .child(line(outer_dark, false, 0., true))
            .child(line(inner_light, true, 1., false))
            .child(line(inner_light, false, 1., false))
            .child(line(inner_dark, true, 1., true))
            .child(line(inner_dark, false, 1., true)),
    )
}

/// Forces the dialog background opaque, overriding the window's translucent
/// ground wash so the backdrop cannot show through the dialog.
pub fn modal_bg(theme: &Theme) -> Hsla {
    theme.colors.background.alpha(1.0)
}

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

pub fn section(theme: &Theme, title: impl Into<SharedString>, cx: &App) -> Div {
    section_with(theme, title, false, cx)
}

pub fn section_compact(theme: &Theme, title: impl Into<SharedString>, cx: &App) -> Div {
    section_with(theme, title, true, cx)
}

fn section_with(theme: &Theme, title: impl Into<SharedString>, compact: bool, cx: &App) -> Div {
    let padding = if compact { px(12.) } else { px(16.) };
    card(theme, cx)
        .p(padding)
        .flex()
        .flex_col()
        .gap_3()
        .child(section_header(theme, title))
}

pub const WIDE_CONTENT_WIDTH: f32 = 1200.;

/// Centers wide forms without adding another background wash.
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

const DIAMOND: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8" viewBox="0 0 8 8"><path d="M4 0L8 4L4 8L0 4Z" fill="currentColor"/></svg>"#;

pub fn tab_pip(theme: &Theme) -> impl IntoElement {
    svg().data(DIAMOND).size(px(6.)).text_color(theme.accent)
}

pub fn tab_underline(cx: &App) -> Div {
    div().h(px(2.)).w_full().bg(crate::theme::accent(cx))
}

pub fn command_bar(theme: &Theme) -> Div {
    div()
        .bg(theme.secondary)
        .border_b_1()
        .border_color(theme.border)
}

/// Centers a form column without adding another background wash. Compact mode
/// reduces margins for narrow windows.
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

pub fn empty_state(theme: &Theme, message: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p_8()
        .child(
            card(theme, cx)
                .max_w(px(420.))
                .px_6()
                .py_5()
                .text_color(theme.muted_foreground)
                .text_size(px(15.))
                .text_center()
                .child(message.into()),
        )
}

/// Derives a scrollbar's id from its scroll region's id.
pub fn scrollbar_id(id: impl Into<ElementId>) -> ElementId {
    (id.into(), "scrollbar").into()
}

/// Fills the parent and shows a scrollbar only when content overflows. The
/// thumb fades in on hover or scrolling. It overlays the region's right edge,
/// so content should reserve space for it.
pub fn scroll_area(
    id: impl Into<ElementId>,
    content: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    scroll_area_sized(id, None, content, window, cx)
}

/// Caps the region at `max_h`; the scrollbar overlay covers only the visible
/// strip.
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

    // Keep the scrollbar outside the scrolling area; a child would move with
    // the content instead of staying over the visible region.
    let overlay = div()
        .id(scrollbar_id)
        .test_support()
        .absolute()
        .inset_0()
        .child(
            Scrollbar::vertical(&handle)
                .mode(ScrollbarMode::Hover)
                .viewport_from_layout(),
        );

    root.child(area).child(overlay)
}

pub const SETTING_LABEL_WIDTH: f32 = 320.;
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

/// Stacks the label above a full-width control for narrow windows.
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
