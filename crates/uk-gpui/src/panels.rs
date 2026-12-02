//! The dock panels that make up the workbench.
//!
//! Each panel renders its full behavior inside a `size_full` wrapper (see
//! [`WorkbenchPanel`]); the dock owns only placement and tab chrome.

use std::sync::Arc;

use gpui_kit::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render, SharedString,
    Subscription, Window,
    component::{
        dock::{
            BasePanel, BasePanelView, DockArea, DockAreaState, DockLayout, DockState, Panel,
            PanelEvent, PanelInfo, PanelState, panel_handle, register_panel,
        },
        theme::Theme,
    },
    div,
    prelude::*,
    px,
};
use rustc_hash::FxHashSet;
use uk_app::Session;

use crate::{
    deploy::DeployUi, info::InfoUi, install::InstallUi, localization::Localizer, log_panel::LogUi,
    mods::ModsUi, package::PackageUi, session::SessionView, theme,
};

/// The panels in the workbench.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PanelKind {
    /// The installed-mod list.
    Mods,
    /// The mod-packaging controls.
    Package,
    /// Information about the selected mod.
    Info,
    /// The mod installer.
    Install,
    /// Deployment controls.
    Deploy,
    /// The application log.
    Log,
}

impl PanelKind {
    /// Every panel kind, in the legacy Window-menu order.
    pub const ALL: [Self; 6] = [
        Self::Info,
        Self::Install,
        Self::Deploy,
        Self::Mods,
        Self::Package,
        Self::Log,
    ];

    /// The stable name used in the persisted dock layout.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Mods => "mods",
            Self::Package => "package",
            Self::Info => "info",
            Self::Install => "install",
            Self::Deploy => "deploy",
            Self::Log => "log",
        }
    }

    /// Finds a panel by its stable name.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }

    /// The localization key for the panel's title.
    pub const fn title_key(self) -> &'static str {
        match self {
            Self::Mods => "Tab_Mods",
            Self::Package => "Tab_Package",
            Self::Info => "Tab_Info",
            Self::Install => "Tab_Install",
            Self::Deploy => "Tab_Deploy",
            Self::Log => "Tab_Log",
        }
    }
}

/// Which dock panels are open.
///
/// Hidden panels keep their place in the dock tree but disappear from their
/// tab bars. This lets the Window menu close and reopen a panel without
/// rebuilding the layout or losing the user's arrangement.
#[derive(Debug, Default)]
pub struct PanelVisibility {
    closed: FxHashSet<PanelKind>,
}

impl PanelVisibility {
    /// Builds the visibility state from persisted panel names.
    pub fn from_closed(ids: impl IntoIterator<Item = String>) -> Self {
        Self {
            closed: ids
                .into_iter()
                .filter_map(|id| PanelKind::from_id(&id))
                .collect(),
        }
    }

    /// Whether `kind` is open.
    pub fn is_open(&self, kind: PanelKind) -> bool {
        !self.closed.contains(&kind)
    }

    /// Opens or closes `kind`.
    pub fn set_open(&mut self, kind: PanelKind, open: bool, cx: &mut Context<Self>) {
        let changed = if open {
            self.closed.remove(&kind)
        } else {
            self.closed.insert(kind)
        };
        if changed {
            cx.notify();
        }
    }

    /// The stable names of the closed panels, in menu order.
    pub fn closed_ids(&self) -> Vec<String> {
        PanelKind::ALL
            .into_iter()
            .filter(|kind| !self.is_open(*kind))
            .map(|kind| kind.id().to_string())
            .collect()
    }
}

/// The shared entities and session used to build a panel.
#[derive(Clone)]
pub struct PanelParts {
    /// The shared, renderable view of the latest snapshot.
    pub view: Entity<SessionView>,
    /// The observable cache of localized strings.
    pub localizer: Entity<Localizer>,
    /// Which dock panels are open.
    pub visibility: Entity<PanelVisibility>,
    /// The domain session.
    pub session: Arc<Session>,
    /// The shared Package panel state.
    pub package: Entity<PackageUi>,
}

/// A panel in the workbench.
pub struct WorkbenchPanel {
    kind: PanelKind,
    localizer: Entity<Localizer>,
    visibility: Entity<PanelVisibility>,
    focus: FocusHandle,
    /// Whether this panel is the active tab of its group.
    ///
    /// The dock tells a panel when it becomes the active tab, and the tab
    /// marks itself with the Sheikah Slate's diamond.
    active: bool,
    /// Repaints this panel when its shared views change.
    _views: Vec<Subscription>,
    /// The Mods panel's dedicated state.
    mods: Option<Entity<ModsUi>>,
    /// The Info panel's dedicated state.
    info: Option<Entity<InfoUi>>,
    /// The Install panel's dedicated state.
    install: Option<Entity<InstallUi>>,
    /// The Deploy panel's dedicated state.
    deploy: Option<Entity<DeployUi>>,
    /// The shared Package panel state.
    package: Option<Entity<PackageUi>>,
    /// The Log panel's filters and buffered records.
    log: Option<Entity<LogUi>>,
}

