//! The root entity.
//!
//! The app owns the session, the last snapshot, and the view state. It
//! redraws when the session publishes an event, when the one-click IPC
//! listener receives a message, or when the log buffer grows — never on a
//! timer.

use std::{collections::VecDeque, path::PathBuf, rc::Rc, sync::Arc};

use anyhow_ext::{Context as _, Result};
use flume::Receiver;
use gpui_kit::{
    Anchor, AnyElement, AppContext, ClickEvent, Context, DismissEvent, Entity, FocusHandle,
    Focusable, MouseButton, SharedString, Subscription, Task, TestSupportExt, Window,
    base::Selectable,
    component::{
        Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        dock::DockArea,
        menu::PopupMenu,
        spinner::Spinner,
    },
    div,
    prelude::*,
    px,
};
use uk_app::{
    Command, Event, FolderKind, Inspection, JobId, Session,
    error::AppError,
    host::{oneclick::IpcMessage, updates::ReleaseCheck},
    model::{Platform, UpdatePreference},
    session::{ModId, OptionsPrompt},
};

use crate::{
    about,
    actions::{
        CloseMenu, Exit, OpenConfigFolder, OpenDeployFolder, OpenDocumentation, OpenFile,
        OpenStorageFolder, RefreshMerge, ResetPending, ResetWindow, RunSetupWizard, ShowAbout,
        ToggleDeploy, ToggleInfo, ToggleInstall, ToggleLog, ToggleMods, TogglePackage,
        ToggleSettings,
    },
    changelog, design,
    install::command_for_paths,
    language::LanguagePicker,
    localization::{Localizer, file_picker_labels, format_message},
    logging, modal_error, modal_meta, modal_options,
    package::PackageUi,
    panels::{self, PanelKind, PanelParts, PanelVisibility},
    restart,
    session::{
        Bridge, COMMAND_QUEUE_REJECTED_KEY, DispatchOutcome, SessionView, SessionViewEvent,
        submit_deferred_command,
    },
    settings::{FrontendSettings, SettingsUi},
    settings_window::{self, SettingsWindow},
    setup::{self, SetupWizard},
    state::{self, UiState},
    theme,
};

/// The height of the toolbar.
const TOOLBAR_HEIGHT: f32 = 40.;

/// The height of the status bar.
const STATUS_HEIGHT: f32 = 28.;

impl App {
    /// Renders one root of the menu bar.
    ///
    /// All roots share the app's single `open_menu` slot, mirroring
    /// gpui-component's `AppMenuBar`: clicking a root toggles its menu, and —
    /// like a native menubar — hovering another root while a menu is open
    /// switches to it. The open root renders its `PopupMenu` inline in a
    /// deferred anchored layer, cached while open and rebuilt after a dismiss
    /// so check marks and labels stay fresh.
    fn render_menu_root(
        &mut self,
        root: MenuRoot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let MenuRoot {
            id,
            label,
            enabled,
            button_focus,
            build,
        } = root;
        let is_open = self.open_menu == Some(id);
        let action_focus = self.focus.clone();
        let this = cx.entity();

        // The cached menu for the open root; built once per open.
        let menu = if is_open {
            let entry = self.menus.entry(id);
            let menu = match entry {
                std::collections::hash_map::Entry::Occupied(entry) => entry.get().clone(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let menu = PopupMenu::build(window, cx, {
                        let build = build.clone();
                        move |menu, window, cx| {
                            build(menu.action_context(action_focus.clone()), window, cx)
                        }
                    });
                    // Picking an item or pressing Escape dismisses the menu;
                    // drop the cache so the next open rebuilds fresh items and
                    // clear the menubar slot.
                    cx.subscribe_in(
                        &menu,
                        window,
                        move |app, _, _: &DismissEvent, window, cx| {
                            app.menus.remove(&id);
                            if app.open_menu == Some(id) {
                                app.open_menu = None;
                                if let Some(focus) = app.menu_action_context.take() {
                                    focus.focus(window, cx);
                                }
                            }
                            cx.notify();
                        },
                    )
                    .detach();
                    entry.insert(menu.clone()).clone()
                }
            };
            Some(menu)
        } else {
            None
        };

        let toggle_app = this.clone();
        let click_app = this.clone();
        let hover_app = this;
        let toggle_focus = button_focus.clone();
        let click_focus = button_focus.clone();
        div()
            .relative()
            .child(
                Button::new(id)
                    .label(label)
                    .ghost()
                    .compact()
                    .px_1()
                    .text_size(px(12.5))
                    .disabled(!enabled)
                    .open(is_open)
                    .track_focus(&button_focus)
                    .on_hover(move |hovered: &bool, _, cx| {
                        if *hovered {
                            hover_app.update(cx, |app, cx| app.hover_menu(id, cx));
                        }
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        // Stop propagation to avoid dragging the window.
                        window.prevent_default();
                        cx.stop_propagation();
                        toggle_app
                            .update(cx, |app, cx| app.toggle_menu(id, &toggle_focus, window, cx));
                    })
                    .on_click(move |event, window, cx| {
                        // Keyboard activation (Enter/Space) toggles too.
                        if matches!(event, ClickEvent::Mouse(_)) {
                            return;
                        }
                        click_app
                            .update(cx, |app, cx| app.toggle_menu(id, &click_focus, window, cx));
                    }),
            )
            .when_some(menu, |this, menu| {
                this.child(gpui_kit::deferred(
                    gpui_kit::anchored()
                        .anchor(Anchor::TopLeft)
                        .snap_to_window_with_margin(px(8.))
                        .child(div().size_full().occlude().top_1().child(menu)),
                ))
            })
            .into_any_element()
    }

