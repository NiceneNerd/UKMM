//! Package options and dependency editors.
//!
//! These editors are frontend-only: they keep an independent draft of the
//! package metadata's option groups and dependency list. The parent integrates
//! the result through [`PackageEditorResult`] or the [`PackageEditor::set_on_apply`]
//! callback; the shared [`crate::package::PackageUi`] is never mutated directly.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui_kit::{
    App, Context, Entity, EventEmitter, IntoElement, Render, Role, Subscription, TestSupportExt,
    Window,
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
use rustc_hash::{FxHashMap, FxHashSet};
use uk_app::{
    ModEntry,
    model::{
        ExclusiveOptionGroup, Meta, ModOption, ModOptionGroup, MultipleOptionGroup, OptionGroup,
    },
};

use crate::localization::{Localizer, format_message};

/// The outcome of an editing session.
#[derive(Debug, Clone)]
pub struct PackageEditorResult {
    /// The edited option groups.
    pub options: Vec<OptionGroup>,
    /// The edited dependencies as `(mod id, name, version)`.
    pub dependencies: Vec<(usize, String, String)>,
    /// Alias for [`Self::dependencies`].
    pub masters: Vec<(usize, String, String)>,
    /// The edited dependency mod ids.
    pub dependency_ids: Vec<usize>,
    /// A full metadata draft carrying the edited option groups and dependencies.
    pub meta: Meta,
}

/// Events emitted by a package editor.
#[derive(Debug, Clone)]
pub enum PackageEditorEvent {
    /// The user confirmed the draft.
    Applied(Box<PackageEditorResult>),
    /// The user cancelled the draft.
    Cancelled,
}

/// A package option definition that cannot be applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageValidationError {
    /// A required group contains no options.
    RequiredGroupEmpty {
        /// The group's name.
        group: String,
    },
    /// An option has no folder assignment.
    MissingFolder {
        /// The group's name.
        group:  String,
        /// The option's display name.
        option: String,
    },
    /// An option folder escapes the package's options directory.
    UnsafeFolder {
        /// The group's name.
        group: String,
        /// The invalid relative path.
        path:  PathBuf,
    },
    /// An option folder does not exist in the package source.
    MissingFolderPath {
        /// The group's name.
        group: String,
        /// The missing relative path.
        path:  PathBuf,
    },
    /// More than one option claims the same folder.
    DuplicateFolder {
        /// The duplicated relative path.
        path: PathBuf,
    },
    /// A default option is not a member of its group.
    InvalidDefault {
        /// The group's name.
        group: String,
        /// The invalid default path.
        path:  PathBuf,
    },
    /// An option requires a folder that no option defines.
    UnknownRequirement {
        /// The requiring option's folder.
        option:   PathBuf,
        /// The unknown required folder.
        required: PathBuf,
    },
}

impl PackageValidationError {
    /// Formats this error for display in the package editor.
    pub fn message(&self, localizer: &Localizer) -> String {
        match self {
            Self::RequiredGroupEmpty { group } => {
                format_message(localizer.get("Package_Validation_RequiredGroupEmpty"), &[(
                    "group",
                    group.clone(),
                )])
            }
            Self::MissingFolder { group, option } => {
                format_message(localizer.get("Package_Validation_MissingFolder"), &[
                    ("group", group.clone()),
                    ("option", option.clone()),
                ])
            }
            Self::UnsafeFolder { group, path } => {
                format_message(localizer.get("Package_Validation_UnsafeFolder"), &[
                    ("group", group.clone()),
                    ("path", path.display().to_string()),
                ])
            }
            Self::MissingFolderPath { group, path } => {
                format_message(localizer.get("Package_Validation_MissingFolderPath"), &[
                    ("group", group.clone()),
                    ("path", path.display().to_string()),
                ])
            }
            Self::DuplicateFolder { path } => {
                format_message(localizer.get("Package_Validation_DuplicateFolder"), &[(
                    "path",
                    path.display().to_string(),
                )])
            }
            Self::InvalidDefault { group, path } => {
                format_message(localizer.get("Package_Validation_InvalidDefault"), &[
                    ("group", group.clone()),
                    ("path", path.display().to_string()),
                ])
            }
            Self::UnknownRequirement { option, required } => {
                format_message(localizer.get("Package_Validation_UnknownRequirement"), &[
                    ("option", option.display().to_string()),
                    ("required", required.display().to_string()),
                ])
            }
        }
    }
}

/// Validates authored option groups against a package source tree.
///
/// The packer accepts relative option paths, so this check keeps empty paths,
/// parent traversal, missing directories, duplicate assignments, empty
/// required groups, and dangling defaults from producing an invalid package.
pub fn validate_option_groups(
    groups: &[OptionGroup],
    source: &Path,
) -> Result<(), PackageValidationError> {
    let options_dir = source.join("options");
    let mut known_paths = FxHashSet::default();

    for group in groups {
        let (name, required, options) = match group {
            OptionGroup::Exclusive(group) => (group.name.as_str(), group.required, &group.options),
            OptionGroup::Multiple(group) => (group.name.as_str(), group.required, &group.options),
        };
        if required && options.is_empty() {
            return Err(PackageValidationError::RequiredGroupEmpty {
                group: name.to_string(),
            });
        }
        for option in options {
            if option.path.as_os_str().is_empty() {
                return Err(PackageValidationError::MissingFolder {
                    group:  name.to_string(),
                    option: option.name.to_string(),
                });
            }
            let mut components = option.path.components();
            if components.next().is_none()
                || !components.all(|component| matches!(component, std::path::Component::Normal(_)))
            {
                return Err(PackageValidationError::UnsafeFolder {
                    group: name.to_string(),
                    path:  option.path.clone(),
                });
            }
            if !options_dir.join(&option.path).is_dir() {
                return Err(PackageValidationError::MissingFolderPath {
                    group: name.to_string(),
                    path:  option.path.clone(),
                });
            }
            if !known_paths.insert(option.path.clone()) {
                return Err(PackageValidationError::DuplicateFolder {
                    path: option.path.clone(),
                });
            }
        }

        match group {
            OptionGroup::Exclusive(group) => {
                if let Some(default) = &group.default
                    && !group.options.iter().any(|option| option.path == *default)
                {
                    return Err(PackageValidationError::InvalidDefault {
                        group: name.to_string(),
                        path:  default.clone(),
                    });
                }
            }
            OptionGroup::Multiple(group) => {
                for default in &group.defaults {
                    if !group.options.iter().any(|option| option.path == *default) {
                        return Err(PackageValidationError::InvalidDefault {
                            group: name.to_string(),
                            path:  default.clone(),
                        });
                    }
                }
            }
        }
    }

    for group in groups {
        for option in group.options() {
            for required in &option.requires {
                if !known_paths.contains(required) {
                    return Err(PackageValidationError::UnknownRequirement {
                        option:   option.path.clone(),
                        required: required.clone(),
                    });
                }
            }
        }
    }
    Ok(())
}

