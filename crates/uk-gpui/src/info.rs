//! The Info panel.
//!
//! This panel describes the selected installed mod. Metadata and enabled
//! options come from the shared session snapshot; thumbnails and manifests
//! come from the mod manager. The frontend owns only caches for those
//! relatively expensive values.

use std::{
    collections::BTreeMap,
    hash::{Hash, Hasher},
    sync::Arc,
};

use gpui_kit::{
    App, Context, Entity, FocusHandle, Image, ImageFormat, IntoElement, Render, SharedString,
    Subscription, TestSupportExt, Window,
    component::{
        Disableable, Icon, WindowExt,
        button::Button,
        checkbox::Checkbox,
        description_list::DescriptionList,
        list::ListItem,
        text::TextView,
        theme::Theme,
        tree::{TreeItem, TreeState, tree},
    },
    div, img,
    prelude::*,
    px,
};
use rustc_hash::{FxHashMap, FxHasher};
use uk_app::{ModEntry, ModId, model::Manifest};

use crate::{
    design,
    localization::{Localizer, format_message},
    modal_options,
    session::SessionView,
};

/// The Info panel's frontend state.
pub struct InfoUi {
    /// The shared session view and current selection.
    view: Entity<SessionView>,
    /// The localized strings shared with the workbench.
    localizer: Entity<Localizer>,
    /// The domain session.
    session: Arc<uk_app::Session>,
    /// The manifest tree's expansion and selection state.
    tree: Entity<TreeState>,
    /// The focus restored after the options dialog closes.
    options_focus: FocusHandle,
    /// Decoded thumbnails, keyed by the mod's content hash.
    previews: FxHashMap<usize, Option<Arc<Image>>>,
    /// The manifest currently represented by the tree.
    manifest_key: Option<u64>,
    /// Whether the selected mod's manifest could not be loaded.
    manifest_failed: bool,
    /// Whether the tree has roots to render.
    manifest_has_items: bool,
    /// Keeps the panel synchronized with the shared session view.
    _view: Subscription,
    /// Keeps manifest root labels synchronized with the interface language.
    _localizer: Subscription,
}

impl InfoUi {
    /// Builds the Info panel state.
    pub fn new(
        view: Entity<SessionView>,
        localizer: Entity<Localizer>,
        session: Arc<uk_app::Session>,
        cx: &mut Context<Self>,
    ) -> Self {
        let tree = cx.new(|cx| TreeState::new(cx));
        let options_focus = cx.focus_handle().tab_index(0).tab_stop(true);
        let view_observer = cx.observe(&view, |this, _, cx| this.refresh_manifest(cx));
        let localizer_observer = cx.observe(&localizer, |this, _, cx| this.refresh_manifest(cx));

        let mut info = Self {
            view,
            localizer,
            session,
            tree,
            options_focus,
            previews: FxHashMap::default(),
            manifest_key: None,
            manifest_failed: false,
            manifest_has_items: false,
            _view: view_observer,
            _localizer: localizer_observer,
        };
        info.refresh_manifest(cx);
        info
    }

    /// Reloads the selected mod's thumbnail and manifest when needed.
    fn refresh_manifest(&mut self, cx: &mut Context<Self>) {
        let selected = self.view.read(cx).selected().first().copied();
        let Some(id) = selected else {
            self.manifest_key = None;
            self.manifest_failed = false;
            self.manifest_has_items = false;
            let tree = self.tree.clone();
            tree.update(cx, |tree, cx| tree.set_items(Vec::new(), cx));
            return;
        };

        let mod_ = self
            .session
            .core()
            .with_mod_manager(|manager| manager.get_mod(id.0));

        self.previews.entry(id.0).or_insert_with(|| {
            mod_.as_ref().and_then(|mod_| {
                match mod_.thumbnail() {
                    Ok(Some(bytes)) => {
                        thumbnail_image(bytes).or_else(|| {
                            log::error!("Error loading mod preview: unsupported thumbnail format");
                            None
                        })
                    }
                    Ok(None) => None,
                    Err(error) => {
                        log::error!("Error loading mod preview: {error}");
                        None
                    }
                }
            })
        });

        let Some(mod_) = mod_ else {
            self.set_manifest_failure(id, cx);
            return;
        };

        let manifest = match mod_.manifest() {
            Ok(manifest) => manifest,
            Err(error) => {
                log::error!("Failed to load manifest: {error:#?}");
                self.set_manifest_failure(id, cx);
                return;
            }
        };

        let content_label = self.localizer.read(cx).get("Info_Manifest_BaseFiles");
        let dlc_label = self.localizer.read(cx).get("Info_Manifest_DLCFiles");
        let key = manifest_key(id, &manifest, &content_label, &dlc_label);
        if self.manifest_key == Some(key) {
            return;
        }

        let mut items = Vec::new();
        if !manifest.content_files.is_empty() {
            items.push(manifest_root(
                "manifest-content",
                content_label,
                &manifest.content_files,
            ));
        }
        if !manifest.aoc_files.is_empty() {
            items.push(manifest_root(
                "manifest-dlc",
                dlc_label,
                &manifest.aoc_files,
            ));
        }

        self.manifest_key = Some(key);
        self.manifest_failed = false;
        self.manifest_has_items = !items.is_empty();
        let tree = self.tree.clone();
        tree.update(cx, |tree, cx| tree.set_items(items, cx));
    }