    /// Toggles a menu-bar root's menu open or closed.
    fn toggle_menu(
        &mut self,
        id: &'static str,
        button_focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_menu == Some(id) {
            self.close_menu(window, cx);
        } else {
            self.menu_action_context = window.focused(cx);
            self.open_menu = Some(id);
            // Keep focus on the root button, like the legacy menubar.
            button_focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Closes the open menu-bar menu, if any, dropping its cached menu.
    fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.open_menu.take() {
            self.menus.remove(&id);
        }
        if let Some(focus) = self.menu_action_context.take() {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Handles the Escape key while a menu-bar root has focus.
    fn handle_close_menu(&mut self, _: &CloseMenu, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
    }
}

/// A modal requested by a session event but not yet opened in the window.
#[derive(Clone)]
enum PendingModal {
    /// A domain error.
    Error(AppError),
    /// Metadata required before opening a legacy mod.
    Meta {
        path: PathBuf,
        suggested_name: String,
        replace: Option<ModId>,
    },
    /// Install options that must be resolved first.
    Options(Box<OptionsPrompt>),
    /// A release changelog or an available update.
    Changelog {
        markdown: String,
        update:   Option<uk_app::host::updates::VersionResponse>,
    },
}

/// Whether two domain errors are the same failure.
fn same_error(left: &AppError, right: &AppError) -> bool {
    match (left, right) {
        (
            AppError::WrongPlatform(left_mod, left_mode),
            AppError::WrongPlatform(right_mod, right_mode),
        ) => left_mod == right_mod && left_mode == right_mode,
        (
            AppError::MissingMasters {
                name: left_name,
                version: left_version,
            },
            AppError::MissingMasters {
                name: right_name,
                version: right_version,
            },
        ) => left_name == right_name && left_version == right_version,
        (AppError::DumpMissing, AppError::DumpMissing) => true,
        (AppError::UpdateUnavailable, AppError::UpdateUnavailable) => true,
        (AppError::WorkerUnavailable, AppError::WorkerUnavailable) => true,
        (
            AppError::WithContext {
                message: left_message,
                context: left_context,
            },
            AppError::WithContext {
                message: right_message,
                context: right_context,
            },
        ) => {
            left_message == right_message
                && format!("{left_context:#?}") == format!("{right_context:#?}")
        }
        (AppError::Other(left), AppError::Other(right)) => left == right,
        _ => false,
    }
}

/// Adds an error to the modal queue while retaining distinct failures in FIFO
/// order and suppressing only exact duplicates.
fn queue_error_modal(
    pending: &mut VecDeque<PendingModal>,
    active: Option<&AppError>,
    error: AppError,
) {
    let already_pending = pending
        .iter()
        .any(|modal| matches!(modal, PendingModal::Error(pending) if same_error(pending, &error)));
    if already_pending || active.is_some_and(|active| same_error(active, &error)) {
        return;
    }
    pending.push_back(PendingModal::Error(error));
}

/// Enforces the restart handoff order: save, spawn, then quit.
#[derive(Debug, Default)]
struct RestartLifecycle {
    saved: bool,
    spawned: bool,
    quit_requested: bool,
}

impl RestartLifecycle {
    /// Saves persistent state before the replacement is started.
    fn save(&mut self, save: impl FnOnce() -> Result<()>) -> Result<()> {
        if self.saved {
            return Ok(());
        }
        save()?;
        self.saved = true;
        Ok(())
    }

    /// Starts the replacement only after state was saved.
    fn spawn(&mut self, spawn: impl FnOnce() -> Result<()>) -> Result<()> {
        if self.spawned {
            return Ok(());
        }
        if !self.saved {
            return Err(anyhow_ext::anyhow!(
                "The restart replacement cannot start before state is saved"
            ));
        }
        spawn()?;
        self.spawned = true;
        Ok(())
    }

    /// Quits the old frontend only after its replacement was started.
    fn quit(&mut self, quit: impl FnOnce()) -> bool {
        if self.quit_requested {
            return false;
        }
        if !self.spawned {
            return false;
        }
        quit();
        self.quit_requested = true;
        true
    }
}

/// Whether the native window may close.
///
/// Native close and the explicit Exit action share the same foreground-work
/// guard, including queued continuations.
fn close_admitted(busy: bool) -> bool {
    !busy
}

/// What the queue does with a retained command after one dispatch attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DrainAction {
    /// The command started; the queue moves on.
    Started,
    /// No job slot is free yet; the command stays at the front of the queue.
    Requeue,
    /// The worker refused the command permanently; the failure is reported
    /// once and the command is dropped.
    Drop,
}

/// Classifies the result of dispatching a retained command.
///
/// Only a temporary "still busy" result is requeued. A permanent failure
/// must be dropped: requeueing it would livelock the queue — the frontend
/// would stay busy forever, and the close guard would keep refusing to let
/// the user quit.
fn drain_outcome(started: &std::result::Result<Option<JobId>, AppError>) -> DrainAction {
    match started {
        Ok(Some(_)) => DrainAction::Started,
        Ok(None) => DrainAction::Requeue,
        Err(_) => DrainAction::Drop,
    }
}

/// Whether release checks and update offers are enabled.
fn updates_enabled(preference: &UpdatePreference) -> bool {
    !matches!(preference, UpdatePreference::None)
}

/// Whether a standalone release changelog should be shown.
fn changelog_enabled(show_changelog: bool, preference: &UpdatePreference) -> bool {
    show_changelog && updates_enabled(preference)
}

/// The shared entities and persisted state used to build the root view.
pub struct AppParts {
    /// The shared, renderable view of the latest snapshot.
    pub view: Entity<SessionView>,
    /// The observable cache of localized strings.
    pub localizer: Entity<Localizer>,
    /// Which dock panels are open.
    pub visibility: Entity<PanelVisibility>,
    /// The workbench dock.
    pub dock: Entity<DockArea>,
    /// The interface-language picker.
    pub language: Entity<LanguagePicker>,
    /// The shared Package panel state.
    pub package: Entity<PackageUi>,
    /// The persisted state.
    pub ui: UiState,
    /// The file the persisted state lives in.
    pub state_path: PathBuf,
}

/// The root view.
/// Builds a menubar root's cached popup menu.
type MenuBuilder =
    std::rc::Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// One menubar root: its id, label, and cached-menu builder.
struct MenuRoot {
    id: &'static str,
    label: SharedString,
    enabled: bool,
    button_focus: FocusHandle,
    build: MenuBuilder,
}

pub struct App {
    /// The session: the only way to change mod state.
    session: Arc<Session>,
    /// The shared, renderable view of the latest snapshot.
    view: Entity<SessionView>,
    /// The workbench dock.
    dock: Entity<DockArea>,
    /// The observable cache of localized strings.
    localizer: Entity<Localizer>,
    /// Which dock panels are open.
    visibility: Entity<PanelVisibility>,
    /// The persisted state.
    ui: UiState,
    /// The file the persisted state lives in.
    state_path: PathBuf,
    /// The durable restart handoff state.
    restart: RestartLifecycle,
    /// The last status line, shown under the toolbar.
    status: String,
    /// The version of an available UKMM update, if the release check found one.
    update_available: Option<String>,
    /// Modals requested by session events, waiting for the next safe frame.
    pending_modals: VecDeque<PendingModal>,
    /// The error currently displayed in a modal, if any.
    error_modal: Option<AppError>,
    /// The session job whose events are currently being handled.
    current_job: Option<JobId>,
    /// The language picker.
    language: Entity<LanguagePicker>,
    /// The shared Package panel state.
    package: Entity<PackageUi>,
    /// The root focus handle, used to dispatch menu and keyboard actions.
    focus: FocusHandle,
    /// Stable focus target for the File menu button.
    file_menu_focus: FocusHandle,
    /// Stable focus target for the Tools menu button.
    tools_menu_focus: FocusHandle,
    /// Stable focus target for the Window menu button.
    window_menu_focus: FocusHandle,
    /// Stable focus target for the Help menu button.
    help_menu_focus: FocusHandle,
    /// Which menu-bar root's menu is open, if any. Shared by all roots so
    /// hovering switches menus while one is open, like a native menubar.
    open_menu: Option<&'static str>,
    /// The popup menus of the currently open menu-bar root, cached while
    /// open and dropped on dismiss so the next open rebuilds them.
    menus: rustc_hash::FxHashMap<&'static str, Entity<PopupMenu>>,
    /// The focus to restore when the open menu closes.
    menu_action_context: Option<FocusHandle>,
    /// The standalone Settings window, while it is open.
    settings_window: Option<gpui_kit::AnyWindowHandle>,
    /// The open Settings window's root view, for forwarding session events.
    settings_window_view: Option<gpui_kit::WeakEntity<settings_window::SettingsWindow>>,
    /// Keeps the open Settings window's frontend-setting events flowing. One
    /// subscription at a time: it is dropped when the window closes, so
    /// reopening never stacks another one.
    settings_window_event: Option<gpui_kit::Subscription>,
    /// The guided setup flow, when it owns the main window.
    setup: Option<Entity<SetupWizard>>,
    /// One-click requests held while the user is configuring UKMM.
    deferred_ipc: VecDeque<IpcMessage>,
    /// The foreground tasks that drain the session and IPC channels.
    _tasks: Vec<Task<()>>,
    /// Keeps the quit handler alive.
    _quit: Subscription,
    /// Keeps the language observer alive.
    _language: Subscription,
    /// Keeps the shared-view observer alive.
    _view: Subscription,
    /// Keeps the shared-view event subscription alive.
    _view_events: Subscription,
}

impl App {
    /// Builds the app around an open session.
    ///
    /// The state file is passed in rather than derived, so a test can keep
    /// its state out of the user's config directory.
    pub fn new(
        bridge: Bridge,
        parts: AppParts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let Bridge {
            session,
            events,
            ipc,
        } = bridge;
        let AppParts {
            view,
            localizer,
            visibility,
            dock,
            language,
            package,
            ui,
            state_path,
        } = parts;

        let focus = cx.focus_handle();
        let file_menu_focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let tools_menu_focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let window_menu_focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let help_menu_focus = cx.focus_handle().tab_index(0).tab_stop(true);

        let mut app = Self {
            session,
            view: view.clone(),
            dock: dock.clone(),
            localizer: localizer.clone(),
            visibility: visibility.clone(),
            ui,
            state_path,
            restart: RestartLifecycle::default(),
            status: String::new(),
            update_available: None,
            pending_modals: VecDeque::new(),
            error_modal: None,
            current_job: None,
            language: language.clone(),
            package: package.clone(),
            focus,
            file_menu_focus,
            tools_menu_focus,
            window_menu_focus,
            help_menu_focus,
            open_menu: None,
            menus: rustc_hash::FxHashMap::default(),
            menu_action_context: None,
            settings_window: None,
            _tasks: Vec::new(),
            _quit: Subscription::new(|| {}),
            _language: Subscription::new(|| {}),
            _view: Subscription::new(|| {}),
            _view_events: Subscription::new(|| {}),
            settings_window_view: None,
            settings_window_event: None,
            setup: None,
            deferred_ipc: VecDeque::new(),
        };

        let (first_run, needs_config, updates_disabled) = {
            let settings = app.session.core().settings();
            (
                settings.last_version.is_none(),
                settings.platform_config().is_none(),
                !updates_enabled(&settings.check_updates),
            )
        };
        if first_run || needs_config {
            app.open_setup(true, window, cx);
        } else if !updates_disabled {
            // Release discovery runs off the domain worker so its network
            // timeout cannot delay ordinary mod-management commands.
            app.spawn_update_check(cx);
        }

        theme::apply(app.ui.theme(), app.ui.font_scale, app.ui.window_opacity, cx);

        let snapshot = app.session.snapshot();
        let sort = app.ui.list_sort;
        let descending = app.ui.list_descending;
        let column_widths = app.ui.column_widths.clone();
        let install_path = app.ui.install_path.clone();
        let install_history = app.ui.install_history.clone();
        let install_path_input = app.ui.install_path_input.clone();
        app.view.update(cx, |view, cx| {
            view.set_sort(sort, descending, cx);
            view.set_column_widths(column_widths, cx);
            view.set_install_browser(install_path, install_history, install_path_input, cx);
            view.set_snapshot(snapshot, cx);
        });

        let dock_state = (!app.ui.dock.center.panel_name.is_empty()).then(|| app.ui.dock.clone());
        let panel_parts = PanelParts {
            view: view.clone(),
            localizer: localizer.clone(),
            visibility: visibility.clone(),
            session: app.session.clone(),
            package: app.package.clone(),
        };
        app.dock.update(cx, |area, cx| {
            panels::install_layout(area, &panel_parts, dock_state, window, cx);
        });
        app.ui.dock = app.dock.read(cx).dump(cx);

        app.spawn_event_loop(events, cx);
        app.spawn_ipc_loop(ipc, cx);
        app.spawn_log_listener(cx);
        app._quit = cx.on_app_quit(|app, cx| {
            // A completed restart already saved durable state before spawning
            // the replacement. Do not write again or clear temporary data
            // underneath the new process.
            if !app.restart.spawned {
                if let Err(error) = app.save_state(cx) {
                    log::error!("Failed to save state before exit: {error:#}");
                }
                uk_app::model::clear_temp();
            }
            async {}
        });
        // The picker owns the language; the app follows it.
        app._language = cx.observe(&language, |app, picker, cx| {
            let lang = picker.read(cx).lang();
            app.set_lang(lang, cx);
        });
        app._view = cx.observe(&view, |app, _, cx| {
            let changed = {
                let view = app.view.read(cx);
                app.ui.list_sort != view.sort()
                    || app.ui.list_descending != view.descending()
                    || app.ui.column_widths != view.column_widths()
                    || app.ui.install_path != *view.install_path()
                    || app.ui.install_history != view.install_history()
                    || app.ui.install_path_input != view.install_path_input()
            };
            if changed {
                app.save_ui_state(cx);
            }
        });
        app._view_events = cx.subscribe(&view, |app, _, event, cx| {
            match event {
                SessionViewEvent::CommandRejected => app.report_queue_rejection(cx),
                SessionViewEvent::CommandFailed(error) => app.queue_error(error.clone()),
            }
            cx.notify();
        });

        // Native window closing must obey the same busy guard as the Exit
        // action. Closing the last window also quits explicitly so macOS does
        // not leave a hidden process behind.
        let app_ref = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            match app_ref.read_with(cx, |app, cx| app.busy(cx)) {
                Ok(busy) if !close_admitted(busy) => false,
                Ok(_) => {
                    let dirty = app_ref
                        .read_with(cx, |app, cx| {
                            app.setup
                                .as_ref()
                                .is_some_and(|setup| setup.read(cx).is_dirty())
                        })
                        .unwrap_or(false);
                    if dirty {
                        setup::confirm_quit(window, cx);
                        return false;
                    }
                    cx.quit();
                    // Returning true lets the native close proceed. Returning
                    // false here cancels the platform close on macOS, even
                    // though the application has already requested a quit.
                    true
                }
                Err(_) => true,
            }
        });
        cx.focus_self(window);
        app
    }