impl WorkbenchPanel {
    /// Builds a panel of `kind` backed by the shared frontend state.
    pub fn new(
        kind: PanelKind,
        parts: PanelParts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let PanelParts {
            view,
            localizer,
            visibility,
            session,
            package,
        } = parts;
        let focus = cx.focus_handle();
        let views = vec![
            cx.observe(&view, |_, _, cx| cx.notify()),
            cx.observe(&localizer, |_, _, cx| cx.notify()),
            cx.observe(&visibility, |_, _, cx| cx.notify()),
        ];
        let mods = (kind == PanelKind::Mods).then(|| {
            cx.new(|cx| ModsUi::new(view.clone(), localizer.clone(), session.clone(), window, cx))
        });
        let info = (kind == PanelKind::Info).then(|| {
            cx.new(|cx| InfoUi::new(view.clone(), localizer.clone(), session.clone(), cx))
        });
        let install = (kind == PanelKind::Install).then(|| {
            cx.new(|cx| {
                InstallUi::new(view.clone(), localizer.clone(), session.clone(), window, cx)
            })
        });

        let deploy = (kind == PanelKind::Deploy).then(|| {
            cx.new(|cx| DeployUi::new(view.clone(), localizer.clone(), session.clone(), cx))
        });
        let package = (kind == PanelKind::Package).then_some(package);

        let log = (kind == PanelKind::Log)
            .then(|| cx.new(|cx| LogUi::new(localizer.clone(), window, cx)));

        Self {
            kind,
            localizer,
            visibility,
            focus,
            active: false,
            _views: views,
            mods,
            info,
            install,
            deploy,
            package,
            log,
        }
    }
}

impl BasePanel for WorkbenchPanel {
    fn panel_name(&self) -> &'static str {
        self.kind.id()
    }

    fn visible(&self, cx: &App) -> bool {
        self.visibility.read(cx).is_open(self.kind)
    }

    fn closable(&self, _cx: &App) -> bool {
        // The Window menu owns panel visibility. Keeping the panel in the dock
        // tree is what lets the menu reopen it in the same place.
        false
    }

    fn set_active(&mut self, active: bool, _window: &mut Window, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        cx.notify();
    }
}

impl Panel for WorkbenchPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The dock tab bar renders `tab_name` as plain text at its own size,
        // so the name is left unset and the tab falls back to this element,
        // which keeps the title a notch smaller than the tab bar default.
        let label = self.localizer.read(cx).get(self.kind.title_key()).clone();
        let theme = Theme::global(cx);
        // The Sheikah Slate marks the active tab with a diamond and a cyan
        // rule; the other themes leave the tab bar as the dock draws it.
        let marked = self.active && theme::current(cx) == theme::Kind::SheikahSlate;
        div()
            .h_full()
            .flex()
            .items_center()
            .gap_1()
            .text_xs()
            .when(marked, |this| {
                this.border_b_1()
                    .border_color(theme.accent)
                    .text_color(theme.accent)
            })
            .child(label)
            .when(marked, |this| this.child(crate::design::tab_pip(theme)))
    }

    fn tab_name(&self, _cx: &App) -> Option<SharedString> {
        None
    }

    fn inner_padding(&self, _cx: &App) -> bool {
        false
    }
}

impl EventEmitter<PanelEvent> for WorkbenchPanel {}

impl Focusable for WorkbenchPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for WorkbenchPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // The wrapper must give the panel a definite height: every panel root
        // is `size_full` with internal `flex_1`/`min_h_0` scroll and list
        // containers, which only bound themselves when the parent has a
        // definite height. A plain auto-height div collapses those containers
        // to zero (empty lists) and disables scrolling (overflowing forms).
        let panel = match self.kind {
            PanelKind::Mods => self.mods.clone().map(|panel| panel.into_any_element()),
            PanelKind::Info => self.info.clone().map(|panel| panel.into_any_element()),
            PanelKind::Install => self.install.clone().map(|panel| panel.into_any_element()),
            PanelKind::Deploy => self.deploy.clone().map(|panel| panel.into_any_element()),
            PanelKind::Package => self.package.clone().map(|panel| panel.into_any_element()),
            PanelKind::Log => self.log.clone().map(|panel| panel.into_any_element()),
        };
        div()
            .size_full()
            .overflow_hidden()
            .child(panel.unwrap_or_else(|| div().into_any_element()))
    }
}

/// Registers every panel builder with GPUI Kit's global panel registry.
///
/// The registry is process-global, but each application's builders capture
/// that application's shared state. Re-registering a name replaces the
/// previous builder, which is what a second test window needs.
pub fn register(cx: &mut App, parts: &PanelParts) {
    for kind in PanelKind::ALL {
        let parts = parts.clone();
        register_panel(cx, kind.id(), move |_, window, cx| {
            let panel: Arc<dyn BasePanelView> =
                panel_handle(cx.new(|cx| WorkbenchPanel::new(kind, parts.clone(), window, cx)));
            panel
        });
    }
}

