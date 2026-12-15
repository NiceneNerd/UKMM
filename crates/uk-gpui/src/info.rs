//! The Info panel.
//!
//! The panel describes the selected mod. Metadata and enabled options come from
//! the session snapshot; thumbnails and manifests come from the mod manager,
//! and only their decoded caches live here.

use std::{
    collections::BTreeMap,
    hash::{Hash, Hasher},
    sync::Arc,
};

use gpui_kit::{
    App, ClickEvent, Context, Div, Entity, FocusHandle, FontWeight, Image, ImageFormat,
    IntoElement, ObjectFit, Pixels, Render, SharedString, Stateful, Subscription, TestSupportExt,
    Window,
    base::ObservedElement,
    component::{
        Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        collapsible::Collapsible,
        list::ListItem,
        text::TextView,
        theme::Theme,
        tree::{TreeItem, TreeState, tree},
    },
    div, img, linear_color_stop, linear_gradient,
    prelude::*,
    px,
};
use rustc_hash::{FxHashMap, FxHasher};
use uk_app::{ModEntry, ModId, host::shell, model::Manifest};

use crate::{
    design,
    localization::{Localizer, format_message},
    modal_options,
    session::SessionView,
};

pub struct InfoUi {
    view: Entity<SessionView>,
    localizer: Entity<Localizer>,
    session: Arc<uk_app::Session>,
    tree: Entity<TreeState>,
    options_focus: FocusHandle,
    /// Decoded thumbnails, keyed by the mod's content hash.
    previews: FxHashMap<usize, Option<Arc<Image>>>,
    manifest_key: Option<u64>,
    manifest_failed: bool,
    manifest_has_items: bool,
    description_open: bool,
    manifest_open: bool,
    _view: Subscription,
    _localizer: Subscription,
}