/// Which editor a [`PackageEditor`] represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorMode {
    Options,
    Dependencies,
}

/// Frontend-only state for one option.
#[derive(Clone)]
struct OptionData {
    /// The option name.
    name: String,
    /// The input backing [`Self::name`].
    name_input: Entity<InputState>,
    /// The option description.
    description: String,
    /// The input backing [`Self::description`].
    description_input: Entity<TextareaState>,
    /// The option folder path below `options/`.
    path: PathBuf,
    /// The option paths this option depends on.
    requires: Vec<PathBuf>,
    /// Whether this option is enabled by default in a multiple group.
    default_enabled: bool,
}

/// Frontend-only state for one option group.
#[derive(Clone)]
struct GroupData {
    /// The group name.
    name: String,
    /// The input backing [`Self::name`].
    name_input: Entity<InputState>,
    /// The group description.
    description: String,
    /// The input backing [`Self::description`].
    description_input: Entity<TextareaState>,
    /// Whether the group is exclusive.
    exclusive: bool,
    /// Whether the group is required.
    required: bool,
    /// The default option path for an exclusive group.
    default: Option<PathBuf>,
    /// The contained options.
    options: Vec<Rc<RefCell<OptionData>>>,
}

/// The independent draft entity used by both package editors.
pub struct PackageEditor {
    /// Which editor this is.
    mode: EditorMode,
    /// The localized strings.
    localizer: Entity<Localizer>,
    /// The option groups in the draft.
    groups: Vec<Rc<RefCell<GroupData>>>,
    /// The available option folders, in stable path order.
    available: Vec<PathBuf>,
    /// All scanned source folders, keyed by their path below `options/`.
    folder_paths: FxHashMap<PathBuf, PathBuf>,
    /// The package source containing the option folders.
    source: PathBuf,
    /// The dependency selection in the draft.
    selected_deps: FxHashSet<usize>,
    /// The installed mods captured for the dependency editor.
    entries: Vec<ModEntry>,
    /// Masters that were selected when the editor opened but are not in the
    /// current snapshot. They remain visible so the user can explicitly
    /// remove them instead of silently losing them on Apply.
    missing_masters: Vec<(usize, String, String)>,
    /// The metadata captured when the editor opened.
    initial_meta: Meta,
    /// The option groups captured when the editor opened.
    initial_options: Vec<OptionGroup>,
    /// The dependencies captured when the editor opened.
    initial_masters: Vec<(usize, String, String)>,
    /// The apply callback.
    on_apply: Option<Box<dyn Fn(PackageEditorResult) + 'static>>,
    /// Whether an apply result has already been emitted.
    applied: bool,
    /// Whether cancellation has already been emitted.
    cancelled: bool,
    /// Keeps subscriptions alive.
    _observers: Vec<Subscription>,
}

impl EventEmitter<PackageEditorEvent> for PackageEditor {}

impl PackageEditor {
    /// Builds an options editor.
    fn new_options(
        localizer: Entity<Localizer>,
        folders: Vec<PathBuf>,
        source: PathBuf,
        meta: Meta,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let options = meta.options.clone();
        let masters = meta
            .masters
            .iter()
            .map(|(id, (name, version))| (*id, name.to_string(), version.to_string()))
            .collect();
        let mut observers = Vec::new();
        let groups: Vec<Rc<RefCell<GroupData>>> = options
            .into_iter()
            .map(|group| make_group(group, window, cx, &mut observers))
            .collect();
        let options_dir = source.join("options");
        let mut folder_paths: FxHashMap<PathBuf, PathBuf> = folders
            .iter()
            .filter_map(|folder| {
                folder
                    .strip_prefix(&options_dir)
                    .ok()
                    .map(|relative| (relative.to_path_buf(), folder.clone()))
            })
            .collect();
        let mut available = folders;
        // A folder already referenced by an option is reserved. Otherwise the
        // same physical component could be assigned to two logical options.
        for group in &groups {
            for option in &group.borrow().options {
                let path = option.borrow().path.clone();
                let folder = options_dir.join(&path);
                if folder.is_dir() {
                    folder_paths.entry(path).or_insert(folder.clone());
                    available.retain(|available| available != &folder);
                } else {
                    folder_paths.remove(&path);
                }
            }
        }
        Self {
            mode: EditorMode::Options,
            localizer,
            groups,
            available,
            folder_paths,
            source,
            selected_deps: FxHashSet::default(),
            entries: Vec::new(),
            missing_masters: Vec::new(),
            initial_meta: meta,
            initial_options: Vec::new(),
            initial_masters: masters,
            on_apply: None,
            applied: false,
            cancelled: false,
            _observers: observers,
        }
    }

    /// Builds a dependency editor.
    fn new_dependencies(
        localizer: Entity<Localizer>,
        meta: Meta,
        entries: Vec<ModEntry>,
        selected: FxHashSet<usize>,
    ) -> Self {
        let options = meta.options.clone();
        let masters: Vec<(usize, String, String)> = meta
            .masters
            .iter()
            .map(|(id, (name, version))| (*id, name.to_string(), version.to_string()))
            .collect();
        let missing_masters = masters
            .iter()
            .filter(|(id, ..)| !entries.iter().any(|entry| entry.id.0 == *id))
            .cloned()
            .collect();
        Self {
            mode: EditorMode::Dependencies,
            localizer,
            groups: Vec::new(),
            available: Vec::new(),
            folder_paths: FxHashMap::default(),
            source: PathBuf::new(),
            selected_deps: selected,
            entries,
            missing_masters,
            initial_meta: meta,
            initial_options: options,
            initial_masters: masters,
            on_apply: None,
            applied: false,
            cancelled: false,
            _observers: Vec::new(),
        }
    }

    /// Registers an apply callback.
    pub fn set_on_apply<F>(&mut self, callback: F)
    where
        F: Fn(PackageEditorResult) + 'static,
    {
        self.on_apply = Some(Box::new(callback));
    }

