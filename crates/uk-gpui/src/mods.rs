//! The Mods panel.
//!
//! This module owns the frontend-only state for the installed-mod workflow:
//! the filter, multi-selection, table sorting and widths, row drag-reorder,
//! context-menu commands, pending changes, and dropped files. Domain state
//! remains in `uk-app`; every mutation is sent through a [`Command`].

use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc};

use gpui_kit::{
    App, AppContext, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, Render, Role, SharedString, Stateful, StatefulInteractiveElement, Subscription,
    TestSupportExt, Window,
    base::Selectable,
    component::{
        Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        checkbox::Checkbox,
        dialog::DialogFooter,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        table::{Column, DataTable, TableDelegate, TableEvent, TableState},
        theme::Theme,
    },
    div,
    prelude::*,
    px,
};
use rustc_hash::FxHashMap;
use uk_app::{
    Command, FolderKind, ModEntry, ModId, ProfileName, ProfileService, Session,
    model::Profile,
    view::{Sort, load_index_of},
};

use crate::{
    design,
    localization::{FilePickerLabels, Localizer, file_picker_labels, format_message},
    session::{
        SessionView, dispatch_command, submit_command, submit_deferred_command,
        submit_replacement_command,
    },
};

/// The number of columns in the Mods table.
const COLUMN_COUNT: usize = 5;

/// The default column widths, in pixels.
const DEFAULT_COLUMN_WIDTHS: [f32; COLUMN_COUNT] = [40., 280., 120., 100., 90.];

/// The legacy destination used by the "Move to End" context action.
///
/// The domain clamps the destination to the list length, but retaining the
/// legacy value keeps the frontend command equivalent as well.
const MOVE_END_INDEX: usize = 9999;

/// The drag payload for a mod row.
#[derive(Clone)]
struct DragItem {
    /// The dragged mod.
    id: ModId,
    /// Whether this gesture is allowed to reorder the load order.
    ///
    /// The legacy frontend does not start a reorder while Control or Shift is
    /// held. The flag is set when the drag actually begins, so releasing a
    /// modifier before the drop does not accidentally enable reordering.
    reorder: Rc<Cell<bool>>,
}

/// The preview shown while a mod row is being dragged.
struct DragPreview {
    name: SharedString,
}

impl Render for DragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_2()
            .rounded(gpui_kit::component::theme::Theme::global(_cx).radius)
            .border_1()
            .border_color(gpui_kit::component::theme::Theme::global(_cx).accent)
            .bg(gpui_kit::component::theme::Theme::global(_cx).accent)
            .text_color(gpui_kit::component::theme::Theme::global(_cx).foreground)
            .child(self.name.clone())
    }
}

/// Starts a mod-row drag and mirrors the legacy selection behavior.
fn start_mod_drag(view: &Entity<SessionView>, drag: &DragItem, window: &mut Window, cx: &mut App) {
    let modifiers = window.modifiers();
    let reorder = !modifiers.shift && !modifiers.control;
    drag.reorder.set(reorder);
    if reorder {
        let dragged = drag.id;
        let selected = view.read(cx).selected().contains(&dragged);
        if !selected {
            view.update(cx, |view, cx| {
                view.clear_selection(cx);
                view.select_only(dragged, cx);
            });
        }
    }
}

/// The Mods panel's shared frontend state.
pub struct ModsUi {
    /// The session and snapshot shared with the rest of the workbench.
    view: Entity<SessionView>,
    /// The localized strings shared with the rest of the workbench.
    localizer: Entity<Localizer>,
    /// The domain session.
    session: Arc<Session>,
    /// The virtualized mod table.
    table: Entity<TableState<ModsDelegate>>,
    /// The name filter.
    filter: Entity<InputState>,
    /// The keyboard focus used by the table's custom navigation.
    focus: FocusHandle,
    /// The focus restored after the profile selector menu closes.
    profile_selector_focus: FocusHandle,
    /// The focus restored after the New Profile dialog closes.
    new_profile_focus: FocusHandle,
    /// The focus restored after the Profile Manager sheet closes.
    manage_profiles_focus: FocusHandle,
    /// Keeps the shared-state observers alive.
    _observers: Vec<Subscription>,
}

impl ModsUi {
    /// Builds the Mods panel state.
    pub fn new(
        view: Entity<SessionView>,
        localizer: Entity<Localizer>,
        session: Arc<Session>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = localizer.read(cx).get("Mod_Filter");
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let profile_selector_focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let new_profile_focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let manage_profiles_focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let delegate = ModsDelegate::new(
            view.clone(),
            localizer.clone(),
            session.clone(),
            focus.clone(),
        );
        let table = cx.new(|cx| {
            TableState::new(delegate, window, cx)
                .row_selectable(false)
                .col_selectable(false)
                .sortable(false)
                .col_movable(false)
        });

        let filter_subscription = cx.subscribe(&filter, |this, _, event, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let value = this.filter.read(cx).value().to_string();
            let view = this.view.clone();
            view.update(cx, |view, cx| view.set_filter(value, cx));
            this.table.update(cx, |table, cx| {
                table
                    .vertical_scroll_handle
                    .scroll_to_item(0, gpui_kit::ScrollStrategy::Top);
                cx.notify();
            });
        });
        let width_subscription = cx.subscribe(&table, |this, _, event, cx| {
            let TableEvent::ColumnWidthsChanged(widths) = event else {
                return;
            };
            let widths = widths.iter().map(|width| f32::from(*width)).collect();
            let view = this.view.clone();
            view.update(cx, |view, cx| view.set_column_widths(widths, cx));
        });
        let view_observer = cx.observe(&view, |this, _, cx| {
            this.table.update(cx, |_, cx| cx.notify());
            cx.notify();
        });
        let localizer_observer = cx.observe(&localizer, |_, _, cx| cx.notify());