    /// Records a manifest load failure for the current selection.
    fn set_manifest_failure(&mut self, id: ModId, cx: &mut Context<Self>) {
        let mut hasher = FxHasher::default();
        id.0.hash(&mut hasher);
        "manifest-error".hash(&mut hasher);
        let key = hasher.finish();
        if self.manifest_key == Some(key) {
            return;
        }
        self.manifest_key = Some(key);
        self.manifest_failed = true;
        self.manifest_has_items = false;
        let tree = self.tree.clone();
        tree.update(cx, |tree, cx| tree.set_items(Vec::new(), cx));
    }

    /// The selected mod's snapshot entry.
    fn selected_entry(&self, cx: &App) -> Option<ModEntry> {
        let view = self.view.read(cx);
        let id = view.selected().first().copied()?;
        view.snapshot()
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .cloned()
    }

    /// Renders the metadata table.
    fn render_metadata(&self, entry: &ModEntry, cx: &App) -> impl IntoElement {
        let localizer = self.localizer.read(cx);
        // Two columns pair the short fields (name/version, author/category)
        // so the list is half as tall.
        let mut list = DescriptionList::vertical().columns(2).bordered(false);
        let name = entry.meta.name.to_string();
        if !name.is_empty() {
            list = list.item(
                localizer.get("Info_Name"),
                div()
                    .id("info-meta-name")
                    .test_support()
                    .aria_label(name.clone())
                    .child(name)
                    .into_any_element(),
                1,
            );
        }
        let version = entry.meta.version.to_string();
        if !version.is_empty() {
            list = list.item(
                localizer.get("Info_Version"),
                div()
                    .id("info-meta-version")
                    .test_support()
                    .aria_label(version.clone())
                    .child(version)
                    .into_any_element(),
                1,
            );
        }
        let category = localizer.get(entry.meta.category.to_loc_str()).to_string();
        if !category.is_empty() {
            list = list.item(
                localizer.get("Info_Category"),
                div()
                    .id("info-meta-category")
                    .test_support()
                    .aria_label(category.clone())
                    .child(category)
                    .into_any_element(),
                1,
            );
        }
        let author = entry.meta.author.to_string();
        if !author.is_empty() {
            list = list.item(
                localizer.get("Info_Author"),
                div()
                    .id("info-meta-author")
                    .test_support()
                    .aria_label(author.clone())
                    .child(author)
                    .into_any_element(),
                1,
            );
        }
        list
    }