impl InfoUi {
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
            description_open: true,
            manifest_open: false,
            _view: view_observer,
            _localizer: localizer_observer,
        };
        info.refresh_manifest(cx);
        info
    }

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

    fn selected_entry(&self, cx: &App) -> Option<ModEntry> {
        let view = self.view.read(cx);
        let id = view.selected().first().copied()?;
        view.snapshot()
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .cloned()
    }

    fn render_hero(
        &self,
        entry: &ModEntry,
        preview: Option<Arc<Image>>,
        cx: &App,
    ) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let name = entry.meta.name.to_string();
        let version = entry.meta.version.to_string();

        hero_card(&ui, preview.map(Into::into)).child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .child(
                    div()
                        .id("info-meta-name")
                        .test_support()
                        .aria_label(name.clone())
                        .text_size(px(17.))
                        .line_clamp(2)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ui.foreground)
                        .child(name),
                )
                .when(!version.is_empty(), |this| {
                    this.child(
                        div()
                            .id("info-meta-version")
                            .test_support()
                            .aria_label(version.clone())
                            .text_sm()
                            .line_clamp(1)
                            .text_color(ui.foreground.alpha(0.75))
                            .child(version),
                    )
                }),
        )
    }

    fn render_metadata(&self, entry: &ModEntry, cx: &App) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let localizer = self.localizer.read(cx);

        let category = localizer.get(entry.meta.category.to_loc_str()).to_string();
        let author = entry.meta.author.to_string();
        let url = entry
            .meta
            .url
            .as_ref()
            .map(|url| url.to_string())
            .unwrap_or_default();

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(meta_row(
                &ui,
                "info-meta-category",
                localizer.get("Info_Category"),
                category,
            ))
            .when(!author.is_empty(), |this| {
                this.child(meta_row(
                    &ui,
                    "info-meta-author",
                    localizer.get("Info_Author"),
                    author,
                ))
            })
            .when(!url.is_empty(), |this| {
                this.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(px(META_LABEL_WIDTH))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(ui.muted_foreground)
                                .child(localizer.get("Info_URL")),
                        )
                        .child(
                            Button::new("info-meta-url")
                                .label(url.clone())
                                .ghost()
                                .compact()
                                .on_click(move |_, _, _| {
                                    shell::open_url(&url);
                                }),
                        ),
                )
            })
    }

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

        div()
            .id("info-options")
            .test_support()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .border_t_1()
            .border_color(ui.border)
            .pt_2()
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(ui.foreground)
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
                        .text_sm()
                        .text_color(ui.muted_foreground)
                        .child(localizer.get("Info_Options_None")),
                )
            })
    }

    /// The description starts open and grows with its text; the panel, not the
    /// text box, scrolls.
    fn render_description(&self, description: String, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let title = self.localizer.read(cx).get("Info_Description");
        let open = self.description_open;
        let manager = cx.entity();

        Collapsible::new()
            .open(open)
            .child(section_toggle(
                &ui,
                "info-description-toggle",
                title,
                open,
                move |_, _, cx| {
                    manager.update(cx, |manager, cx| {
                        manager.description_open = !manager.description_open;
                        cx.notify();
                    });
                },
            ))
            .content(
                div()
                    .id("info-description-content")
                    .test_support()
                    .mt_2()
                    .child(
                        div().id("info-description-text").test_support().child(
                            TextView::markdown("info-description", SharedString::from(description))
                                .scrollable(false),
                        ),
                    ),
            )
    }

    /// The manifest starts closed; load errors render inline.
    fn render_manifest(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let localizer = self.localizer.read(cx);
        let title = localizer.get("Info_Manifest");
        let open = self.manifest_open;
        let manager = cx.entity();

        if self.manifest_failed {
            return div()
                .id("info-manifest")
                .test_support()
                .w_full()
                .child(
                    div()
                        .id("info-manifest-error")
                        .test_support()
                        .rounded(ui.radius)
                        .border_1()
                        .border_color(ui.danger.alpha(0.55))
                        .bg(ui.danger.alpha(0.1))
                        .px_2()
                        .py_1()
                        .text_sm()
                        .text_color(ui.danger)
                        .child(localizer.get("Info_Manifest_LoadFailed")),
                )
                .into_any_element();
        }

        let tree_ui = ui.clone();
        let tree = tree(&self.tree, move |_, entry, _, _, _| {
            let marker = if entry.is_folder() {
                if entry.is_expanded() { "▾" } else { "▸" }
            } else {
                "•"
            };
            let indent = px(12. * entry.depth() as f32);
            ListItem::new(entry.item().id.clone())
                .accessibility_label(entry.item().label.clone())
                .child(
                    div()
                        .id(format!("info-manifest-row:{}", entry.item().id))
                        .test_support()
                        .flex()
                        .items_center()
                        .gap_2()
                        .ml(indent)
                        .child(
                            div()
                                .w(px(12.))
                                .flex_shrink_0()
                                .text_color(tree_ui.muted_foreground)
                                .child(marker),
                        )
                        .child(entry.item().label.clone()),
                )
        });

        div()
            .id("info-manifest")
            .test_support()
            .w_full()
            .child(
                Collapsible::new()
                    .open(open)
                    .child(section_toggle(
                        &ui,
                        "info-manifest-toggle",
                        title,
                        open,
                        move |_, _, cx| {
                            manager.update(cx, |manager, cx| {
                                manager.manifest_open = !manager.manifest_open;
                                cx.notify();
                            });
                        },
                    ))
                    .content(
                        div()
                            .mt_2()
                            .when(!self.manifest_has_items, |this| {
                                this.child(
                                    div()
                                        .id("info-manifest-empty")
                                        .test_support()
                                        .text_sm()
                                        .text_color(ui.muted_foreground)
                                        .child(localizer.get("Info_Manifest_Empty")),
                                )
                            })
                            .when(self.manifest_has_items, |this| {
                                this.child(
                                    div()
                                        .id("info-manifest-tree")
                                        .test_support()
                                        .h(px(200.))
                                        .rounded(ui.radius)
                                        .border_1()
                                        .border_color(ui.border)
                                        .overflow_hidden()
                                        .child(tree),
                                )
                            }),
                    ),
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
                .child(
                    div()
                        .id("info-empty")
                        .test_support()
                        .size_full()
                        .child(design::empty_state(&ui, message, cx)),
                )
                .test_support()
                .into_any_element();
        };

        let preview = self.previews.get(&entry.id.0).cloned().flatten();
        let description = entry.meta.description.to_string();
        let has_options = !entry.meta.options.is_empty();

        design::scroll_area(
            "info-panel",
            div()
                // The panel's scrollbar sits over the right edge, so the
                // content keeps a gutter wide enough to clear it.
                .px_3()
                .py_2()
                .child(
                    div()
                        .id("info-columns")
                        .test_support()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .id("info-left-column")
                                .test_support()
                                .flex_1()
                                .min_w(px(190.))
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(self.render_hero(&entry, preview, cx))
                                .child(
                                    design::card(&ui, cx)
                                        .id("info-summary")
                                        .test_support()
                                        .p_2()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(self.render_metadata(&entry, cx))
                                        .when(has_options, |this| {
                                            this.child(self.render_options(&entry, window, cx))
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .id("info-right-column")
                                .test_support()
                                .flex_1()
                                .min_w(px(210.))
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    design::card(&ui, cx)
                                        .id("info-details")
                                        .test_support()
                                        .p_2()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(self.render_description(description, cx))
                                        .child(self.render_manifest(cx)),
                                ),
                        ),
                ),
            window,
            cx,
        )
        .into_any_element()
    }
}