    /// Checks GitHub for releases without occupying the domain worker.
    fn spawn_update_check(&mut self, cx: &mut Context<Self>) {
        let core = self.session.core().clone();
        let check = cx
            .background_executor()
            .spawn(async move { uk_app::host::updates::check_releases(&core) });
        let task = cx.spawn(async move |weak, cx| {
            let result = check.await;
            let _ = weak.update(cx, |app, cx| app.on_release_check(result, cx));
        });
        self._tasks.push(task);
    }

    /// Presents the result of a background release check.
    fn on_release_check(&mut self, result: ReleaseCheck, cx: &mut Context<Self>) {
        let settings = self.session.core().settings();
        match result {
            ReleaseCheck::OfferUpdate(version) if updates_enabled(&settings.check_updates) => {
                let message = self.localizer.read(cx).get("Update_Available").to_string();
                self.update_available = Some(version.tag_name.clone());
                self.pending_modals.push_back(PendingModal::Changelog {
                    markdown: format!("{message}\n\n{}", version.description()),
                    update:   Some(version),
                });
            }
            ReleaseCheck::Changelog(markdown)
                if changelog_enabled(settings.show_changelog, &settings.check_updates) =>
            {
                self.pending_modals.push_back(PendingModal::Changelog {
                    markdown,
                    update: None,
                });
            }
            ReleaseCheck::OfferUpdate(_) | ReleaseCheck::Changelog(_) | ReleaseCheck::None => {}
        }
        cx.notify();
    }

