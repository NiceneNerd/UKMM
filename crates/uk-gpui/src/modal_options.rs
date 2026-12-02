//! Install and edit option pickers.
//!
//! Opens a modal that resolves an install-time [`uk_app::session::OptionsPrompt`]
//! or edits an installed mod's option picks. The dialog is built around a
//! persistent [`OptionsDialog`] entity created before `window.open_dialog`, so
//! its picks and focus survive re-renders.
//!
//! # Stable test IDs
//!
//! These ids are part of the dialog's public contract for headless tests:
//!
//! - `options-dialog-content` — the outer dialog body container.
//! - `options-group-{n}` is exposed as `("options-group", n)` — per-group container.
//! - `options-none-{n}` is exposed as `("options-none", n)` — the "None" radio of an optional
//!   exclusive group `n`.
//! - `options-option-{n}` is exposed as `("options-option", n)` — the radio/checkbox for the `n`-th
//!   option in document order (groups, then options within a group).
//! - `options-required` — the red "required options missing" message.
//! - `options-cancel` — the cancel button.
//! - `options-ok` — the OK button (disabled until required groups are satisfied).

use std::sync::Arc;

use gpui_kit::{
    App, Context, Entity, IntoElement, Render, Role, TestSupportExt, Window,
    component::{
        Disableable, WindowExt, button::Button, checkbox::Checkbox, dialog::DialogFooter,
        radio::Radio, theme::Theme,
    },
    div,
    prelude::*,
    px,
};
use uk_app::{
    ModId, Session,
    model::{ModOption, ModOptionGroup, OptionGroup},
    session::OptionsPrompt,
};

use crate::{
    design,
    localization::Localizer,
    session::{SessionView, submit_command},
};

/// Which flow the dialog is resolving.
enum Mode {
    Install(Box<OptionsPrompt>),
    Edit(ModId),
}

/// Persistent state for one options dialog.
pub struct OptionsDialog {
    groups: Vec<OptionGroup>,
    picks: Vec<ModOption>,
    mode: Mode,
    view: Entity<SessionView>,
    session: Arc<Session>,
    localizer: Entity<Localizer>,
    submitted: bool,
}

/// The result of attempting to complete an options dialog.
enum Completion {
    /// The current draft does not satisfy the options.
    Invalid,
    /// The dialog has already completed.
    AlreadySubmitted,
    /// The command accepted by the dialog.
    Accepted(Box<uk_app::Command>),
}

impl OptionsDialog {
    /// Creates the state for an install flow.
    pub fn new_install(
        prompt: OptionsPrompt,
        view: Entity<SessionView>,
        session: Arc<Session>,
        localizer: Entity<Localizer>,
    ) -> Self {
        let groups = prompt.groups().to_vec();
        let picks = prompt.defaults().to_vec();
        Self {
            groups,
            picks,
            mode: Mode::Install(Box::new(prompt)),
            view,
            session,
            localizer,
            submitted: false,
        }
    }

    /// Creates the state for an edit flow.
    pub fn new_edit(
        id: ModId,
        groups: Vec<OptionGroup>,
        picks: Vec<ModOption>,
        view: Entity<SessionView>,
        session: Arc<Session>,
        localizer: Entity<Localizer>,
    ) -> Self {
        Self {
            groups,
            picks,
            mode: Mode::Edit(id),
            view,
            session,
            localizer,
            submitted: false,
        }
    }

    /// Builds the command accepted by the dialog, if it has not completed yet.
    fn completion(&self) -> Completion {
        if self.submitted {
            return Completion::AlreadySubmitted;
        }
        if !uk_app::required_satisfied(&self.groups, &self.picks) {
            return Completion::Invalid;
        }
        let command = match &self.mode {
            Mode::Install(prompt) => {
                let Some(candidate) = prompt.as_ref().clone().resolve(self.picks.clone()) else {
                    return Completion::Invalid;
                };
                uk_app::Command::Install(candidate)
            }
            Mode::Edit(id) => {
                uk_app::Command::SetOptions {
                    id:    *id,
                    picks: self.picks.clone(),
                }
            }
        };
        Completion::Accepted(Box::new(command))
    }
}