    /// Emits the applied event once and invokes the optional callback.
    fn emit_applied(&mut self, result: PackageEditorResult, cx: &mut Context<Self>) -> bool {
        if self.applied || self.cancelled {
            return false;
        }
        self.applied = true;
        cx.emit(PackageEditorEvent::Applied(Box::new(result.clone())));
        if let Some(callback) = &self.on_apply {
            callback(result);
        }
        true
    }

    /// Emits the cancellation event once.
    fn emit_cancelled(&mut self, cx: &mut Context<Self>) {
        if self.applied || self.cancelled {
            return;
        }
        self.cancelled = true;
        cx.emit(PackageEditorEvent::Cancelled);
    }

    /// Returns the current draft as a result without applying it.
    pub fn result(&self) -> PackageEditorResult {
        let (options, masters_vec) = match self.mode {
            EditorMode::Options => {
                let options = self
                    .groups
                    .iter()
                    .map(|group| {
                        let group = group.borrow();
                        if group.exclusive {
                            OptionGroup::Exclusive(ExclusiveOptionGroup {
                                name: group.name.clone().into(),
                                description: group.description.clone().into(),
                                required: group.required,
                                default: group.default.clone(),
                                options: group
                                    .options
                                    .iter()
                                    .map(|option| {
                                        let option = option.borrow();
                                        ModOption {
                                            name: option.name.clone().into(),
                                            description: option.description.clone().into(),
                                            path: option.path.clone(),
                                            requires: option.requires.clone(),
                                        }
                                    })
                                    .collect(),
                            })
                        } else {
                            OptionGroup::Multiple(MultipleOptionGroup {
                                name: group.name.clone().into(),
                                description: group.description.clone().into(),
                                required: group.required,
                                defaults: group
                                    .options
                                    .iter()
                                    .filter(|option| option.borrow().default_enabled)
                                    .map(|option| option.borrow().path.clone())
                                    .collect(),
                                options: group
                                    .options
                                    .iter()
                                    .map(|option| {
                                        let option = option.borrow();
                                        ModOption {
                                            name: option.name.clone().into(),
                                            description: option.description.clone().into(),
                                            path: option.path.clone(),
                                            requires: option.requires.clone(),
                                        }
                                    })
                                    .collect(),
                            })
                        }
                    })
                    .collect();
                (options, self.initial_masters.clone())
            }
            EditorMode::Dependencies => {
                let options = self.initial_options.clone();
                let masters_vec =
                    dependency_masters(&self.initial_masters, &self.selected_deps, &self.entries);
                (options, masters_vec)
            }
        };

        let mut meta = self.initial_meta.clone();
        let mut masters_map = meta.masters.clone();
        masters_map.clear();
        for (id, name, version) in &masters_vec {
            masters_map.insert(*id, (name.clone().into(), version.clone().into()));
        }
        meta.options = options.clone();
        meta.masters = masters_map;

        PackageEditorResult {
            options,
            dependencies: masters_vec.clone(),
            masters: masters_vec.clone(),
            dependency_ids: masters_vec.iter().map(|(id, ..)| *id).collect(),
            meta,
        }
    }

    /// Returns the reason the current option draft cannot be applied.
    ///
    /// Dependency-only drafts do not alter option definitions and therefore
    /// are not subject to option-source validation.
    pub fn validation_error(&self) -> Option<PackageValidationError> {
        match self.mode {
            EditorMode::Options => {
                validate_option_groups(&self.result().options, &self.source).err()
            }
            EditorMode::Dependencies => None,
        }
    }