    /// Renders the enabled options and their editor action.
    fn render_options(
        &self,
        entry: &ModEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let busy = self.view.read(cx).is_busy();
        let disabled = busy || window.has_active_dialog(cx);
        let dialog_localizer = self.localizer.clone();
        let localizer = self.localizer.read(cx);
        let options_label = localizer.get("Info_Options");
        let option_accessible_template = localizer.get("Info_Option_Accessible");
        let mod_name = entry.meta.name.to_string();
        let tooltip = localizer.get("Options_Select");
        let id = entry.id;
        let groups = entry.meta.options.clone();
        let picks = entry.options.clone();
        let session = self.session.clone();
        let view = self.view.clone();
        let options_button_focus = self.options_focus.clone();
        let options_restore_focus = self.options_focus.clone();

        design::card(&ui)
            .id("info-options")
            .test_support()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .child(options_label),
                    )
                    .child(
                        Button::new("info-options-gear")
                            .icon(Icon::from(gpui_kit::assets::IconName::Settings))
                            .compact()
                            .tooltip(tooltip.clone())
                            .accessibility_label(tooltip)
                            .disabled(disabled)
                            .track_focus(&options_button_focus)
                            .on_click(move |_, window, cx| {
                                options_restore_focus.focus(window, cx);
                                modal_options::show_edit(
                                    id,
                                    groups.clone(),
                                    picks.clone(),
                                    view.clone(),
                                    session.clone(),
                                    dialog_localizer.clone(),
                                    window,
                                    cx,
                                );
                            }),
                    ),
            )
            .when(!entry.options.is_empty(), |this| {
                this.children(entry.options.iter().enumerate().map(|(index, option)| {
                    let accessible_label = format_message(option_accessible_template.clone(), &[
                        ("option", option.name.to_string()),
                        ("option_index", (index + 1).to_string()),
                        ("mod", mod_name.clone()),
                    ]);
                    Checkbox::new(("info-option", index))
                        .label(option.name.to_string())
                        .checked(true)
                        .disabled(true)
                        .aria_label(accessible_label)
                }))
            })
            .when(entry.options.is_empty(), |this| {
                this.child(
                    div()
                        .id("info-options-none")
                        .text_color(ui.muted_foreground)
                        .child(localizer.get("Info_Options_None")),
                )
            })
    }

    /// Renders the manifest tree or its load error.
    fn render_manifest(&self, cx: &App) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let localizer = self.localizer.read(cx);
        let title = design::section_header(&ui, localizer.get("Info_Manifest"));

        if self.manifest_failed {
            return design::card(&ui)
                .id("info-manifest-error")
                .p_3()
                .flex()
                .flex_col()
                .gap_2()
                .border_color(ui.danger.alpha(0.55))
                .child(title)
                .child(
                    div()
                        .text_color(ui.danger)
                        .child(localizer.get("Info_Manifest_LoadFailed")),
                )
                .into_any_element();
        }
        if !self.manifest_has_items {
            return design::card(&ui)
                .id("info-manifest")
                .p_3()
                .child(title)
                .into_any_element();
        }

        let tree = tree(&self.tree, |_, entry, _, _, _| {
            let marker = if entry.is_folder() {
                if entry.is_expanded() { "▾" } else { "▸" }
            } else {
                "•"
            };
            ListItem::new(entry.item().id.clone())
                .accessibility_label(entry.item().label.clone())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().w(px(12.)).child(marker))
                        .child(entry.item().label.clone()),
                )
        });

        design::card(&ui)
            .id("info-manifest")
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(title)
            .child(
                div()
                    .id("info-manifest-tree")
                    .test_support()
                    .h(px(200.))
                    .rounded_md()
                    .border_1()
                    .border_color(ui.border)
                    .bg(ui.tokens.background)
                    .overflow_hidden()
                    .child(tree),
            )
            .into_any_element()
    }
}

impl Render for InfoUi {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let Some(entry) = self.selected_entry(cx) else {
            let message = self.localizer.read(cx).get("Mod_Selected_None");
            return div()
                .id("info-panel")
                .size_full()
                .bg(ui.tokens.background)
                .child(
                    div()
                        .id("info-empty")
                        .test_support()
                        .size_full()
                        .child(design::empty_state(&ui, message)),
                )
                .test_support()
                .into_any_element();
        };

        let preview = self.previews.get(&entry.id.0).cloned().flatten();
        let thumbnail = preview.map(|preview| thumbnail_element(&ui, preview));
        let description = entry.meta.description.to_string();
        let description_label = self.localizer.read(cx).get("Info_Description");
        let has_options = !entry.meta.options.is_empty();

        div()
            .id("info-panel")
            .size_full()
            .overflow_y_scroll()
            .p_2()
            .bg(ui.tokens.background)
            .child(
                // Two columns on a wide dock: thumbnail + metadata + options on
                // the left, description + manifest on the right. Both columns
                // keep a minimum width, so a narrow split stacks them.
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .id("info-left-column")
                            .test_support()
                            .flex_1()
                            .min_w(px(280.))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .when_some(thumbnail, |this, thumbnail| this.child(thumbnail))
                            .child(
                                design::card(&ui)
                                    .p_3()
                                    .child(self.render_metadata(&entry, cx)),
                            )
                            .when(has_options, |this| {
                                this.child(self.render_options(&entry, window, cx))
                            }),
                    )
                    .child(
                        div()
                            .id("info-right-column")
                            .test_support()
                            .flex_1()
                            .min_w(px(320.))
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                design::section(&ui, description_label).child(
                                    TextView::markdown(
                                        "info-description",
                                        SharedString::from(description),
                                    )
                                    .scrollable(false),
                                ),
                            )
                            .child(self.render_manifest(cx)),
                    ),
            )
            .test_support()
            .into_any_element()
    }
}

