//! The guided first-run setup flow.
//!
//! The wizard owns one uncommitted [`SettingsDraft`] until the user verifies
//! the complete configuration. Ordinary settings remain available for
//! advanced changes; this flow only asks for the choices needed to make UKMM
//! usable.

use std::{path::PathBuf, rc::Rc, sync::Arc};

use gpui_kit::{
    AnyElement, Context, Entity, IntoElement, Render, SharedString, Subscription, Task,
    TestSupportExt, Window,
    base::Selectable,
    component::{
        Disableable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        dialog::DialogFooter,
        input::{Input, InputEvent, InputState},
        theme::Theme,
    },
    div,
    prelude::*,
    px,
};
use rustc_hash::FxHashMap;
use uk_app::{
    Command, Session,
    model::{DeployLayout, DeployMethod, Language, Platform},
    settings::{DumpDraft, PlatformDraft, SettingsDraft, dump_endian},
    setup::{SetupField, SetupIssue, SetupIssueKind, SetupReport},
};
use uk_localization::string_ext::LocString;

use crate::{
    design,
    language::LanguagePicker,
    localization::{Localizer, format_message},
    session::{SessionView, dispatch_command},
    settings::{
        DumpType, PickerTarget, draft_from_settings, path_text, platform_draft_ref, set_draft_path,
    },
    theme,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Welcome,
    Platform,
    Game,
    Deployment,
    Review,
    Success,
}

impl Step {
    const ORDER: [Self; 5] = [
        Self::Welcome,
        Self::Platform,
        Self::Game,
        Self::Deployment,
        Self::Review,
    ];

    fn index(self) -> usize {
        match self {
            Self::Success => Self::Review.index(),
            _ => {
                Self::ORDER
                    .iter()
                    .position(|step| *step == self)
                    .unwrap_or(0)
            }
        }
    }