    /// Adds an empty option group to the draft.
    pub fn add_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut observers = Vec::new();
        let group = make_group(
            OptionGroup::Multiple(MultipleOptionGroup::default()),
            window,
            cx,
            &mut observers,
        );
        self.groups.push(group);
        self._observers.extend(observers);
        cx.notify();
    }

    /// Deletes an option group from the draft.
    pub fn delete_group(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.groups.len() {
            return;
        }
        let paths = self.groups[index]
            .borrow()
            .options
            .iter()
            .map(|option| option.borrow().path.clone())
            .collect::<Vec<_>>();
        self.groups.remove(index);
        for path in paths {
            self.release_folder_if_unused(&path);
        }
        cx.notify();
    }

    /// Adds an empty option to a group.
    pub fn add_option(&mut self, group_index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(group) = self.groups.get(group_index).cloned() else {
            return;
        };
        let mut observers = Vec::new();
        let option = make_option(
            ModOption {
                name: Default::default(),
                description: Default::default(),
                path: Default::default(),
                requires: Vec::new(),
            },
            window,
            cx,
            &mut observers,
        );
        group.borrow_mut().options.push(option);
        self._observers.extend(observers);
        cx.notify();
    }

    /// Deletes an option from a group.
    pub fn delete_option(
        &mut self,
        group_index: usize,
        option_index: usize,
        cx: &mut Context<Self>,
    ) {
        let removed_path = if let Some(group) = self.groups.get(group_index) {
            let mut group = group.borrow_mut();
            if option_index < group.options.len() {
                let removed = group.options.remove(option_index);
                let path = removed.borrow().path.clone();
                if group.default.as_ref() == Some(&path) {
                    group.default = None;
                }
                Some(path)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(path) = removed_path {
            for group in &self.groups {
                for option in &group.borrow().options {
                    option
                        .borrow_mut()
                        .requires
                        .retain(|required| required != &path);
                }
            }
            self.release_folder_if_unused(&path);
            cx.notify();
        }
    }

    /// Sets whether a group is exclusive.
    pub fn set_group_exclusive(
        &mut self,
        group_index: usize,
        exclusive: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(group) = self.groups.get(group_index) {
            let mut group = group.borrow_mut();
            if group.exclusive == exclusive {
                return;
            }
            group.exclusive = exclusive;
            // Changing the group type intentionally clears the old
            // type-specific default, but merely clicking the active type
            // must not discard it.
            group.default = None;
            for option in &mut group.options {
                option.borrow_mut().default_enabled = false;
            }
            cx.notify();
        }
    }

    /// Sets a group's required flag.
    pub fn set_group_required(
        &mut self,
        group_index: usize,
        required: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(group) = self.groups.get(group_index) {
            group.borrow_mut().required = required;
            cx.notify();
        }
    }

    /// Sets an exclusive group's default option.
    pub fn set_group_default(
        &mut self,
        group_index: usize,
        default: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if let Some(group) = self.groups.get(group_index) {
            group.borrow_mut().default = default;
            cx.notify();
        }
    }

    /// Toggles an option's default-enabled flag in a multiple group.
    pub fn set_option_default_enabled(
        &mut self,
        group_index: usize,
        option_index: usize,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(group) = self.groups.get(group_index) {
            let group = group.borrow_mut();
            if let Some(option) = group.options.get(option_index) {
                option.borrow_mut().default_enabled = enabled;
                cx.notify();
            }
        }
    }

    /// Whether any option in the draft still uses `path`.
    fn path_in_use(&self, path: &Path) -> bool {
        self.groups.iter().any(|group| {
            group
                .borrow()
                .options
                .iter()
                .any(|option| option.borrow().path == path)
        })
    }

    /// Whether an option other than the edited one uses `path`.
    fn path_used_by_other(&self, group_index: usize, option_index: usize, path: &Path) -> bool {
        self.groups
            .iter()
            .enumerate()
            .any(|(current_group, group)| {
                group
                    .borrow()
                    .options
                    .iter()
                    .enumerate()
                    .any(|(current_option, option)| {
                        (current_group != group_index || current_option != option_index)
                            && option.borrow().path == path
                    })
            })
    }

    /// Makes a source folder available again when no option uses it.
    fn release_folder_if_unused(&mut self, path: &Path) {
        if path.as_os_str().is_empty() || self.path_in_use(path) {
            return;
        }
        if let Some(folder) = self.folder_paths.get(path)
            && !self.available.iter().any(|available| available == folder)
        {
            self.available.push(folder.clone());
            self.available.sort();
        }
    }

    /// Selects a folder for an option, consuming it from the available set.
    pub fn select_option_folder(
        &mut self,
        group_index: usize,
        option_index: usize,
        folder: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self.groups.get(group_index).cloned() else {
            return;
        };
        if !self.folder_paths.values().any(|known| known == &folder) {
            return;
        }
        let mut group = group.borrow_mut();
        if option_index >= group.options.len() {
            return;
        }
        let old_path = group.options[option_index].borrow().path.clone();
        let options_dir = self.source.join("options");
        let Some(new_path) = folder
            .strip_prefix(&options_dir)
            .ok()
            .map(|relative| relative.to_path_buf())
        else {
            return;
        };
        if new_path.as_os_str().is_empty() {
            return;
        }
        if new_path != old_path && self.path_used_by_other(group_index, option_index, &new_path) {
            return;
        }
        self.available.retain(|available| available != &folder);
        group.options[option_index].borrow_mut().path = new_path.clone();
        if group.exclusive && group.default.as_ref() == Some(&old_path) {
            group.default = Some(new_path.clone());
        }
        drop(group);

        // Keep authored option relationships pointing at the renamed folder.
        if !old_path.as_os_str().is_empty() && old_path != new_path {
            for group in &self.groups {
                for option in &group.borrow().options {
                    let mut option = option.borrow_mut();
                    for required in &mut option.requires {
                        if required == &old_path {
                            *required = new_path.clone();
                        }
                    }
                }
            }
        }
        self.release_folder_if_unused(&old_path);
        cx.notify();
    }

    #[allow(clippy::large_unopt_stack_frames)]
    fn render_options(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let localizer = self.localizer.read(cx);
        let add_group_label = localizer.get("Options_Group_Add");
        let delete_label = localizer.get("Generic_Delete");
        let group_name_label = localizer.get("Options_Group_Name");
        let group_desc_label = localizer.get("Options_Group_Desc");
        let group_type_label = localizer.get("Options_Group_Type");
        let exclusive_label = localizer.get("Options_Group_Exclusive");
        let multiple_label = localizer.get("Options_Group_Multiple");
        let required_label = localizer.get("Options_Group_Required");
        let required_desc = localizer.get("Options_Group_Required_Desc");
        let default_label = localizer.get("Options_Default");
        let none_label = localizer.get("Options_None");
        let add_option_label = localizer.get("Options_Add");
        let add_option_accessible = localizer.get("Options_Add_Accessible");
        let option_name_label = localizer.get("Options_Name");
        let option_name_accessible = localizer.get("Options_Name_Accessible");
        let option_desc_label = localizer.get("Options_Desc");
        let option_desc_accessible = localizer.get("Options_Desc_Accessible");
        let option_folder_label = localizer.get("Options_Folder");
        let option_folder_accessible = localizer.get("Options_Folder_Accessible");
        let default_enable_label = localizer.get("Options_Default_Enable");
        let default_enable_accessible = localizer.get("Options_Default_Enable_Accessible");
        let new_group_label = localizer.get("Options_Group_New");
        let new_option_label = localizer.get("Options_New");
        let delete_group_accessible = localizer.get("Options_Delete_Group_Accessible");
        let delete_option_accessible = localizer.get("Options_Delete_Option_Accessible");
        let group_name_accessible = localizer.get("Options_Group_Name_Accessible");
        let group_desc_accessible = localizer.get("Options_Group_Desc_Accessible");
        let group_exclusive_accessible = localizer.get("Options_Group_Exclusive_Accessible");
        let group_multiple_accessible = localizer.get("Options_Group_Multiple_Accessible");
        let group_required_accessible = localizer.get("Options_Group_Required_Accessible");
        let default_accessible = localizer.get("Options_Default_Accessible");
        let default_none_accessible = localizer.get("Options_Default_None_Accessible");
        let editor_label = localizer.get("Options_Configure");

        let groups = self.groups.clone();
        let options_dir = self.source.join("options");
        let available = self
            .available
            .iter()
            .map(|folder| {
                let display = folder
                    .strip_prefix(&options_dir)
                    .unwrap_or(folder)
                    .display()
                    .to_string();
                (display, folder.clone())
            })
            .collect::<Vec<_>>();
        let validation_error = self
            .validation_error()
            .map(|error| error.message(localizer));
        let danger = Theme::global(cx).danger;
        let panel = cx.entity();

        let mut root = div()
            .id("package-options-editor")
            .test_support()
            .role(Role::Group)
            .aria_label(editor_label)
            .w(px(720.))
            .max_h(px(620.))
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                Button::new("options-group-add")
                    .label(add_group_label.clone())
                    .on_click({
                        let panel = panel.clone();
                        move |_, window, cx| {
                            panel.update(cx, |this, cx| this.add_group(window, cx));
                        }
                    }),
            )
            .when_some(validation_error, |this, error| {
                this.child(
                    div()
                        .id("options-editor-error")
                        .test_support()
                        .text_color(danger)
                        .child(error),
                )
            });

        for (i, group) in groups.iter().enumerate() {
            let new_option_label = new_option_label.clone();
            let none_label = none_label.clone();
            let group = group.clone();
            let group_borrow = group.borrow();
            let name_input = group_borrow.name_input.clone();
            let desc_input = group_borrow.description_input.clone();
            let exclusive = group_borrow.exclusive;
            let required = group_borrow.required;
            let default = group_borrow.default.clone();
            let options = group_borrow.options.clone();
            let group_name_text = if group_borrow.name.is_empty() {
                new_group_label.to_string()
            } else {
                group_borrow.name.clone()
            };
            drop(group_borrow);
            let group_index = (i + 1).to_string();
            let group_context = [
                ("group", group_name_text.clone()),
                ("group_index", group_index.clone()),
            ];

            let mut group_view = div()
                .id(format!("options-group-{}", i))
                .test_support()
                .border_1()
                .border_color(Theme::global(cx).border)
                .rounded(px(6.))
                .p_2()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().child(group_name_text.clone()))
                        .child(
                            Button::new(("options-group-delete", i))
                                .label(delete_label.clone())
                                .accessibility_label(format_message(
                                    delete_group_accessible.clone(),
                                    &group_context,
                                ))
                                .compact()
                                .on_click({
                                    let panel = panel.clone();
                                    move |_, _, cx| {
                                        panel.update(cx, |this, cx| this.delete_group(i, cx));
                                    }
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(group_name_label.clone())
                        .child(
                            Input::new(&name_input)
                                .id(("options-group-name", i))
                                .aria_label(format_message(
                                    group_name_accessible.clone(),
                                    &group_context,
                                ))
                                .w_full(),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(group_desc_label.clone())
                        .child(
                            div().id(("options-group-desc", i)).child(
                                Textarea::new(&desc_input)
                                    .aria_label(format_message(
                                        group_desc_accessible.clone(),
                                        &group_context,
                                    ))
                                    .w_full()
                                    .h(px(60.)),
                            ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(group_type_label.clone())
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    Button::new(("options-group-type-exclusive", i))
                                        .label(exclusive_label.clone())
                                        .accessibility_label(format_message(
                                            group_exclusive_accessible.clone(),
                                            &group_context,
                                        ))
                                        .when(exclusive, ButtonVariants::primary)
                                        .on_click({
                                            let panel = panel.clone();
                                            move |_, _, cx| {
                                                panel.update(cx, |this, cx| {
                                                    this.set_group_exclusive(i, true, cx);
                                                });
                                            }
                                        }),
                                )
                                .child(
                                    Button::new(("options-group-type-multiple", i))
                                        .label(multiple_label.clone())
                                        .accessibility_label(format_message(
                                            group_multiple_accessible.clone(),
                                            &group_context,
                                        ))
                                        .when(!exclusive, ButtonVariants::primary)
                                        .on_click({
                                            let panel = panel.clone();
                                            move |_, _, cx| {
                                                panel.update(cx, |this, cx| {
                                                    this.set_group_exclusive(i, false, cx);
                                                });
                                            }
                                        }),
                                ),
                        ),
                )
                .child(
                    Checkbox::new(("options-group-required", i))
                        .label(required_label.clone())
                        .accessibility_label(format_message(
                            group_required_accessible.clone(),
                            &group_context,
                        ))
                        .checked(required)
                        .tooltip(required_desc.clone())
                        .on_change({
                            let panel = panel.clone();
                            move |checked, _, cx| {
                                panel.update(cx, |this, cx| {
                                    this.set_group_required(i, *checked, cx);
                                });
                            }
                        }),
                );

            if exclusive {
                let default_option = default.as_ref().and_then(|default| {
                    options
                        .iter()
                        .enumerate()
                        .find(|(_, option)| option.borrow().path == *default)
                });
                let def_name = default_option
                    .map(|(_, option)| {
                        let option = option.borrow();
                        if option.name.is_empty() {
                            new_option_label.clone().to_string()
                        } else {
                            option.name.clone()
                        }
                    })
                    .unwrap_or_else(|| none_label.to_string());
                let default_accessible_label = default_option.map_or_else(
                    || format_message(default_none_accessible.clone(), &group_context),
                    |(option_index, option)| {
                        let option_name = {
                            let option = option.borrow();
                            if option.name.is_empty() {
                                new_option_label.clone().to_string()
                            } else {
                                option.name.clone()
                            }
                        };
                        format_message(default_accessible.clone(), &[
                            ("group", group_name_text.clone()),
                            ("group_index", group_index.clone()),
                            ("option", option_name),
                            ("option_index", (option_index + 1).to_string()),
                        ])
                    },
                );
                let group_for_menu = group.clone();
                let panel_for_menu = panel.clone();
                let new_option_for_menu = new_option_label.clone();
                group_view = group_view.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(default_label.clone())
                        .child(
                            Button::new(("options-group-default", i))
                                .label(format!("{}: {}", default_label, def_name))
                                .accessibility_label(default_accessible_label)
                                .dropdown_menu(move |menu, _window, _cx| {
                                    let opts = group_for_menu.borrow().options.clone();
                                    let panel = panel_for_menu.clone();
                                    let mut menu =
                                        menu.item(PopupMenuItem::new(none_label.clone()).on_click(
                                            move |_, _, cx| {
                                                panel.update(cx, |this, cx| {
                                                    this.set_group_default(i, None, cx);
                                                });
                                            },
                                        ));
                                    for opt in &opts {
                                        let opt_path = opt.borrow().path.clone();
                                        let opt_name = {
                                            let o = opt.borrow();
                                            if o.name.is_empty() {
                                                new_option_for_menu.clone().to_string()
                                            } else {
                                                o.name.clone()
                                            }
                                        };
                                        let panel = panel_for_menu.clone();
                                        menu = menu.item(PopupMenuItem::new(opt_name).on_click(
                                            move |_, _, cx| {
                                                panel.update(cx, |this, cx| {
                                                    this.set_group_default(
                                                        i,
                                                        Some(opt_path.clone()),
                                                        cx,
                                                    );
                                                });
                                            },
                                        ));
                                    }
                                    menu
                                }),
                        ),
                );
            }

            group_view = group_view.child(
                Button::new(("options-group-add-option", i))
                    .label(add_option_label.clone())
                    .accessibility_label(format_message(
                        add_option_accessible.clone(),
                        &group_context,
                    ))
                    .disabled(available.is_empty())
                    .on_click({
                        let panel = panel.clone();
                        move |_, window, cx| {
                            panel.update(cx, |this, cx| this.add_option(i, window, cx));
                        }
                    }),
            );

            for (j, option) in options.iter().enumerate() {
                let option_data = option.borrow().clone();
                let option_name_input = option_data.name_input.clone();
                let option_desc_input = option_data.description_input.clone();
                let option_path = option_data.path.clone();
                let default_enabled = option_data.default_enabled;
                let option_name_text = if option_data.name.is_empty() {
                    new_option_label.clone().to_string()
                } else {
                    option_data.name.clone()
                };
                let option_context = [
                    ("group", group_name_text.clone()),
                    ("group_index", group_index.clone()),
                    ("option", option_name_text.clone()),
                    ("option_index", (j + 1).to_string()),
                ];

                let mut option_view = div()
                    .id(format!("options-option-{}-{}", i, j))
                    .test_support()
                    .border_1()
                    .border_color(Theme::global(cx).border)
                    .rounded(px(4.))
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div().flex().justify_end().child(
                            Button::new(format!("options-option-delete-{}-{}", i, j))
                                .label(delete_label.clone())
                                .accessibility_label(format_message(
                                    delete_option_accessible.clone(),
                                    &option_context,
                                ))
                                .compact()
                                .on_click({
                                    let panel = panel.clone();
                                    move |_, _, cx| {
                                        panel.update(cx, |this, cx| {
                                            this.delete_option(i, j, cx);
                                        });
                                    }
                                }),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(option_name_label.clone())
                            .child(
                                Input::new(&option_name_input)
                                    .id(format!("options-option-name-{}-{}", i, j))
                                    .aria_label(format_message(
                                        option_name_accessible.clone(),
                                        &option_context,
                                    ))
                                    .w_full(),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(option_desc_label.clone())
                            .child(
                                div().id(format!("options-option-desc-{}-{}", i, j)).child(
                                    Textarea::new(&option_desc_input)
                                        .aria_label(format_message(
                                            option_desc_accessible.clone(),
                                            &option_context,
                                        ))
                                        .w_full()
                                        .h(px(50.)),
                                ),
                            ),
                    );

                if !exclusive {
                    option_view = option_view.child(
                        Checkbox::new(format!("options-option-default-{}-{}", i, j))
                            .label(default_enable_label.clone())
                            .accessibility_label(format_message(
                                default_enable_accessible.clone(),
                                &option_context,
                            ))
                            .checked(default_enabled)
                            .on_change({
                                let panel = panel.clone();
                                move |checked, _, cx| {
                                    panel.update(cx, |this, cx| {
                                        this.set_option_default_enabled(i, j, *checked, cx);
                                    });
                                }
                            }),
                    );
                }

                let available_for_combo = available.clone();
                let panel_for_folder = panel.clone();
                let current_display = if option_path.as_os_str().is_empty() {
                    option_folder_label.to_string()
                } else {
                    option_path.display().to_string()
                };
                let folder_accessible_label = format_message(option_folder_accessible.clone(), &[
                    ("group", group_name_text.clone()),
                    ("group_index", group_index.clone()),
                    ("option", option_name_text.clone()),
                    ("option_index", (j + 1).to_string()),
                    ("path", current_display.clone()),
                ]);
                option_view = option_view.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(option_folder_label.clone())
                        .child(
                            Button::new(format!("options-option-folder-{}-{}", i, j))
                                .label(current_display)
                                .accessibility_label(folder_accessible_label)
                                .dropdown_menu(move |menu, _window, _cx| {
                                    let mut menu = menu;
                                    for (folder_name, folder) in available_for_combo.iter() {
                                        let folder_clone = folder.clone();
                                        let folder_name = folder_name.clone();
                                        let panel = panel_for_folder.clone();
                                        menu = menu.item(PopupMenuItem::new(folder_name).on_click(
                                            move |_, _, cx| {
                                                panel.update(cx, |this, cx| {
                                                    this.select_option_folder(
                                                        i,
                                                        j,
                                                        folder_clone.clone(),
                                                        cx,
                                                    );
                                                });
                                            },
                                        ));
                                    }
                                    menu
                                }),
                        ),
                );

                group_view = group_view.child(option_view);
            }

            root = root.child(group_view);
        }

        root
    }

    fn render_dependencies(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let entries = self.entries.clone();
        let missing_masters = self.missing_masters.clone();
        let selected = self.selected_deps.clone();
        let editor_label = self.localizer.read(cx).get("Package_Dependencies");
        let panel = cx.entity();

        let mut root = div()
            .id("package-dependencies-editor")
            .test_support()
            .role(Role::Group)
            .aria_label(editor_label)
            .w(px(520.))
            .max_h(px(620.))
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap_2();

        for entry in &entries {
            let id = entry.id.0;
            let checked = selected.contains(&id);
            let label = format!("{} (v{})", entry.meta.name, entry.meta.version);
            let panel = panel.clone();
            root = root.child(
                Checkbox::new(("package-dependency", id))
                    .label(label)
                    .checked(checked)
                    .on_change(move |value, _, cx| {
                        panel.update(cx, |this, cx| {
                            if *value {
                                this.selected_deps.insert(id);
                            } else {
                                this.selected_deps.remove(&id);
                            }
                            cx.notify();
                        });
                    }),
            );
        }

        for (id, name, version) in &missing_masters {
            let id = *id;
            let checked = selected.contains(&id);
            let label = format!("{name} (v{version})");
            let panel = panel.clone();
            root = root.child(
                Checkbox::new(("package-dependency", id))
                    .label(label)
                    .checked(checked)
                    .on_change(move |value, _, cx| {
                        panel.update(cx, |this, cx| {
                            if *value {
                                this.selected_deps.insert(id);
                            } else {
                                this.selected_deps.remove(&id);
                            }
                            cx.notify();
                        });
                    }),
            );
        }

        root
    }
}

impl Render for PackageEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.mode {
            EditorMode::Options => self.render_options(window, cx).into_any_element(),
            EditorMode::Dependencies => self.render_dependencies(window, cx).into_any_element(),
        }
    }
}