    /// Drains the session's event stream.
    fn spawn_event_loop(&mut self, events: Receiver<Event>, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |weak, cx| {
            while let Ok(event) = events.recv_async().await {
                let Ok(()) = weak.update(cx, |app, cx| app.on_event(event, cx)) else {
                    break;
                };
            }
        });
        self._tasks.push(task);
    }

    /// Wakes the root view when the log buffer or fallback progress changes.
    fn spawn_log_listener(&mut self, cx: &mut Context<Self>) {
        let records = logging::LOG_BUFFER.subscribe();
        let task = cx.spawn(async move |weak, cx| {
            while records.recv_async().await.is_ok() {
                let Ok(()) = weak.update(cx, |_, cx| cx.notify()) else {
                    break;
                };
            }
        });
        self._tasks.push(task);
    }

    /// Drains the one-click IPC listener.
    fn spawn_ipc_loop(&mut self, ipc: Receiver<IpcMessage>, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |weak, cx| {
            while let Ok(message) = ipc.recv_async().await {
                let Ok(()) = weak.update(cx, |app, cx| app.on_ipc(message, cx)) else {
                    break;
                };
            }
        });
        self._tasks.push(task);
    }

    /// Reacts to a session event.
    fn on_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match &event {
            Event::Error(error) => {
                self.status = format!("{error}");
                self.queue_error(error.clone());
            }
            Event::Progress { message, .. } => {
                self.status = message.clone();
                self.sync_snapshot(cx);
            }
            Event::Revision(_) => self.sync_snapshot(cx),
            Event::BackgroundJobStarted(_) => self.sync_snapshot(cx),
            Event::JobStarted(job) => {
                self.current_job = Some(*job);
                self.sync_snapshot(cx);
                // The session emits JobStarted immediately before publishing
                // the snapshot that marks the worker busy. The event can
                // therefore arrive first, so use the job id as the
                // authoritative foreground state until JobDone arrives.
                let view = self.view.clone();
                let job = *job;
                view.update(cx, |view, cx| view.job_started(job, cx));
            }
            Event::JobDone { job, result } => {
                self.sync_snapshot(cx);
                // A completed inspection either consumed its replacement
                // context or no longer needs it. Clearing only this job's
                // context preserves targets for later queued update jobs.
                if self.current_job == Some(*job) {
                    self.current_job = None;
                }
                let view = self.view.clone();
                let job = *job;
                view.update(cx, |view, cx| {
                    // The live snapshot may already describe a newer queued
                    // job. Only this job's completion is removed; a newer
                    // outstanding job remains busy.
                    view.job_finished(job, cx);
                    view.finish_meta_replacement(job, cx);
                });
                let package = self.package.clone();
                package.update(cx, |package, cx| package.finish_parse(job, cx));
                if let Err(error) = result {
                    self.status = format!("{error}");
                    let setup_save = self
                        .setup
                        .as_ref()
                        .is_some_and(|setup| setup.read(cx).is_save_job(job));
                    if setup_save {
                        if let Some(setup) = &self.setup {
                            setup.update(cx, |setup, cx| setup.save_failed(error, cx));
                        }
                    } else {
                        self.queue_error(error.clone());
                    }
                }
            }
            Event::Updated { from, to } => {
                let view = self.view.clone();
                view.update(cx, |view, cx| view.replace_selected(*from, *to, cx));
            }
            Event::Removed { ids } => {
                let view = self.view.clone();
                let ids = ids.clone();
                view.update(cx, |view, cx| view.remove_selected(&ids, cx));
            }
            Event::SettingsChanged => {
                self.forward_to_settings_window(cx, |settings, cx| settings.reset_from_core(cx));
                // The legacy frontend resets the package builder when the
                // active platform/configuration changes.
                let package = self.package.clone();
                package.update(cx, |package, cx| package.reset(cx));
            }
            Event::SettingsSaved {
                output_wiped,
                pending_reset,
            } => {
                if let Some(setup) = &self.setup {
                    setup.update(cx, |setup, cx| setup.settings_saved(cx));
                }
                let view = self.view.clone();
                view.update(cx, |view, cx| view.clear_selection(cx));
                self.forward_to_settings_window(cx, |settings, cx| settings.finish_save(cx));
                self.status = self.localizer.read(cx).get("Settings_Saved").to_string();
                if *output_wiped {
                    let message = self
                        .localizer
                        .read(cx)
                        .get("Settings_OutputWiped")
                        .to_string();
                    let entity_id = cx.entity_id();
                    cx.with_window(entity_id, |window, cx| {
                        window.push_notification(message, cx);
                    });
                }
                if *pending_reset {
                    log::info!("Pending deployment reset after settings wipe");
                }
            }
            Event::PackageMeta(meta) => {
                let meta = meta.clone();
                self.package
                    .update(cx, |package, cx| package.apply_parsed_meta(meta, cx));
            }
            Event::Packaged => {
                self.package.update(cx, |package, cx| package.reset(cx));
            }
            Event::Inspection(inspection) => {
                match inspection {
                    Inspection::Ready(candidate) => {
                        // Inspection completes inside the current worker job.
                        // Queue the install continuation so it starts only
                        // after that job has been acknowledged as complete.
                        if matches!(
                            self.submit_or_queue(Command::Install(candidate.clone()), cx),
                            DispatchOutcome::Rejected
                        ) {
                            self.report_queue_rejection(cx);
                        }
                    }
                    Inspection::NeedsOptions(prompt) => {
                        self.status = self
                            .localizer
                            .read(cx)
                            .get("App_Options_Required")
                            .to_string();
                        self.pending_modals
                            .push_back(PendingModal::Options(Box::new(prompt.clone())));
                    }
                    Inspection::NeedsMeta {
                        path,
                        suggested_name,
                    } => {
                        let replace = self.current_job.and_then(|job| {
                            self.view
                                .update(cx, |view, cx| view.take_meta_replacement(job, path, cx))
                        });
                        self.status = format_message(
                            self.localizer.read(cx).get("App_Metadata_Required"),
                            &[("mod_name", suggested_name.clone())],
                        );
                        self.pending_modals.push_back(PendingModal::Meta {
                            path: path.clone(),
                            suggested_name: suggested_name.clone(),
                            replace,
                        });
                    }
                    Inspection::WrongPlatform { mod_is, current } => {
                        self.status =
                            format_message(self.localizer.read(cx).get("App_Wrong_Platform"), &[
                                ("mod_platform", mod_is.clone()),
                                ("current_platform", current.clone()),
                            ]);
                        self.queue_error(AppError::WrongPlatform(mod_is.clone(), current.clone()));
                    }
                    Inspection::MissingMasters(masters) => {
                        let count = masters.len();
                        let masters = masters
                            .iter()
                            .map(|master| format!("{} (v{})", master.name, master.version))
                            .collect::<Vec<_>>()
                            .join(", ");
                        self.status = if count == 1 {
                            format_message(self.localizer.read(cx).get("App_MissingMaster"), &[(
                                "master",
                                masters.clone(),
                            )])
                        } else {
                            format_message(self.localizer.read(cx).get("App_MissingMasters"), &[(
                                "masters",
                                masters.clone(),
                            )])
                        };
                        // Missing masters are an advisory, not a failure. Keep
                        // the install running and report every dependency in a
                        // non-blocking notification.
                        let notification = self.status.clone();
                        let entity_id = cx.entity_id();
                        cx.with_window(entity_id, |window, cx| {
                            window.push_notification(notification, cx);
                        });
                    }
                }
            }
            Event::Changelog(markdown) => {
                let settings = self.session.core().settings();
                if changelog_enabled(settings.show_changelog, &settings.check_updates) {
                    self.pending_modals.push_back(PendingModal::Changelog {
                        markdown: markdown.clone(),
                        update:   None,
                    });
                }
            }
            Event::UpdateAvailable(version) => {
                let settings = self.session.core().settings();
                if updates_enabled(&settings.check_updates) {
                    let message = self.localizer.read(cx).get("Update_Available").to_string();
                    self.pending_modals.push_back(PendingModal::Changelog {
                        markdown: format!("{message}\n\n{}", version.description()),
                        update:   Some(version.clone()),
                    });
                }
            }
            Event::Restart => {
                // Persist before spawning the replacement, then explicitly
                // quit so every platform releases the window and IPC port.
                let mut lifecycle = std::mem::take(&mut self.restart);
                if let Err(error) = lifecycle.save(|| self.save_state(cx)) {
                    self.restart = lifecycle;
                    self.status = format!("{error:#}");
                    self.queue_error(AppError::Other(format!("{error:#}")));
                } else if let Err(error) = lifecycle.spawn(restart::spawn_replacement) {
                    self.restart = lifecycle;
                    self.status = format!("{error:#}");
                    self.queue_error(AppError::Other(format!("{error:#}")));
                } else {
                    lifecycle.quit(|| cx.quit());
                    self.restart = lifecycle;
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// Queues an error dialog while retaining distinct failures in FIFO order.
    fn queue_error(&mut self, error: AppError) {
        queue_error_modal(&mut self.pending_modals, self.error_modal.as_ref(), error);
    }

    /// Opens the next event-requested modal when no other dialog is active.
    fn open_pending_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        loop {
            let Some(modal) = self.pending_modals.pop_front() else {
                return;
            };
            if !self.modal_allowed(&modal) {
                continue;
            }
            match modal {
                PendingModal::Error(error) => {
                    self.error_modal = Some(error.clone());
                    let root = cx.entity().downgrade();
                    let shown_error = error.clone();
                    modal_error::show_with_close(
                        error,
                        self.localizer.clone(),
                        move |app| {
                            let _ = root.update(app, |app, cx| {
                                if app
                                    .error_modal
                                    .as_ref()
                                    .is_some_and(|active| same_error(active, &shown_error))
                                {
                                    app.error_modal = None;
                                }
                                cx.notify();
                            });
                        },
                        window,
                        cx,
                    );
                }
                PendingModal::Meta {
                    path,
                    suggested_name,
                    replace,
                } => {
                    modal_meta::show_with_replace(
                        path,
                        suggested_name,
                        replace,
                        self.view.clone(),
                        self.session.clone(),
                        self.localizer.clone(),
                        window,
                        cx,
                    );
                }
                PendingModal::Options(prompt) => {
                    modal_options::show_install(
                        *prompt,
                        self.view.clone(),
                        self.session.clone(),
                        self.localizer.clone(),
                        window,
                        cx,
                    );
                }
                PendingModal::Changelog { markdown, update } => {
                    changelog::show(
                        markdown,
                        update,
                        self.view.clone(),
                        self.session.clone(),
                        self.localizer.clone(),
                        window,
                        cx,
                    );
                }
            }
            return;
        }
    }

    /// Whether a queued modal still matches the current user preferences.
    fn modal_allowed(&self, modal: &PendingModal) -> bool {
        let settings = self.session.core().settings();
        match modal {
            PendingModal::Meta { .. } | PendingModal::Options(_) => true,
            PendingModal::Error(_) => true,
            PendingModal::Changelog { update: None, .. } => {
                changelog_enabled(settings.show_changelog, &settings.check_updates)
            }
            PendingModal::Changelog {
                update: Some(_), ..
            } => updates_enabled(&settings.check_updates),
        }
    }

    /// Reconciles the shared view with the session's latest snapshot.
    fn sync_snapshot(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.session.snapshot();
        let view = self.view.clone();
        view.update(cx, |view, cx| view.set_snapshot(snapshot, cx));
    }

    /// Reacts to a one-click IPC message.
    fn on_ipc(&mut self, message: IpcMessage, cx: &mut Context<Self>) {
        if self.setup.is_some() && !matches!(message, IpcMessage::Error(_)) {
            if self.deferred_ipc.len() < 64 {
                self.deferred_ipc.push_back(message);
            } else {
                log::warn!("Dropping one-click request received during setup: queue is full");
            }
            return;
        }
        match message {
            IpcMessage::OpenMod(path) => {
                if matches!(
                    self.submit_or_queue(Command::Open { path, meta: None }, cx),
                    DispatchOutcome::Rejected
                ) {
                    self.report_queue_rejection(cx);
                }
            }
            IpcMessage::OneClick(url) => {
                if matches!(
                    self.submit_or_queue(Command::OneClick(url), cx),
                    DispatchOutcome::Rejected
                ) {
                    self.report_queue_rejection(cx);
                }
            }
            IpcMessage::Error(error) => {
                self.status = error.clone();
                self.queue_error(AppError::Other(error));
            }
        }
        cx.notify();
    }

    /// Handles hovering a menu-bar root: while any menu is open, switch to
    /// the hovered root — the native menubar behavior. Hover alone never
    /// opens a menu from cold.
    pub fn hover_menu(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if self.open_menu.is_some() && self.open_menu != Some(id) {
            self.open_menu = Some(id);
            cx.notify();
        }
    }

    /// Which menu-bar root's menu is open, if any.
    pub fn open_menu(&self) -> Option<&'static str> {
        self.open_menu
    }

    /// Opens the guided setup flow in the main window.
    pub fn open_setup(&mut self, required: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.setup.is_some() {
            return;
        }
        let completed = cx.entity().downgrade();
        let on_completed = Rc::new(move |cx: &mut gpui_kit::App| {
            let _ = completed.update(cx, |app, cx| {
                app.setup = None;
                app.replay_deferred_ipc(cx);
                cx.notify();
            });
        });
        let dismissed = cx.entity().downgrade();
        let on_dismissed = Rc::new(move |cx: &mut gpui_kit::App| {
            let _ = dismissed.update(cx, |app, cx| {
                app.setup = None;
                cx.notify();
            });
        });
        let setup = cx.new(|cx| {
            SetupWizard::new(
                self.view.clone(),
                self.localizer.clone(),
                self.session.clone(),
                self.language.clone(),
                required,
                on_completed,
                on_dismissed,
                window,
                cx,
            )
        });
        self.setup = Some(setup);
        cx.notify();
    }

    /// Replays one-click requests received while setup owned the window.
    fn replay_deferred_ipc(&mut self, cx: &mut Context<Self>) {
        while let Some(message) = self.deferred_ipc.pop_front() {
            self.on_ipc(message, cx);
        }
    }

    /// Opens the standalone Settings window, or brings the existing one to
    /// the front.
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        // Drop the handle if the window was closed.
        let windows = cx.windows();
        self.settings_window = self
            .settings_window
            .take()
            .filter(|handle| windows.contains(handle));
        if self.settings_window.is_none() {
            self.settings_window_view = None;
            // The closed window's subscription is dead weight: drop it so
            // reopening does not stack another one.
            self.settings_window_event = None;
        }
        if let Some(handle) = self.settings_window {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
            return;
        }
        let title = format!(
            "{} — {}",
            "U-King Mod Manager",
            self.localizer.read(cx).get("Tab_Settings")
        );
        let shared = settings_window::SharedFrontend {
            view: self.view.clone(),
            localizer: self.localizer.clone(),
            session: self.session.clone(),
            language: self.language.clone(),
            frontend: FrontendSettings {
                font_scale: self.ui.font_scale,
                window_opacity: self.ui.window_opacity,
                theme: self.ui.theme(),
            },
            state_path: self.state_path.clone(),
        };
        // Wrap the window in gpui-component's Root, exactly like the main
        // window, so it gets the standard border, backdrop, and dialog layer.
        let build = move |window: &mut Window, cx: &mut gpui_kit::App| {
            window.set_window_title(title.as_str());
            cx.new(|cx| SettingsWindow::new(shared, window, cx))
        };
        match gpui_kit::open_window(settings_window::window_options(), cx, build) {
            Ok((handle, view)) => {
                self.settings_window = Some(handle);
                self.settings_window_view = Some(view.downgrade());
                // The Settings window owns the frontend-only settings, so
                // mirror its changes here: the main window writes the state
                // file too, and it must not write a stale copy back.
                self.settings_window_event = Some(cx.subscribe(&view, |this, _, event, cx| {
                    let settings_window::SettingsWindowEvent::Frontend(frontend) = event;
                    this.ui.font_scale = frontend.font_scale;
                    this.ui.window_opacity = frontend.window_opacity;
                    // The theme's name is persisted, so the main window
                    // keeps the one the Settings window picked.
                    this.ui.theme = frontend.theme.name().to_string();
                    cx.notify();
                }));
            }
            Err(error) => log::error!("Failed to open the Settings window: {error:#}"),
        }
    }

    /// Whether the standalone Settings window is open.
    pub fn settings_window_open(&self, cx: &gpui_kit::App) -> bool {
        self.settings_window
            .is_some_and(|handle| cx.windows().contains(&handle))
    }

    /// The standalone Settings window's handle, if it is open.
    pub fn settings_window_handle(&self) -> Option<gpui_kit::AnyWindowHandle> {
        self.settings_window
    }

    /// Runs `action` on the open Settings window's panel, if there is one.
    fn forward_to_settings_window(
        &self,
        cx: &mut Context<Self>,
        action: impl Fn(&mut SettingsUi, &mut Context<SettingsUi>) + 'static,
    ) {
        let Some(window) = self
            .settings_window_view
            .as_ref()
            .and_then(|weak| weak.upgrade())
        else {
            return;
        };
        window.update(cx, |window, cx| {
            window
                .settings()
                .update(cx, |settings, cx| action(settings, cx));
        });
    }

    /// Opens or closes a dock panel.
    fn toggle_panel(&mut self, kind: PanelKind, cx: &mut Context<Self>) {
        let open = !self.visibility.read(cx).is_open(kind);
        self.visibility.update(cx, |visibility, cx| {
            visibility.set_open(kind, open, cx);
        });
        self.dock.update(cx, |_, cx| cx.notify());
        self.ui.set_panel_open(kind.id(), open);
        self.save_ui_state(cx);
        cx.notify();
    }

    /// Restores the default dock arrangement without changing which panels
    /// are open.
    fn reset_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let parts = PanelParts {
            view: self.view.clone(),
            localizer: self.localizer.clone(),
            visibility: self.visibility.clone(),
            session: self.session.clone(),
            package: self.package.clone(),
        };
        let layout = panels::default_layout(&parts, window, cx);
        self.dock.update(cx, |area, cx| {
            area.set_center(layout, window, cx);
        });
        self.save_ui_state(cx);
        cx.notify();
    }

    /// Switches the interface language.
    fn set_lang(&mut self, lang: uk_localization::LocLang, cx: &mut Context<Self>) {
        if self.ui.lang == lang {
            return;
        }
        self.ui.lang = lang;
        self.localizer.update(cx, |localizer, cx| {
            localizer.set_lang(lang, cx);
        });
        self.language
            .update(cx, |picker, cx| picker.set_lang(lang, cx));
        self.save_ui_state(cx);
        cx.notify();
    }

    /// Writes the frontend's persisted state, including the current dock.
    fn save_ui_state(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.try_save_ui_state(cx) {
            log::error!("Failed to save the frontend state: {error:#}");
        }
    }

    /// Writes the frontend's persisted state and reports failures.
    fn try_save_ui_state(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let dock = self.dock.read(cx).dump(cx);
        {
            let view = self.view.read(cx);
            self.ui.list_sort = view.sort();
            self.ui.list_descending = view.descending();
            self.ui.column_widths = view.column_widths().to_vec();
            self.ui.install_path = view.install_path().clone();
            self.ui.install_history = view.install_history().to_vec();
            self.ui.install_path_input = view.install_path_input().to_string();
        }
        self.ui.dock = dock;
        self.ui.closed_panels = self.visibility.read(cx).closed_ids();
        self.ui.show_log = self.visibility.read(cx).is_open(PanelKind::Log);
        state::save_to(&self.state_path, &self.ui)
    }

    /// Writes the frontend's state and the core's version stamp.
    fn save_state(&mut self, cx: &mut Context<Self>) -> Result<()> {
        self.try_save_ui_state(cx)?;
        {
            let mut settings = self.session.core().settings_mut();
            settings.last_version = Some(env!("CARGO_PKG_VERSION").into());
        }
        self.session
            .core()
            .settings()
            .save()
            .context("Failed to save core settings")
    }

    /// Opens the native mod picker without blocking GPUI's event loop.
    fn pick_mod_files(&mut self, cx: &mut Context<Self>) {
        let title = self.localizer.read(cx).get("Mod_Select_Title").to_string();
        let filters = file_picker_labels(self.localizer.read(cx));
        let task = cx.spawn(async move |weak, cx| {
            let dialog = rfd::AsyncFileDialog::new()
                .set_title(title)
                .add_filter(filters.any_mod.clone(), &["zip", "rar", "7z", "bnp", "txt"])
                .add_filter(filters.ukmm_mod.clone(), &["zip"])
                .add_filter(filters.bcml_mod.clone(), &["bnp"])
                .add_filter(filters.legacy_mod.clone(), &["zip", "rar", "7z", "txt"])
                .add_filter(filters.all_files.clone(), &["*"]);
            let Some(paths) = dialog.pick_files().await else {
                return;
            };
            let paths = paths
                .iter()
                .map(|path| path.path().to_path_buf())
                .collect::<Vec<_>>();
            let Ok(()) = weak.update(cx, |app, cx| app.open_selected_paths(paths, cx)) else {
                return;
            };
        });
        self._tasks.push(task);
    }

    /// Sends the paths chosen in the native picker to the session.
    fn open_selected_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if let Some(command) = command_for_paths(paths)
            && matches!(self.submit_or_queue(command, cx), DispatchOutcome::Rejected)
        {
            self.report_queue_rejection(cx);
        }
        cx.notify();
    }

    /// Handles the Open File action.
    fn handle_open_file(&mut self, _: &OpenFile, window: &mut Window, cx: &mut Context<Self>) {
        if self.actions_admitted(window, cx) {
            self.pick_mod_files(cx);
        }
    }

    /// Handles the Exit action.
    fn handle_exit(&mut self, _: &Exit, window: &mut Window, cx: &mut Context<Self>) {
        if self.actions_admitted(window, cx) {
            cx.quit();
        }
    }

    /// Handles the Refresh Merge action.
    fn handle_refresh_merge(
        &mut self,
        _: &RefreshMerge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions_admitted(window, cx) {
            self.refresh_merge(cx);
        }
    }

    /// Handles the Reset Pending action.
    fn handle_reset_pending(
        &mut self,
        _: &ResetPending,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions_admitted(window, cx) {
            self.reset_pending(cx);
        }
    }

    /// Handles the Open Config Folder action.
    fn handle_open_config_folder(
        &mut self,
        _: &OpenConfigFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions_admitted(window, cx) {
            self.open_folder(FolderKind::Config, cx);
        }
    }

    /// Handles the Open Storage Folder action.
    fn handle_open_storage_folder(
        &mut self,
        _: &OpenStorageFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions_admitted(window, cx) {
            self.open_folder(FolderKind::Storage, cx);
        }
    }

    /// Handles the Open Deployment Folder action.
    fn handle_open_deploy_folder(
        &mut self,
        _: &OpenDeployFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions_admitted(window, cx) {
            self.open_folder(FolderKind::DeployOutput, cx);
        }
    }

    /// Handles the Reset Window action.
    fn handle_reset_window(
        &mut self,
        _: &ResetWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions_admitted(window, cx) {
            self.reset_layout(window, cx);
        }
    }

    /// Handles the Mods panel toggle action.
    fn handle_toggle_mods(&mut self, _: &ToggleMods, window: &mut Window, cx: &mut Context<Self>) {
        if self.actions_admitted(window, cx) {
            self.toggle_panel(PanelKind::Mods, cx);
        }
    }

    /// Handles the Package panel toggle action.
    fn handle_toggle_package(
        &mut self,
        _: &TogglePackage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions_admitted(window, cx) {
            self.toggle_panel(PanelKind::Package, cx);
        }
    }

    /// Handles the Settings action: opens the standalone Settings window.
    fn handle_toggle_settings(
        &mut self,
        _: &ToggleSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions_admitted(window, cx) {
            self.open_settings(cx);
        }
    }

    /// Handles the Info panel toggle action.
    fn handle_toggle_info(&mut self, _: &ToggleInfo, window: &mut Window, cx: &mut Context<Self>) {
        if self.actions_admitted(window, cx) {
            self.toggle_panel(PanelKind::Info, cx);
        }
    }

    /// Handles the Install panel toggle action.
    fn handle_toggle_install(
        &mut self,
        _: &ToggleInstall,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions_admitted(window, cx) {
            self.toggle_panel(PanelKind::Install, cx);
        }
    }

    /// Handles the Deploy panel toggle action.
    fn handle_toggle_deploy(
        &mut self,
        _: &ToggleDeploy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions_admitted(window, cx) {
            self.toggle_panel(PanelKind::Deploy, cx);
        }
    }

    /// Handles the Log panel toggle action.
    fn handle_toggle_log(&mut self, _: &ToggleLog, window: &mut Window, cx: &mut Context<Self>) {
        if self.actions_admitted(window, cx) {
            self.toggle_panel(PanelKind::Log, cx);
        }
    }

    /// Handles the Documentation action.
    fn handle_open_documentation(
        &mut self,
        _: &OpenDocumentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions_admitted(window, cx) {
            uk_app::host::shell::open_url("https://nicenenerd.github.io/UKMM");
        }
    }

    /// Handles the guided setup action.
    fn handle_run_setup_wizard(
        &mut self,
        _: &RunSetupWizard,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.actions_admitted(window, cx) {
            self.open_setup(false, window, cx);
        }
    }

    /// Handles the About action.
    fn handle_show_about(&mut self, _: &ShowAbout, window: &mut Window, cx: &mut Context<Self>) {
        if self.actions_admitted(window, cx) {
            self.help_menu_focus.focus(window, cx);
            about::show(&self.localizer, window, cx);
        }
    }

    /// Starts a foreground session command when the frontend is idle.
    fn dispatch(&mut self, command: Command, cx: &mut Context<Self>) -> Option<JobId> {
        let view = self.view.clone();
        let session = self.session.clone();
        view.update(cx, |view, cx| view.dispatch_command(&session, command, cx))
            .ok()
            .flatten()
    }

    /// Rebuilds the merged mod output.
    fn refresh_merge(&mut self, cx: &mut Context<Self>) {
        self.dispatch(Command::Remerge, cx);
    }

    /// Clears the deployment pending log.
    fn reset_pending(&mut self, cx: &mut Context<Self>) {
        self.dispatch(Command::ResetPending, cx);
    }

    /// Opens one of the application's folders in the desktop shell.
    fn open_folder(&mut self, kind: FolderKind, cx: &mut Context<Self>) {
        self.dispatch(Command::OpenFolder(kind), cx);
    }

    /// The platform currently being managed.
    pub fn platform(&self) -> Platform {
        self.session.core().settings().current_mode
    }

    /// Whether a dock panel is open.
    pub fn panel_is_open(&self, kind: PanelKind, cx: &gpui_kit::App) -> bool {
        self.visibility.read(cx).is_open(kind)
    }

    /// The shared session view, used by panels and frontend tests.
    pub fn session_view(&self) -> Entity<SessionView> {
        self.view.clone()
    }

    /// Whether a command may be submitted right now.
    fn command_admitted(&self, cx: &mut Context<Self>) -> bool {
        let entity_id = cx.entity_id();
        cx.with_window(entity_id, |window, cx| self.actions_admitted(window, cx))
            .unwrap_or(false)
    }

    /// Submits a command or queues it until the frontend becomes admissible.
    fn submit_or_queue(&mut self, command: Command, cx: &mut Context<Self>) -> DispatchOutcome {
        let defer = !self.command_admitted(cx);
        let view = self.view.clone();
        let session = self.session.clone();
        submit_deferred_command(&view, &session, command, defer, cx)
    }

    /// Reports a deferred command that could not be admitted.
    fn report_queue_rejection(&mut self, cx: &mut Context<Self>) {
        let message = self
            .localizer
            .read(cx)
            .get(COMMAND_QUEUE_REJECTED_KEY)
            .to_string();
        self.status = message.clone();
        self.queue_error(AppError::Other(message));
    }

    /// Starts the oldest queued command when the frontend becomes admissible.
    fn drain_pending_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.view.read(cx).has_outstanding_jobs() || window.has_active_dialog(cx) {
            return;
        }
        let pending = {
            let view = self.view.clone();
            view.update(cx, |view, _| view.take_pending_command())
        };
        let Some(pending) = pending else {
            return;
        };
        let view = self.view.clone();
        let session = self.session.clone();
        let started = view.update(cx, |view, cx| {
            view.dispatch_pending_command(&session, pending.clone(), cx)
        });
        match drain_outcome(&started) {
            DrainAction::Started => {}
            // No job slot is free yet: the command goes back to the front of
            // the queue and the next idle frame tries again.
            DrainAction::Requeue => {
                view.update(cx, |view, cx| view.requeue_pending_command(pending, cx));
            }
            // The worker refused the command for good (it shut down). The
            // failure was already reported through
            // `SessionViewEvent::CommandFailed`, so the command is dropped:
            // requeueing a permanent failure would keep the frontend busy
            // forever and the close guard would refuse to let the user quit.
            DrainAction::Drop => {
                log::error!(
                    target: "uk_gpui",
                    "Dropped a deferred command after a permanent dispatch failure"
                );
            }
        }
    }

    /// Whether global workbench actions may run.
    ///
    /// Menus and keyboard shortcuts use the same predicate so a shortcut
    /// cannot bypass foreground work, a queued continuation, or an active
    /// modal.
    fn actions_admitted(&self, window: &mut Window, cx: &mut gpui_kit::App) -> bool {
        !self.view.read(cx).is_busy() && !window.has_active_dialog(cx)
    }

    /// Whether foreground work is running or waiting to be admitted.
    pub fn busy(&self, cx: &gpui_kit::App) -> bool {
        self.view.read(cx).is_busy()
    }

    /// The interface language.
    pub fn language(&self) -> uk_localization::LocLang {
        self.ui.lang
    }

    /// Whether the log panel is open.
    pub fn show_log(&self) -> bool {
        self.ui.show_log
    }

    /// The revision of the snapshot the app last read.
    pub fn revision(&self, cx: &gpui_kit::App) -> u64 {
        self.view.read(cx).snapshot().revision
    }

    /// The status line.
    pub fn status(&self) -> &str {
        &self.status
    }

    /// The persisted state.
    pub fn state(&self) -> &UiState {
        &self.ui
    }

    /// Renders the File, Tools, Window, and Help menus.
    fn render_menu_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let localizer = self.localizer.read(cx);
        let file_label = localizer.get("Menu_File");
        let file_open_label = localizer.get("Menu_File_Open");
        let exit_label = localizer.get("Generic_Exit");
        let tools_label = localizer.get("Menu_Tools");
        let refresh_label = localizer.get("Menu_Tools_RefreshMerge");
        let reset_pending_label = localizer.get("Menu_Tools_ResetPending");
        let config_folder_label = localizer.get("Menu_Tools_ConfigFolder");
        let storage_folder_label = localizer.get("Menu_Tools_StorageFolder");
        let deploy_folder_label = localizer.get("Menu_Tools_DeployFolder");
        let window_label = localizer.get("Menu_Window");
        let reset_window_label = localizer.get("Menu_Window_Reset");
        let info_label = localizer.get("Tab_Info");
        let install_label = localizer.get("Tab_Install");
        let deploy_label = localizer.get("Tab_Deploy");
        let mods_label = localizer.get("Tab_Mods");
        let package_label = localizer.get("Tab_Package");
        let settings_label = localizer.get("Tab_Settings");
        let log_label = localizer.get("Tab_Log");
        let help_label = localizer.get("Menu_Help");
        let setup_label = localizer.get("Setup_Menu");
        let about_label = localizer.get("Menu_Help_About");

        let visibility = self.visibility.read(cx);
        let info_open = visibility.is_open(PanelKind::Info);
        let install_open = visibility.is_open(PanelKind::Install);
        let deploy_open = visibility.is_open(PanelKind::Deploy);
        let mods_open = visibility.is_open(PanelKind::Mods);
        let package_open = visibility.is_open(PanelKind::Package);
        let log_open = visibility.is_open(PanelKind::Log);

        let enabled = self.actions_admitted(window, cx);
        let deploy_folder_enabled =
            enabled && self.session.core().settings().deploy_dir().is_some();
        let file_menu_focus = self.file_menu_focus.clone();
        let tools_menu_focus = self.tools_menu_focus.clone();
        let window_menu_focus = self.window_menu_focus.clone();
        let help_menu_focus = self.help_menu_focus.clone();
        let file = self.render_menu_root(
            MenuRoot {
                id: "menu-file",
                label: file_label,
                enabled,
                button_focus: file_menu_focus,
                build: std::rc::Rc::new(move |menu, _, _| {
                    menu.menu_with_disabled(file_open_label.clone(), Box::new(OpenFile), !enabled)
                        .menu_with_disabled(exit_label.clone(), Box::new(Exit), !enabled)
                }),
            },
            window,
            cx,
        );
        let tools = self.render_menu_root(
            MenuRoot {
                id: "menu-tools",
                label: tools_label,
                enabled,
                button_focus: tools_menu_focus,
                build: std::rc::Rc::new(move |menu, _, _| {
                    menu.menu_with_disabled(refresh_label.clone(), Box::new(RefreshMerge), !enabled)
                        .menu_with_disabled(
                            reset_pending_label.clone(),
                            Box::new(ResetPending),
                            !enabled,
                        )
                        .menu_with_disabled(
                            config_folder_label.clone(),
                            Box::new(OpenConfigFolder),
                            !enabled,
                        )
                        .menu_with_disabled(
                            storage_folder_label.clone(),
                            Box::new(OpenStorageFolder),
                            !enabled,
                        )
                        .menu_with_disabled(
                            deploy_folder_label.clone(),
                            Box::new(OpenDeployFolder),
                            !deploy_folder_enabled,
                        )
                }),
            },
            window,
            cx,
        );
        let window_menu = self.render_menu_root(
            MenuRoot {
                id: "menu-window",
                label: window_label,
                enabled,
                button_focus: window_menu_focus,
                build: std::rc::Rc::new(move |menu, _, _| {
                    menu.menu_with_disabled(
                        reset_window_label.clone(),
                        Box::new(ResetWindow),
                        !enabled,
                    )
                    .separator()
                    .menu_with_check_and_disabled(
                        info_label.clone(),
                        info_open,
                        Box::new(ToggleInfo),
                        !enabled,
                    )
                    .menu_with_check_and_disabled(
                        install_label.clone(),
                        install_open,
                        Box::new(ToggleInstall),
                        !enabled,
                    )
                    .menu_with_check_and_disabled(
                        deploy_label.clone(),
                        deploy_open,
                        Box::new(ToggleDeploy),
                        !enabled,
                    )
                    .menu_with_check_and_disabled(
                        mods_label.clone(),
                        mods_open,
                        Box::new(ToggleMods),
                        !enabled,
                    )
                    .menu_with_check_and_disabled(
                        package_label.clone(),
                        package_open,
                        Box::new(TogglePackage),
                        !enabled,
                    )
                    // Settings is a standalone window now, not a dock panel.
                    .menu_with_disabled(settings_label.clone(), Box::new(ToggleSettings), !enabled)
                    .menu_with_check_and_disabled(
                        log_label.clone(),
                        log_open,
                        Box::new(ToggleLog),
                        !enabled,
                    )
                }),
            },
            window,
            cx,
        );
        let help = self.render_menu_root(
            MenuRoot {
                id: "menu-help",
                label: help_label.clone(),
                enabled,
                button_focus: help_menu_focus,
                build: std::rc::Rc::new(move |menu, _, _| {
                    menu.menu_with_disabled(
                        help_label.clone(),
                        Box::new(OpenDocumentation),
                        !enabled,
                    )
                    .menu_with_disabled(setup_label.clone(), Box::new(RunSetupWizard), !enabled)
                    .menu_with_disabled(
                        about_label.clone(),
                        Box::new(ShowAbout),
                        !enabled,
                    )
                }),
            },
            window,
            cx,
        );

        div()
            .id("menu-bar")
            .key_context("MenuBar")
            .on_action(cx.listener(Self::handle_close_menu))
            .flex()
            .items_center()
            .gap_1()
            .child(file)
            .child(tools)
            .child(window_menu)
            .child(help)
            .into_any_element()
    }
}