        Self {
            view,
            localizer,
            session,
            table,
            filter,
            focus,
            profile_selector_focus,
            new_profile_focus,
            manage_profiles_focus,
            _observers: vec![
                filter_subscription,
                width_subscription,
                view_observer,
                localizer_observer,
            ],
        }
    }

    /// Handles a platform file drop on the Mods panel.
    fn handle_external_drop(
        &mut self,
        paths: &gpui_kit::ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) || self.view.read(cx).is_busy() {
            return;
        }
        let paths = paths.paths().to_vec();
        dispatch_paths(&self.view, &self.session, paths, cx);
    }

    /// Handles arrow-key navigation in the table.
    fn handle_key_down(
        &mut self,
        event: &gpui_kit::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        if (key != "up" && key != "down") || window.has_active_dialog(cx) {
            return;
        }
        let visible = self.view.read(cx).visible().to_vec();
        if visible.is_empty() {
            return;
        }
        let selected = self.view.read(cx).selected().to_vec();
        let current = if key == "down" {
            visible.iter().rposition(|id| selected.contains(id))
        } else {
            visible.iter().position(|id| selected.contains(id))
        };
        let Some(current) = current else {
            return;
        };
        let target = if key == "down" {
            current.saturating_add(1).min(visible.len() - 1)
        } else {
            current.saturating_sub(1)
        };
        let id = visible[target];
        let extend = event.keystroke.modifiers.shift;
        let view = self.view.clone();
        view.update(cx, |view, cx| {
            if extend {
                view.select_also(id, cx);
            } else {
                view.select_only(id, cx);
            }
        });
        cx.stop_propagation();
    }

    /// Renders the profile bar above the table.
    fn render_profile_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let snapshot = self.view.read(cx).snapshot().clone();
        let current = snapshot.profile.as_str().to_string();
        let profiles = snapshot.profiles.clone();
        let session = self.session.clone();
        let view = self.view.clone();
        let localizer = self.localizer.clone();
        let disabled = self.view.read(cx).is_busy() || window.has_active_dialog(cx);
        let enabled = snapshot
            .entries
            .iter()
            .filter(|entry| entry.enabled)
            .count();
        let total = snapshot.entries.len();
        let displayed = self.view.read(cx).visible().len();
        let active_label = self.localizer.read(cx).get("Profile_ActiveMods_2");
        let mods_label = self.localizer.read(cx).get("Profile_ActiveMods_1");
        let displayed_label = self.localizer.read(cx).get("Profile_ActiveMods_3");
        let new_label = self.localizer.read(cx).get("Profile_New");
        let manage_label = self.localizer.read(cx).get("Profile_Manage");
        let profile_select = self.localizer.read(cx).get("Profile_Select");
        let filter_label = self.localizer.read(cx).get("Mod_Filter");

        let selector_session = session.clone();
        let selector_view = view.clone();
        let selector_focus = self.profile_selector_focus.clone();
        let current_label = current.clone();
        let profile_button = Button::new("profile-selector")
            .label(current)
            .small()
            .selected(true)
            .disabled(disabled)
            .accessibility_label(profile_select)
            .track_focus(&selector_focus)
            .dropdown_menu({
                let menu_focus = selector_focus.clone();
                move |menu, window, cx| {
                    menu_focus.focus(window, cx);
                    let session = selector_session.clone();
                    let view = selector_view.clone();
                    profiles.iter().fold(menu, |menu, profile| {
                        let session = session.clone();
                        let view = view.clone();
                        let profile = profile.clone();
                        let is_current = profile.as_str() == current_label.as_str();
                        menu.item(
                            PopupMenuItem::new(profile.as_str().to_string())
                                .disabled(is_current)
                                .on_click(move |_, _, cx| {
                                    let _ = dispatch_command(
                                        &view,
                                        &session,
                                        Command::SwitchProfile(profile.clone()),
                                        cx,
                                    );
                                }),
                        )
                    })
                }
            });

        let new_session = session.clone();
        let new_view = view.clone();
        let new_localizer = localizer.clone();
        let new_button_focus = self.new_profile_focus.clone();
        let new_restore_focus = self.new_profile_focus.clone();
        let manage_session = session.clone();
        let manage_localizer = localizer.clone();
        let manage_view = view.clone();
        let manage_button_focus = self.manage_profiles_focus.clone();
        let manage_restore_focus = self.manage_profiles_focus.clone();

        design::command_bar(&ui)
            .id("profile-bar")
            .w_full()
            .h(px(36.))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .child(profile_button)
            .child(
                Button::new("profile-new")
                    .label(new_label)
                    .small()
                    .disabled(disabled)
                    .track_focus(&new_button_focus)
                    .on_click(move |_, window, cx| {
                        new_restore_focus.focus(window, cx);
                        show_new_profile(&new_view, &new_session, &new_localizer, window, cx);
                    }),
            )
            .child(
                Button::new("profile-manage")
                    .label(manage_label)
                    .small()
                    .disabled(disabled)
                    .track_focus(&manage_button_focus)
                    .on_click(move |_, window, cx| {
                        manage_restore_focus.focus(window, cx);
                        show_profile_manager(
                            &manage_view,
                            &manage_session,
                            &manage_localizer,
                            window,
                            cx,
                        );
                    }),
            )
            .child(div().flex_1())
            .child(design::pill(
                format!(
                    "{enabled} {active_label} / {total} {mods_label} / {displayed} \
                     {displayed_label}"
                ),
                ui.accent,
            ))
            .child(
                Input::new(&self.filter)
                    .id("mods-filter")
                    .w(px(200.))
                    .h(px(26.))
                    .aria_label(filter_label.clone())
                    .cleanable(true),
            )
    }

    /// Renders the pending-changes panel.
    fn render_pending(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let snapshot = self.view.read(cx).snapshot().clone();
        let pending = &snapshot.pending;
        let title = self.localizer.read(cx).get("Pending_Changes");
        let files_title = self.localizer.read(cx).get("Pending_Files");
        let apply = self.localizer.read(cx).get("Generic_Apply");
        let cancel = self.localizer.read(cx).get("Generic_Cancel");
        let apply_session = self.session.clone();
        let cancel_session = self.session.clone();
        let view = self.view.clone();
        let disabled = self.view.read(cx).is_busy() || window.has_active_dialog(cx);
        let files = pending.manifest.resources().collect::<Vec<_>>();

        div()
            .id("pending-changes")
            .w_full()
            .max_h(px(200.))
            .flex()
            .flex_col()
            .test_support()
            .bg(ui.muted)
            .border_t_1()
            .border_color(ui.border)
            .child(
                design::command_bar(&ui)
                    .h(px(32.))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(ui.foreground)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_color(
                                gpui_kit::component::theme::Theme::global(cx).muted_foreground,
                            )
                            .child(files_title),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("pending-apply")
                            .label(apply)
                            .primary()
                            .small()
                            .disabled(disabled)
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    let _ =
                                        dispatch_command(&view, &apply_session, Command::Apply, cx);
                                }
                            }),
                    )
                    .child(
                        Button::new("pending-cancel")
                            .label(cancel)
                            .small()
                            .disabled(disabled)
                            .on_click({
                                let view = view.clone();
                                move |_, _, cx| {
                                    let _ = dispatch_command(
                                        &view,
                                        &cancel_session,
                                        Command::CancelPending,
                                        cx,
                                    );
                                }
                            }),
                    ),
            )
            .child(design::scroll_area_max_h(
                "pending-files",
                170.,
                div().px_3().pb_2().children(files.into_iter().map(|file| {
                    div()
                        .font(gpui_kit::font("Noto Sans Mono"))
                        .child(file.to_string())
                })),
                window,
                cx,
            ))
    }
}

impl Render for ModsUi {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let snapshot = self.view.read(cx).snapshot();
        let pending = !snapshot.pending.is_empty();
        let table = DataTable::new(&self.table)
            .stripe(false)
            .bordered(true)
            .accessibility_label(self.localizer.read(cx).get("Tab_Mods"));

        div()
            .id("mod-list")
            .size_full()
            .flex()
            .flex_col()
            .on_drop(cx.listener(Self::handle_external_drop))
            .child(self.render_profile_bar(window, cx))
            .child(
                div()
                    .id("mod-table-container")
                    .flex_1()
                    .min_h_0()
                    .m_3()
                    .rounded(ui.radius)
                    .border_1()
                    .border_color(ui.border)
                    .overflow_hidden()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::handle_key_down))
                    .child(table),
            )
            .when(pending, |this| this.child(self.render_pending(window, cx)))
            .test_support()
    }
}

/// Supplies rows, cells, sorting, selection, and commands to the Mods table.
struct ModsDelegate {
    /// The shared session view.
    view: Entity<SessionView>,
    /// The shared localizer.
    localizer: Entity<Localizer>,
    /// The domain session.
    session: Arc<Session>,
    /// The keyboard focus used by the table's custom navigation.
    focus: FocusHandle,
}

impl ModsDelegate {
    /// Builds a delegate around the shared frontend state.
    fn new(
        view: Entity<SessionView>,
        localizer: Entity<Localizer>,
        session: Arc<Session>,
        focus: FocusHandle,
    ) -> Self {
        Self {
            view,
            localizer,
            session,
            focus,
        }
    }

    /// The mod id at a visible row index.
    fn id_at(&self, row_ix: usize, cx: &App) -> Option<ModId> {
        self.view.read(cx).visible().get(row_ix).copied()
    }

    /// The entry for a visible row index.
    fn entry_at(&self, row_ix: usize, cx: &App) -> Option<ModEntry> {
        let id = self.id_at(row_ix, cx)?;
        self.view
            .read(cx)
            .snapshot()
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .cloned()
    }

    /// The domain sort represented by a table column.
    fn sort_for_column(column: usize) -> Sort {
        match column {
            0 => Sort::Enabled,
            1 => Sort::Name,
            2 => Sort::Category,
            3 => Sort::Version,
            4 => Sort::Priority,
            _ => Sort::Enabled,
        }
    }

    /// Applies the legacy sort-header behavior.
    fn toggle_sort(&mut self, column: usize, cx: &mut Context<TableState<Self>>) {
        let sort = Self::sort_for_column(column);
        let (current, descending) = {
            let view = self.view.read(cx);
            (view.sort(), view.descending())
        };
        let descending = if current == sort {
            !descending
        } else {
            // The legacy frontend preserves the current direction when the
            // user chooses a different column.
            descending
        };
        let view = self.view.clone();
        view.update(cx, |view, cx| view.set_sort(sort, descending, cx));
    }

    /// The ids affected by a context-menu action.
    fn context_target(&self, id: ModId, cx: &App) -> Vec<ModId> {
        context_target(self.view.read(cx).selected(), id)
    }
}

impl TableDelegate for ModsDelegate {
    fn columns_count(&self, _cx: &App) -> usize {
        COLUMN_COUNT
    }

    fn rows_count(&self, cx: &App) -> usize {
        self.view.read(cx).visible().len()
    }

    fn column(&self, col_ix: usize, cx: &App) -> Column {
        let localizer = self.localizer.read(cx);
        let (key, name) = match col_ix {
            0 => ("enabled", SharedString::from("✓")),
            1 => ("name", localizer.get("Info_Name")),
            2 => ("category", localizer.get("Info_Category")),
            3 => ("version", localizer.get("Info_Version")),
            4 => ("priority", localizer.get("Info_Priority")),
            _ => ("", SharedString::default()),
        };
        let widths = self.view.read(cx).column_widths();
        let width = widths
            .get(col_ix)
            .copied()
            .or_else(|| DEFAULT_COLUMN_WIDTHS.get(col_ix).copied())
            .unwrap_or(100.);
        Column::new(key, name)
            .width(px(width))
            .min_width(px(24.))
            .max_width(px(1200.))
    }