/// Creates a group editor from a domain option group.
fn make_group(
    group: OptionGroup,
    window: &mut Window,
    cx: &mut Context<PackageEditor>,
    observers: &mut Vec<Subscription>,
) -> Rc<RefCell<GroupData>> {
    match group {
        OptionGroup::Exclusive(group) => {
            let name_input =
                cx.new(|cx| InputState::new(window, cx).default_value(group.name.to_string()));
            let desc_input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .default_value(group.description.to_string())
                    .rows(3)
            });
            let options: Vec<Rc<RefCell<OptionData>>> = group
                .options
                .into_iter()
                .map(|option| make_option(option, window, cx, observers))
                .collect();
            let data = Rc::new(RefCell::new(GroupData {
                name: group.name.to_string(),
                name_input: name_input.clone(),
                description: group.description.to_string(),
                description_input: desc_input.clone(),
                exclusive: true,
                required: group.required,
                default: group.default,
                options,
            }));

            let data_for_name = data.clone();
            let name_input_for_sub = name_input.clone();
            let sub = cx.subscribe(&name_input, move |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    data_for_name.borrow_mut().name =
                        name_input_for_sub.read(cx).value().to_string();
                    cx.notify();
                }
            });
            observers.push(sub);

            let data_for_desc = data.clone();
            let desc_input_for_sub = desc_input.clone();
            let sub = cx.subscribe(&desc_input, move |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    data_for_desc.borrow_mut().description =
                        desc_input_for_sub.read(cx).value().to_string();
                    cx.notify();
                }
            });
            observers.push(sub);

            data
        }
        OptionGroup::Multiple(group) => {
            let defaults: FxHashSet<PathBuf> = group.defaults.into_iter().collect();
            let name_input =
                cx.new(|cx| InputState::new(window, cx).default_value(group.name.to_string()));
            let desc_input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .default_value(group.description.to_string())
                    .rows(3)
            });
            let options: Vec<Rc<RefCell<OptionData>>> = group
                .options
                .into_iter()
                .map(|option| {
                    let default_enabled = defaults.contains(&option.path);
                    let option = make_option(option, window, cx, observers);
                    option.borrow_mut().default_enabled = default_enabled;
                    option
                })
                .collect();
            let data = Rc::new(RefCell::new(GroupData {
                name: group.name.to_string(),
                name_input: name_input.clone(),
                description: group.description.to_string(),
                description_input: desc_input.clone(),
                exclusive: false,
                required: group.required,
                default: None,
                options,
            }));

            let data_for_name = data.clone();
            let name_input_for_sub = name_input.clone();
            let sub = cx.subscribe(&name_input, move |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    data_for_name.borrow_mut().name =
                        name_input_for_sub.read(cx).value().to_string();
                    cx.notify();
                }
            });
            observers.push(sub);

            let data_for_desc = data.clone();
            let desc_input_for_sub = desc_input.clone();
            let sub = cx.subscribe(&desc_input, move |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    data_for_desc.borrow_mut().description =
                        desc_input_for_sub.read(cx).value().to_string();
                    cx.notify();
                }
            });
            observers.push(sub);

            data
        }
    }
}

