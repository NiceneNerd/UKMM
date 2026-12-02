//! Metadata input dialog for legacy mods.
//!
//! Opens a modal that collects the missing [`uk_app::model::Meta`] for a
//! legacy-format mod and re-dispatches [`uk_app::Command::Open`] (or
//! [`uk_app::Command::UpdateFromPath`]) with the supplied metadata. The
//! dialog is built around persistent
//! [`gpui_kit::component::input::InputState`] and
//! [`gpui_kit::component::input::TextareaState`] entities created before the
//! dialog is opened, so their focus and contents survive re-renders.
//!
//! # Stable test ids
//!
//! These ids are part of the dialog's public contract for headless tests:
//!
//! - `meta-dialog-content` — outer dialog body container.
//! - `meta-input-dialog-content` — inner content container (alias).
//! - `meta-provide-message` — the explanatory message label.
//! - `meta-name-field` / `meta-name` — name field container and its input.
//! - `meta-category-field` / `meta-category` — category field and its dropdown.
//! - `meta-description-field` / `meta-description` — description field and textarea.
//! - `meta-description-markdown` — the Markdown support note.
//! - `meta-cancel` — cancel button (closes without dispatching).
//! - `meta-ok` — OK button (dispatches the completed open or update command).

use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc};

use gpui_kit::{
    App, Context, Entity, Focusable, IntoElement, Render, Role, TestSupportExt, Window,
    component::{
        WindowExt,
        button::Button,
        dialog::DialogFooter,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        theme::Theme,
    },
    div,
    prelude::*,
    px,
};
use uk_app::{
    Command, Session,
    model::{Meta, ModCategory, ModPlatform},
    session::ModId,
};

use crate::{
    design,
    localization::Localizer,
    session::{SessionView, submit_command},
};

/// The dialog's persistent frontend state.
struct MetaInputDialog {
    /// The legacy mod being described.
    path: PathBuf,
    /// The installed mod to replace, when this metadata prompt belongs to an update.
    replace: Option<ModId>,
    /// The shared frontend view that records foreground jobs.
    view: Entity<SessionView>,
    /// The domain session that receives the completed command.
    session: Arc<Session>,
    /// The shared localizer.
    localizer: Entity<Localizer>,
    /// The metadata being edited.
    meta: Meta,
    /// The name editor.
    name_input: Entity<InputState>,
    /// The description editor.
    description_input: Entity<TextareaState>,
    /// Keeps the input subscriptions alive.
    _observers: Vec<gpui_kit::Subscription>,
    /// Ensures the completion command is dispatched exactly once.
    submitted: Rc<Cell<bool>>,
}

impl MetaInputDialog {
    /// Changes the selected category and notifies the view.
    fn set_category(&mut self, category: ModCategory, cx: &mut Context<Self>) {
        self.meta.category = category;
        cx.notify();
    }

    /// Builds the completion command without consuming the submission guard.
    fn completion(&self) -> Command {
        completion_command(self.path.clone(), self.meta.clone(), self.replace)
    }
}

impl Render for MetaInputDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let localizer = self.localizer.read(cx);
        let message = localizer.get("Info_Provide_Message");
        let dialog_label = localizer.get("Info_Provide_Label");
        let name_label = localizer.get("Info_Name");
        let category_label = localizer.get("Info_Category");
        let description_label = localizer.get("Info_Description");
        let markdown_label = localizer.get("Generic_MarkdownSupported");
        let ok_label = localizer.get("Generic_OK");
        let cancel_label = localizer.get("Generic_Cancel");

        let muted = Theme::global(cx).muted_foreground;
        let current_category = self.meta.category;
        let category_text = self.localizer.read(cx).get(current_category.to_loc_str());
        let category_accessible_label = format!("{}: {category_text}", category_label);
        let category_panel = cx.entity();
        let category_localizer = self.localizer.clone();
        let ok_panel = category_panel.clone();

        let name_input = Input::new(&self.name_input)
            .id("meta-name")
            .w_full()
            .aria_label(name_label.clone());

        let category_button = Button::new("meta-category")
            .label(category_text)
            .accessibility_label(category_accessible_label)
            .dropdown_menu(move |menu, _, menu_cx| {
                ModCategory::iter().fold(menu, |menu, category| {
                    let panel = category_panel.clone();
                    let category = *category;
                    menu.item(
                        PopupMenuItem::new(
                            category_localizer.read(menu_cx).get(category.to_loc_str()),
                        )
                        .checked(category == current_category)
                        .on_click(move |_, _, cx| {
                            panel.update(cx, |this, cx| this.set_category(category, cx));
                        }),
                    )
                })
            });

        let description_textarea = Textarea::new(&self.description_input)
            .w_full()
            .h(px(140.))
            .aria_label(description_label.clone());

        let cancel_button = Button::new("meta-cancel")
            .label(cancel_label.clone())
            .on_click(|_, window, cx| window.close_dialog(cx));

        let ok_button =
            Button::new("meta-ok")
                .label(ok_label.clone())
                .on_click(move |_, window, cx| {
                    if submit_dialog(&ok_panel, cx) {
                        window.close_dialog(cx);
                    }
                });

        div()
            .id("meta-dialog-content")
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .test_support()
            .role(Role::Group)
            .aria_label(dialog_label)
            .child(
                div()
                    .id("meta-input-dialog-content")
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .id("meta-provide-message")
                            .test_support()
                            .child(message),
                    )
                    .child(
                        div()
                            .id("meta-name-field")
                            .test_support()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(name_label)
                            .child(name_input),
                    )
                    .child(
                        div()
                            .id("meta-category-field")
                            .test_support()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(category_label)
                            .child(category_button),
                    )
                    .child(
                        div()
                            .id("meta-description-field")
                            .test_support()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(description_label.clone())
                            .child(
                                div()
                                    .id("meta-description")
                                    .test_support()
                                    .w_full()
                                    .child(description_textarea),
                            )
                            .child(
                                div()
                                    .id("meta-description-markdown")
                                    .test_support()
                                    .text_color(muted)
                                    .child(markdown_label),
                            ),
                    ),
            )
            .child(DialogFooter::new().child(cancel_button).child(ok_button))
    }
}