/// The default workbench layout.
///
/// The center contains the legacy three root tabs on the left and the
/// information/installer column on the right. Log occupies the bottom split.
pub fn default_layout(parts: &PanelParts, window: &mut Window, cx: &mut App) -> DockLayout {
    let mut panel =
        |kind, cx: &mut App| cx.new(|cx| WorkbenchPanel::new(kind, parts.clone(), window, cx));

    // The center holds the two workbench tabs.
    let root_tabs = DockLayout::tabs()
        .panel_view(panel_handle(panel(PanelKind::Mods, cx)), cx)
        .panel_view(panel_handle(panel(PanelKind::Package, cx)), cx);
    let side_tabs = DockLayout::tabs()
        .panel_view(panel_handle(panel(PanelKind::Info, cx)), cx)
        .panel_view(panel_handle(panel(PanelKind::Install, cx)), cx);
    let side = DockLayout::v_split().child(side_tabs, None).child(
        DockLayout::tabs().panel_view(panel_handle(panel(PanelKind::Deploy, cx)), cx),
        Some(px(260.)),
    );
    let main = DockLayout::h_split()
        .child(root_tabs, None)
        .child(side, Some(px(380.)));
    let log = DockLayout::tabs().panel_view(panel_handle(panel(PanelKind::Log, cx)), cx);

    DockLayout::v_split()
        .child(main, None)
        .child(log, Some(px(240.)))
}

/// The panel name removed from the workbench: Settings lives in its own
/// window now, so persisted layouts that still contain it are sanitized.
const REMOVED_PANEL: &str = "settings";

/// Drops every removed-panel leaf from a persisted layout tree, pruning tab
/// groups left empty. Returns whether the node itself should be dropped.
fn prune_removed_panels(state: &mut PanelState) -> bool {
    state
        .children
        .retain_mut(|child| !prune_removed_panels(child));
    match &state.info {
        PanelInfo::Panel(_) => state.panel_name == REMOVED_PANEL,
        PanelInfo::Tabs { .. } => state.children.is_empty(),
        PanelInfo::Stack { .. } => state.children.is_empty(),
    }
}

/// Removes the retired panels from a persisted dock state in place.
pub fn sanitize_dock_state(state: &mut DockAreaState) {
    prune_removed_panels(&mut state.center);
    for dock in [
        &mut state.left_dock,
        &mut state.right_dock,
        &mut state.bottom_dock,
    ]
    .into_iter()
    .flatten()
    {
        let mut panel = dock.panel().clone();
        prune_removed_panels(&mut panel);
        *dock = DockState::new(panel, dock.placement(), dock.size(), dock.open());
    }
}

/// Installs a persisted layout, or the default layout when there is none.
pub fn install_layout(
    area: &mut DockArea,
    parts: &PanelParts,
    state: Option<DockAreaState>,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) {
    if let Some(mut state) = state {
        sanitize_dock_state(&mut state);
        match area.load(state, window, cx) {
            Ok(()) => return,
            Err(error) => log::error!("Failed to restore the GPUI dock layout: {error}"),
        }
    }

    let layout = default_layout(parts, window, cx);
    area.set_center(layout, window, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_panels_start_open() {
        let visibility = PanelVisibility::default();
        assert!(
            PanelKind::ALL
                .into_iter()
                .all(|kind| visibility.is_open(kind))
        );
        assert!(visibility.closed_ids().is_empty());
    }

    #[test]
    fn closed_panel_names_are_stable_and_ordered() {
        let visibility = PanelVisibility::from_closed([
            "log".to_string(),
            "not-a-panel".to_string(),
            "settings".to_string(),
        ]);
        assert!(!visibility.is_open(PanelKind::Log));
        // The Settings panel no longer exists; the stale name is ignored.
        assert_eq!(visibility.closed_ids(), ["log"]);
    }

    #[test]
    fn persisted_layouts_drop_the_retired_settings_panel() {
        let panel = |name: &str| {
            PanelState {
                panel_name: name.to_string(),
                children: Vec::new(),
                info: PanelInfo::Panel(serde_json::Value::Null),
            }
        };
        let tabs = |children: Vec<PanelState>| {
            PanelState {
                panel_name: "TabPanel".to_string(),
                children,
                info: PanelInfo::Tabs { active_index: 0 },
            }
        };
        let mut center = PanelState {
            panel_name: "StackPanel".to_string(),
            children: vec![
                tabs(vec![panel("mods"), panel("settings")]),
                tabs(vec![panel("log")]),
            ],
            info: PanelInfo::Stack {
                sizes: vec![px(100.), px(100.)],
                axis:  0,
            },
        };
        prune_removed_panels(&mut center);
        assert!(matches!(&center.info, PanelInfo::Stack { .. }));
        assert_eq!(center.children.len(), 2);
        let first = &center.children[0];
        assert!(matches!(&first.info, PanelInfo::Tabs { .. }));
        assert_eq!(first.children.len(), 1);
        assert_eq!(first.children[0].panel_name, "mods");
    }
}