    fn render_th(
        &mut self,
        col_ix: usize,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let label = self.column(col_ix, cx).name;
        let sort = Self::sort_for_column(col_ix);
        let (active, descending) = {
            let view = self.view.read(cx);
            (view.sort() == sort, view.descending())
        };
        let arrow = if active {
            if descending { " ▼" } else { " ▲" }
        } else {
            ""
        };
        div()
            .id(("mod-header", col_ix))
            .w_full()
            .h_full()
            .flex()
            .items_center()
            .on_click(cx.listener(move |table, _, _, cx| {
                table.delegate_mut().toggle_sort(col_ix, cx);
                table.refresh(cx);
            }))
            .child(label)
            .child(arrow)
            .into_any_element()
    }

    fn render_tr(
        &mut self,
        row_ix: usize,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let Some(id) = self.id_at(row_ix, cx) else {
            return div().id(("mod-row", row_ix));
        };
        let selected = self.view.read(cx).selected().contains(&id);
        let accent = gpui_kit::component::theme::Theme::global(cx).accent;

        div()
            .id(("mod-row", id.0))
            .when(selected, |this| this.border_l_2().border_color(accent))
            .on_click(cx.listener(move |table, event: &ClickEvent, window, cx| {
                let id = table.delegate().id_at(row_ix, cx).unwrap_or(id);
                let view = table.delegate().view.clone();
                let modifiers = event.modifiers();
                if modifiers.shift {
                    view.update(cx, |view, cx| view.select_through(id, cx));
                } else if modifiers.control {
                    view.update(cx, |view, cx| view.toggle_selected(id, cx));
                } else {
                    view.update(cx, |view, cx| view.select_only(id, cx));
                }
                table.delegate().focus.focus(window, cx);
            }))
            .can_drop(|drag, _, _| drag.downcast_ref::<DragItem>().is_some())
            .on_drop(cx.listener(move |table, drag: &DragItem, _, cx| {
                if !drag.reorder.get() || table.delegate().view.read(cx).is_busy() {
                    return;
                }
                let Some(target) = table.delegate().id_at(row_ix, cx) else {
                    return;
                };
                if target == drag.id {
                    return;
                }
                let (entries, selected) = {
                    let view = table.delegate().view.read(cx);
                    (view.snapshot().entries.clone(), view.selected().to_vec())
                };
                if let Some(command) = reorder_command(&entries, &selected, drag.id, target) {
                    let view = table.delegate().view.clone();
                    let session = table.delegate().session.clone();
                    let _ = dispatch_command(&view, &session, command, cx);
                }
            }))
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(entry) = self.entry_at(row_ix, cx) else {
            return div().into_any_element();
        };
        let id = entry.id;
        let name = entry.meta.name.to_string();
        let enable_accessible_label = format_message(
            self.localizer.read(cx).get("Mod_Enable_Accessible"),
            &[("mod", name.clone())],
        );
        let drag_view = self.view.clone();
        let disabled = self.view.read(cx).is_busy() || window.has_active_dialog(cx);
        let accent = gpui_kit::component::theme::Theme::global(cx).accent;
        let content = match col_ix {
            0 => {
                let id = entry.id;
                let enabled = entry.enabled;
                let session = self.session.clone();
                let view = self.view.clone();
                Checkbox::new(("mod-enabled", id.0))
                    .checked(enabled)
                    .disabled(disabled)
                    .aria_label(enable_accessible_label)
                    .on_change(move |checked, _, cx| {
                        cx.stop_propagation();
                        let _ = dispatch_command(
                            &view,
                            &session,
                            Command::SetEnabled {
                                ids:     vec![id],
                                enabled: *checked,
                            },
                            cx,
                        );
                    })
                    .into_any_element()
            }
            1 => {
                div()
                    .w_full()
                    .truncate()
                    .child(entry.meta.name.to_string())
                    .into_any_element()
            }
            2 => {
                div()
                    .w_full()
                    .truncate()
                    .child(
                        self.localizer
                            .read(cx)
                            .get(entry.meta.category.to_loc_str()),
                    )
                    .into_any_element()
            }
            3 => {
                div()
                    .w_full()
                    .child(entry.meta.version.to_string())
                    .into_any_element()
            }
            4 => {
                let entries = &self.view.read(cx).snapshot().entries;
                let priority = load_index_of(entries, entry.id).unwrap_or_default();
                div()
                    .w_full()
                    .child(priority.to_string())
                    .into_any_element()
            }
            _ => div().into_any_element(),
        };

        div()
            .id(SharedString::from(format!("mod-cell:{}:{col_ix}", id.0)))
            .test_support()
            .w_full()
            .h_full()
            .on_drag(
                DragItem {
                    id,
                    reorder: Rc::new(Cell::new(false)),
                },
                move |drag, _, window, cx| {
                    start_mod_drag(&drag_view, drag, window, cx);
                    cx.new(|_| {
                        DragPreview {
                            name: name.clone().into(),
                        }
                    })
                },
            )
            .drag_over::<DragItem>(move |style, drag, _, _| {
                if drag.reorder.get() {
                    style.border_t_2().border_color(accent)
                } else {
                    style
                }
            })
            .child(content)
            .into_any_element()
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, cx: &App) -> Option<SharedString> {
        let entry = self.entry_at(row_ix, cx)?;
        if col_ix == 2 {
            return Some(
                self.localizer
                    .read(cx)
                    .get(entry.meta.category.to_loc_str()),
            );
        }
        let value = match col_ix {
            0 => entry.enabled.to_string(),
            1 => entry.meta.name.to_string(),
            3 => entry.meta.version.to_string(),
            4 => {
                load_index_of(&self.view.read(cx).snapshot().entries, entry.id)
                    .unwrap_or_default()
                    .to_string()
            }
            _ => return None,
        };
        Some(value.into())
    }

    fn row_label(&self, row_ix: usize, cx: &App) -> Option<SharedString> {
        let entry = self.entry_at(row_ix, cx)?;
        let localizer = self.localizer.read(cx);
        let state = localizer.get(if entry.enabled {
            "Mod_Enabled"
        } else {
            "Mod_Disabled"
        });
        Some(
            format_message(localizer.get("Mod_Row_Label"), &[
                ("name", entry.meta.name.to_string()),
                ("version", entry.meta.version.to_string()),
                ("state", state.to_string()),
            ])
            .into(),
        )
    }

    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(id) = self.id_at(row_ix, cx) else {
            return menu;
        };
        let Some(entry) = self.entry_at(row_ix, cx) else {
            return menu;
        };
        let ids = self.context_target(id, cx);
        let session = self.session.clone();
        let table_focus = self.focus.clone();
        let localizer = self.localizer.clone();
        let view = self.view.read(cx);
        let busy = view.is_busy();
        let profiles = self
            .view
            .read(cx)
            .snapshot()
            .profiles
            .iter()
            .filter(|profile| profile.as_str() != self.view.read(cx).snapshot().profile.as_str())
            .cloned()
            .collect::<Vec<_>>();
        let send_label = localizer.read(cx).get("Mod_Send");
        let update_label = localizer.read(cx).get("Generic_Update");
        let dev_update_label = localizer.read(cx).get("Mod_Dev_Update");
        let uninstall_label = localizer.read(cx).get("Mod_Uninstall");
        let toggle_label = localizer.read(cx).get(if entry.enabled {
            "Mod_Disable"
        } else {
            "Mod_Enable"
        });
        let view_label = localizer.read(cx).get("Mod_View");
        let extract_label = localizer.read(cx).get("Mod_Extract");
        let move_start_label = localizer.read(cx).get("Mod_Move_Start");
        let move_end_label = localizer.read(cx).get("Mod_Move_End");
        let picker_title = localizer.read(cx).get("Mod_Select_Title");
        let picker_filters = file_picker_labels(localizer.read(cx));
        let unpack_title = localizer.read(cx).get("Mod_Unpack_Folder");
        let prompt = format_message(localizer.read(cx).get("Mod_Uninstall_Confirmation"), &[(
            "mod_name",
            entry.meta.name.to_string(),
        )]);
        let update_titles = ids
            .iter()
            .map(|target| {
                let name = self
                    .view
                    .read(cx)
                    .snapshot()
                    .entries
                    .iter()
                    .find(|candidate| candidate.id == *target)
                    .map(|candidate| candidate.meta.name.to_string())
                    .unwrap_or_default();
                format_message(localizer.read(cx).get("Mod_Update_Folder"), &[(
                    "mod_name", name,
                )])
            })
            .collect::<Vec<_>>();

