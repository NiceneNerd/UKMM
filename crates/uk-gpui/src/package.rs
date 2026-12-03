//! The Package panel.
//!
//! This panel owns the frontend-only draft used to build a mod package. The
//! domain session performs the actual packaging through [`Command::Package`],
//! while parsed metadata arrives asynchronously as
//! [`uk_app::Event::PackageMeta`].
//!
//! The source and destination pickers use `rfd` directly so they do not block
//! GPUI's event loop. Their tasks are kept alive by [`PackageUi`].

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::{
    ClickEvent, Context, Entity, FocusHandle, IntoElement, Render, SharedString, Subscription,
    Task, TestSupportExt, Window,
    component::{
        Disableable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        theme::Theme,
    },
    div,
    prelude::*,
    px,
};
use uk_app::{
    Command, JobId, Session,
    host::shell,
    model::{Meta, ModCategory, ModPlatform, OptionGroup, Platform, pack::sanitise},
};

use crate::{
    design,
    localization::{Localizer, file_picker_labels},
    package_editor::{self, PackageEditor, PackageEditorEvent},
    session::{SessionView, dispatch_command, submit_deferred_command},
};

/// Metadata files recognized in a package source, in priority order.
const METADATA_FILES: [&str; 3] = ["info.json", "rules.txt", "meta.yml"];

/// One metadata parse request and the source it belongs to.
#[derive(Clone, Debug)]
struct ParseRequest {
    /// The metadata file to parse.
    path:   PathBuf,
    /// The package source current when the request was made.
    source: PathBuf,
}

/// The Package panel's frontend state.
pub struct PackageUi {
    /// The shared session view and busy state.
    view: Entity<SessionView>,
    /// The localized strings shared with the workbench.
    localizer: Entity<Localizer>,
    /// The domain session.
    session: Arc<Session>,
    /// The loose source directory to package.
    source: PathBuf,
    /// The metadata included in the package.
    meta: Meta,
    /// Whether the package targets both supported platforms.
    cross_platform: bool,
    /// Whether the version currently shown in the editor is valid.
    version_valid: bool,
    /// The destination selected by the native save picker.
    destination: Option<PathBuf>,
    /// A metadata parse waiting for the session to become idle.
    pending_parse: Option<ParseRequest>,
    /// The metadata parse currently running in the session, with its job id.
    active_parse: Option<(JobId, ParseRequest)>,
    /// Whether the text controls need to be synchronized with `meta`.
    pending_input_sync: bool,
    /// The name editor.
    name_input: Entity<InputState>,
    /// The version editor.
    version_input: Entity<InputState>,
    /// The author editor.
    author_input: Entity<InputState>,
    /// The URL editor.
    url_input: Entity<InputState>,
    /// The description editor.
    description_input: Entity<TextareaState>,
    /// The focus restored after the option-group editor closes.
    options_focus: FocusHandle,
    /// The focus restored after the dependency editor closes.
    dependencies_focus: FocusHandle,
    /// Keeps the input subscriptions and observers alive.
    _observers: Vec<Subscription>,
    /// Keeps native picker tasks alive.
    _tasks: Vec<Task<()>>,
    /// Keeps the most recently opened package editor and its subscription alive.
    _editor: Option<(Entity<PackageEditor>, Subscription)>,
}