/// Builds the dependency list while preserving existing dependency metadata.
///
/// Dependencies that were already selected keep the name and version stored
/// in the package. Newly selected installed dependencies use the installed
/// mod's current metadata and are appended in snapshot order.
fn dependency_masters(
    initial: &[(usize, String, String)],
    selected: &FxHashSet<usize>,
    entries: &[ModEntry],
) -> Vec<(usize, String, String)> {
    let mut masters = Vec::new();
    let mut seen = FxHashSet::default();

    for (id, name, version) in initial {
        if selected.contains(id) {
            masters.push((*id, name.clone(), version.clone()));
            seen.insert(*id);
        }
    }

    for entry in entries {
        let id = entry.id.0;
        if selected.contains(&id) && seen.insert(id) {
            masters.push((
                id,
                entry.meta.name.to_string(),
                entry.meta.version.to_string(),
            ));
        }
    }

    masters
}

/// Creates an option editor from a domain option.
fn make_option(
    option: ModOption,
    window: &mut Window,
    cx: &mut Context<PackageEditor>,
    observers: &mut Vec<Subscription>,
) -> Rc<RefCell<OptionData>> {
    let name_input =
        cx.new(|cx| InputState::new(window, cx).default_value(option.name.to_string()));
    let desc_input = cx.new(|cx| {
        TextareaState::new(window, cx)
            .default_value(option.description.to_string())
            .rows(2)
    });
    let data = Rc::new(RefCell::new(OptionData {
        name: option.name.to_string(),
        name_input: name_input.clone(),
        description: option.description.to_string(),
        description_input: desc_input.clone(),
        path: option.path.clone(),
        requires: option.requires.clone(),
        default_enabled: false,
    }));

    let data_for_name = data.clone();
    let name_input_for_sub = name_input.clone();
    let sub = cx.subscribe(&name_input, move |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            data_for_name.borrow_mut().name = name_input_for_sub.read(cx).value().to_string();
            cx.notify();
        }
    });
    observers.push(sub);

    let data_for_desc = data.clone();
    let desc_input_for_sub = desc_input.clone();
    let sub = cx.subscribe(&desc_input, move |_, _, event, cx| {
        if matches!(event, InputEvent::Change) {
            data_for_desc.borrow_mut().description =
                desc_input_for_sub.read(cx).value().to_string();
            cx.notify();
        }
    });
    observers.push(sub);

    data
}