        let send_session = session.clone();
        let send_view = self.view.clone();
        let send_ids = ids.clone();
        let send_menu = PopupMenu::build(window, cx, move |menu, _, _| {
            profiles.into_iter().fold(menu, |menu, profile| {
                let session = send_session.clone();
                let view = send_view.clone();
                let profile = profile.clone();
                let ids = send_ids.clone();
                menu.item(PopupMenuItem::new(profile.as_str().to_string()).on_click(
                    move |_, _, cx| {
                        let _ = dispatch_command(
                            &view,
                            &session,
                            Command::AddToProfile {
                                ids:     ids.clone(),
                                profile: profile.clone(),
                            },
                            cx,
                        );
                    },
                ))
            })
        });
        let mut menu = menu
            .item(PopupMenuItem::submenu(send_label, send_menu).disabled(busy || ids.is_empty()));
        let update_session = session.clone();
        let update_view = self.view.clone();
        let update_title = picker_title.clone();
        let update_filters = picker_filters.clone();
        menu = menu.item(PopupMenuItem::new(update_label).disabled(busy).on_click(
            move |_, window, cx| {
                pick_update_file(
                    &update_view,
                    &update_session,
                    id,
                    update_title.clone(),
                    update_filters.clone(),
                    window,
                    cx,
                );
            },
        ));
        let dev_session = session.clone();
        let dev_view = self.view.clone();
        let dev_ids = ids.clone();
        menu = menu.item(
            PopupMenuItem::new(dev_update_label)
                .disabled(busy)
                .on_click(move |_, window, cx| {
                    pick_dev_update_folders(
                        &dev_view,
                        &dev_session,
                        dev_ids.clone(),
                        update_titles.clone(),
                        window,
                        cx,
                    );
                }),
        );
        let uninstall_session = session.clone();
        let uninstall_view = self.view.clone();
        let uninstall_ids = ids.clone();
        let uninstall_localizer = localizer.clone();
        let uninstall_focus = table_focus.clone();
        menu = menu.item(PopupMenuItem::new(uninstall_label).disabled(busy).on_click(
            move |_, window, cx| {
                uninstall_focus.focus(window, cx);
                confirm_command(
                    &uninstall_view,
                    &uninstall_session,
                    Command::Uninstall(uninstall_ids.clone()),
                    prompt.clone(),
                    &uninstall_localizer,
                    window,
                    cx,
                );
            },
        ));
        let toggle_session = session.clone();
        let toggle_view = self.view.clone();
        let toggle_ids = ids.clone();
        let enabled = !entry.enabled;
        menu = menu.item(PopupMenuItem::new(toggle_label).disabled(busy).on_click(
            move |_, _, cx| {
                let _ = dispatch_command(
                    &toggle_view,
                    &toggle_session,
                    Command::SetEnabled {
                        ids: toggle_ids.clone(),
                        enabled,
                    },
                    cx,
                );
            },
        ));
        let view_session = session.clone();
        let view_entity = self.view.clone();
        let extract_session = session.clone();
        let extract_view = self.view.clone();
        let extract_ids = ids.clone();
        let move_start_session = session.clone();
        let move_start_view = self.view.clone();
        let move_start_ids = ids.clone();
        let move_end_session = session.clone();
        let move_end_view = self.view.clone();
        let move_end_ids = ids.clone();
        menu = menu
            .item(
                PopupMenuItem::new(view_label)
                    .disabled(busy)
                    .on_click(move |_, _, cx| {
                        let _ = dispatch_command(
                            &view_entity,
                            &view_session,
                            Command::OpenFolder(FolderKind::Mod(id)),
                            cx,
                        );
                    }),
            )
            .item(PopupMenuItem::new(extract_label).disabled(busy).on_click(
                move |_, window, cx| {
                    pick_extract_folder(
                        &extract_view,
                        &extract_session,
                        extract_ids.clone(),
                        unpack_title.clone(),
                        window,
                        cx,
                    );
                },
            ))
            .item(
                PopupMenuItem::new(move_start_label)
                    .disabled(busy)
                    .on_click(move |_, _, cx| {
                        let _ = dispatch_command(
                            &move_start_view,
                            &move_start_session,
                            Command::MoveTo {
                                ids:   move_start_ids.clone(),
                                index: 0,
                            },
                            cx,
                        );
                    }),
            )
            .item(
                PopupMenuItem::new(move_end_label)
                    .disabled(busy)
                    .on_click(move |_, _, cx| {
                        let _ = dispatch_command(
                            &move_end_view,
                            &move_end_session,
                            Command::MoveTo {
                                ids:   move_end_ids.clone(),
                                index: MOVE_END_INDEX,
                            },
                            cx,
                        );
                    }),
            );
        menu
    }

    fn render_empty(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let snapshot = self.view.read(cx).snapshot();
        if !snapshot.entries.is_empty() {
            // A filter that matches nothing keeps the legacy empty table body.
            return div().size_full().into_any_element();
        }
        let has_config = self.session.core().settings().platform_config().is_some();
        let platform = self.session.core().settings().current_mode.to_string();
        let (message, hint) = if has_config {
            (
                self.localizer.read(cx).get("Helper_Modlist_NoMods"),
                self.localizer.read(cx).get("Helper_Modlist_NoMods_Hint"),
            )
        } else {
            (
                format_message(self.localizer.read(cx).get("Helper_Modlist_NoConfig"), &[(
                    "platform", platform,
                )])
                .into(),
                self.localizer.read(cx).get("Helper_Modlist_NoConfig_Hint"),
            )
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .p_8()
            .child(div().child(message))
            .child(
                div()
                    .text_color(gpui_kit::component::theme::Theme::global(cx).muted_foreground)
                    .child(hint),
            )
            .into_any_element()
    }
}

/// The ids affected by a context-menu action.
///
/// A clicked row is part of the current selection, so the action applies to
/// the whole selection. Otherwise it applies only to the clicked row.
fn context_target(selected: &[ModId], clicked: ModId) -> Vec<ModId> {
    if selected.contains(&clicked) {
        selected.to_vec()
    } else {
        vec![clicked]
    }
}

/// Builds the command for a row reorder.
///
/// The destination is always the target's load-order index, never its display
/// row index. A selected dragged row moves the whole selection.
fn reorder_command(
    entries: &[ModEntry],
    selected: &[ModId],
    dragged: ModId,
    target: ModId,
) -> Option<Command> {
    if dragged == target {
        return None;
    }
    let ids = if selected.contains(&dragged) {
        selected.to_vec()
    } else {
        vec![dragged]
    };
    let index = load_index_of(entries, target).unwrap_or(entries.len());
    Some(Command::MoveTo { ids, index })
}

/// The command for one or more dropped or picked paths.
///
/// One path gets the full inspection flow; multiple paths are installed as a
/// batch with their default options.
fn command_for_paths(paths: &[PathBuf]) -> Option<Command> {
    match paths {
        [path] => {
            Some(Command::Open {
                path: path.clone(),
                meta: None,
            })
        }
        [] => None,
        paths => {
            Some(Command::InstallBatch {
                paths:   paths.to_vec(),
                replace: None,
            })
        }
    }
}

/// Sends one or more dropped or picked paths to the session.
pub fn dispatch_paths(
    view: &Entity<SessionView>,
    session: &Session,
    paths: Vec<PathBuf>,
    cx: &mut App,
) {
    if let Some(command) = command_for_paths(&paths) {
        let _ = dispatch_command(view, session, command, cx);
    }
}

/// Opens the native picker for an updated mod file.
fn pick_update_file(
    view: &Entity<SessionView>,
    session: &Arc<Session>,
    id: ModId,
    title: SharedString,
    filters: FilePickerLabels,
    window: &mut Window,
    cx: &mut App,
) {
    let session = session.clone();
    let view = view.clone();
    let window_handle = window.window_handle();
    let task = cx.spawn(async move |cx| {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(title.to_string())
            .add_filter(filters.any_mod.clone(), &["zip", "rar", "7z", "bnp", "txt"])
            .add_filter(filters.ukmm_mod.clone(), &["zip"])
            .add_filter(filters.bcml_mod.clone(), &["bnp"])
            .add_filter(filters.legacy_mod.clone(), &["zip", "rar", "7z", "txt"])
            .add_filter(filters.all_files.clone(), &["*"]);
        let Some(file) = dialog.pick_file().await else {
            return;
        };
        let path = file.path().to_path_buf();
        let modal_open = cx
            .update_window(window_handle, |_, window, cx| window.has_active_dialog(cx))
            .unwrap_or(true);
        cx.update(|cx| {
            let command = Command::UpdateFromPath {
                id,
                path: path.clone(),
                meta: None,
            };
            let _ = submit_replacement_command(&view, &session, command, path, id, modal_open, cx);
        });
    });
    task.detach();
}