impl Render for OptionsDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity();
        let localizer = self.localizer.read(cx);
        let dialog_label = localizer.get("Options_Select");
        let none_label = localizer.get("Options_None");
        let required_label = localizer.get("Options_Required");
        let ok_label = localizer.get("Generic_OK");
        let cancel_label = localizer.get("Generic_Cancel");

        let groups = self.groups.clone();
        let picks = self.picks.clone();
        let satisfied = uk_app::required_satisfied(&groups, &picks);

        let danger = Theme::global(cx).danger;
        let muted = Theme::global(cx).muted_foreground;

        // Pre-compute a flat option index so each control gets a unique id.
        let mut option_index: usize = 0;

        let mut content = div()
            .id("options-dialog-content")
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .test_support()
            .role(Role::Group)
            .aria_label(dialog_label);

        for (group_ix, group) in groups.iter().enumerate() {
            let group_options = group.options().clone();
            let group_name = group.name().to_string();
            let group_description = group.description().to_string();
            let group_accessible_name = group_name.clone();
            let required = group.required();
            let is_exclusive = matches!(group, OptionGroup::Exclusive(_));

            let mut group_div = div()
                .id(("options-group", group_ix))
                .test_support()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::BOLD)
                        .child(group_name.clone()),
                );

            if !group_description.is_empty() {
                group_div =
                    group_div.child(div().text_color(muted).child(group_description.clone()));
            }

            if is_exclusive {
                // Optional "None" radio for non-required exclusive groups.
                if !required {
                    let none_checked = !group_options.iter().any(|opt| picks.contains(opt));
                    let entity = this.clone();
                    let group_opts = group_options.clone();
                    let none_radio = Radio::new(("options-none", group_ix))
                        .label(none_label.clone())
                        .accessibility_label(format!("{group_accessible_name}: {none_label}"))
                        .checked(none_checked)
                        .on_change(move |checked, _, cx| {
                            if *checked {
                                let entity = entity.clone();
                                let group_opts = group_opts.clone();
                                entity.update(cx, |this, cx| {
                                    this.picks.retain(|pick| !group_opts.contains(pick));
                                    cx.notify();
                                });
                            }
                        });
                    group_div = group_div.child(none_radio);
                }

                for opt in group_options.iter() {
                    let checked = picks.contains(opt);
                    let entity = this.clone();
                    let group_opts = group_options.clone();
                    let opt_clone = opt.clone();
                    let current_index = option_index;
                    option_index += 1;

                    let radio = Radio::new(("options-option", current_index))
                        .label(opt.name.clone().to_string())
                        .accessibility_label(format!("{group_accessible_name}: {}", opt.name))
                        .checked(checked)
                        .on_change(move |checked, _, cx| {
                            if *checked {
                                let entity = entity.clone();
                                let group_opts = group_opts.clone();
                                let opt_clone = opt_clone.clone();
                                entity.update(cx, |this, cx| {
                                    this.picks.retain(|pick| !group_opts.contains(pick));
                                    if !this.picks.contains(&opt_clone) {
                                        this.picks.push(opt_clone.clone());
                                    }
                                    cx.notify();
                                });
                            }
                        });
                    group_div = group_div.child(radio);
                    if !opt.description.is_empty() {
                        group_div = group_div.child(
                            div()
                                .text_color(muted)
                                .child(opt.description.clone().to_string()),
                        );
                    }
                }
            } else {
                for opt in group_options.iter() {
                    let checked = picks.contains(opt);
                    let entity = this.clone();
                    let opt_clone = opt.clone();
                    let current_index = option_index;
                    option_index += 1;

                    let checkbox = Checkbox::new(("options-option", current_index))
                        .label(opt.name.clone().to_string())
                        .accessibility_label(format!("{group_accessible_name}: {}", opt.name))
                        .checked(checked)
                        .on_change(move |checked, _, cx| {
                            let entity = entity.clone();
                            let opt_clone = opt_clone.clone();
                            entity.update(cx, |this, cx| {
                                if *checked {
                                    if !this.picks.contains(&opt_clone) {
                                        this.picks.push(opt_clone.clone());
                                    }
                                } else {
                                    this.picks.retain(|pick| pick != &opt_clone);
                                }
                                cx.notify();
                            });
                        });
                    group_div = group_div.child(checkbox);
                    if !opt.description.is_empty() {
                        group_div = group_div.child(
                            div()
                                .text_color(muted)
                                .child(opt.description.clone().to_string()),
                        );
                    }
                }
            }

            content = content.child(group_div);
        }

        // Required message.
        if !satisfied {
            content = content.child(
                div()
                    .id("options-required")
                    .test_support()
                    .text_color(danger)
                    .child(required_label.clone()),
            );
        }

        // Footer with cancel + ok.
        let entity_for_ok = this.clone();
        let cancel_button = Button::new("options-cancel")
            .label(cancel_label.clone())
            .on_click(|_, window, cx| window.close_dialog(cx));

        let ok_button = Button::new("options-ok")
            .label(ok_label.clone())
            .disabled(!satisfied)
            .on_click(move |_, window, cx| {
                if submit_dialog(&entity_for_ok, cx) {
                    window.close_dialog(cx);
                }
            });

        content.child(DialogFooter::new().child(cancel_button).child(ok_button))
    }
}