impl Focusable for App {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for App {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.open_pending_modal(window, cx);
        self.drain_pending_commands(window, cx);
        if let Some(setup) = self.setup.clone() {
            return div()
                .size_full()
                .relative()
                .font(theme::ui_font())
                .bg(theme::ground_wash(cx))
                .text_color(gpui_kit::component::theme::Theme::global(cx).foreground)
                .when_some(theme::current(cx).grid(), |this, color| {
                    this.child(
                        div()
                            .absolute()
                            .inset_0()
                            .id("setup-ground-grid")
                            .child(design::grid(color).w_full().h_full()),
                    )
                })
                .child(setup);
        }
        let (foreground, accent, border, danger) = {
            let theme = gpui_kit::component::theme::Theme::global(cx);
            (theme.foreground, theme.accent, theme.border, theme.danger)
        };
        let view = self.view.read(cx);
        let snapshot = view.snapshot();
        let profile = snapshot.profile.as_str().to_string();
        let count = view.visible().len();
        let total = snapshot.entries.len();
        let busy = view.is_busy();
        let progress = snapshot
            .progress
            .clone()
            .or_else(|| logging::LOG_BUFFER.progress());
        let busy_label = self.localizer.read(cx).get("Busy_Processing").to_string();
        let working_label = self.localizer.read(cx).get("Busy_Working").to_string();
        let status = self.status.clone();
        let pending_files = snapshot.pending.files();
        let pending_label = if pending_files > 0 {
            Some(
                format_message(self.localizer.read(cx).get("Status_Pending"), &[(
                    "count",
                    pending_files.to_string(),
                )])
                .to_string(),
            )
        } else {
            None
        };
        let dump_valid = self
            .session
            .core()
            .settings()
            .dump()
            .is_some_and(|dump| dump.source().host_path().exists());
        let dump_missing_label = if dump_valid {
            None
        } else {
            Some(
                self.localizer
                    .read(cx)
                    .get("Status_Dump_Missing")
                    .to_string(),
            )
        };
        let update_label = self.update_available.as_ref().map(|version| {
            format_message(self.localizer.read(cx).get("Status_Update_Available"), &[(
                "version",
                version.clone(),
            )])
            .to_string()
        });
        let version_label = format!("v{}", env!("CARGO_PKG_VERSION"));
        let platform = self.platform().to_string().to_uppercase();
        let menu_bar = self.render_menu_bar(window, cx);
        let muted_foreground = gpui_kit::component::theme::Theme::global(cx).muted_foreground;
        let settings_label = self.localizer.read(cx).get("Tab_Settings").to_string();
        let log_open = self.visibility.read(cx).is_open(PanelKind::Log);
        let log_toggle_label = if log_open {
            self.localizer.read(cx).get("Log_Hide").to_string()
        } else {
            self.localizer.read(cx).get("Log_Show").to_string()
        };
        let profile_pill = if total == 0 {
            profile.clone()
        } else {
            format!("{profile} · {count}/{total}")
        };
        let settings_app = cx.entity();