/// Opens one native folder picker per mod for a developer update.
fn pick_dev_update_folders(
    view: &Entity<SessionView>,
    session: &Arc<Session>,
    ids: Vec<ModId>,
    titles: Vec<String>,
    window: &mut Window,
    cx: &mut App,
) {
    let session = session.clone();
    let view = view.clone();
    let window_handle = window.window_handle();
    let task = cx.spawn(async move |cx| {
        let mut folders = Vec::with_capacity(ids.len());
        for title in titles {
            let Some(folder) = rfd::AsyncFileDialog::new()
                .set_title(title)
                .pick_folder()
                .await
            else {
                return;
            };
            folders.push(folder.path().to_path_buf());
        }
        let modal_open = cx
            .update_window(window_handle, |_, window, cx| window.has_active_dialog(cx))
            .unwrap_or(true);
        cx.update(|cx| {
            let command = Command::DevUpdate { ids, folders };
            let _ = submit_deferred_command(&view, &session, command, modal_open, cx);
        });
    });
    task.detach();
}

/// Opens the native destination picker for extracting mods.
fn pick_extract_folder(
    view: &Entity<SessionView>,
    session: &Arc<Session>,
    ids: Vec<ModId>,
    title: SharedString,
    window: &mut Window,
    cx: &mut App,
) {
    let session = session.clone();
    let view = view.clone();
    let window_handle = window.window_handle();
    let task = cx.spawn(async move |cx| {
        let Some(folder) = rfd::AsyncFileDialog::new()
            .set_title(title.to_string())
            .pick_folder()
            .await
        else {
            return;
        };
        let dest = folder.path().to_path_buf();
        let modal_open = cx
            .update_window(window_handle, |_, window, cx| window.has_active_dialog(cx))
            .unwrap_or(true);
        cx.update(|cx| {
            let command = Command::Extract { ids, dest };
            let _ = submit_deferred_command(&view, &session, command, modal_open, cx);
        });
    });
    task.detach();
}

/// Opens a confirmation dialog and dispatches `command` only after approval.
fn confirm_command(
    view: &Entity<SessionView>,
    session: &Arc<Session>,
    command: Command,
    prompt: String,
    localizer: &Entity<Localizer>,
    window: &mut Window,
    cx: &mut App,
) {
    if view.read(cx).is_busy() || window.has_active_dialog(cx) {
        return;
    }
    let session = session.clone();
    let view = view.clone();
    let title = localizer.read(cx).get("Generic_Confirm");
    let cancel = localizer.read(cx).get("Generic_Cancel");
    let confirm = localizer.read(cx).get("Generic_OK");
    let submitted = Rc::new(Cell::new(false));
    let submitted_for_dialog = submitted.clone();
    window.open_dialog(cx, move |dialog, _window, cx| {
        let session = session.clone();
        let view = view.clone();
        let command = command.clone();
        let submitted = submitted_for_dialog.clone();
        let theme = Theme::global(cx);
        dialog
            .title(title.clone())
            .close_button(false)
            .w(px(420.))
            .centered()
            .bg(design::modal_bg(theme))
            .on_ok({
                let session = session.clone();
                let view = view.clone();
                let command = command.clone();
                let submitted = submitted.clone();
                move |_, _window, cx| {
                    submit_confirmation(&view, &session, command.clone(), &submitted, cx)
                }
            })
            .child(
                div()
                    .id("confirm-dialog-content")
                    .p_2()
                    .test_support()
                    .role(Role::Group)
                    .aria_label(title.clone())
                    .child(prompt.clone()),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("confirm-cancel")
                            .label(cancel.clone())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(Button::new("confirm-ok").label(confirm.clone()).on_click({
                        let session = session.clone();
                        let view = view.clone();
                        let command = command.clone();
                        let submitted = submitted.clone();
                        move |_, window, cx| {
                            if submit_confirmation(&view, &session, command.clone(), &submitted, cx)
                            {
                                window.close_dialog(cx);
                            }
                        }
                    })),
            )
    });
}

/// Submits a confirmation exactly once.
fn submit_confirmation(
    view: &Entity<SessionView>,
    session: &Arc<Session>,
    command: Command,
    submitted: &Rc<Cell<bool>>,
    cx: &mut App,
) -> bool {
    if submitted.get() {
        return false;
    }
    let outcome = submit_command(view, session, command, cx);
    if !outcome.accepted() {
        return false;
    }
    submitted.set(true);
    true
}

/// Opens the New Profile dialog.
fn show_new_profile(
    view: &Entity<SessionView>,
    session: &Arc<Session>,
    localizer: &Entity<Localizer>,
    window: &mut Window,
    cx: &mut App,
) {
    if view.read(cx).is_busy() || window.has_active_dialog(cx) {
        return;
    }
    let title = localizer.read(cx).get("Profile_New");
    let label = localizer.read(cx).get("Profile_New_Label");
    let cancel = localizer.read(cx).get("Generic_Cancel");
    let ok = localizer.read(cx).get("Generic_OK");
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(label.clone()));
    let initial_focus = Cell::new(true);
    let session = session.clone();
    let view = view.clone();
    let submitted = Rc::new(Cell::new(false));
    let submitted_for_dialog = submitted.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            input.read(cx).focus_handle(cx).focus(window, cx);
        }
        let session = session.clone();
        let view = view.clone();
        let input = input.clone();
        let submitted = submitted_for_dialog.clone();
        let valid = ProfileName::parse(input.read(cx).value()).is_ok();
        dialog
            .title(title.clone())
            .close_button(false)
            .w(px(420.))
            .centered()
            .bg(design::modal_bg(Theme::global(cx)))
            .on_ok({
                let session = session.clone();
                let view = view.clone();
                let input = input.clone();
                let submitted = submitted.clone();
                move |_, window, cx| {
                    submit_new_profile(&input, &view, &session, &submitted, window, cx)
                }
            })
            .child(
                div()
                    .id("new-profile-dialog-content")
                    .p_2()
                    .test_support()
                    .role(Role::Group)
                    .aria_label(title.clone())
                    .child(
                        Input::new(&input)
                            .id("new-profile-name")
                            .aria_label(label.clone()),
                    ),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("new-profile-cancel")
                            .label(cancel.clone())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("new-profile-ok")
                            .label(ok.clone())
                            .disabled(!valid)
                            .on_click({
                                let session = session.clone();
                                let view = view.clone();
                                let input = input.clone();
                                let submitted = submitted.clone();
                                move |_, window, cx| {
                                    if submit_new_profile(
                                        &input, &view, &session, &submitted, window, cx,
                                    ) {
                                        window.close_dialog(cx);
                                    }
                                }
                            }),
                    ),
            )
    });
}

/// Submits the New Profile dialog exactly once.
fn submit_new_profile(
    input: &Entity<InputState>,
    view: &Entity<SessionView>,
    session: &Arc<Session>,
    submitted: &Rc<Cell<bool>>,
    _window: &mut Window,
    cx: &mut App,
) -> bool {
    if submitted.get() {
        return false;
    }
    let Ok(profile) = ProfileName::parse(input.read(cx).value()) else {
        return false;
    };
    let outcome = submit_command(view, session, Command::CreateProfile(profile), cx);
    if !outcome.accepted() {
        return false;
    }
    submitted.set(true);
    true
}

/// Stable focus targets for the sheet's action buttons and the "New Profile"
/// button.
///
/// Kept on the manager for the sheet's entire lifetime, so the tab order of
/// the action bar survives the selection changing in the rail.
#[derive(Clone)]
struct ProfileFocus {
    /// The "New Profile" button in the rail footer.
    new_profile: FocusHandle,
    /// The "Switch to this profile" button in the detail header.
    switch_profile: FocusHandle,
    /// The "Rename" button.
    rename: FocusHandle,
    /// The "Duplicate" button.
    duplicate: FocusHandle,
    /// The "Delete" button.
    delete: FocusHandle,
}