    fn previous(self) -> Self {
        match self {
            Self::Welcome => Self::Welcome,
            Self::Platform => Self::Welcome,
            Self::Game => Self::Platform,
            Self::Deployment => Self::Game,
            Self::Review => Self::Deployment,
            Self::Success => Self::Success,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Welcome => "Setup_Step_Welcome",
            Self::Platform => "Setup_Step_Platform",
            Self::Game => "Setup_Step_Game",
            Self::Deployment => "Setup_Step_Deployment",
            Self::Review => "Setup_Step_Review",
            Self::Success => "Setup_Step_Review",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetupTarget {
    Cemu,
    SdCafiine,
    Atmosphere,
    Emulator,
    Custom,
}

impl SetupTarget {
    fn key(self) -> &'static str {
        match self {
            Self::Cemu => "Setup_Target_Cemu",
            Self::SdCafiine => "Setup_Target_SdCafiine",
            Self::Atmosphere => "Setup_Target_Atmosphere",
            Self::Emulator => "Setup_Target_Emulator",
            Self::Custom => "Setup_Target_Custom",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Cemu => "Setup_Target_Cemu_Desc",
            Self::SdCafiine => "Setup_Target_SdCafiine_Desc",
            Self::Atmosphere => "Setup_Target_Atmosphere_Desc",
            Self::Emulator => "Setup_Target_Emulator_Desc",
            Self::Custom => "Setup_Target_Custom_Desc",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckScope {
    Game,
    Deployment,
    Finish,
    PostSave,
}

enum CheckOutcome {
    Single(Platform, SetupReport),
    Multiple(Vec<(Platform, SetupReport)>),
}

pub struct SetupWizard {
    view: Entity<SessionView>,
    localizer: Entity<Localizer>,
    session: Arc<Session>,
    language: Entity<LanguagePicker>,
    draft: SettingsDraft,
    step: Step,
    editing: Platform,
    enabled: [bool; 2],
    targets: [SetupTarget; 2],
    required: bool,
    reports: [SetupReport; 2],
    game_ready: [bool; 2],
    deployment_ready: [bool; 2],
    checking: bool,
    generation: u64,
    active_check: Option<u64>,
    save_job: Option<uk_app::JobId>,
    error: Option<String>,
    dirty: bool,
    pending_path_sync: bool,
    syncing_paths: bool,
    path_inputs: FxHashMap<PickerTarget, Entity<InputState>>,
    _tasks: Vec<Task<()>>,
    _observers: Vec<Subscription>,
    on_completed: Rc<dyn Fn(&mut gpui_kit::App)>,
    on_dismissed: Rc<dyn Fn(&mut gpui_kit::App)>,
}

impl SetupWizard {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        view: Entity<SessionView>,
        localizer: Entity<Localizer>,
        session: Arc<Session>,
        language: Entity<LanguagePicker>,
        required: bool,
        on_completed: Rc<dyn Fn(&mut gpui_kit::App)>,
        on_dismissed: Rc<dyn Fn(&mut gpui_kit::App)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = draft_from_settings(&session);
        let targets = [
            if draft.wiiu.is_some() {
                SetupTarget::Custom
            } else {
                SetupTarget::Cemu
            },
            if draft.switch.is_some() {
                SetupTarget::Custom
            } else {
                SetupTarget::Atmosphere
            },
        ];
        let editing = draft.current_mode;
        let enabled = [editing == Platform::WiiU, editing == Platform::Switch];
        let mut observers = vec![
            cx.observe(&localizer, |_, _, cx| cx.notify()),
            cx.observe(&language, |_, _, cx| cx.notify()),
        ];
        let mut path_inputs = FxHashMap::default();
        for target in PickerTarget::ALL {
            let value = path_text(&draft, target);
            let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
            let subscribed = input.clone();
            let subscription = cx.subscribe(&input, move |this, _, event, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let value = subscribed.read(cx).value().to_string();
                this.set_path(target, value, cx);
            });
            path_inputs.insert(target, input);
            observers.push(subscription);
        }
        Self {
            view,
            localizer,
            session,
            language,
            draft,
            step: Step::Welcome,
            editing,
            enabled,
            targets,
            required,
            reports: [SetupReport::default(), SetupReport::default()],
            game_ready: [false; 2],
            deployment_ready: [false; 2],
            checking: false,
            generation: 0,
            active_check: None,
            save_job: None,
            error: None,
            dirty: false,
            pending_path_sync: false,
            syncing_paths: false,
            path_inputs,
            _tasks: Vec::new(),
            _observers: observers,
            on_completed,
            on_dismissed,
        }
    }

    fn target(&self) -> SetupTarget {
        self.targets[platform_index(self.editing)]
    }

    fn report(&self) -> &SetupReport {
        &self.reports[platform_index(self.editing)]
    }

    fn enabled_platforms(&self) -> Vec<Platform> {
        [Platform::WiiU, Platform::Switch]
            .into_iter()
            .filter(|platform| self.enabled[platform_index(*platform)])
            .collect()
    }

    fn enabled_count(&self) -> usize {
        self.enabled.iter().filter(|enabled| **enabled).count()
    }

    fn next_unverified(&self, platform: Platform, deployment: bool) -> Option<Platform> {
        self.enabled_platforms().into_iter().find(|candidate| {
            let ready = if deployment {
                self.deployment_ready
            } else {
                self.game_ready
            };
            *candidate != platform && !ready[platform_index(*candidate)]
        })
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn is_save_job(&self, job: uk_app::JobId) -> bool {
        self.save_job == Some(job)
    }

    pub fn save_failed(&mut self, error: impl ToString, cx: &mut Context<Self>) {
        self.save_job = None;
        self.checking = false;
        let message = self.localizer.read(cx).get("Setup_Save_Failed").to_string();
        self.error = Some(format!("{message}: {}", error.to_string()));
        cx.notify();
    }

    pub fn settings_saved(&mut self, cx: &mut Context<Self>) {
        self.save_job = None;
        self.draft = draft_from_settings(&self.session);
        self.pending_path_sync = true;
        self.begin_check(CheckScope::PostSave, cx);
    }

    fn go_to(&mut self, step: Step, cx: &mut Context<Self>) {
        self.step = step;
        self.error = None;
        cx.notify();
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.changed_platform(self.editing, cx);
    }

    fn changed_platform(&mut self, platform: Platform, cx: &mut Context<Self>) {
        self.dirty = true;
        self.generation += 1;
        self.active_check = None;
        self.checking = false;
        let index = platform_index(platform);
        self.reports[index] = SetupReport::default();
        self.game_ready[index] = false;
        self.deployment_ready[index] = false;
        self.error = None;
        cx.notify();
    }

    /// Invalidates both platforms after a shared-storage change.
    fn changed_storage(&mut self, cx: &mut Context<Self>) {
        for platform in [Platform::WiiU, Platform::Switch] {
            self.changed_platform(platform, cx);
        }
    }

    fn set_path(&mut self, target: PickerTarget, value: String, cx: &mut Context<Self>) {
        if self.syncing_paths {
            return;
        }
        set_draft_path(&mut self.draft, target, value);
        if matches!(target, PickerTarget::Storage) {
            self.changed_storage(cx);
        } else {
            self.changed(cx);
        }
    }

    fn sync_path_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pending_path_sync {
            return;
        }
        self.pending_path_sync = false;
        self.syncing_paths = true;
        let values = self
            .path_inputs
            .keys()
            .map(|target| (*target, path_text(&self.draft, *target)))
            .collect::<Vec<_>>();
        for (target, value) in values {
            if let Some(input) = self.path_inputs.get(&target).cloned() {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
        self.syncing_paths = false;
    }

    /// Restores one platform from the saved settings when it is removed from
    /// this setup flow, so deselection never saves an unverified edit.
    fn restore_platform(&mut self, platform: Platform) {
        let saved = self.session.core().settings().clone();
        let saved = match platform {
            Platform::WiiU => saved.wiiu_config.as_ref(),
            Platform::Switch => saved.switch_config.as_ref(),
        };
        let restored = saved
            .map(PlatformDraft::try_from)
            .transpose()
            .unwrap_or_else(|error| {
                log::error!("Failed to restore the saved platform draft: {error}");
                None
            });
        match platform {
            Platform::WiiU => self.draft.wiiu = restored,
            Platform::Switch => self.draft.switch = restored,
        }
        self.targets[platform_index(platform)] = if saved.is_some() {
            SetupTarget::Custom
        } else {
            match platform {
                Platform::WiiU => SetupTarget::Cemu,
                Platform::Switch => SetupTarget::Atmosphere,
            }
        };
    }

    /// Enables or removes a platform from this setup flow.
    ///
    /// Selecting a second platform does not switch the visible settings. The
    /// labeled platform tabs control that separately, so the result does not
    /// depend on the order in which the checkboxes were selected.
    fn set_platform_enabled(&mut self, platform: Platform, enabled: bool, cx: &mut Context<Self>) {
        let index = platform_index(platform);
        if self.enabled[index] == enabled || (!enabled && self.enabled_count() == 1) {
            cx.notify();
            return;
        }
        self.enabled[index] = enabled;
        if enabled {
            let config = self.draft.platform_draft_mut(platform);
            if platform == Platform::Switch && matches!(config.dump, DumpDraft::ZArchive { .. }) {
                config.dump = DumpDraft::Unpacked {
                    host_path:   PathBuf::new(),
                    content_dir: None,
                    update_dir:  None,
                    aoc_dir:     None,
                };
            }
            self.apply_target_defaults(platform, self.targets[index]);
        } else {
            self.restore_platform(platform);
            if self.editing == platform || self.draft.current_mode == platform {
                let other = if platform == Platform::WiiU {
                    Platform::Switch
                } else {
                    Platform::WiiU
                };
                self.editing = other;
                self.draft.current_mode = other;
            }
        }
        self.pending_path_sync = true;
        self.changed_platform(platform, cx);
    }

    fn set_editing(&mut self, platform: Platform, cx: &mut Context<Self>) {
        if self.enabled[platform_index(platform)] {
            self.editing = platform;
            cx.notify();
        }
    }

    fn set_startup_platform(&mut self, platform: Platform, cx: &mut Context<Self>) {
        if self.enabled[platform_index(platform)] {
            self.draft.current_mode = platform;
            self.dirty = true;
            cx.notify();
        }
    }

    fn set_target(&mut self, target: SetupTarget, cx: &mut Context<Self>) {
        if self.target() == target {
            return;
        }
        self.targets[platform_index(self.editing)] = target;
        self.apply_target_defaults(self.editing, target);
        self.changed(cx);
    }

    /// Applies the safe defaults for a deployment target.
    ///
    /// The output path and emulator command are preserved: the target picks
    /// the layout and method, not the user's folders.
    fn apply_target_defaults(&mut self, platform: Platform, target: SetupTarget) {
        let config = self.draft.platform_draft_mut(platform);
        match target {
            SetupTarget::Cemu => {
                config.deploy_config.method = DeployMethod::Copy;
                config.deploy_config.layout = DeployLayout::WithName;
                config.deploy_config.auto = true;
                config.deploy_config.cemu_rules = true;
            }
            SetupTarget::SdCafiine => {
                config.deploy_config.method = DeployMethod::Copy;
                config.deploy_config.layout = DeployLayout::WithoutName;
                config.deploy_config.auto = false;
                config.deploy_config.cemu_rules = false;
            }
            SetupTarget::Atmosphere => {
                config.deploy_config.method = DeployMethod::Copy;
                config.deploy_config.layout = DeployLayout::WithoutName;
                config.deploy_config.auto = false;
                config.deploy_config.cemu_rules = false;
            }
            SetupTarget::Emulator => {
                config.deploy_config.method = DeployMethod::Copy;
                config.deploy_config.layout = DeployLayout::WithName;
                config.deploy_config.auto = true;
                config.deploy_config.cemu_rules = false;
            }
            SetupTarget::Custom => {}
        }
    }

    fn set_dump_type(&mut self, kind: DumpType, cx: &mut Context<Self>) {
        let platform = self.editing;
        let config = self.draft.platform_draft_mut(platform);
        config.dump = match kind {
            DumpType::ZArchive => {
                DumpDraft::ZArchive {
                    content_dir: Default::default(),
                    update_dir:  Default::default(),
                    aoc_dir:     None,
                    host_path:   Default::default(),
                }
            }
            DumpType::Unpacked => {
                DumpDraft::Unpacked {
                    host_path:   Default::default(),
                    content_dir: None,
                    update_dir:  None,
                    aoc_dir:     None,
                }
            }
            DumpType::Packages => {
                DumpDraft::Packages {
                    base:    Default::default(),
                    updates: Default::default(),
                    dlc:     Default::default(),
                    keys:    Default::default(),
                }
            }
        };
        self.pending_path_sync = true;
        self.changed(cx);
    }

    fn set_language(&mut self, language: Language, cx: &mut Context<Self>) {
        self.draft.platform_draft_mut(self.editing).language = language;
        self.changed(cx);
    }

    fn pick_path(
        &mut self,
        target: PickerTarget,
        title: SharedString,
        folder: bool,
        cx: &mut Context<Self>,
    ) {
        let title = title.to_string();
        let multi = matches!(
            target,
            PickerTarget::DumpUpdates(_) | PickerTarget::DumpDlcs(_)
        );
        let package_base = matches!(target, PickerTarget::DumpContent(platform)
        if matches!(
            platform_draft_ref(&self.draft, platform).map(|c| &c.dump),
            Some(DumpDraft::Packages { .. })
        ));
        let task = cx.spawn(async move |weak, cx| {
            let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
            if matches!(target, PickerTarget::DumpWua(_)) {
                dialog = dialog.add_filter("WUA", &["wua"]);
            } else if multi {
                dialog = dialog.add_filter("NSP", &["nsp"]);
            } else if matches!(target, PickerTarget::DumpKeys(_)) {
                dialog = dialog.add_filter("Switch keys", &["keys"]);
            } else if package_base {
                dialog = dialog.add_filter("Switch package", &["nsp", "xci"]);
            }
            if multi {
                let Some(selected) = dialog.pick_files().await else {
                    return;
                };
                let value = selected
                    .into_iter()
                    .map(|file| file.path().display().to_string())
                    .collect::<Vec<_>>()
                    .join("; ");
                let Ok(()) = weak.update(cx, |this, cx| {
                    set_draft_path(&mut this.draft, target, value);
                    this.pending_path_sync = true;
                    this.changed(cx);
                }) else {
                    return;
                };
                return;
            }
            let selected = if folder {
                dialog.pick_folder().await
            } else {
                dialog.pick_file().await
            };
            let Some(selected) = selected else {
                return;
            };
            let path = selected.path().to_path_buf();
            let Ok(()) = weak.update(cx, |this, cx| {
                set_draft_path(&mut this.draft, target, path.to_string_lossy().into_owned());
                this.pending_path_sync = true;
                if matches!(target, PickerTarget::Storage) {
                    this.changed_storage(cx);
                } else {
                    this.changed(cx);
                }
            }) else {
                return;
            };
        });
        self._tasks.push(task);
    }

    /// Reads a Cemu installation into the draft without saving it.
    fn pick_cemu(&mut self, cx: &mut Context<Self>) {
        let title = self
            .localizer
            .read(cx)
            .get("Settings_SelectFolder_Cemu")
            .to_string();
        let task = cx.spawn(async move |weak, cx| {
            let Some(selected) = rfd::AsyncFileDialog::new()
                .set_title(title)
                .pick_folder()
                .await
            else {
                return;
            };
            let path = selected.path().to_path_buf();
            let Ok(()) = weak.update(cx, |this, cx| this.apply_cemu(path, cx)) else {
                return;
            };
        });
        self._tasks.push(task);
    }

    fn apply_cemu(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        match uk_app::cemu_settings_draft(&self.draft, &path) {
            Ok(draft) => {
                let startup = self.draft.current_mode;
                self.draft = draft;
                self.draft.current_mode = startup;
                self.editing = Platform::WiiU;
                self.enabled[platform_index(Platform::WiiU)] = true;
                self.targets[platform_index(Platform::WiiU)] = SetupTarget::Cemu;
                self.pending_path_sync = true;
                self.changed(cx);
            }
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn begin_check(&mut self, scope: CheckScope, cx: &mut Context<Self>) {
        self.checking = true;
        self.error = None;
        self.generation += 1;
        let generation = self.generation;
        self.active_check = Some(generation);
        let draft = self.draft.clone();
        let editing = self.editing;
        let platforms = self.enabled_platforms();
        let check = cx.background_executor().spawn(async move {
            match scope {
                CheckScope::Game | CheckScope::Deployment => {
                    CheckOutcome::Single(editing, uk_app::setup::inspect_platform(&draft, editing))
                }
                CheckScope::Finish | CheckScope::PostSave => {
                    CheckOutcome::Multiple(uk_app::setup::probe_platforms(&draft, &platforms))
                }
            }
        });
        let task = cx.spawn(async move |weak, cx| {
            let outcome = check.await;
            let _ = weak.update(cx, |this, cx| {
                this.finish_check(generation, scope, outcome, cx);
            });
        });
        self._tasks.push(task);
    }

    fn finish_check(
        &mut self,
        generation: u64,
        scope: CheckScope,
        outcome: CheckOutcome,
        cx: &mut Context<Self>,
    ) {
        if self.active_check != Some(generation) {
            return;
        }
        self.active_check = None;
        self.checking = false;
        let previous = self.editing;
        match outcome {
            CheckOutcome::Single(platform, report) => {
                self.reports[platform_index(platform)] = report;
            }
            CheckOutcome::Multiple(reports) => {
                for (platform, report) in reports {
                    self.reports[platform_index(platform)] = report;
                }
                if let Some((platform, _)) = self
                    .enabled_platforms()
                    .into_iter()
                    .map(|platform| {
                        let index = platform_index(platform);
                        (platform, &self.reports[index])
                    })
                    .find(|(_, report)| !report.is_ready())
                {
                    self.editing = platform;
                }
            }
        }
        match scope {
            CheckScope::Game => {
                if self.report().has_game_issues() {
                    cx.notify();
                    return;
                }
                self.game_ready[platform_index(previous)] = true;
                if let Some(next) = self.next_unverified(previous, false) {
                    self.editing = next;
                    self.go_to(Step::Game, cx);
                } else {
                    self.editing = self.enabled_platforms()[0];
                    self.go_to(Step::Deployment, cx);
                }
            }
            CheckScope::Deployment => {
                if self.report().has_deployment_issues() {
                    cx.notify();
                    return;
                }
                self.deployment_ready[platform_index(previous)] = true;
                if let Some(next) = self.next_unverified(previous, true) {
                    self.editing = next;
                    self.go_to(Step::Deployment, cx);
                } else {
                    self.editing = self.enabled_platforms()[0];
                    self.go_to(Step::Review, cx);
                }
            }
            CheckScope::Finish => {
                if self
                    .enabled_platforms()
                    .into_iter()
                    .any(|platform| !self.reports[platform_index(platform)].is_ready())
                {
                    cx.notify();
                    return;
                }
                self.save_or_finish(cx);
            }
            CheckScope::PostSave => {
                if self
                    .enabled_platforms()
                    .into_iter()
                    .all(|platform| self.reports[platform_index(platform)].is_ready())
                {
                    self.step = Step::Success;
                    self.dirty = false;
                } else {
                    self.error = Some(
                        self.localizer
                            .read(cx)
                            .get("Setup_Save_Verify_Failed")
                            .to_string(),
                    );
                }
                cx.notify();
            }
        }
    }

    /// Saves a changed draft, or finishes immediately when it is unchanged.
    fn save_or_finish(&mut self, cx: &mut Context<Self>) {
        let saved = self.session.core().settings().clone();
        if !self.draft.differs_from(&saved) {
            self.step = Step::Success;
            self.dirty = false;
            cx.notify();
            return;
        }
        match dispatch_command(
            &self.view,
            &self.session,
            Command::SaveSettings(self.draft.clone()),
            cx,
        ) {
            Ok(Some(job)) => {
                self.save_job = Some(job);
                self.checking = true;
                cx.notify();
            }
            Ok(None) => {
                self.checking = false;
                self.error = Some(self.localizer.read(cx).get("Setup_Save_Busy").to_string());
                cx.notify();
            }
            Err(error) => {
                self.checking = false;
                self.error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn dismiss(&self, cx: &mut Context<Self>) {
        (self.on_dismissed)(cx);
    }

    fn complete(&self, cx: &mut Context<Self>) {
        (self.on_completed)(cx);
    }

    fn render_stepper(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let underline = design::tab_underline(cx);
        let localizer = self.localizer.clone();
        let current = self.step.index();
        div()
            .id("setup-stepper")
            .test_support()
            .w_full()
            .flex()
            .flex_wrap()
            .gap_1()
            .children(Step::ORDER.into_iter().enumerate().map(|(index, step)| {
                let selected = step == self.step;
                let enabled = index <= current && step != self.step;
                Button::new(("setup-step", index))
                    .label(localizer.read(cx).get(step.key()))
                    .compact()
                    .ghost()
                    .selected(selected)
                    .disabled(self.checking || (!enabled && !selected))
                    .on_click(cx.listener(move |this, _, _, cx| this.go_to(step, cx)))
            }))
            .child(underline)
    }

    fn render_welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::global(cx);
        let localizer = self.localizer.clone();
        design::section(theme, localizer.read(cx).get("Setup_Welcome_Title"))
            .id("setup-page-welcome")
            .test_support()
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(localizer.read(cx).get("Setup_Welcome_Body")),
            )
            .child(
                div()
                    .id("setup-interface-language")
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(localizer.read(cx).get("Setup_Interface_Language")),
                    )
                    .child(self.language.clone()),
            )
            .into_any_element()
    }

    fn render_platform(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::global(cx).clone();
        let accent = theme::accent(cx);
        let localizer = self.localizer.clone();
        let targets = match self.editing {
            Platform::WiiU => {
                [
                    SetupTarget::Cemu,
                    SetupTarget::SdCafiine,
                    SetupTarget::Custom,
                ]
            }
            Platform::Switch => {
                [
                    SetupTarget::Atmosphere,
                    SetupTarget::Emulator,
                    SetupTarget::Custom,
                ]
            }
        };
        design::section(&theme, localizer.read(cx).get("Setup_Platform_Title"))
            .id("setup-page-platform")
            .test_support()
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(localizer.read(cx).get("Setup_Platform_Desc")),
            )
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .text_size(px(13.))
                    .child(localizer.read(cx).get("Setup_Platform_Dual_Desc")),
            )
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(localizer.read(cx).get("Setup_Platform_Selection")),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap_4()
                    .child(
                        Checkbox::new("setup-platform-wiiu")
                            .label(localizer.read(cx).get("Setup_Platform_WiiU"))
                            .checked(self.enabled[platform_index(Platform::WiiU)])
                            .disabled(
                                self.checking
                                    || (self.enabled_count() == 1
                                        && self.enabled[platform_index(Platform::WiiU)]),
                            )
                            .on_change(cx.listener(|this, checked, _, cx| {
                                this.set_platform_enabled(Platform::WiiU, *checked, cx);
                            })),
                    )
                    .child(
                        Checkbox::new("setup-platform-switch")
                            .label(localizer.read(cx).get("Setup_Platform_Switch"))
                            .checked(self.enabled[platform_index(Platform::Switch)])
                            .disabled(
                                self.checking
                                    || (self.enabled_count() == 1
                                        && self.enabled[platform_index(Platform::Switch)]),
                            )
                            .on_change(cx.listener(|this, checked, _, cx| {
                                this.set_platform_enabled(Platform::Switch, *checked, cx);
                            })),
                    ),
            )
            .child(self.render_platform_tabs(cx))
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .mt_2()
                    .child(localizer.read(cx).get("Setup_Target_Title")),
            )
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(localizer.read(cx).get("Setup_Target_Desc")),
            )
            .children(targets.into_iter().map(|target| {
                let label = localizer.read(cx).get(target.key());
                let description = localizer.read(cx).get(target.description());
                div()
                    .id(format!("setup-target-{}", target_name(target)))
                    .test_support()
                    .w_full()
                    .p_3()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(if self.target() == target {
                        accent
                    } else {
                        theme.border
                    })
                    .bg(if self.target() == target {
                        accent.alpha(0.10)
                    } else {
                        theme.muted
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_target(target, cx);
                    }))
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .text_size(px(13.))
                            .child(description),
                    )
            }))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_path(
        &self,
        target: PickerTarget,
        input_id: &'static str,
        picker_id: &'static str,
        label: SharedString,
        description: Option<SharedString>,
        folder: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::global(cx);
        let localizer = self.localizer.clone();
        let Some(input) = self.path_inputs.get(&target).cloned() else {
            return div().into_any_element();
        };
        let browse = localizer.read(cx).get("Settings_Browse");
        let input = Input::new(&input)
            .id(input_id)
            .w_full()
            .aria_label(label.clone())
            .disabled(self.checking);
        let picker_label = label.clone();
        let picker = Button::new(picker_id)
            .label(browse)
            .disabled(self.checking)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.pick_path(target, picker_label.clone(), folder, cx);
            }));
        design::setting_row(
            theme,
            label,
            description,
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(input)
                .child(picker),
        )
        .into_any_element()
    }

    fn render_platform_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.enabled_count() < 2 {
            return div().into_any_element();
        }
        let localizer = self.localizer.clone();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(localizer.read(cx).get("Setup_Editing_Platform")),
            )
            .child(
                div()
                    .id("setup-platform-tabs")
                    .test_support()
                    .w_full()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("setup-platform-tab-wiiu")
                            .label(localizer.read(cx).get("Setup_Platform_WiiU"))
                            .compact()
                            .selected(self.editing == Platform::WiiU)
                            .disabled(self.checking)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_editing(Platform::WiiU, cx);
                            })),
                    )
                    .child(
                        Button::new("setup-platform-tab-switch")
                            .label(localizer.read(cx).get("Setup_Platform_Switch"))
                            .compact()
                            .selected(self.editing == Platform::Switch)
                            .disabled(self.checking)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_editing(Platform::Switch, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_game(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::global(cx).clone();
        let localizer = self.localizer.clone();
        let platform = self.editing;
        let config = platform_draft_ref(&self.draft, platform)
            .cloned()
            .unwrap_or_default();
        let mut card = design::section(&theme, localizer.read(cx).get("Setup_Game_Title"))
            .id("setup-page-game")
            .test_support();
        card = card.child(self.render_platform_tabs(cx)).child(
            div()
                .text_color(theme.muted_foreground)
                .child(localizer.read(cx).get("Setup_Game_Desc")),
        );
        if self.target() == SetupTarget::Cemu {
            card = card.child(
                div()
                    .id("setup-import-cemu")
                    .w_full()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("setup-import-cemu-button")
                            .label(localizer.read(cx).get("Setup_Cemu_Fill"))
                            .disabled(self.checking)
                            .on_click(cx.listener(|this, _, _, cx| this.pick_cemu(cx))),
                    )
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .text_size(px(13.))
                            .child(localizer.read(cx).get("Setup_Cemu_Fill_Desc")),
                    ),
            );
        }
        card = card.child(
            div()
                .id("setup-dump-type")
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(localizer.read(cx).get("Settings_Platform_Dump_Type")),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("setup-dump-unpacked")
                                .label(
                                    localizer
                                        .read(cx)
                                        .get("Settings_Platform_Dump_Type_Unpacked"),
                                )
                                .selected(matches!(config.dump, DumpDraft::Unpacked { .. }))
                                .disabled(self.checking)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_dump_type(DumpType::Unpacked, cx);
                                })),
                        )
                        .when(platform == Platform::WiiU, |this| {
                            this.child(
                                Button::new("setup-dump-wua")
                                    .label(
                                        localizer.read(cx).get("Settings_Platform_Dump_Type_WUA"),
                                    )
                                    .selected(matches!(config.dump, DumpDraft::ZArchive { .. }))
                                    .disabled(self.checking)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_dump_type(DumpType::ZArchive, cx);
                                    })),
                            )
                        })
                        .when(platform == Platform::Switch, |this| {
                            this.child(
                                Button::new("setup-dump-packages")
                                    .label(
                                        localizer
                                            .read(cx)
                                            .get("Settings_Platform_Dump_Type_Packages"),
                                    )
                                    .selected(matches!(config.dump, DumpDraft::Packages { .. }))
                                    .disabled(self.checking)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_dump_type(DumpType::Packages, cx);
                                    })),
                            )
                        }),
                ),
        );
        match &config.dump {
            DumpDraft::Unpacked { .. } => {
                card = card
                    .child(self.render_path(
                        PickerTarget::DumpContent(platform),
                        "setup-dump-base-input",
                        "setup-dump-base-picker",
                        localizer.read(cx).get(match platform {
                            Platform::WiiU => "Settings_Platform_Dump_WiiU_Base",
                            Platform::Switch => "Settings_Platform_Dump_NX_Base",
                        }),
                        Some(localizer.read(cx).get(match platform {
                            Platform::WiiU => "Settings_Platform_Dump_WiiU_Base_Desc",
                            Platform::Switch => "Settings_Platform_Dump_NX_Base_Desc",
                        })),
                        true,
                        cx,
                    ))
                    .when(platform == Platform::WiiU, |this| {
                        this.child(self.render_path(
                            PickerTarget::DumpUpdate(platform),
                            "setup-dump-update-input",
                            "setup-dump-update-picker",
                            localizer.read(cx).get("Settings_Platform_Dump_Update"),
                            Some(localizer.read(cx).get("Settings_Platform_Dump_Update_Desc")),
                            true,
                            cx,
                        ))
                    })
                    .child(self.render_path(
                        PickerTarget::DumpDlc(platform),
                        "setup-dump-dlc-input",
                        "setup-dump-dlc-picker",
                        localizer.read(cx).get("Settings_Platform_Dump_DLC"),
                        Some(localizer.read(cx).get(match platform {
                            Platform::WiiU => "Settings_Platform_Dump_DLC_WiiU_Desc",
                            Platform::Switch => "Settings_Platform_Dump_DLC_NX_Desc",
                        })),
                        true,
                        cx,
                    ));
            }
            DumpDraft::ZArchive { .. } => {
                card = card.child(self.render_path(
                    PickerTarget::DumpWua(platform),
                    "setup-dump-wua-input",
                    "setup-dump-wua-picker",
                    localizer.read(cx).get("Settings_Platform_Dump_WUA"),
                    Some(localizer.read(cx).get("Settings_Platform_Dump_WUA_Desc")),
                    false,
                    cx,
                ));
            }
            DumpDraft::Packages { .. } => {
                card = card
                    .child(
                        self.render_path(
                            PickerTarget::DumpContent(platform),
                            "setup-dump-package-base-input",
                            "setup-dump-package-base-picker",
                            localizer
                                .read(cx)
                                .get("Settings_Platform_Dump_Packages_Base"),
                            Some(
                                localizer
                                    .read(cx)
                                    .get("Settings_Platform_Dump_Packages_Base_Desc"),
                            ),
                            false,
                            cx,
                        ),
                    )
                    .child(
                        self.render_path(
                            PickerTarget::DumpUpdates(platform),
                            "setup-dump-package-updates-input",
                            "setup-dump-package-updates-picker",
                            localizer
                                .read(cx)
                                .get("Settings_Platform_Dump_Packages_Update"),
                            Some(
                                localizer
                                    .read(cx)
                                    .get("Settings_Platform_Dump_Packages_Update_Desc"),
                            ),
                            false,
                            cx,
                        ),
                    )
                    .child(
                        self.render_path(
                            PickerTarget::DumpDlcs(platform),
                            "setup-dump-package-dlc-input",
                            "setup-dump-package-dlc-picker",
                            localizer
                                .read(cx)
                                .get("Settings_Platform_Dump_Packages_DLC"),
                            Some(
                                localizer
                                    .read(cx)
                                    .get("Settings_Platform_Dump_Packages_DLC_Desc"),
                            ),
                            false,
                            cx,
                        ),
                    )
                    .child(self.render_path(
                        PickerTarget::DumpKeys(platform),
                        "setup-dump-package-keys-input",
                        "setup-dump-package-keys-picker",
                        localizer.read(cx).get("Settings_Platform_Dump_Keys"),
                        Some(localizer.read(cx).get("Settings_Platform_Dump_Keys_Desc")),
                        false,
                        cx,
                    ));
            }
        }
        card = card.child(
            div()
                .id("setup-game-language")
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(localizer.read(cx).get("Settings_Platform_Language")),
                )
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .text_size(px(13.))
                        .child(localizer.read(cx).get("Settings_Platform_Language_Desc")),
                )
                .child(div().flex().flex_wrap().gap_1().children(
                    Language::iter().enumerate().map(|(index, language)| {
                        Button::new(("setup-game-language-option", index))
                            .label(language.to_str())
                            .compact()
                            .selected(config.language == *language)
                            .disabled(self.checking)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_language(*language, cx);
                            }))
                    }),
                )),
        );
        card.child(self.render_issues(false, cx)).into_any_element()
    }

    fn render_deployment(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::global(cx).clone();
        let localizer = self.localizer.clone();
        let platform = self.editing;
        let config = platform_draft_ref(&self.draft, platform)
            .cloned()
            .unwrap_or_default();
        let card = design::section(&theme, localizer.read(cx).get("Setup_Deploy_Title"))
            .id("setup-page-deployment")
            .test_support()
            .child(self.render_platform_tabs(cx))
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(localizer.read(cx).get("Setup_Deploy_Desc")),
            )
            .child(
                self.render_path(
                    PickerTarget::DeployOutput(platform),
                    "setup-deploy-output-input",
                    "setup-deploy-output-picker",
                    localizer.read(cx).get("Settings_Platform_Deploy_Output"),
                    Some(
                        localizer
                            .read(cx)
                            .get("Settings_Platform_Deploy_Output_Desc"),
                    ),
                    true,
                    cx,
                ),
            )
            .child(
                div()
                    .id("setup-deploy-method")
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(localizer.read(cx).get("Settings_Platform_Deploy_Method")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                Button::new("setup-deploy-method-copy")
                                    .label(
                                        localizer
                                            .read(cx)
                                            .get("Settings_Platform_Deploy_Method_Copy"),
                                    )
                                    .selected(config.deploy_config.method == DeployMethod::Copy)
                                    .disabled(self.checking)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let config = this.draft.platform_draft_mut(this.editing);
                                        config.deploy_config.method = DeployMethod::Copy;
                                        this.changed(cx);
                                    })),
                            )
                            .child(
                                Button::new("setup-deploy-method-hardlink")
                                    .label(
                                        localizer
                                            .read(cx)
                                            .get("Settings_Platform_Deploy_Method_HardLink"),
                                    )
                                    .selected(config.deploy_config.method == DeployMethod::HardLink)
                                    .disabled(self.checking)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let config = this.draft.platform_draft_mut(this.editing);
                                        config.deploy_config.method = DeployMethod::HardLink;
                                        this.changed(cx);
                                    })),
                            )
                            .child(
                                Button::new("setup-deploy-method-symlink")
                                    .label(
                                        localizer
                                            .read(cx)
                                            .get("Settings_Platform_Deploy_Method_Symlink"),
                                    )
                                    .selected(config.deploy_config.method == DeployMethod::Symlink)
                                    .disabled(self.checking)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let config = this.draft.platform_draft_mut(this.editing);
                                        config.deploy_config.method = DeployMethod::Symlink;
                                        this.changed(cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("setup-deploy-layout")
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(localizer.read(cx).get("Settings_Platform_Deploy_Layout")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .child(
                                Button::new("setup-deploy-layout-without")
                                    .label(localizer.read(cx).get(match platform {
                                        Platform::WiiU => {
                                            "Settings_Platform_Deploy_Layout_WiiU_WithoutName"
                                        }
                                        Platform::Switch => {
                                            "Settings_Platform_Deploy_Layout_NX_WithoutName"
                                        }
                                    }))
                                    .selected(
                                        config.deploy_config.layout == DeployLayout::WithoutName,
                                    )
                                    .disabled(self.checking)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let config = this.draft.platform_draft_mut(this.editing);
                                        config.deploy_config.layout = DeployLayout::WithoutName;
                                        this.changed(cx);
                                    })),
                            )
                            .child(
                                Button::new("setup-deploy-layout-with")
                                    .label(localizer.read(cx).get(match platform {
                                        Platform::WiiU => {
                                            "Settings_Platform_Deploy_Layout_WiiU_WithName"
                                        }
                                        Platform::Switch => {
                                            "Settings_Platform_Deploy_Layout_NX_WithName"
                                        }
                                    }))
                                    .selected(config.deploy_config.layout == DeployLayout::WithName)
                                    .disabled(self.checking)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let config = this.draft.platform_draft_mut(this.editing);
                                        config.deploy_config.layout = DeployLayout::WithName;
                                        this.changed(cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div().id("setup-deploy-auto").w_full().child(
                    Checkbox::new("setup-deploy-auto-toggle")
                        .label(localizer.read(cx).get("Settings_Platform_Deploy_Auto"))
                        .checked(config.deploy_config.auto)
                        .disabled(self.checking)
                        .on_change(cx.listener(|this, checked, _, cx| {
                            let config = this.draft.platform_draft_mut(this.editing);
                            config.deploy_config.auto = *checked;
                            this.changed(cx);
                        })),
                ),
            )
            .when(platform == Platform::WiiU, |this| {
                this.child(
                    div().id("setup-deploy-rules").w_full().child(
                        Checkbox::new("setup-deploy-rules-toggle")
                            .label(localizer.read(cx).get("Settings_Platform_Deploy_Rules"))
                            .checked(config.deploy_config.cemu_rules)
                            .disabled(self.checking)
                            .on_change(cx.listener(|this, checked, _, cx| {
                                let config = this.draft.platform_draft_mut(this.editing);
                                config.deploy_config.cemu_rules = *checked;
                                this.changed(cx);
                            })),
                    ),
                )
            })
            .child(self.render_path(
                PickerTarget::Storage,
                "setup-storage-input",
                "setup-storage-picker",
                localizer.read(cx).get("Settings_Storage"),
                Some(localizer.read(cx).get("Settings_Storage_Desc")),
                true,
                cx,
            ));
        card.child(self.render_issues(true, cx)).into_any_element()
    }

    fn render_review(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::global(cx).clone();
        let localizer = self.localizer.clone();
        let platform = self.editing;
        let config = platform_draft_ref(&self.draft, platform)
            .cloned()
            .unwrap_or_default();
        let saved = self.session.core().settings().clone();
        let (content_output, dlc_output) = config
            .deploy_config
            .final_output_paths(dump_endian(platform));
        let has_dlc = match &config.dump {
            DumpDraft::Unpacked { aoc_dir, .. } => {
                aoc_dir
                    .as_ref()
                    .is_some_and(|path| !path.as_os_str().is_empty())
            }
            DumpDraft::ZArchive { aoc_dir, .. } => aoc_dir.is_some(),
            DumpDraft::Packages { dlc, .. } => !dlc.is_empty(),
        };
        let card = design::section(&theme, localizer.read(cx).get("Setup_Review_Title"))
            .id("setup-page-review")
            .test_support()
            .child(self.render_platform_tabs(cx))
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(localizer.read(cx).get("Setup_Review_Desc")),
            )
            .child(self.summary_row(
                "setup-review-platform",
                localizer.read(cx).get("Setup_Field_Platform"),
                localizer.read(cx).get(match platform {
                    Platform::WiiU => "Setup_Platform_WiiU",
                    Platform::Switch => "Setup_Platform_Switch",
                }),
                cx,
            ))
            .child(self.summary_row(
                "setup-review-target",
                localizer.read(cx).get("Setup_Target_Title"),
                localizer.read(cx).get(self.target().key()),
                cx,
            ))
            .child(self.summary_row(
                "setup-review-output",
                localizer.read(cx).get("Settings_Platform_Deploy_Output"),
                config.deploy_config.output.display().to_string(),
                cx,
            ))
            .child(self.summary_row(
                "setup-review-content",
                localizer.read(cx).get("Setup_Review_Content"),
                content_output.display().to_string(),
                cx,
            ))
            .when(has_dlc, |this| {
                this.child(self.summary_row(
                    "setup-review-dlc",
                    localizer.read(cx).get("Setup_Review_Dlc"),
                    dlc_output.display().to_string(),
                    cx,
                ))
            })
            .child(self.summary_row(
                "setup-review-method",
                localizer.read(cx).get("Settings_Platform_Deploy_Method"),
                localizer.read(cx).get(config.deploy_config.method.name()),
                cx,
            ))
            .child(self.summary_row(
                "setup-review-language",
                localizer.read(cx).get("Settings_Platform_Language"),
                config.language.to_str(),
                cx,
            ))
            .when(self.enabled_count() > 1, |this| {
                this.child(
                    div()
                        .id("setup-startup-mode")
                        .test_support()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .py_2()
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(localizer.read(cx).get("Setup_Startup_Mode")),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    Button::new("setup-startup-wiiu")
                                        .label(localizer.read(cx).get("Setup_Platform_WiiU"))
                                        .selected(self.draft.current_mode == Platform::WiiU)
                                        .disabled(self.checking)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_startup_platform(Platform::WiiU, cx);
                                        })),
                                )
                                .child(
                                    Button::new("setup-startup-switch")
                                        .label(localizer.read(cx).get("Setup_Platform_Switch"))
                                        .selected(self.draft.current_mode == Platform::Switch)
                                        .disabled(self.checking)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.set_startup_platform(Platform::Switch, cx);
                                        })),
                                ),
                        ),
                )
            })
            .when(self.draft.wipe_needed(&saved), |this| {
                this.child(
                    div()
                        .id("setup-wipe-warning")
                        .test_support()
                        .text_color(theme.warning)
                        .child(localizer.read(cx).get("Setup_Wipe_Warning")),
                )
            })
            .when(self.draft.storage_dir != saved.storage_dir, |this| {
                this.child(
                    div()
                        .id("setup-storage-warning")
                        .test_support()
                        .text_color(theme.warning)
                        .child(localizer.read(cx).get("Setup_Storage_Warning")),
                )
            });
        card.child(self.render_issues(false, cx)).into_any_element()
    }

    fn summary_row(
        &self,
        id: &'static str,
        label: SharedString,
        value: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::global(cx);
        div()
            .id(id)
            .test_support()
            .w_full()
            .flex()
            .gap_3()
            .py_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .w(px(180.))
                    .flex_shrink_0()
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(value.into()),
            )
            .into_any_element()
    }

    fn render_success(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::global(cx);
        let localizer = self.localizer.clone();
        design::section(theme, localizer.read(cx).get("Setup_Success_Title"))
            .id("setup-page-success")
            .test_support()
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(localizer.read(cx).get("Setup_Success_Body")),
            )
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(localizer.read(cx).get("Setup_Next_Steps")),
            )
            .child(
                div()
                    .text_color(theme.muted_foreground)
                    .child(localizer.read(cx).get("Setup_Next_Steps_Body")),
            )
            .child(
                Button::new("setup-start-using")
                    .label(localizer.read(cx).get("Setup_Start_Using"))
                    .primary()
                    .on_click(cx.listener(|this, _, _, cx| this.complete(cx))),
            )
            .into_any_element()
    }

    fn render_issues(&self, deployment: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx).clone();
        let localizer = self.localizer.clone();
        let issues = self
            .report()
            .issues
            .iter()
            .filter(|issue| {
                if deployment {
                    matches!(
                        issue.field,
                        SetupField::Storage | SetupField::DeployOutput | SetupField::DeployMethod
                    )
                } else {
                    matches!(
                        issue.field,
                        SetupField::Platform
                            | SetupField::Base
                            | SetupField::Update
                            | SetupField::Dlc
                            | SetupField::Wua
                            | SetupField::Language
                    )
                }
            })
            .collect::<Vec<_>>();
        div()
            .id(if deployment {
                "setup-deployment-issues"
            } else {
                "setup-game-issues"
            })
            .test_support()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .when(!issues.is_empty(), |this| {
                this.child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(theme.danger)
                        .child(localizer.read(cx).get("Setup_Issues_Title")),
                )
            })
            .children(issues.into_iter().map(|issue| {
                let field = issue_field_name(issue.field);
                let text = issue_text(issue, field);
                div()
                    .id(format!("setup-issue-{}", issue.field_id()))
                    .test_support()
                    .w_full()
                    .p_3()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.danger.alpha(0.5))
                    .bg(theme.danger.alpha(0.08))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_color(theme.foreground).child(text))
                    .when_some(issue.path.as_ref(), |this, path| {
                        this.child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme.muted_foreground)
                                .child(path.display().to_string()),
                        )
                    })
                    .when(
                        matches!(
                            issue.kind,
                            SetupIssueKind::HardLinkUnsupported
                                | SetupIssueKind::SymlinkUnsupported
                        ),
                        |this| {
                            this.child(
                                Button::new("setup-use-copy")
                                    .label(localizer.read(cx).get("Setup_Use_Copy"))
                                    .compact()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let config = this.draft.platform_draft_mut(this.editing);
                                        config.deploy_config.method = DeployMethod::Copy;
                                        this.changed(cx);
                                    })),
                            )
                        },
                    )
            }))
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::global(cx);
        let localizer = self.localizer.clone();
        let back_label = localizer.read(cx).get("Setup_Back");
        let later_label = localizer.read(cx).get(if self.required {
            "Setup_Setup_Later"
        } else {
            "Generic_Cancel"
        });
        let continue_label = localizer.read(cx).get(match self.step {
            Step::Review => "Setup_Finish",
            _ => "Setup_Continue",
        });
        div()
            .id("setup-footer")
            .test_support()
            .w_full()
            .flex()
            .items_center()
            .gap_2()
            .px_6()
            .py_3()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .when(
                self.step != Step::Welcome && self.step != Step::Success,
                |this| {
                    this.child(
                        Button::new("setup-back")
                            .label(back_label)
                            .disabled(self.checking)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let step = this.step.previous();
                                this.go_to(step, cx);
                            })),
                    )
                },
            )
            .child(div().flex_1())
            .when(self.step != Step::Success, |this| {
                this.child(
                    Button::new("setup-later")
                        .label(later_label)
                        .ghost()
                        .disabled(self.checking)
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))),
                )
            })
            .when(self.step != Step::Success, |this| {
                this.child(
                    Button::new(if self.step == Step::Review {
                        "setup-finish"
                    } else {
                        "setup-continue"
                    })
                    .label(continue_label)
                    .primary()
                    .disabled(self.checking)
                    .on_click(cx.listener(|this, _, _, cx| this.continue_flow(cx))),
                )
            })
    }

    fn continue_flow(&mut self, cx: &mut Context<Self>) {
        match self.step {
            Step::Welcome => self.go_to(Step::Platform, cx),
            Step::Platform => {
                for platform in self.enabled_platforms() {
                    self.editing = platform;
                    self.draft.platform_draft_mut(platform);
                    let target = self.target();
                    self.apply_target_defaults(platform, target);
                }
                self.editing = self.enabled_platforms()[0];
                self.go_to(Step::Game, cx);
            }
            Step::Game => self.begin_check(CheckScope::Game, cx),
            Step::Deployment => self.begin_check(CheckScope::Deployment, cx),
            Step::Review => self.begin_check(CheckScope::Finish, cx),
            Step::Success => {}
        }
    }
}