impl PackageUi {
    /// Builds the Package panel state.
    pub fn new(
        view: Entity<SessionView>,
        localizer: Entity<Localizer>,
        session: Arc<Session>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let platform = current_platform(&session);
        let meta = Meta::blank(ModPlatform::Specific(platform.into()));
        let name_input =
            cx.new(|cx| InputState::new(window, cx).default_value(meta.name.to_string()));
        let version_input =
            cx.new(|cx| InputState::new(window, cx).default_value(meta.version.to_string()));
        let author_input =
            cx.new(|cx| InputState::new(window, cx).default_value(meta.author.to_string()));
        let url_input = cx.new(|cx| {
            InputState::new(window, cx).default_value(
                meta.url
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_default(),
            )
        });
        let description_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(meta.description.to_string())
                .rows(6)
        });
        let options_focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let dependencies_focus = cx.focus_handle().tab_index(0).tab_stop(true);

        let name_subscription = cx.subscribe(&name_input, |this, _, event, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            this.meta.name = this.name_input.read(cx).value().to_string().into();
            cx.notify();
        });
        let version_subscription = cx.subscribe(&version_input, |this, _, event, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let value = this.version_input.read(cx).value().to_string();
            this.version_valid = uk_app::lenient_semver::Version::parse(value.as_str()).is_ok();
            if this.version_valid {
                // Keep the legacy behavior: an invalid version remains visible
                // in the editor but does not replace the last valid draft value.
                this.meta.version = value.into();
            }
            cx.notify();
        });
        let author_subscription = cx.subscribe(&author_input, |this, _, event, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            this.meta.author = this.author_input.read(cx).value().to_string().into();
            cx.notify();
        });
        let url_subscription = cx.subscribe(&url_input, |this, _, event, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let value = this.url_input.read(cx).value().to_string();
            this.meta.url = if value.is_empty() {
                None
            } else {
                Some(value.into())
            };
            cx.notify();
        });
        let description_subscription = cx.subscribe(&description_input, |this, _, event, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            this.meta.description = this.description_input.read(cx).value().to_string().into();
            cx.notify();
        });
        let view_observer = cx.observe(&view, |_, _, cx| cx.notify());
        let localizer_observer = cx.observe(&localizer, |_, _, cx| cx.notify());

        Self {
            view,
            localizer,
            session,
            source: PathBuf::new(),
            meta,
            cross_platform: false,
            version_valid: true,
            destination: None,
            pending_parse: None,
            active_parse: None,
            pending_input_sync: false,
            name_input,
            version_input,
            author_input,
            url_input,
            description_input,
            options_focus,
            dependencies_focus,
            _observers: vec![
                name_subscription,
                version_subscription,
                author_subscription,
                url_subscription,
                description_subscription,
                view_observer,
                localizer_observer,
            ],
            _tasks: Vec::new(),
            _editor: None,
        }
    }

    /// The current platform configured in the shared session.
    pub fn current_platform(&self) -> Platform {
        current_platform(&self.session)
    }

    /// The source directory selected for packaging.
    pub fn source(&self) -> &Path {
        &self.source
    }

    /// The metadata draft that will be written into the package.
    pub fn meta(&self) -> &Meta {
        &self.meta
    }

    /// The destination selected by the native save picker.
    pub fn destination(&self) -> Option<&Path> {
        self.destination.as_deref()
    }

    /// Applies metadata returned by [`Command::ParseMeta`].
    ///
    /// This replaces the draft unconditionally. The root event handler uses
    /// [`Self::apply_parsed_meta`] instead so a result from an obsolete
    /// source cannot overwrite the current package.
    pub fn apply_meta(&mut self, meta: Meta, cx: &mut Context<Self>) {
        self.active_parse = None;
        self.pending_parse = None;
        self.replace_meta(meta, cx);
    }

    /// Applies a metadata result only when it belongs to the current source.
    ///
    /// The session's metadata event predates job-scoped events and carries no
    /// path or job id. The Package panel therefore permits only one parse at
    /// a time and records the source that requested it. A newer pending
    /// request or a changed source makes the result stale.
    pub fn apply_parsed_meta(&mut self, meta: Meta, cx: &mut Context<Self>) {
        let Some((_job, request)) = self.active_parse.take() else {
            return;
        };
        if self.pending_parse.is_some() || request.source != self.source {
            cx.notify();
            return;
        }
        self.replace_meta(meta, cx);
    }

    /// Clears a completed metadata parse.
    ///
    /// A newer request is dispatched by the next modal-free render.
    pub fn finish_parse(&mut self, job: JobId, cx: &mut Context<Self>) {
        if !self
            .active_parse
            .as_ref()
            .is_some_and(|(active_job, _)| *active_job == job)
        {
            return;
        }
        self.active_parse = None;
        // The next render dispatches the newer request only when no modal is
        // active. A completion callback cannot safely query another window
        // while it is being dispatched.
        cx.notify();
    }

    /// Replaces the metadata draft and schedules the text-control sync.
    fn replace_meta(&mut self, meta: Meta, cx: &mut Context<Self>) {
        self.cross_platform = matches!(meta.platform, ModPlatform::Universal);
        self.version_valid = uk_app::lenient_semver::Version::parse(meta.version.as_str()).is_ok();
        self.meta = meta;
        self.pending_input_sync = true;
        cx.notify();
    }

    /// Opens the option-group editor and applies an accepted draft.
    pub fn open_options_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<PackageEditor> {
        let editor = package_editor::show_options(
            self.source.clone(),
            self.meta.clone(),
            self.localizer.clone(),
            window,
            cx,
        );
        let subscription = cx.subscribe(&editor, |this, _, event, cx| {
            if let PackageEditorEvent::Applied(result) = event {
                this.apply_options(result.options.clone(), cx);
            }
        });
        self._editor = Some((editor.clone(), subscription));
        editor
    }

    /// Opens the dependency editor and applies an accepted draft.
    pub fn open_dependencies_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<PackageEditor> {
        let editor = package_editor::show_dependencies(
            self.meta.clone(),
            self.view.read(cx).snapshot().entries.clone(),
            self.localizer.clone(),
            window,
            cx,
        );
        let subscription = cx.subscribe(&editor, |this, _, event, cx| {
            if let PackageEditorEvent::Applied(result) = event {
                this.apply_dependencies(result.masters.clone(), cx);
            }
        });
        self._editor = Some((editor.clone(), subscription));
        editor
    }

    /// Replaces the package's option groups with an editor result.
    pub fn apply_options(&mut self, options: Vec<OptionGroup>, cx: &mut Context<Self>) {
        self.meta.options = options;
        cx.notify();
    }

    /// Replaces the package's master dependencies with an editor result.
    pub fn apply_dependencies(
        &mut self,
        masters: Vec<(usize, String, String)>,
        cx: &mut Context<Self>,
    ) {
        self.meta.masters.clear();
        for (id, name, version) in masters {
            self.meta.masters.insert(id, (name.into(), version.into()));
        }
        cx.notify();
    }

    /// Resets the builder for the current platform.
    ///
    /// The root event handler should call this for [`uk_app::Event::Packaged`].
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.source.clear();
        self.meta = Meta::blank(ModPlatform::Specific(self.current_platform().into()));
        self.cross_platform = false;
        self.version_valid = true;
        self.destination = None;
        self.pending_parse = None;
        self.active_parse = None;
        self.pending_input_sync = true;
        cx.notify();
    }

    /// Selects a source directory and requests its metadata, when present.
    ///
    /// This is also useful to integrations that receive a folder from a drag
    /// and drop or an external request instead of the native picker.
    pub fn set_source(&mut self, source: PathBuf, cx: &mut Context<Self>) {
        self.set_source_inner(source, true, cx);
    }

    /// Sets a package source while a modal is active.
    ///
    /// The metadata request remains pending until the modal closes and the
    /// panel renders again. This is the path used by native picker
    /// completions, which may return after another dialog has opened.
    pub fn set_source_deferred(&mut self, source: PathBuf, cx: &mut Context<Self>) {
        self.set_source_inner(source, false, cx);
    }

    /// Replaces the source and optionally dispatches its metadata parse.
    fn set_source_inner(&mut self, source: PathBuf, dispatch: bool, cx: &mut Context<Self>) {
        let changed = self.source != source;
        if changed {
            // Every metadata field belongs to the selected source tree. Clear
            // the old draft before parsing the new source so a failed or
            // stale parse cannot package one source with another's data.
            self.meta = Meta::blank(ModPlatform::Specific(self.current_platform().into()));
            self.cross_platform = false;
            self.version_valid = true;
            self.pending_input_sync = true;
        }
        self.source = source;
        if changed || (self.pending_parse.is_none() && self.active_parse.is_none()) {
            self.pending_parse = metadata_path(&self.source).map(|path| {
                ParseRequest {
                    path,
                    source: self.source.clone(),
                }
            });
        }
        if dispatch {
            self.dispatch_pending_parse(cx);
        }
        cx.notify();
    }

    /// Dispatches a pending metadata parse when the session is idle.
    pub fn dispatch_pending_parse(&mut self, cx: &mut Context<Self>) {
        if self.active_parse.is_some() || self.view.read(cx).is_busy() {
            return;
        }
        let Some(request) = self.pending_parse.take() else {
            return;
        };
        let view = self.view.clone();
        let session = self.session.clone();
        let job = dispatch_command(
            &view,
            &session,
            Command::ParseMeta(request.path.clone()),
            cx,
        );
        if let Ok(Some(job)) = job {
            self.active_parse = Some((job, request));
        } else {
            self.pending_parse = Some(request);
        }
    }

    /// Opens the native source-folder picker.
    fn pick_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.view.read(cx).is_busy() || window.has_active_dialog(cx) {
            return;
        }
        let title = self
            .localizer
            .read(cx)
            .get("Package_RootFolder")
            .to_string();
        let window_handle = window.window_handle();
        let task = cx.spawn(async move |weak, cx| {
            let Some(selected) = rfd::AsyncFileDialog::new()
                .set_title(title)
                .pick_folder()
                .await
            else {
                return;
            };
            let path = selected.path().to_path_buf();
            let modal_open = cx
                .update_window(window_handle, |_, window, cx| window.has_active_dialog(cx))
                .unwrap_or(true);
            let Ok(()) = weak.update(cx, |this, cx| {
                if modal_open {
                    this.set_source_deferred(path, cx);
                } else {
                    this.set_source(path, cx);
                }
            }) else {
                return;
            };
        });
        self._tasks.push(task);
    }

    /// Opens the native destination picker.
    fn pick_destination(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_package() || self.view.read(cx).is_busy() || window.has_active_dialog(cx) {
            return;
        }
        let title = self
            .localizer
            .read(cx)
            .get("Package_Save_Title")
            .to_string();
        let default_name = format!("{}.zip", sanitise(&self.meta.name));
        let filters = file_picker_labels(self.localizer.read(cx));
        let window_handle = window.window_handle();
        let task = cx.spawn(async move |weak, cx| {
            let Some(selected) = rfd::AsyncFileDialog::new()
                .set_title(title)
                .add_filter(filters.ukmm_mod.clone(), &["zip"])
                .set_file_name(default_name)
                .save_file()
                .await
            else {
                return;
            };
            let destination = selected.path().to_path_buf();
            let modal_open = cx
                .update_window(window_handle, |_, window, cx| window.has_active_dialog(cx))
                .unwrap_or(true);
            let Ok(()) = weak.update(cx, |this, cx| this.package_to(destination, modal_open, cx))
            else {
                return;
            };
        });
        self._tasks.push(task);
    }

    /// Dispatches the package command for a selected destination.
    fn package_to(&mut self, destination: PathBuf, modal_open: bool, cx: &mut Context<Self>) {
        if !self.can_package() {
            return;
        }
        self.destination = Some(destination.clone());
        let command = Command::Package {
            source: self.source.clone(),
            dest:   destination,
            meta:   self.meta.clone(),
        };
        let view = self.view.clone();
        let session = self.session.clone();
        let _ = submit_deferred_command(&view, &session, command, modal_open, cx);
        cx.notify();
    }

    /// Whether the current draft has enough information to package.
    pub fn can_package(&self) -> bool {
        !self.source.as_os_str().is_empty()
            && self.source.exists()
            && self.pending_parse.is_none()
            && self.active_parse.is_none()
            && !self.meta.name.is_empty()
            && self.version_valid
            && package_editor::validate_option_groups(&self.meta.options, &self.source).is_ok()
    }

    /// Changes the category selected in the category picker.
    fn set_category(&mut self, category: ModCategory, cx: &mut Context<Self>) {
        self.meta.category = category;
        cx.notify();
    }

    /// Changes the cross-platform flag and the metadata platform together.
    fn set_cross_platform(&mut self, cross_platform: bool, cx: &mut Context<Self>) {
        self.cross_platform = cross_platform;
        self.meta.platform = if cross_platform {
            ModPlatform::Universal
        } else {
            ModPlatform::Specific(self.current_platform().into())
        };
        cx.notify();
    }

    /// Synchronizes the text controls after an external metadata update.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pending_input_sync {
            return;
        }
        self.pending_input_sync = false;

        // `set_value` deliberately does not emit `InputEvent::Change`, so the
        // authoritative `Meta` values are not overwritten by this sync.
        let name = self.meta.name.to_string();
        self.name_input
            .update(cx, |state, cx| state.set_value(name, window, cx));
        let version = self.meta.version.to_string();
        self.version_input
            .update(cx, |state, cx| state.set_value(version, window, cx));
        let author = self.meta.author.to_string();
        self.author_input
            .update(cx, |state, cx| state.set_value(author, window, cx));
        let url = self
            .meta
            .url
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default();
        self.url_input
            .update(cx, |state, cx| state.set_value(url, window, cx));
        let description = self.meta.description.to_string();
        self.description_input
            .update(cx, |state, cx| state.set_value(description, window, cx));
    }

    /// Renders the category picker.
    fn render_category_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.meta.category;
        let panel = cx.entity();
        let localizer = self.localizer.clone();
        let label = category_label(current, self.localizer.read(cx));
        let accessible_label = format!("{}: {label}", self.localizer.read(cx).get("Info_Category"));

        Button::new("package-category")
            .label(label)
            .accessibility_label(accessible_label)
            .dropdown_menu(move |menu, _, menu_cx| {
                ModCategory::iter().fold(menu, |menu, category| {
                    let panel = panel.clone();
                    let category = *category;
                    let label = category_label(category, localizer.read(menu_cx));
                    menu.item(
                        PopupMenuItem::new(label)
                            .checked(category == current)
                            .on_click(move |_, _, cx| {
                                panel.update(cx, |this, cx| this.set_category(category, cx));
                            }),
                    )
                })
            })
    }

    /// Renders the package metadata form.
    #[allow(clippy::large_unopt_stack_frames)]
    fn render_form(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let localizer = self.localizer.read(cx);
        let root_label = localizer.get("Package_RootFolder");
        let cross_label = localizer.get("Package_CrossPlatform");
        let cross_description = localizer.get("Package_CrossPlatform_Desc");
        let metadata_label = localizer.get("Package_Metadata");
        let name_label = localizer.get("Info_Name");
        let version_label = localizer.get("Info_Version");
        let version_description = localizer.get("Package_Version_Desc");
        let author_label = localizer.get("Info_Author");
        let category_label = localizer.get("Info_Category");
        let url_label = localizer.get("Info_URL");
        let description_label = localizer.get("Info_Description");
        let markdown_label = localizer.get("Generic_MarkdownSupported");
        let options_label = localizer.get("Package_ManageOptions");
        let dependencies_label = localizer.get("Package_Dependencies");
        let help_label = localizer.get("Menu_Help");
        let source_missing_message = localizer.get("Package_Source_Missing");
        let name_missing_message = localizer.get("Package_Name_Required");
        let version_invalid_message = localizer.get("Package_Version_Invalid");
        let busy = self.view.read(cx).is_busy();
        let disabled = busy || window.has_active_dialog(cx);
        let danger = ui.danger;
        let muted_foreground = ui.muted_foreground;
        let panel = cx.entity();
        let options_button_focus = self.options_focus.clone();
        let options_restore_focus = self.options_focus.clone();
        let dependencies_button_focus = self.dependencies_focus.clone();
        let dependencies_restore_focus = self.dependencies_focus.clone();
        let source = self.source.display().to_string();
        let source_ready = !self.source.as_os_str().is_empty() && self.source.exists();
        let source_missing = !self.source.as_os_str().is_empty() && !self.source.exists();
        let name_missing = self.meta.name.is_empty();
        let version_invalid = !self.version_valid;

        let source_button = Button::new("package-source")
            .label(root_label.clone())
            .icon(gpui_kit::component::Icon::from(
                gpui_kit::assets::IconName::FolderOpen,
            ))
            .w_full()
            .justify_start()
            .disabled(disabled)
            .on_click(package_click(&panel, |this, window, cx| {
                this.pick_source(window, cx);
            }));

        let name_input = Input::new(&self.name_input)
            .id("package-name")
            .w_full()
            .aria_label(name_label.clone());
        let name_input = if name_missing {
            name_input.border_color(danger)
        } else {
            name_input
        };

        let version_input = Input::new(&self.version_input)
            .id("package-version")
            .w_full()
            .aria_label(version_label.clone());
        let version_input = if version_invalid {
            version_input.border_color(danger)
        } else {
            version_input
        };

        let author_input = Input::new(&self.author_input)
            .id("package-author")
            .w_full()
            .aria_label(author_label.clone());
        let url_input = Input::new(&self.url_input)
            .id("package-url")
            .w_full()
            .aria_label(url_label.clone());

        design::content_wide().child(
            // Two columns on a wide dock: the metadata on the left, the
            // source and its actions on the right. Both columns keep a
            // minimum width, so a narrow split stacks them.
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_start()
                .gap_4()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(340.))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            design::section(&ui, metadata_label)
                                .child(
                                    // The short fields pair up so the form
                                    // is two columns wide instead of one
                                    // tall column.
                                    div()
                                        .w_full()
                                        .flex()
                                        .flex_wrap()
                                        .gap_3()
                                        .child(
                                            div()
                                                .id("package-name-field")
                                                .test_support()
                                                .flex_1()
                                                .min_w(px(220.))
                                                .child(design::field(
                                                    &ui,
                                                    name_label,
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .gap_1()
                                                        .child(name_input)
                                                        .when(name_missing, |this| {
                                                            this.child(
                                                                div()
                                                                    .id("package-name-invalid")
                                                                    .test_support()
                                                                    .text_color(danger)
                                                                    .child(name_missing_message),
                                                            )
                                                        }),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("package-version-field")
                                                .test_support()
                                                .flex_1()
                                                .min_w(px(220.))
                                                .child(design::field(
                                                    &ui,
                                                    version_label,
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .text_color(muted_foreground)
                                                                .text_xs()
                                                                .child(version_description.clone()),
                                                        )
                                                        .child(version_input)
                                                        .when(version_invalid, |this| {
                                                            this.child(
                                                                div()
                                                                    .id("package-version-invalid")
                                                                    .test_support()
                                                                    .text_color(danger)
                                                                    .child(version_invalid_message),
                                                            )
                                                        }),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("package-author-field")
                                                .test_support()
                                                .flex_1()
                                                .min_w(px(220.))
                                                .child(design::field(
                                                    &ui,
                                                    author_label,
                                                    author_input,
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id("package-url-field")
                                                .test_support()
                                                .flex_1()
                                                .min_w(px(220.))
                                                .child(design::field(&ui, url_label, url_input)),
                                        )
                                        .child(
                                            div()
                                                .id("package-category-field")
                                                .test_support()
                                                .flex_1()
                                                .min_w(px(220.))
                                                .child(design::field(
                                                    &ui,
                                                    category_label,
                                                    self.render_category_picker(cx),
                                                )),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("package-description-field")
                                        .test_support()
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                                .text_color(ui.foreground)
                                                .child(description_label.clone()),
                                        )
                                        .child(
                                            div()
                                                .id("package-description")
                                                .test_support()
                                                .w_full()
                                                .child(
                                                    Textarea::new(&self.description_input)
                                                        .w_full()
                                                        .h(px(120.))
                                                        .aria_label(description_label.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("package-description-markdown")
                                                .test_support()
                                                .text_color(muted_foreground)
                                                .child(markdown_label),
                                        ),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(340.))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            design::card(&ui)
                                .p_3()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    Button::new("package-options")
                                        .label(options_label)
                                        .disabled(disabled || !source_ready)
                                        .track_focus(&options_button_focus)
                                        .on_click({
                                            let panel = panel.clone();
                                            move |_, window, cx| {
                                                options_restore_focus.focus(window, cx);
                                                panel.update(cx, |this, cx| {
                                                    this.open_options_editor(window, cx);
                                                });
                                            }
                                        }),
                                )
                                .child(
                                    Button::new("package-dependencies")
                                        .label(dependencies_label)
                                        .disabled(disabled)
                                        .track_focus(&dependencies_button_focus)
                                        .on_click({
                                            let panel = panel.clone();
                                            move |_, window, cx| {
                                                dependencies_restore_focus.focus(window, cx);
                                                panel.update(cx, |this, cx| {
                                                    this.open_dependencies_editor(window, cx);
                                                });
                                            }
                                        }),
                                )
                                .child(div().flex_1())
                                .child(
                                    Button::new("package-help")
                                        .label(help_label)
                                        .icon(gpui_kit::component::Icon::from(
                                            gpui_kit::assets::IconName::CircleQuestionMark,
                                        ))
                                        .disabled(disabled)
                                        .on_click(|_, _, _| {
                                            shell::open_url(
                                                "https://nicenenerd.github.io/UKMM/mod_format.html",
                                            );
                                        }),
                                ),
                        )
                        .child(
                            design::card(&ui)
                                .p_4()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(
                                    div()
                                        .id("package-source-field")
                                        .test_support()
                                        .w_full()
                                        .child(design::field(
                                            &ui,
                                            root_label,
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(source_button)
                                                .when(!source.is_empty(), |this| {
                                                    this.child(
                                                        div()
                                                            .id("package-source-path")
                                                            .test_support()
                                                            .text_color(if source_missing {
                                                                danger
                                                            } else {
                                                                muted_foreground
                                                            })
                                                            .text_size(px(13.))
                                                            .truncate()
                                                            .child(source),
                                                    )
                                                })
                                                .when(source_missing, |this| {
                                                    this.child(
                                                        div()
                                                            .id("package-source-invalid")
                                                            .test_support()
                                                            .text_color(danger)
                                                            .child(source_missing_message),
                                                    )
                                                }),
                                        )),
                                )
                                .child(
                                    div()
                                        .id("package-cross-platform-field")
                                        .test_support()
                                        .w_full()
                                        .child(
                                            Checkbox::new("package-cross-platform")
                                                .label(cross_label)
                                                .checked(self.cross_platform)
                                                .tooltip(cross_description)
                                                .disabled(disabled)
                                                .on_change(move |checked, _, cx| {
                                                    panel.update(cx, |this, cx| {
                                                        this.set_cross_platform(*checked, cx);
                                                    });
                                                }),
                                        ),
                                ),
                        ),
                ),
        )
    }
}

impl Render for PackageUi {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A native picker may return while another dialog is active. Keep the
        // metadata request pending until this render observes an idle modal
        // layer; dispatching from an async completion would bypass that gate.
        if !window.has_active_dialog(cx) {
            self.dispatch_pending_parse(cx);
        }
        self.sync_inputs(window, cx);

        let localizer = self.localizer.read(cx);
        let finish_label = localizer.get("Package_Finish");
        let busy = self.view.read(cx).is_busy();
        let disabled = busy || window.has_active_dialog(cx) || !self.can_package();
        let panel = cx.entity();

        div()
            .id("package-panel")
            .test_support()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(div().flex_1().min_h_0().child(design::scroll_area(
                "package-content",
                // `into_any_element` ends the form's borrow of `cx`, so
                // the scroll area can take the context too.
                self.render_form(window, cx).into_any_element(),
                window,
                cx,
            )))
            .child(
                div()
                    .id("package-actions")
                    .test_support()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .bg(Theme::global(cx).secondary)
                    .border_t_1()
                    .border_color(Theme::global(cx).border)
                    .px_5()
                    .py_3()
                    .child(
                        Button::new("package-finish")
                            .label(finish_label)
                            .primary()
                            .disabled(disabled)
                            .on_click(package_click(&panel, |this, window, cx| {
                                this.pick_destination(window, cx);
                            })),
                    ),
            )
    }
}

/// Builds a button handler that updates the Package entity.
fn package_click<F>(
    panel: &Entity<PackageUi>,
    action: F,
) -> impl Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static
where
    F: Fn(&mut PackageUi, &mut Window, &mut Context<PackageUi>) + 'static,
{
    let panel = panel.clone();
    let action = std::cell::RefCell::new(action);
    move |_, window, cx| {
        let action = action.borrow();
        panel.update(cx, |package, cx| action(package, window, cx));
    }
}

/// Reads the current platform from the shared session settings.
fn current_platform(session: &Session) -> Platform {
    session.core().settings().current_mode
}

/// Finds the first recognized metadata file in a source directory.
fn metadata_path(source: &Path) -> Option<PathBuf> {
    METADATA_FILES
        .iter()
        .map(|file| source.join(file))
        .find(|path| path.exists())
}

/// Localizes a mod category.
fn category_label(category: ModCategory, localizer: &Localizer) -> SharedString {
    localizer.get(category.to_loc_str())
}