/// The live contents of the profile manager sheet.
///
/// Two panes: a left rail listing every profile with its mod count, and a
/// right pane previewing the selected profile's mods and actions. Clicking a
/// row previews the profile in the detail pane; the session profile only
/// changes when the user explicitly switches to it.
struct ProfileManager {
    /// The shared view containing the current profile list.
    view: Entity<SessionView>,
    /// The domain session.
    session: Arc<Session>,
    /// The localized strings shared with the workbench.
    localizer: Entity<Localizer>,
    /// The profile whose contents are shown in the detail pane.
    selected: ProfileName,
    /// The selected profile's saved mods and load order.
    selected_profile: Option<Profile>,
    /// Every profile's mod count, keyed by profile name. Computed when the
    /// manager reloads and shown beside each profile in the rail.
    profile_counts: FxHashMap<ProfileName, usize>,
    /// The profile list the counts were computed from, and the session
    /// revision they were computed at.
    ///
    /// Counting reads every profile file, so the counts are refreshed only
    /// when the list or the revision changes while the session is idle — a
    /// running job publishes a snapshot per progress step, and those steps
    /// must not re-read the whole profile store.
    counted_profiles: Vec<ProfileName>,
    /// The revision the counts were computed at.
    counts_revision: u64,
    /// The profile the detail pane's contents were read from, and the
    /// revision they were read at.
    counted_selected: ProfileName,
    /// The revision the selected profile was read at.
    selected_revision: u64,
    /// Stable focus targets for the profile selection buttons, keyed by name.
    row_focus: FxHashMap<String, FocusHandle>,
    /// Stable focus targets for the sheet's action buttons.
    focus: ProfileFocus,
    /// Keeps the manager synchronized with profile changes.
    _view: Subscription,
}

impl ProfileManager {
    /// Selects a profile and reloads its saved contents.
    ///
    /// This only previews the profile in the detail pane: the session's
    /// current profile is not changed unless the user explicitly switches to
    /// it.
    fn select_profile(&mut self, profile: ProfileName, cx: &mut Context<Self>) {
        self.selected = profile;
        self.reload_selected(cx);
    }

    /// Creates stable focus targets for newly visible profile rows.
    fn ensure_row_focus(&mut self, profiles: &[ProfileName], cx: &mut Context<Self>) {
        self.row_focus.retain(|name, _| {
            profiles
                .iter()
                .any(|profile| profile.as_str() == name.as_str())
        });
        for profile in profiles {
            let name = profile.as_str().to_string();
            self.row_focus
                .entry(name)
                .or_insert_with(|| cx.focus_handle().tab_index(0).tab_stop(true));
        }
    }

    /// Reloads the selected profile through the app-layer profile service,
    /// and refreshes the mod counts shown for every profile in the rail.
    ///
    /// Both reads hit the profile store on disk, so they are cached on the
    /// profile list, the selected profile, and the session revision: selection,
    /// filtering, and sorting notify the view without bumping the revision and
    /// must not re-read anything, and a running job's per-step snapshots are
    /// coalesced into the single refresh when the job finishes.
    fn reload_selected(&mut self, cx: &mut Context<Self>) {
        let (profiles, revision, busy) = {
            let view = self.view.read(cx);
            let snapshot = view.snapshot();
            (snapshot.profiles.clone(), snapshot.revision, view.is_busy())
        };
        self.ensure_row_focus(&profiles, cx);
        if !profiles.contains(&self.selected) {
            self.selected = profiles
                .first()
                .cloned()
                .unwrap_or_else(|| ProfileName::from_existing("Default"));
        }
        let refresh_counts =
            !busy && (profiles != self.counted_profiles || revision != self.counts_revision);
        let refresh_selected =
            self.selected != self.counted_selected || (!busy && revision != self.selected_revision);
        if refresh_counts || refresh_selected {
            let settings = self.session.core().settings();
            let service = ProfileService::new(&settings);
            if refresh_counts {
                self.profile_counts = service.counts().into_iter().collect();
                self.counted_profiles = profiles.clone();
                self.counts_revision = revision;
            }
            if refresh_selected {
                self.selected_profile = service.read(&self.selected).ok().flatten();
                self.counted_selected = self.selected.clone();
                self.selected_revision = revision;
            }
        }
        cx.notify();
    }
}