impl Render for SetupWizard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_path_inputs(window, cx);
        let theme = Theme::global(cx).clone();
        let localizer = self.localizer.clone();
        let page: AnyElement = match self.step {
            Step::Welcome => self.render_welcome(cx),
            Step::Platform => self.render_platform(cx),
            Step::Game => self.render_game(cx),
            Step::Deployment => self.render_deployment(cx),
            Step::Review => self.render_review(cx),
            Step::Success => self.render_success(cx),
        };
        let error = self.error.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .font(crate::theme::ui_font())
            .text_color(theme.foreground)
            .child(
                div()
                    .w_full()
                    .px_6()
                    .pt_5()
                    .pb_3()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .id("setup-title")
                            .test_support()
                            .text_size(px(24.))
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .child(localizer.read(cx).get("Setup_Title")),
                    )
                    .child(self.render_stepper(cx)),
            )
            .child(
                div().flex_1().min_h_0().child(design::scroll_area(
                    "setup-scroll",
                    div()
                        .w_full()
                        .max_w(px(920.))
                        .mx_auto()
                        .px_6()
                        .py_5()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child(page),
                    window,
                    cx,
                )),
            )
            .when_some(error, |this, error| {
                this.child(
                    div()
                        .id("setup-error")
                        .test_support()
                        .w_full()
                        .px_6()
                        .py_2()
                        .text_color(theme.danger)
                        .child(error),
                )
            })
            .child(self.render_footer(cx))
    }
}