/// Scans the leaf directories below `<source>/options`.
///
/// Option paths may be nested (for example `group/option`), so only leaf
/// directories are offered as selectable option roots.
fn scan_option_folders(source: &Path) -> Vec<PathBuf> {
    fn collect_leaf_directories(directory: &Path, folders: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        let mut children = entries
            .flatten()
            .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
            .map(|entry| entry.path())
            .collect::<Vec<_>>();
        children.sort();
        if children.is_empty() {
            folders.push(directory.to_path_buf());
            return;
        }
        for child in children {
            collect_leaf_directories(&child, folders);
        }
    }

    let mut folders = Vec::new();
    let options_dir = source.join("options");
    let Ok(entries) = std::fs::read_dir(&options_dir) else {
        return folders;
    };
    let mut children = entries
        .flatten()
        .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    children.sort();
    for child in children {
        collect_leaf_directories(&child, &mut folders);
    }
    folders.sort();
    folders
}

/// Applies a valid options draft.
fn apply_options(editor: &Entity<PackageEditor>, cx: &mut App) -> bool {
    if editor.read(cx).validation_error().is_some() {
        return false;
    }
    let result = editor.read(cx).result();
    editor.update(cx, |editor, cx| editor.emit_applied(result, cx))
}

/// Applies the dependency draft.
fn apply_dependencies(editor: &Entity<PackageEditor>, cx: &mut App) -> bool {
    let result = editor.read(cx).result();
    editor.update(cx, |editor, cx| editor.emit_applied(result, cx))
}