/// A node in the manifest's path hierarchy.
#[derive(Default)]
struct FileNode {
    /// The node's child paths.
    children: BTreeMap<String, FileNode>,
}

/// Adds one manifest path to the hierarchy.
fn insert_path(node: &mut FileNode, parts: &[&str]) {
    let Some((name, rest)) = parts.split_first() else {
        return;
    };
    let child = node.children.entry((*name).to_string()).or_default();
    if rest.is_empty() {
        return;
    }
    insert_path(child, rest);
}

/// Converts a path hierarchy into tree items.
fn into_tree_items(node: FileNode, prefix: &str) -> Vec<TreeItem> {
    node.children
        .into_iter()
        .map(|(name, child)| {
            let id = format!("{prefix}/{name}");
            let children = into_tree_items(child, &id);
            let mut item = TreeItem::new(id, name);
            if !children.is_empty() {
                item = item.children(children);
            }
            item
        })
        .collect()
}

/// Builds one manifest root and its path hierarchy.
fn manifest_root<I, S>(id: &'static str, label: SharedString, files: I) -> TreeItem
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut root = FileNode::default();
    for file in files {
        let parts = file.as_ref().split('/').collect::<Vec<_>>();
        insert_path(&mut root, &parts);
    }
    TreeItem::new(id, label).children(into_tree_items(root, id))
}

/// Produces a stable key for the selected mod's manifest and root labels.
fn manifest_key(
    id: ModId,
    manifest: &Manifest,
    content_label: &SharedString,
    dlc_label: &SharedString,
) -> u64 {
    let mut hasher = FxHasher::default();
    id.0.hash(&mut hasher);
    manifest.hash(&mut hasher);
    content_label.hash(&mut hasher);
    dlc_label.hash(&mut hasher);
    hasher.finish()
}

/// The selected mod's thumbnail element.
///
/// The image is capped at the panel width and 240 px tall and painted with
/// `object-fit: contain`, so it always scales down to fit with its aspect
/// ratio intact instead of rendering at its natural size and being cropped.
pub fn thumbnail_element(
    theme: &Theme,
    preview: impl Into<gpui_kit::ImageSource>,
) -> gpui_kit::AnyElement {
    div()
        .id("info-thumbnail")
        .test_support()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            img(preview.into())
                .max_w_full()
                .max_h(px(160.))
                .object_fit(gpui_kit::ObjectFit::Contain)
                .id("info-thumbnail-image")
                .test_support()
                .rounded_md()
                .border_1()
                .border_color(theme.border),
        )
        .into_any_element()
}

/// Detects a thumbnail's image format from its bytes.
fn thumbnail_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Some(ImageFormat::Png);
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(ImageFormat::Jpeg);
    }
    let prefix = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
    if prefix.contains("<svg") {
        return Some(ImageFormat::Svg);
    }
    None
}

/// Decodes a thumbnail into GPUI's image representation.
fn thumbnail_image(bytes: Vec<u8>) -> Option<Arc<Image>> {
    let format = thumbnail_format(&bytes)?;
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_paths_become_a_nested_tree() {
        let root = manifest_root("root", "Root".into(), ["content/a.txt", "content/b.txt"]);
        assert_eq!(root.id, "root");
        assert_eq!(root.children.len(), 1);
        assert_eq!(root.children[0].label, "content");
        assert_eq!(root.children[0].children.len(), 2);
        assert_eq!(root.children[0].children[0].label, "a.txt");
        assert_eq!(root.children[0].children[1].label, "b.txt");
    }

    #[test]
    fn thumbnail_formats_are_detected_from_their_signatures() {
        assert_eq!(
            thumbnail_format(&[0x89, b'P', b'N', b'G']),
            Some(ImageFormat::Png)
        );
        assert_eq!(
            thumbnail_format(&[0xff, 0xd8, 0xff]),
            Some(ImageFormat::Jpeg)
        );
        assert_eq!(
            thumbnail_format(b"<?xml version=\"1.0\"?><svg/>"),
            Some(ImageFormat::Svg)
        );
        assert_eq!(thumbnail_format(b"not an image"), None);
    }
}