impl Render for ProfileManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The theme is cloned out of the app on purpose: refreshing the focus
        // targets borrows the app mutably, and a borrow of the live theme
        // would still be alive across that call.
        let theme = Theme::global(cx).clone();
        let busy = self.view.read(cx).is_busy();

        let (profiles, current) = {
            let snapshot = self.view.read(cx).snapshot();
            (snapshot.profiles.clone(), snapshot.profile.clone())
        };
        self.ensure_row_focus(&profiles, cx);
        let selected = self.selected.clone();

        let localizer = self.localizer.read(cx);
        let label_profiles = localizer.get("Profile_Label").clone();
        let label_new = localizer.get("Profile_New").clone();
        let label_in_use = localizer.get("Profile_In_Use").clone();
        let label_switch = localizer.get("Profile_Switch").clone();
        let label_no_mods = localizer.get("Profile_NoMods").clone();
        let label_rename = localizer.get("Profile_Rename").clone();
        let label_duplicate = localizer.get("Profile_Duplicate").clone();
        let label_delete = localizer.get("Generic_Delete").clone();
        let acc_select = localizer.get("Profile_Select_Accessible").clone();
        let acc_rename = localizer.get("Profile_Rename_Accessible").clone();
        let acc_duplicate = localizer.get("Profile_Duplicate_Accessible").clone();
        let acc_delete = localizer.get("Profile_Delete_Accessible").clone();

        let counts = self.profile_counts.clone();
        let selected_count = counts.get(&selected).copied().unwrap_or(0);
        let selected_mods: Vec<String> = self
            .selected_profile
            .as_ref()
            .map(|profile| {
                let mods = profile.mods();
                profile
                    .load_order()
                    .iter()
                    .filter_map(|hash| mods.get(hash))
                    .map(|mod_| mod_.meta.name.to_string())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let subtitle: SharedString = if selected_count == 1 {
            localizer.get("Profile_Mod_Count_One")
        } else {
            format_message(localizer.get("Profile_Mod_Count"), &[(
                "count",
                selected_count.to_string(),
            )])
            .into()
        };
        let selected_is_current = current == selected;
        let selected_name = selected.to_string();

        let row_focus = self.row_focus.clone();
        let focus = self.focus.clone();
        let view = self.view.clone();
        let session = self.session.clone();
        let localizer_entity = self.localizer.clone();
        let manager = cx.entity();
        // A fresh handle stands in for a row whose focus target is missing;
        // the row map falls back to it instead of panicking.
        let fallback_row_focus = cx.focus_handle().tab_index(0).tab_stop(true);

        // The rail's rows share two color treatments: a plain row that lifts
        // on hover, and the selected row, which keeps the selection color.
        let row_variant = ButtonCustomVariant::new(cx)
            .foreground(theme.muted_foreground)
            .hover(theme.secondary_hover)
            .active(theme.secondary_active);
        let selected_variant = ButtonCustomVariant::new(cx)
            .foreground(theme.foreground)
            .hover(theme.selection)
            .active(theme.secondary_active);

        div()
            .id("profile-manager-dialog-content")
            .test_support()
            .size_full()
            .flex()
            .child(
                // Left rail: the profile list, with its section header above
                // and the "New Profile" button in the footer.
                div()
                    .w(px(240.))
                    .flex_shrink_0()
                    .bg(theme.secondary)
                    .border_r_1()
                    .border_color(theme.border)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px_4()
                            .py_3()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(design::section_header(&theme, label_profiles)),
                    )
                    .child(div().flex_1().min_h_0().child(design::scroll_area(
                        "profile-manager-list",
                        div().children(profiles.iter().enumerate().map(|(index, profile)| {
                            let is_selected = selected == *profile;
                            let in_use = current == *profile;
                            let profile_name = profile.as_str().to_string();
                            let count = counts.get(profile).copied().unwrap_or(0);
                            // `ensure_row_focus` ran above, so the map normally
                            // hits; a fresh handle is the fallback, not a panic.
                            let select_focus = row_focus
                                .get(profile.as_str())
                                .cloned()
                                .unwrap_or_else(|| fallback_row_focus.clone());
                            let select_accessible_label = format_message(acc_select.clone(), &[(
                                "profile",
                                profile_name.clone(),
                            )]);
                            let manager = manager.clone();
                            let profile = profile.clone();

                            let content = div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    // The name wraps instead of truncating: a
                                    // profile called "Breath of the Wild"
                                    // must stay readable in full.
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .when(is_selected, |this| {
                                            this.font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                                .text_color(theme.foreground)
                                        })
                                        .when(!is_selected, |this| {
                                            this.text_color(theme.muted_foreground)
                                        })
                                        .child(profile_name.clone()),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(12.))
                                        .text_color(theme.muted_foreground)
                                        .child(count.to_string()),
                                )
                                .when(in_use, |this| {
                                    this.child(
                                        design::pill(label_in_use.clone(), theme.accent)
                                            .flex_shrink_0(),
                                    )
                                });

                            div()
                                .id(format!("profile-manager-row:{}", profile.as_str()))
                                .test_support()
                                .w_full()
                                .flex()
                                .items_center()
                                .border_b_1()
                                .border_color(theme.border)
                                .when(is_selected, |this| {
                                    this.bg(theme.selection).child(
                                        div().w(px(2.)).h(px(24.)).flex_shrink_0().bg(theme.accent),
                                    )
                                })
                                .child(
                                    Button::new(("profile-select", index))
                                        .accessibility_label(select_accessible_label)
                                        .custom(if is_selected {
                                            selected_variant
                                        } else {
                                            row_variant
                                        })
                                        .track_focus(&select_focus)
                                        .flex_1()
                                        .on_click({
                                            let focus = select_focus.clone();
                                            let manager = manager.clone();
                                            let profile = profile.clone();
                                            move |_, window, cx| {
                                                focus.focus(window, cx);
                                                manager.update(cx, |manager, cx| {
                                                    manager.select_profile(profile.clone(), cx);
                                                });
                                            }
                                        })
                                        .child(content),
                                )
                        })),
                        window,
                        cx,
                    )))
                    .child(
                        div()
                            .px_4()
                            .py_3()
                            .border_t_1()
                            .border_color(theme.border)
                            .child(
                                Button::new("profile-manager-new")
                                    .icon(Icon::from(gpui_kit::assets::IconName::Plus))
                                    .label(label_new.clone())
                                    .compact()
                                    .disabled(busy)
                                    .track_focus(&focus.new_profile)
                                    .w_full()
                                    .on_click({
                                        let view = view.clone();
                                        let session = session.clone();
                                        let localizer = localizer_entity.clone();
                                        let new_focus = focus.new_profile.clone();
                                        move |_, window, cx| {
                                            // The dialog restores the focus
                                            // to the button that opened it.
                                            new_focus.focus(window, cx);
                                            show_new_profile(
                                                &view, &session, &localizer, window, cx,
                                            )
                                        }
                                    }),
                            ),
                    ),
            )
            .child(
                // Right pane: the selected profile's header, its mods, and the
                // pane-level action bar.
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .w_full()
                            .border_b_1()
                            .border_color(theme.border)
                            .px_4()
                            .py_3()
                            .flex()
                            .items_start()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        // The name wraps rather than
                                        // ellipsizes, so the header always
                                        // shows the profile in full.
                                        div()
                                            .text_size(px(20.))
                                            .font_weight(gpui_kit::FontWeight::BOLD)
                                            .text_color(theme.foreground)
                                            .whitespace_normal()
                                            .child(selected_name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .text_color(theme.muted_foreground)
                                            .child(subtitle.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .when(selected_is_current, |this| {
                                        this.child(design::pill(label_in_use.clone(), theme.accent))
                                    })
                                    .when(!selected_is_current, |this| {
                                        this.child({
                                            let view = view.clone();
                                            let session = session.clone();
                                            let selected = selected.clone();
                                            Button::new(("profile-switch", 0usize))
                                                .label(label_switch.clone())
                                                .primary()
                                                .compact()
                                                .disabled(busy)
                                                .track_focus(&focus.switch_profile)
                                                .on_click({
                                                    let view = view.clone();
                                                    let session = session.clone();
                                                    let selected = selected.clone();
                                                    let switch_focus = focus.switch_profile.clone();
                                                    move |_, window, cx| {
                                                        // The button keeps the
                                                        // focus, so the sheet
                                                        // gives it back when
                                                        // the profile switch
                                                        // finishes.
                                                        switch_focus.focus(window, cx);
                                                        let _ = dispatch_command(
                                                            &view,
                                                            &session,
                                                            Command::SwitchProfile(
                                                                selected.clone(),
                                                            ),
                                                            cx,
                                                        );
                                                    }
                                                })
                                        })
                                    }),
                            ),
                    )
                    .child(
                        div().flex_1().min_h_0().child(design::scroll_area(
                            "profile-manager-mods",
                            div().px_4().py_3().child(
                                div()
                                    .id("profile-manager-selected-profile")
                                    .test_support()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .when(selected_mods.is_empty(), |this| {
                                        // An empty profile gets a quiet, framed
                                        // note rather than an empty card.
                                        this.child(
                                            div()
                                                .id("profile-manager-no-mods")
                                                .test_support()
                                                .w_full()
                                                .rounded(theme.radius)
                                                .border_1()
                                                .border_color(theme.border)
                                                .px_4()
                                                .py_8()
                                                .text_center()
                                                .text_color(theme.muted_foreground)
                                                .child(label_no_mods.clone()),
                                        )
                                    })
                                    .when(!selected_mods.is_empty(), |this| {
                                        this.child(design::card(&theme).p_4().children(
                                            selected_mods.iter().enumerate().map(
                                                |(index, name)| {
                                                    div()
                                                        .id(format!("profile-manager-mod:{name}"))
                                                        .test_support()
                                                        .w_full()
                                                        .flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .px_2()
                                                        .py_1()
                                                        .child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .text_size(px(12.))
                                                                .text_color(theme.muted_foreground)
                                                                .child(format!("{}.", index + 1)),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_color(theme.foreground)
                                                                .child(name.clone()),
                                                        )
                                                },
                                            ),
                                        ))
                                    }),
                            ),
                            window,
                            cx,
                        )),
                    )
                    .child(
                        div()
                            .w_full()
                            .border_t_1()
                            .border_color(theme.border)
                            .px_4()
                            .py_3()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child({
                                let view = view.clone();
                                let session = session.clone();
                                let localizer = localizer_entity.clone();
                                let profile = selected.clone();
                                Button::new(("profile-rename", 0usize))
                                    .label(label_rename.clone())
                                    .accessibility_label(format_message(acc_rename.clone(), &[(
                                        "profile",
                                        profile.as_str().to_string(),
                                    )]))
                                    .ghost()
                                    .compact()
                                    .disabled(busy)
                                    .track_focus(&focus.rename)
                                    .on_click({
                                        let view = view.clone();
                                        let session = session.clone();
                                        let localizer = localizer.clone();
                                        let profile = profile.clone();
                                        let rename_focus = focus.rename.clone();
                                        move |_, window, cx| {
                                            // The dialog restores the focus
                                            // to the button that opened it.
                                            rename_focus.focus(window, cx);
                                            show_rename_profile(
                                                &view,
                                                &session,
                                                &localizer,
                                                profile.clone(),
                                                window,
                                                cx,
                                            )
                                        }
                                    })
                            })
                            .child({
                                let view = view.clone();
                                let session = session.clone();
                                let profile = selected.clone();
                                Button::new(("profile-duplicate", 0usize))
                                    .icon(Icon::from(gpui_kit::assets::IconName::Copy))
                                    .label(label_duplicate.clone())
                                    .accessibility_label(format_message(acc_duplicate.clone(), &[
                                        ("profile", profile.as_str().to_string()),
                                    ]))
                                    .ghost()
                                    .compact()
                                    .disabled(busy)
                                    .track_focus(&focus.duplicate)
                                    .on_click({
                                        let view = view.clone();
                                        let session = session.clone();
                                        let profile = profile.clone();
                                        let duplicate_focus = focus.duplicate.clone();
                                        move |_, window, cx| {
                                            duplicate_focus.focus(window, cx);
                                            let _ = dispatch_command(
                                                &view,
                                                &session,
                                                Command::DuplicateProfile(profile.clone()),
                                                cx,
                                            );
                                        }
                                    })
                            })
                            .child(div().flex_1().min_w_0())
                            .child({
                                let view = view.clone();
                                let session = session.clone();
                                let localizer = localizer_entity.clone();
                                let profile = selected.clone();
                                Button::new(("profile-delete", 0usize))
                                    .icon(Icon::from(gpui_kit::assets::IconName::Delete))
                                    .label(label_delete.clone())
                                    .accessibility_label(format_message(acc_delete.clone(), &[(
                                        "profile",
                                        profile.as_str().to_string(),
                                    )]))
                                    .danger()
                                    .compact()
                                    .disabled(busy)
                                    .track_focus(&focus.delete)
                                    .on_click({
                                        let view = view.clone();
                                        let session = session.clone();
                                        let localizer = localizer.clone();
                                        let profile = profile.clone();
                                        let delete_focus = focus.delete.clone();
                                        move |_, window, cx| {
                                            delete_focus.focus(window, cx);
                                            let prompt = format_message(
                                                localizer
                                                    .read(cx)
                                                    .get("Profile_Delete_Confirmation"),
                                                &[("profile_name", profile.as_str().to_string())],
                                            );
                                            confirm_command(
                                                &view,
                                                &session,
                                                Command::DeleteProfile(profile.clone()),
                                                prompt,
                                                &localizer,
                                                window,
                                                cx,
                                            )
                                        }
                                    })
                            }),
                    ),
            )
    }
}