/// Asks for confirmation before closing a dirty setup flow.
pub fn confirm_quit(window: &mut Window, cx: &mut gpui_kit::App) {
    if window.has_active_dialog(cx) {
        return;
    }
    window.open_dialog(cx, |dialog, _window, cx| {
        let theme = Theme::global(cx).clone();
        dialog
            .title("Setup_Quit_Title".localize().to_string())
            .bg(design::modal_bg(&theme))
            .child(
                div()
                    .id("setup-quit-content")
                    .test_support()
                    .p_2()
                    .child("Setup_Quit_Body".localize().to_string()),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("setup-quit-cancel")
                            .label("Generic_Cancel".localize().as_ref())
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        Button::new("setup-quit-confirm")
                            .label("Setup_Quit_Confirm".localize().as_ref())
                            .primary()
                            .on_click(|_, _, cx| cx.quit()),
                    ),
            )
    });
}

fn platform_index(platform: Platform) -> usize {
    match platform {
        Platform::WiiU => 0,
        Platform::Switch => 1,
    }
}

fn target_name(target: SetupTarget) -> &'static str {
    match target {
        SetupTarget::Cemu => "cemu",
        SetupTarget::SdCafiine => "sdcafiine",
        SetupTarget::Atmosphere => "atmosphere",
        SetupTarget::Emulator => "emulator",
        SetupTarget::Custom => "custom",
    }
}