        div()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::handle_open_file))
            .on_action(cx.listener(Self::handle_exit))
            .on_action(cx.listener(Self::handle_refresh_merge))
            .on_action(cx.listener(Self::handle_reset_pending))
            .on_action(cx.listener(Self::handle_open_config_folder))
            .on_action(cx.listener(Self::handle_open_storage_folder))
            .on_action(cx.listener(Self::handle_open_deploy_folder))
            .on_action(cx.listener(Self::handle_reset_window))
            .on_action(cx.listener(Self::handle_toggle_mods))
            .on_action(cx.listener(Self::handle_toggle_package))
            .on_action(cx.listener(Self::handle_toggle_settings))
            .on_action(cx.listener(Self::handle_toggle_info))
            .on_action(cx.listener(Self::handle_toggle_install))
            .on_action(cx.listener(Self::handle_toggle_deploy))
            .on_action(cx.listener(Self::handle_toggle_log))
            .on_action(cx.listener(Self::handle_open_documentation))
            .on_action(cx.listener(Self::handle_run_setup_wizard))
            .on_action(cx.listener(Self::handle_show_about))
            .size_full()
            .relative()
            .flex()
            .flex_col()
            // The UI font carries the CJK fallback chain; see `theme::ui_font`.
            .font(theme::ui_font())
            // The one wash of the window's ground: the Root surface and the
            // dock's tab groups paint `tokens.background`, which stays
            // transparent, so this root is the only place the frosted
            // backdrop gets its tint — painting the wash again anywhere else
            // would stack the washes and hide the backdrop.
            .bg(theme::ground_wash(cx))
            .text_color(foreground)
            // The Sheikah Slate's ground carries a faint grid. It sits under
            // every surface that washes it, so no text ever shares a line
            // with it.
            .when_some(theme::current(cx).grid(), |this, color| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .id("app-ground-grid")
                        .child(design::grid(color).w_full().h_full()),
                )
            })
            // Toolbar.
            .child(
                div()
                    .h(px(TOOLBAR_HEIGHT))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .bg(gpui_kit::component::theme::Theme::global(cx)
                        .tokens
                        .title_bar)
                    .border_b_1()
                    .border_color(border)
                    .child(menu_bar)
                    .when(busy, |this| {
                        this.child(
                            div()
                                .text_color(accent)
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(working_label.clone()),
                        )
                    })
                    .child(div().flex_1())
                    // The profile pill sits on the right side of the bar,
                    // apart from the menu items: the window manager's title
                    // bar already carries the app's name, so the left side is
                    // just the menus.
                    .child(
                        design::pill(profile_pill, accent)
                            .id("toolbar-profile-pill")
                            .test_support(),
                    )
                    .child(
                        Button::new("toolbar-log-toggle")
                            .icon(Icon::from(gpui_kit::assets::IconName::ChevronsUpDown))
                            .ghost()
                            .compact()
                            .tooltip(log_toggle_label.clone())
                            .accessibility_label(log_toggle_label.clone())
                            .on_click(move |_, window, cx| {
                                window.dispatch_action(Box::new(ToggleLog), cx);
                            }),
                    )
                    // Settings lives in its own window; the toolbar button
                    // opens or focuses it.
                    .child(
                        Button::new("toolbar-settings")
                            .icon(Icon::from(gpui_kit::assets::IconName::Settings))
                            .ghost()
                            .compact()
                            .tooltip(settings_label.clone())
                            .accessibility_label(settings_label)
                            .on_click(move |_, _, cx| {
                                settings_app.update(cx, |app, cx| app.open_settings(cx));
                            }),
                    )
                    .child(design::pill(
                        platform,
                        gpui_kit::component::theme::Theme::global(cx).muted_foreground,
                    ))
                    .px_2(),
            )
            // The workbench dock. The Mods panel owns the live list, and the
            // Log panel lives in the dock's bottom split.
            .child(
                div()
                    .id("workbench-dock")
                    .flex_1()
                    .min_h_0()
                    .child(self.dock.clone()),
            )
            // Status line: profile + pending on the left, update/dump/version on the right.
            .child(
                div()
                    .id("status-bar")
                    .test_support()
                    .w_full()
                    .h(px(STATUS_HEIGHT))
                    .px_4()
                    .flex()
                    .items_center()
                    .bg(gpui_kit::component::theme::Theme::global(cx)
                        .tokens
                        .status_bar)
                    .border_t_1()
                    .border_color(border)
                    // Left: current profile and pending change count.
                    .child(
                        div()
                            .id("status-left")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_color(muted_foreground)
                            .text_size(px(13.))
                            .child(profile.clone())
                            .when_some(pending_label.clone(), |this, label| {
                                this.child(div().text_color(accent).child(label))
                            }),
                    )
                    .child(div().flex_1())
                    // Right: update available, dump validity, version.
                    .child(
                        div()
                            .id("status-right")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap_3()
                            .text_color(muted_foreground)
                            .text_size(px(13.))
                            .when_some(update_label.clone(), |this, label| {
                                this.child(div().text_color(accent).child(label))
                            })
                            .when_some(dump_missing_label.clone(), |this, label| {
                                this.child(div().text_color(danger).child(label))
                            })
                            .child(version_label),
                    )
                    // The transient status message overlays the left side when set.
                    .when(!status.is_empty(), |this| {
                        this.child(
                            div()
                                .absolute()
                                .left(px(16.))
                                .text_color(muted_foreground)
                                .text_size(px(13.))
                                .child(status.clone()),
                        )
                    }),
            )
            .when(busy, |this| {
                this.child(
                    div()
                        .id("busy-overlay")
                        .test_support()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(gpui_kit::hsla(0., 0., 0., 0.35))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            design::card(gpui_kit::component::theme::Theme::global(cx))
                                .id("busy-dialog")
                                .test_support()
                                .min_w(px(280.))
                                .max_w(px(480.))
                                .p_5()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2()
                                .child(Spinner::new().large())
                                .child(busy_label.clone())
                                .when_some(progress.clone(), |this, progress| {
                                    this.child(
                                        div()
                                            .id("busy-progress")
                                            .test_support()
                                            .text_color(muted_foreground)
                                            .child(progress),
                                    )
                                }),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_and_changelog_preferences_are_enforced() {
        assert!(!updates_enabled(&UpdatePreference::None));
        assert!(updates_enabled(&UpdatePreference::Stable));
        assert!(updates_enabled(&UpdatePreference::Beta));

        assert!(changelog_enabled(true, &UpdatePreference::Stable));
        assert!(!changelog_enabled(false, &UpdatePreference::Stable));
        assert!(!changelog_enabled(true, &UpdatePreference::None));
    }

    #[test]
    fn distinct_pending_errors_are_retained_in_fifo_order() {
        let mut pending = VecDeque::new();
        queue_error_modal(&mut pending, None, AppError::Other("first".into()));
        queue_error_modal(&mut pending, None, AppError::Other("second".into()));
        queue_error_modal(&mut pending, None, AppError::Other("first".into()));

        assert_eq!(pending.len(), 2);
        let first = pending.pop_front().expect("first pending error");
        let second = pending.pop_front().expect("second pending error");
        assert!(matches!(
            first,
            PendingModal::Error(AppError::Other(error)) if error == "first"
        ));
        assert!(matches!(
            second,
            PendingModal::Error(AppError::Other(error)) if error == "second"
        ));
    }

    #[test]
    fn an_active_duplicate_error_is_not_queued_again() {
        let active = AppError::Other("active".into());
        let mut pending = VecDeque::new();
        queue_error_modal(&mut pending, Some(&active), active.clone());
        assert!(pending.is_empty());
    }

    #[test]
    fn only_temporary_contention_requeues_a_deferred_command() {
        // A started command is done: nothing to requeue.
        assert_eq!(
            drain_outcome(&Ok(Some(JobId(1)))),
            DrainAction::Started,
            "a started command must not be requeued"
        );
        // A busy worker is temporary contention: the command waits.
        assert_eq!(
            drain_outcome(&Ok(None)),
            DrainAction::Requeue,
            "a busy worker is temporary: the command has to be requeued"
        );
        // A permanent failure (the worker is gone) must be dropped, or the
        // queue would stay busy forever and block quitting.
        assert_eq!(
            drain_outcome(&Err(AppError::WorkerUnavailable)),
            DrainAction::Drop,
            "a permanent failure must be dropped, not retried forever"
        );
    }

    #[test]
    fn restart_lifecycle_saves_before_spawning_and_quitting() {
        let calls = std::cell::RefCell::new(Vec::new());
        let mut lifecycle = RestartLifecycle::default();

        lifecycle
            .save(|| {
                calls.borrow_mut().push("save");
                Ok(())
            })
            .expect("save state");
        lifecycle
            .spawn(|| {
                calls.borrow_mut().push("spawn");
                Ok(())
            })
            .expect("spawn the replacement");
        assert!(lifecycle.quit(|| calls.borrow_mut().push("quit")));

        assert_eq!(*calls.borrow(), vec!["save", "spawn", "quit"]);
        assert!(lifecycle.quit_requested);
    }

    #[test]
    fn restart_lifecycle_does_not_quit_when_the_replacement_fails_to_start() {
        let calls = std::cell::RefCell::new(Vec::new());
        let mut lifecycle = RestartLifecycle::default();

        lifecycle
            .save(|| {
                calls.borrow_mut().push("save");
                Ok(())
            })
            .expect("save state");
        assert!(
            lifecycle
                .spawn(|| {
                    calls.borrow_mut().push("spawn");
                    Err(anyhow_ext::anyhow!("spawn failed"))
                })
                .is_err()
        );
        assert!(!lifecycle.quit(|| calls.borrow_mut().push("quit")));
        assert_eq!(*calls.borrow(), vec!["save", "spawn"]);
    }

    #[test]
    fn restart_lifecycle_does_not_spawn_or_quit_when_saving_fails() {
        let calls = std::cell::RefCell::new(Vec::new());
        let mut lifecycle = RestartLifecycle::default();

        assert!(
            lifecycle
                .save(|| {
                    calls.borrow_mut().push("save");
                    Err(anyhow_ext::anyhow!("save failed"))
                })
                .is_err()
        );
        assert!(
            lifecycle
                .spawn(|| {
                    calls.borrow_mut().push("spawn");
                    Ok(())
                })
                .is_err()
        );
        assert!(!lifecycle.quit(|| calls.borrow_mut().push("quit")));
        assert_eq!(*calls.borrow(), vec!["save"]);
    }

    #[test]
    fn restart_lifecycle_does_not_spawn_or_quit_twice() {
        let calls = std::cell::RefCell::new(Vec::new());
        let mut lifecycle = RestartLifecycle::default();

        lifecycle
            .save(|| {
                calls.borrow_mut().push("save");
                Ok(())
            })
            .expect("save state");
        lifecycle
            .spawn(|| {
                calls.borrow_mut().push("spawn");
                Ok(())
            })
            .expect("spawn replacement");
        assert!(lifecycle.quit(|| calls.borrow_mut().push("quit")));

        lifecycle
            .save(|| {
                calls.borrow_mut().push("second save");
                Ok(())
            })
            .expect("repeat save");
        lifecycle
            .spawn(|| {
                calls.borrow_mut().push("second spawn");
                Ok(())
            })
            .expect("repeat spawn");
        assert!(!lifecycle.quit(|| calls.borrow_mut().push("second quit")));
        assert_eq!(*calls.borrow(), vec!["save", "spawn", "quit"]);
    }

    #[test]
    fn native_close_is_refused_while_foreground_work_is_pending() {
        assert!(!close_admitted(true));
        assert!(close_admitted(false));
    }
}