/// Opens the profile manager as a non-modal side sheet.
fn show_profile_manager(
    view: &Entity<SessionView>,
    session: &Arc<Session>,
    localizer: &Entity<Localizer>,
    window: &mut Window,
    cx: &mut App,
) {
    let title = localizer.read(cx).get("Profile_Manage");
    if view.read(cx).is_busy() || window.has_active_dialog(cx) {
        return;
    }
    let manager_view = view.clone();
    let manager_session = session.clone();
    let manager_localizer = localizer.clone();
    let manager = cx.new(|cx| {
        let selected = manager_view.read(cx).snapshot().profile.clone();
        let observer = cx.observe(&manager_view, |manager: &mut ProfileManager, _, cx| {
            manager.reload_selected(cx)
        });
        let mut manager = ProfileManager {
            view: manager_view.clone(),
            session: manager_session.clone(),
            localizer: manager_localizer.clone(),
            selected: selected.clone(),
            selected_profile: None,
            profile_counts: FxHashMap::default(),
            counted_profiles: Vec::new(),
            // `u64::MAX` means "never computed", so the first reload reads the
            // store even when the session is still at revision 0.
            counts_revision: u64::MAX,
            counted_selected: selected,
            selected_revision: u64::MAX,
            row_focus: FxHashMap::default(),
            focus: ProfileFocus {
                new_profile: cx.focus_handle().tab_index(0).tab_stop(true),
                switch_profile: cx.focus_handle().tab_index(0).tab_stop(true),
                rename: cx.focus_handle().tab_index(0).tab_stop(true),
                duplicate: cx.focus_handle().tab_index(0).tab_stop(true),
                delete: cx.focus_handle().tab_index(0).tab_stop(true),
            },
            _view: observer,
        };
        manager.reload_selected(cx);
        manager
    });
    window.open_sheet(cx, move |sheet, _window, cx| {
        let theme = Theme::global(cx);
        sheet
            .title(title.clone())
            .overlay(false)
            .size(px(680.))
            .bg(design::modal_bg(theme))
            .px_0()
            .child(
                div()
                    .id("profile-manager-sheet-content")
                    .test_support()
                    .role(Role::Complementary)
                    .aria_label(title.clone())
                    .bg(design::modal_bg(theme))
                    .size_full()
                    .child(manager.clone()),
            )
    });
}

/// Opens the Rename Profile dialog.
fn show_rename_profile(
    view: &Entity<SessionView>,
    session: &Arc<Session>,
    localizer: &Entity<Localizer>,
    profile: ProfileName,
    window: &mut Window,
    cx: &mut App,
) {
    if view.read(cx).is_busy() || window.has_active_dialog(cx) {
        return;
    }
    let title = localizer.read(cx).get("Profile_Rename_Title");
    let cancel = localizer.read(cx).get("Generic_Cancel");
    let ok = localizer.read(cx).get("Generic_OK");
    let input =
        cx.new(|cx| InputState::new(window, cx).default_value(profile.as_str().to_string()));
    let initial_focus = Cell::new(true);
    let session = session.clone();
    let view = view.clone();
    let submitted = Rc::new(Cell::new(false));
    let submitted_for_dialog = submitted.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            input.read(cx).focus_handle(cx).focus(window, cx);
        }
        let session = session.clone();
        let view = view.clone();
        let input = input.clone();
        let profile = profile.clone();
        let submitted = submitted_for_dialog.clone();
        let valid = ProfileName::parse(input.read(cx).value()).is_ok();
        dialog
            .title(title.clone())
            .close_button(false)
            .w(px(420.))
            .centered()
            .bg(design::modal_bg(Theme::global(cx)))
            .on_ok({
                let session = session.clone();
                let view = view.clone();
                let input = input.clone();
                let profile = profile.clone();
                let submitted = submitted.clone();
                move |_, window, cx| {
                    submit_rename_profile(&input, &view, &session, &profile, &submitted, window, cx)
                }
            })
            .child(
                div()
                    .id("rename-profile-dialog-content")
                    .p_2()
                    .test_support()
                    .role(Role::Group)
                    .aria_label(title.clone())
                    .child(
                        Input::new(&input)
                            .id("rename-profile-name")
                            .aria_label(title.clone()),
                    ),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("rename-profile-cancel")
                            .label(cancel.clone())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("rename-profile-ok")
                            .label(ok.clone())
                            .disabled(!valid)
                            .on_click({
                                let session = session.clone();
                                let view = view.clone();
                                let input = input.clone();
                                let profile = profile.clone();
                                let submitted = submitted.clone();
                                move |_, window, cx| {
                                    if submit_rename_profile(
                                        &input, &view, &session, &profile, &submitted, window, cx,
                                    ) {
                                        window.close_dialog(cx);
                                    }
                                }
                            }),
                    ),
            )
    });
}

/// Submits the Rename Profile dialog exactly once.
fn submit_rename_profile(
    input: &Entity<InputState>,
    view: &Entity<SessionView>,
    session: &Arc<Session>,
    profile: &ProfileName,
    submitted: &Rc<Cell<bool>>,
    _window: &mut Window,
    cx: &mut App,
) -> bool {
    if submitted.get() {
        return false;
    }
    let Ok(to) = ProfileName::parse(input.read(cx).value()) else {
        return false;
    };
    let outcome = submit_command(
        view,
        session,
        Command::RenameProfile {
            from: profile.clone(),
            to,
        },
        cx,
    );
    if !outcome.accepted() {
        return false;
    }
    submitted.set(true);
    true
}

#[cfg(test)]
mod tests {
    use uk_app::model::{Meta, ModPlatform};

    use super::*;

    fn entry(id: usize) -> ModEntry {
        let mut meta = Meta::blank(ModPlatform::Universal);
        meta.name = format!("Mod {id}").into();
        ModEntry {
            id: ModId(id),
            meta,
            enabled: true,
            options: Vec::new(),
            path: PathBuf::from(format!("/mods/{id}.zip")),
        }
    }

    #[test]
    fn context_actions_use_the_selection_only_when_the_clicked_row_is_selected() {
        let selected = [ModId(1), ModId(2)];
        assert_eq!(context_target(&selected, ModId(2)), selected);
        assert_eq!(context_target(&selected, ModId(3)), vec![ModId(3)]);
    }

    #[test]
    fn reorder_commands_use_the_targets_load_order_index() {
        let entries = vec![entry(1), entry(2), entry(3)];
        let command = reorder_command(&entries, &[ModId(1), ModId(2)], ModId(1), ModId(3));
        let Some(Command::MoveTo { ids, index }) = command else {
            panic!("reorder did not produce a MoveTo command");
        };
        assert_eq!(ids, vec![ModId(1), ModId(2)]);
        assert_eq!(index, 2);
    }

    #[test]
    fn reorder_commands_move_only_an_unselected_dragged_row() {
        let entries = vec![entry(1), entry(2), entry(3)];
        let command = reorder_command(&entries, &[ModId(2)], ModId(1), ModId(3));
        let Some(Command::MoveTo { ids, index }) = command else {
            panic!("reorder did not produce a MoveTo command");
        };
        assert_eq!(ids, vec![ModId(1)]);
        assert_eq!(index, 2);
        assert!(reorder_command(&entries, &[], ModId(1), ModId(1)).is_none());
    }

    #[test]
    fn one_path_opens_and_multiple_paths_install_as_a_batch() {
        let one = PathBuf::from("/mods/one.zip");
        let two = PathBuf::from("/mods/two.zip");
        let Some(Command::Open { path, meta }) = command_for_paths(std::slice::from_ref(&one))
        else {
            panic!("one path did not produce an Open command");
        };
        assert_eq!(path, one);
        assert!(meta.is_none());

        let Some(Command::InstallBatch { paths, replace }) = command_for_paths(&[one, two.clone()])
        else {
            panic!("multiple paths did not produce an InstallBatch command");
        };
        assert_eq!(paths, vec![PathBuf::from("/mods/one.zip"), two]);
        assert!(replace.is_none());
        assert!(command_for_paths(&[]).is_none());
    }
}