/// Opens the metadata input dialog for a legacy mod.
pub fn show(
    path: PathBuf,
    suggested_name: String,
    view: Entity<SessionView>,
    session: Arc<Session>,
    localizer: Entity<Localizer>,
    window: &mut Window,
    cx: &mut App,
) {
    show_with_replace(
        path,
        suggested_name,
        None,
        view,
        session,
        localizer,
        window,
        cx,
    );
}

/// Opens the metadata input dialog, optionally for an update replacement.
#[allow(clippy::too_many_arguments)]
pub fn show_with_replace(
    path: PathBuf,
    suggested_name: String,
    replace: Option<ModId>,
    view: Entity<SessionView>,
    session: Arc<Session>,
    localizer: Entity<Localizer>,
    window: &mut Window,
    cx: &mut App,
) {
    let dialog = cx.new(|cx| {
        let platform = session.core().settings().current_mode;
        let mut meta = Meta::blank(ModPlatform::Specific(platform.into()));
        let name = if suggested_name.is_empty() {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            suggested_name
        };
        meta.name = name.replace('_', " ").into();

        let name_input =
            cx.new(|cx| InputState::new(window, cx).default_value(meta.name.to_string()));
        let description_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(meta.description.to_string())
                .rows(6)
        });

        let name_subscription =
            cx.subscribe(&name_input, |this: &mut MetaInputDialog, _, event, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                this.meta.name = this.name_input.read(cx).value().to_string().into();
                cx.notify();
            });
        let description_subscription = cx.subscribe(
            &description_input,
            |this: &mut MetaInputDialog, _, event, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                this.meta.description = this.description_input.read(cx).value().to_string().into();
                cx.notify();
            },
        );

        MetaInputDialog {
            path,
            replace,
            view,
            session: session.clone(),
            localizer: localizer.clone(),
            meta,
            name_input,
            description_input,
            _observers: vec![name_subscription, description_subscription],
            submitted: Rc::new(Cell::new(false)),
        }
    });

    let name_input = dialog.read(cx).name_input.clone();
    let initial_focus = Cell::new(true);
    let dialog_entity = dialog.clone();

    window.open_dialog(cx, move |dialog_builder, window, cx| {
        if initial_focus.replace(false) {
            name_input.read(cx).focus_handle(cx).focus(window, cx);
        }
        let title = dialog_entity
            .read(cx)
            .localizer
            .read(cx)
            .get("Info_Provide_Label");
        dialog_builder
            .title(title)
            .w(px(560.))
            .centered()
            .bg(design::modal_bg(Theme::global(cx)))
            .on_ok({
                let dialog = dialog_entity.clone();
                move |_, _window, cx| submit_dialog(&dialog, cx)
            })
            .child(dialog_entity.clone())
    });
}

/// Submits the metadata dialog exactly once.
///
/// The same path serves the visible OK button and the dialog's Enter
/// action. If the inspection job is still finishing, the command is retained
/// by the shared frontend queue and runs after the modal closes.
fn submit_dialog(dialog: &Entity<MetaInputDialog>, cx: &mut App) -> bool {
    let (view, session, command, submitted) = {
        let dialog = dialog.read(cx);
        (
            dialog.view.clone(),
            dialog.session.clone(),
            dialog.completion(),
            dialog.submitted.clone(),
        )
    };
    if submitted.get() {
        return false;
    }
    let outcome = submit_command(&view, &session, command, cx);
    if !outcome.accepted() {
        return false;
    }
    submitted.set(true);
    true
}

/// Builds the command that completes a metadata prompt.
fn completion_command(path: PathBuf, meta: Meta, replace: Option<ModId>) -> Command {
    match replace {
        Some(id) => {
            Command::UpdateFromPath {
                id,
                path,
                meta: Some(meta),
            }
        }
        None => {
            Command::Open {
                path,
                meta: Some(meta),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_completion_preserves_the_update_replacement() {
        let path = PathBuf::from("/mods/legacy.zip");
        let meta = Meta::blank(ModPlatform::Universal);
        let command = completion_command(path.clone(), meta.clone(), Some(ModId(42)));
        let Command::UpdateFromPath {
            id,
            path: command_path,
            meta: command_meta,
        } = command
        else {
            panic!("an update metadata prompt did not produce UpdateFromPath");
        };
        assert_eq!(id, ModId(42));
        assert_eq!(command_path, path);
        assert_eq!(command_meta, Some(meta.clone()));

        let command = completion_command(path, meta, None);
        let Command::Open {
            path: command_path,
            meta: command_meta,
        } = command
        else {
            panic!("an install metadata prompt did not produce Open");
        };
        assert_eq!(command_path, PathBuf::from("/mods/legacy.zip"));
        assert!(command_meta.is_some());
    }
}
