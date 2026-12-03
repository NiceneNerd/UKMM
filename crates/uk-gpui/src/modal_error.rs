//! Error dialog.
//!
//! Renders an [`uk_app::error::AppError`] as a GPUI Kit dialog: the error's
//! head is shown prominently, the full debug representation lives in a
//! collapsible section, and a button copies that representation to the
//! clipboard.
//!
//! # Stable test IDs
//!
//! - `error-dialog-content` — the dialog's content container.
//! - `error-head` — the prominent head line.
//! - `error-details` — the toggle button for the collapsible details section (labeled with the
//!   localized `Error_Details` string).
//! - `error-details-content` — the container holding the full debug text.
//! - `error-copy` — the copy-to-clipboard button (labeled `Generic_Copy`, or `Generic_Copied` after
//!   a successful copy).
//! - `error-ok` — the button that closes the dialog (labeled `Generic_OK`).

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    App, ClipboardItem, Context, Entity, FontWeight, IntoElement, Render, Role, TestSupportExt,
    Window,
    component::{
        WindowExt,
        button::{Button, ButtonVariants},
        collapsible::Collapsible,
        dialog::DialogFooter,
        theme::Theme,
    },
    div,
    prelude::*,
    px,
};
use uk_app::error::AppError;

use crate::{design, localization::Localizer};

/// Persistent state for one error dialog.
pub struct ErrorDialog {
    error: AppError,
    localizer: Entity<Localizer>,
    details_open: bool,
    copied: bool,
    /// Called exactly once when the dialog closes.
    on_close: Rc<dyn Fn(&mut App)>,
    /// Guards the close callback against duplicate OK/Escape notifications.
    closed: Rc<Cell<bool>>,
}

impl ErrorDialog {
    /// Creates a new persistent error dialog state.
    pub fn new(error: AppError, localizer: Entity<Localizer>) -> Self {
        Self::new_with_close(error, localizer, |_| {})
    }

    /// Creates a new persistent error dialog state with a close callback.
    pub fn new_with_close(
        error: AppError,
        localizer: Entity<Localizer>,
        on_close: impl Fn(&mut App) + 'static,
    ) -> Self {
        Self {
            error,
            localizer,
            details_open: false,
            copied: false,
            on_close: Rc::new(on_close),
            closed: Rc::new(Cell::new(false)),
        }
    }

    /// The error chain rendered as individual messages.
    fn chain(&self) -> Vec<String> {
        match &self.error {
            AppError::Other(text) | AppError::WithContext { message: text, .. } => {
                let chain = text
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty() && *line != "Caused by:")
                    .map(|line| {
                        let mut parts = line.splitn(2, ": ");
                        match (parts.next(), parts.next()) {
                            (Some(index), Some(message)) if index.parse::<usize>().is_ok() => {
                                message.to_string()
                            }
                            _ => line.to_string(),
                        }
                    })
                    .collect::<Vec<_>>();
                if chain.is_empty() {
                    vec![text.clone()]
                } else {
                    chain
                }
            }
            _ => vec![self.error.to_string()],
        }
    }
}

impl Render for ErrorDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let localizer = self.localizer.read(cx);
        let ok_label = localizer.get("Generic_OK");
        let copy_label = if self.copied {
            localizer.get("Generic_Copied")
        } else {
            localizer.get("Generic_Copy")
        };
        let details_label = localizer.get("Error_Details");
        let context_label = localizer.get("Error_Context");
        let error_label = localizer.get("Error_Label");

        let chain = self.chain();
        let head = match chain.as_slice() {
            [] => format!("{error_label}: {details_label}"),
            [only] => only.clone(),
            [first, .., last] => format!("{first}: {last}"),
        };
        let chain_text = chain
            .iter()
            .enumerate()
            .map(|(index, message)| format!("{index}. {message}"))
            .collect::<Vec<_>>()
            .join("\n");
        let context_text = self
            .error
            .context_data()
            .map(|context| format!("{context:#?}"));
        let copy_text = match &context_text {
            Some(context) => format!("{chain_text}\n\n{context_label}:\n{context}"),
            None => chain_text.clone(),
        };
        let details_open = self.details_open;
        let on_close = self.on_close.clone();
        let closed = self.closed.clone();

        div()
            .id("error-dialog-content")
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .test_support()
            .role(Role::Group)
            .aria_label(error_label.clone())
            .child(
                div()
                    .id("error-head")
                    .font_weight(FontWeight::BOLD)
                    .aria_label(head.clone())
                    .test_support()
                    .child(head),
            )
            .child(
                Collapsible::new()
                    .open(details_open)
                    .child(
                        Button::new("error-details")
                            .label(details_label)
                            .ghost()
                            .compact()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.details_open = !this.details_open;
                                cx.notify();
                            })),
                    )
                    .content(
                        div()
                            .id("error-details-content")
                            .p_2()
                            .test_support()
                            .child(chain_text.clone()),
                    ),
            )
            .when_some(context_text, |this, context| {
                this.child(
                    Collapsible::new()
                        .open(false)
                        .child(
                            Button::new("error-context")
                                .label(context_label.clone())
                                .ghost()
                                .compact(),
                        )
                        .content(
                            div()
                                .id("error-context-content")
                                .p_2()
                                .test_support()
                                .child(context),
                        ),
                )
            })
            .child(
                DialogFooter::new()
                    .child(
                        Button::new("error-copy")
                            .label(copy_label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                                this.copied = true;
                                cx.notify();
                            })),
                    )
                    .child(Button::new("error-ok").label(ok_label).on_click(
                        move |_, window, cx| {
                            if !closed.replace(true) {
                                on_close(cx);
                            }
                            window.close_dialog(cx);
                        },
                    )),
            )
    }
}

/// Opens the error dialog.
pub fn show(error: AppError, localizer: Entity<Localizer>, window: &mut Window, cx: &mut App) {
    show_with_close(error, localizer, |_| {}, window, cx);
}

/// Opens the error dialog and reports when it closes.
pub fn show_with_close(
    error: AppError,
    localizer: Entity<Localizer>,
    on_close: impl Fn(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let callback = Rc::new(on_close);
    let entity = cx.new(|_| {
        ErrorDialog::new_with_close(error, localizer.clone(), {
            let callback = callback.clone();
            move |app| callback(app)
        })
    });
    let title = localizer.read(cx).get("Error_Label");
    let cancel_closed = entity.read(cx).closed.clone();
    let cancel_callback = callback.clone();
    let ok_closed = entity.read(cx).closed.clone();
    let ok_callback = callback.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let theme = Theme::global(cx);
        dialog
            .title(title.clone())
            .w(px(520.))
            .centered()
            .bg(design::modal_bg(theme))
            .on_ok({
                let ok_closed = ok_closed.clone();
                let ok_callback = ok_callback.clone();
                move |_, _, cx| {
                    if !ok_closed.replace(true) {
                        ok_callback(cx);
                    }
                    true
                }
            })
            .on_cancel({
                let cancel_closed = cancel_closed.clone();
                let cancel_callback = cancel_callback.clone();
                move |_, _, cx| {
                    if !cancel_closed.replace(true) {
                        cancel_callback(cx);
                    }
                    true
                }
            })
            .child(entity.clone())
    });
}