/// Opens the options editor dialog.
pub fn show_options(
    source: PathBuf,
    meta: Meta,
    localizer: Entity<Localizer>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<PackageEditor> {
    let folders = scan_option_folders(&source);

    let editor = cx.new(|cx| {
        PackageEditor::new_options(localizer.clone(), folders, source.clone(), meta, window, cx)
    });

    let title = localizer.read(cx).get("Options_Configure");
    let ok_label = localizer.read(cx).get("Generic_OK");
    let cancel_label = localizer.read(cx).get("Generic_Cancel");
    let editor_for_dialog = editor.clone();
    let editor_for_ok = editor.clone();
    let editor_for_cancel = editor.clone();
    window.open_dialog(cx, move |dialog, _window, cx| {
        let editor = editor_for_dialog.clone();
        let editor_ok = editor_for_ok.clone();
        let editor_ok_button = editor_for_ok.clone();
        let editor_cancel_dialog = editor_for_cancel.clone();
        let editor_cancel_button = editor_for_cancel.clone();
        let ok_label = ok_label.clone();
        let cancel_label = cancel_label.clone();
        let options_valid = editor_ok.read(cx).validation_error().is_none();
        dialog
            .title(title.clone())
            .w(px(760.))
            .max_h(px(680.))
            .centered()
            .on_cancel({
                let editor_cancel = editor_cancel_dialog.clone();
                move |_, _, cx| {
                    editor_cancel.update(cx, |editor, cx| editor.emit_cancelled(cx));
                    true
                }
            })
            .on_ok({
                let editor_ok = editor_ok.clone();
                move |_, _window, cx| apply_options(&editor_ok, cx)
            })
            .child(editor.clone())
            .footer(
                gpui_kit::component::dialog::DialogFooter::new()
                    .child(
                        Button::new("options-cancel")
                            .label(cancel_label.clone())
                            .on_click(move |_, window, cx| {
                                editor_cancel_button
                                    .update(cx, |editor, cx| editor.emit_cancelled(cx));
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("options-ok")
                            .label(ok_label.clone())
                            .primary()
                            .disabled(!options_valid)
                            .on_click(move |_, window, cx| {
                                if apply_options(&editor_ok_button, cx) {
                                    window.close_dialog(cx);
                                }
                            }),
                    ),
            )
    });

    editor
}

/// Opens the dependency editor dialog.
pub fn show_dependencies(
    meta: Meta,
    entries: Vec<ModEntry>,
    localizer: Entity<Localizer>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<PackageEditor> {
    let selected: FxHashSet<usize> = meta.masters.keys().copied().collect();

    let editor =
        cx.new(|_cx| PackageEditor::new_dependencies(localizer.clone(), meta, entries, selected));

    let title = localizer.read(cx).get("Package_Dependencies");
    let ok_label = localizer.read(cx).get("Generic_OK");
    let cancel_label = localizer.read(cx).get("Generic_Cancel");
    let editor_for_dialog = editor.clone();
    let editor_for_ok = editor.clone();
    let editor_for_cancel = editor.clone();
    window.open_dialog(cx, move |dialog, _window, _cx| {
        let editor = editor_for_dialog.clone();
        let editor_ok = editor_for_ok.clone();
        let editor_ok_button = editor_for_ok.clone();
        let editor_cancel_dialog = editor_for_cancel.clone();
        let editor_cancel_button = editor_for_cancel.clone();
        let ok_label = ok_label.clone();
        let cancel_label = cancel_label.clone();
        dialog
            .title(title.clone())
            .w(px(560.))
            .max_h(px(680.))
            .centered()
            .on_cancel({
                let editor_cancel = editor_cancel_dialog.clone();
                move |_, _, cx| {
                    editor_cancel.update(cx, |editor, cx| editor.emit_cancelled(cx));
                    true
                }
            })
            .on_ok({
                let editor_ok = editor_ok.clone();
                move |_, _window, cx| apply_dependencies(&editor_ok, cx)
            })
            .child(editor.clone())
            .footer(
                gpui_kit::component::dialog::DialogFooter::new()
                    .child(
                        Button::new("dependencies-cancel")
                            .label(cancel_label.clone())
                            .on_click(move |_, window, cx| {
                                editor_cancel_button
                                    .update(cx, |editor, cx| editor.emit_cancelled(cx));
                                window.close_dialog(cx);
                            }),
                    )
                    .child(
                        Button::new("dependencies-ok")
                            .label(ok_label.clone())
                            .primary()
                            .on_click(move |_, window, cx| {
                                if apply_dependencies(&editor_ok_button, cx) {
                                    window.close_dialog(cx);
                                }
                            }),
                    ),
            )
    });

    editor
}

// Type aliases for integration flexibility.
pub type PackageEditorUi = PackageEditor;
pub type PackageOptionsEditor = PackageEditor;
pub type PackageDependenciesEditor = PackageEditor;
pub type OptionsEditor = PackageEditor;
pub type DependenciesEditor = PackageEditor;
pub type PackageEditorHandle = Entity<PackageEditor>;

#[cfg(test)]
mod tests {
    use uk_app::{
        ModId,
        model::{Meta, ModPlatform},
    };

    use super::*;

    #[test]
    fn existing_dependencies_keep_their_original_metadata() {
        let initial = vec![(7usize, "Original Master".to_string(), "1.0.0".to_string())];

        let mut installed_meta = Meta::blank(ModPlatform::Universal);
        installed_meta.name = "Current Master".into();
        installed_meta.version = "2.0.0".into();
        let installed = ModEntry {
            id: ModId(7),
            meta: installed_meta,
            enabled: true,
            options: Vec::new(),
            path: PathBuf::from("/mods/master.zip"),
        };
        let selected = FxHashSet::from_iter([7]);

        let result = dependency_masters(&initial, &selected, &[installed]);
        assert_eq!(result, vec![(
            7,
            "Original Master".to_string(),
            "1.0.0".to_string()
        )]);
    }
}
