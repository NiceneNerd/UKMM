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
    App, ClickEvent, Context, Div, Entity, FocusHandle, FontWeight, Image, ImageFormat,
    IntoElement, ObjectFit, Render, SharedString, Stateful, Subscription, TestSupportExt, Window,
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
    /// Whether the description section is expanded.
    ///
    /// The description is the first thing a reader wants, so it starts open.
    description_open: bool,
    /// Whether the manifest section is expanded.
    ///
    /// The manifest is a long file list that most readers skip, so it starts
    /// closed.
    manifest_open: bool,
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
            description_open: true,
            manifest_open: false,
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

    /// Renders the mod's title card.
    ///
    /// The card is a poster: the mod's picture fills it, a scrim fades that
    /// picture into the panel's ground, and the name and version sit over the
    /// bottom of it. The name is clamped to two lines, so a long title never
    /// pushes past the card.
    fn render_hero(
        &self,
        entry: &ModEntry,
        preview: Option<Arc<Image>>,
        cx: &App,
    ) -> impl IntoElement {
        let ui = Theme::global(cx).clone();
        let name = entry.meta.name.to_string();
        let version = entry.meta.version.to_string();

        hero_card(&ui, preview.map(Into::into))
            // The title, over the bottom of the picture.
            .child(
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

    /// Renders the metadata table.
    ///
    /// The rows are label/value pairs in a narrow, fixed label column: the
    /// value takes the rest of the row and truncates, so the table survives a
    /// narrow panel instead of pushing past its edge.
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

    /// Renders the enabled options and their editor action.
    ///
    /// The options live inside the summary card rather than in a card of their
    /// own: the panel shows one card per column, and a rule is enough to
    /// separate the options from the metadata above them.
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

    /// Renders the description section.
    ///
    /// The section is open by default: the description is the part of the
    /// panel a reader comes for. Its box takes as much height as the text
    /// needs: the panel scrolls, not the box, so a paragraph is never cut off
    /// in the middle of a word.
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

    /// Renders the manifest section or its load error.
    ///
    /// The manifest is a long file list that most readers skip, so the
    /// section starts closed. A manifest that failed to load says so without
    /// being expanded first.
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
            // Each level is indented by its own depth, so the hierarchy is
            // readable instead of a flat list of names.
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
                        .child(design::empty_state(&ui, message)),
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
                    // The mod's header sits at the top of the left column, so the
                    // panel opens with the mod itself. Below it, a wide dock splits
                    // into two columns and a narrow one stacks them.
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
                                    design::card(&ui)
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
                                    design::card(&ui)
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

/// The width of the label column in the metadata rows.
///
/// Narrow enough to leave the value room in a short panel, wide enough for
/// the longest label ("Category").
const META_LABEL_WIDTH: f32 = 62.;

/// A compact label/value row.
///
/// The label sits in a fixed, narrow column and the value takes the rest of
/// the row. The value truncates rather than pushing the row past the edge of
/// the panel, so the table keeps its shape in a narrow dock.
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

/// A collapsible section header: a chevron, the accent rule, and the title.
///
/// The header is a button, so the section can be folded with the keyboard as
/// well as the mouse.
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
    TreeItem::new(id, label)
        .expanded(true)
        .children(into_tree_items(root, id))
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

/// The proportions of the title card.
///
/// The card is a little wider than it is tall, so the mod's picture fills a
/// band rather than a sliver.
const HERO_ASPECT: f32 = 1.9;

/// The shortest the title card may be.
///
/// A narrow panel would otherwise squeeze the card down to a strip that the
/// title cannot fit in.
const HERO_MIN_HEIGHT: f32 = 132.;

/// The widest the title card grows.
///
/// Past this the picture would be stretched into a banner so wide that a
/// square thumbnail turns into a band of pixels.
const HERO_MAX_WIDTH: f32 = 420.;

/// The title card: the mod's picture, the scrim over it, and the surface the
/// title sits on.
///
/// The card is a poster. The picture fills it, a wash keeps a bright picture
/// from glaring, and a scrim fades its lower half into the panel's ground so
/// the title stays readable over it. The title itself is a child of the card,
/// so it lands over the bottom of the picture.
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
        // The minimum height must not push a minimum width onto the card: in a
        // narrow column that would make the card wider than the panel it sits
        // in.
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
            Some(preview) => hero_image(preview),
            None => hero_placeholder(theme),
        })
        // A wash that keeps a bright picture from glaring...
        .child(div().absolute().inset_0().bg(theme.background.alpha(0.25)))
        // ...and a scrim that fades it into the ground behind the title.
        .child(div().absolute().inset_0().bg(linear_gradient(
            0.,
            linear_color_stop(theme.background.alpha(0.94), 0.),
            linear_color_stop(theme.background.alpha(0.), 1.),
        )))
}

/// The mod's picture, cropped to fill the title card.
///
/// The picture is painted with `object-fit: cover`, so it fills the card and
/// is cropped rather than letterboxed: a title card shows a band of the
/// image, not a small picture floating in it.
pub fn hero_image(preview: impl Into<gpui_kit::ImageSource>) -> gpui_kit::AnyElement {
    div()
        .id("info-hero-image-layer")
        .test_support()
        .absolute()
        .inset_0()
        // The layer is a flex container on purpose: in a flex container the
        // picture's height resolves against the card, so it fills the card
        // instead of taking the height its own proportions would give it.
        .flex()
        .items_center()
        .justify_center()
        .child(
            img(preview.into())
                .size_full()
                .object_fit(ObjectFit::Cover)
                .id("info-hero-image")
                .test_support(),
        )
        .into_any_element()
}

/// The title card's placeholder, shown for a mod without a picture.
///
/// The placeholder keeps the card the same shape from one mod to the next,
/// so the panel does not jump when the selection changes. It sits behind the
/// title as a faint watermark.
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
