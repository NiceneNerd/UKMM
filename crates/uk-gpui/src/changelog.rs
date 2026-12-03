//! Changelog and update dialog.
//!
//! # Stable test ids
//!
//! - `changelog-dialog-content` — the dialog's content container.
//! - `changelog-markdown` — the Markdown view holding the changelog text.
//! - `changelog-patreon` — the Patreon subscription button.
//! - `changelog-bitcoin` — the Bitcoin copy button.
//! - `changelog-update` — the update button (only when an update is offered).
//! - `changelog-cancel` — the cancel button (only when an update is offered).
//! - `changelog-ok` — the OK button (only when no update is offered).

use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui_kit::{
    App, ClipboardItem, Entity, IntoElement, Role, SharedString, TestSupportExt, Window,
    component::{WindowExt, button::Button, text::TextView, theme::Theme},
    div,
    prelude::*,
    px,
};
use uk_app::{
    Command, Session,
    host::{shell, updates::VersionResponse},
};

use crate::{
    design,
    localization::Localizer,
    session::{SessionView, submit_command},
};

/// Opens the changelog / update dialog.
pub fn show(
    markdown: String,
    update: Option<VersionResponse>,
    view: Entity<SessionView>,
    session: Arc<Session>,
    localizer: Entity<Localizer>,
    window: &mut Window,
    cx: &mut App,
) {
    let title = localizer.read(cx).get("Changelog_New");
    let patreon_label = localizer.read(cx).get("Changelog_Subscribe");
    let bitcoin_label = localizer.read(cx).get("Changelog_Bitcoin");
    let bitcoin_tooltip = localizer.read(cx).get("Changelog_Bitcoin_Copy");
    let bitcoin_copied = localizer.read(cx).get("Changelog_Bitcoin_Copied");
    let update_label = localizer.read(cx).get("Generic_Update");
    let cancel_label = localizer.read(cx).get("Generic_Cancel");
    let ok_label = localizer.read(cx).get("Generic_OK");

    let patreon_url = "https://www.patreon.com/nicenenerd";
    let bitcoin_address = "392YEGQ8WybkRSg4oyeLf7Pj2gQNhPcWoa";

    let markdown_text: SharedString = markdown.into();
    let submitted = Rc::new(Cell::new(false));
    let submitted_for_dialog = submitted.clone();
    window.open_dialog(cx, move |dialog, _window, cx| {
        let theme = Theme::global(cx);
        let markdown_text = markdown_text.clone();
        let bitcoin_copied = bitcoin_copied.clone();
        let bitcoin_tooltip = bitcoin_tooltip.clone();
        let patreon_label = patreon_label.clone();
        let bitcoin_label = bitcoin_label.clone();
        let update_label = update_label.clone();
        let cancel_label = cancel_label.clone();
        let ok_label = ok_label.clone();
        let submitted = submitted_for_dialog.clone();

        let patreon_button = Button::new("changelog-patreon")
            .label(patreon_label)
            .on_click(|_, _, _| {
                shell::open_url(patreon_url);
            });

        let bitcoin_copied_for_click = bitcoin_copied.clone();
        let bitcoin_button = Button::new("changelog-bitcoin")
            .label(bitcoin_label)
            .tooltip(bitcoin_tooltip)
            .on_click(move |_, window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(bitcoin_address.to_string()));
                window.push_notification(bitcoin_copied_for_click.clone(), cx);
            });

        let right_buttons = if let Some(version) = update.clone() {
            let submitted = submitted.clone();
            let view = view.clone();
            let session = session.clone();
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(
                    Button::new("changelog-update")
                        .label(update_label)
                        .on_click(move |_, window, cx| {
                            if submit_update(&submitted, Some(&version), &view, &session, cx) {
                                window.close_dialog(cx);
                            }
                        }),
                )
                .child(
                    Button::new("changelog-cancel")
                        .label(cancel_label)
                        .on_click(|_, window, cx| {
                            window.close_dialog(cx);
                        }),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(
                    Button::new("changelog-ok")
                        .label(ok_label)
                        .on_click(|_, window, cx| {
                            window.close_dialog(cx);
                        }),
                )
                .into_any_element()
        };

        let footer = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(patreon_button)
                    .child(bitcoin_button),
            )
            .child(right_buttons);

        dialog
            .title(title.clone())
            .w(px(640.))
            .centered()
            .bg(design::modal_bg(theme))
            .on_ok({
                let submitted = submitted.clone();
                let update = update.clone();
                let view = view.clone();
                let session = session.clone();
                move |_, _window, cx| {
                    submit_update(&submitted, update.as_ref(), &view, &session, cx)
                }
            })
            .child(
                div()
                    .id("changelog-dialog-content")
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .test_support()
                    .role(Role::Group)
                    .aria_label(title.clone())
                    .child(
                        TextView::markdown("changelog-markdown", markdown_text.clone())
                            .scrollable(false),
                    ),
            )
            .footer(footer)
    });
}

/// Accepts the update offer exactly once.
fn submit_update(
    submitted: &Rc<Cell<bool>>,
    update: Option<&VersionResponse>,
    view: &Entity<SessionView>,
    session: &Arc<Session>,
    cx: &mut App,
) -> bool {
    if submitted.get() {
        return false;
    }
    if let Some(version) = update {
        let outcome = submit_command(view, session, Command::InstallUpdate(version.clone()), cx);
        if !outcome.accepted() {
            return false;
        }
        submitted.set(true);
    }
    true
}