fn issue_field_name(field: SetupField) -> &'static str {
    match field {
        SetupField::Platform => "Setup_Field_Platform",
        SetupField::Base => "Setup_Field_Base",
        SetupField::Update => "Setup_Field_Update",
        SetupField::Dlc => "Setup_Field_Dlc",
        SetupField::Wua => "Setup_Field_Wua",
        SetupField::Keys => "Setup_Field_Keys",
        SetupField::Language => "Setup_Field_Language",
        SetupField::Storage => "Setup_Field_Storage",
        SetupField::DeployOutput => "Setup_Field_DeployOutput",
        SetupField::DeployMethod => "Setup_Field_DeployMethod",
    }
}

trait SetupIssueId {
    fn field_id(&self) -> &'static str;
}

impl SetupIssueId for SetupIssue {
    fn field_id(&self) -> &'static str {
        match self.field {
            SetupField::Platform => "platform",
            SetupField::Base => "base",
            SetupField::Update => "update",
            SetupField::Dlc => "dlc",
            SetupField::Wua => "wua",
            SetupField::Keys => "keys",
            SetupField::Language => "language",
            SetupField::Storage => "storage",
            SetupField::DeployOutput => "output",
            SetupField::DeployMethod => "method",
        }
    }
}

fn issue_text(issue: &SetupIssue, field: &'static str) -> String {
    let key = match issue.kind {
        SetupIssueKind::Required => "Setup_Issue_Required",
        SetupIssueKind::NotFound => "Setup_Issue_NotFound",
        SetupIssueKind::Invalid => "Setup_Issue_Invalid",
        SetupIssueKind::Unsupported => "Setup_Issue_Unsupported",
        SetupIssueKind::LanguageUnavailable => "Setup_Issue_LanguageUnavailable",
        SetupIssueKind::NotWritable => "Setup_Issue_NotWritable",
        SetupIssueKind::PathOverlap => "Setup_Issue_PathOverlap",
        SetupIssueKind::HardLinkUnsupported => "Setup_Issue_HardLinkUnsupported",
        SetupIssueKind::SymlinkUnsupported => "Setup_Issue_SymlinkUnsupported",
    };
    let template = key.localize().to_string();
    let field = field.localize().to_string();
    let mut text = format_message(template, &[("field", field)]);
    if let Some(detail) = &issue.detail {
        text.push_str(&format!(" ({detail})"));
    }
    text
}