const META_LABEL_WIDTH: f32 = 62.;

/// Truncates the value within a fixed-label row.
fn meta_row(
    theme: &Theme,
    id: &'static str,
    label: impl Into<SharedString>,
    value: impl Into<SharedString>,
) -> Div {
    let value = value.into();
    div()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(META_LABEL_WIDTH))
                .flex_shrink_0()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(label.into()),
        )
        .child(
            div()
                .id(id)
                .test_support()
                .aria_label(value.clone())
                .flex_1()
                .min_w_0()
                .text_sm()
                .text_color(theme.foreground)
                .truncate()
                .child(value),
        )
}

fn section_toggle(
    theme: &Theme,
    id: &'static str,
    title: SharedString,
    open: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    Button::new(id)
        .ghost()
        .compact()
        .w_full()
        .on_click(on_click)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Icon::from(if open {
                        gpui_kit::assets::IconName::ChevronDown
                    } else {
                        gpui_kit::assets::IconName::ChevronRight
                    })
                    .small()
                    .text_color(theme.muted_foreground),
                )
                .child(design::section_header(theme, title)),
        )
}

#[derive(Default)]
struct FileNode {
    children: BTreeMap<String, FileNode>,
}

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
    TreeItem::new(id, label)
        .expanded(true)
        .children(into_tree_items(root, id))
}

/// Includes localized root labels so a language change rebuilds the tree.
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

const HERO_ASPECT: f32 = 1.9;

const HERO_MIN_HEIGHT: f32 = 132.;

const HERO_MAX_WIDTH: f32 = 420.;
pub fn hero_card(
    theme: &Theme,
    preview: Option<gpui_kit::ImageSource>,
) -> ObservedElement<Stateful<Div>> {
    div()
        .id("info-hero")
        .test_support()
        .relative()
        .w_full()
        .max_w(px(HERO_MAX_WIDTH))
        .aspect_ratio(HERO_ASPECT)
        .min_h(px(HERO_MIN_HEIGHT))
        // Prevent the aspect ratio and minimum height from forcing a minimum
        // width in a narrow column.
        .min_w_0()
        .rounded(theme.radius_lg)
        .overflow_hidden()
        .border_1()
        .border_color(theme.border)
        .bg(theme.secondary)
        .flex()
        .flex_col()
        .justify_end()
        .child(match preview {
            Some(preview) => hero_image(preview, theme.radius_lg),
            None => hero_placeholder(theme),
        })
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(theme.radius_lg)
                .bg(theme.background.alpha(0.25)),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(theme.radius_lg)
                .bg(linear_gradient(
                    0.,
                    linear_color_stop(theme.background.alpha(0.94), 0.),
                    linear_color_stop(theme.background.alpha(0.), 1.),
                )),
        )
}

pub fn hero_image(
    preview: impl Into<gpui_kit::ImageSource>,
    radius: Pixels,
) -> gpui_kit::AnyElement {
    div()
        .id("info-hero-image-layer")
        .test_support()
        .absolute()
        .inset_0()
        // Flex layout resolves the picture's height against the card rather
        // than its intrinsic aspect ratio.
        .flex()
        .items_center()
        .justify_center()
        .child(
            img(preview.into())
                .size_full()
                .object_fit(ObjectFit::Cover)
                // The card's overflow mask is rectangular, so the painted
                // image and overlays need the corner radius themselves.
                .rounded(radius)
                .id("info-hero-image")
                .test_support(),
        )
        .into_any_element()
}

pub fn hero_placeholder(theme: &Theme) -> gpui_kit::AnyElement {
    div()
        .id("info-hero-placeholder")
        .test_support()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::from(gpui_kit::assets::IconName::Frame)
                .with_size(px(48.))
                .text_color(theme.muted_foreground.alpha(0.18)),
        )
        .into_any_element()
}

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