/// Submits the option dialog exactly once.
fn submit_dialog(dialog: &Entity<OptionsDialog>, cx: &mut App) -> bool {
    let completion = dialog.read(cx).completion();
    let Completion::Accepted(command) = completion else {
        return false;
    };
    let (view, session) = {
        let dialog = dialog.read(cx);
        (dialog.view.clone(), dialog.session.clone())
    };
    let outcome = submit_command(&view, &session, *command, cx);
    if !outcome.accepted() {
        return false;
    }
    dialog.update(cx, |dialog, _| dialog.submitted = true);
    true
}

/// Opens the install-time option picker.
pub fn show_install(
    prompt: OptionsPrompt,
    view: Entity<SessionView>,
    session: Arc<Session>,
    localizer: Entity<Localizer>,
    window: &mut Window,
    cx: &mut App,
) {
    let dialog = cx.new(|_cx| OptionsDialog::new_install(prompt, view, session, localizer.clone()));
    let dialog_entity = dialog.clone();

    window.open_dialog(cx, move |dialog_builder, _window, cx| {
        let title = dialog_entity
            .read(cx)
            .localizer
            .read(cx)
            .get("Options_Select");
        dialog_builder
            .title(title)
            .w(px(480.))
            .centered()
            .bg(design::modal_bg(Theme::global(cx)))
            .on_ok({
                let dialog = dialog_entity.clone();
                move |_, _window, cx| submit_dialog(&dialog, cx)
            })
            .child(dialog_entity.clone())
    });
}

/// Opens the edit-time option picker.
#[allow(clippy::too_many_arguments)]
pub fn show_edit(
    id: ModId,
    groups: Vec<OptionGroup>,
    picks: Vec<ModOption>,
    view: Entity<SessionView>,
    session: Arc<Session>,
    localizer: Entity<Localizer>,
    window: &mut Window,
    cx: &mut App,
) {
    let dialog =
        cx.new(|_cx| OptionsDialog::new_edit(id, groups, picks, view, session, localizer.clone()));
    let dialog_entity = dialog.clone();

    window.open_dialog(cx, move |dialog_builder, _window, cx| {
        let title = dialog_entity
            .read(cx)
            .localizer
            .read(cx)
            .get("Options_Select");
        dialog_builder
            .title(title)
            .w(px(480.))
            .centered()
            .bg(design::modal_bg(Theme::global(cx)))
            .on_ok({
                let dialog = dialog_entity.clone();
                move |_, _window, cx| submit_dialog(&dialog, cx)
            })
            .child(dialog_entity.clone())
    });
}
