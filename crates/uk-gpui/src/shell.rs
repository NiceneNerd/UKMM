//! Construction of the GPUI workbench shell.

use std::path::PathBuf;

use gpui_kit::{
    App as GpuApp, AppContext, Entity, Window,
    component::dock::{DockSkin, PanelStyle},
};

use crate::{
    actions,
    app::{App as WorkbenchApp, AppParts as WorkbenchAppParts},
    language::LanguagePicker,
    localization::Localizer,
    package::PackageUi,
    panels::{self, PanelParts, PanelVisibility},
    session::{Bridge, SessionView},
    state,
};

/// Builds the dock, shared session view, and root application entity.
pub fn open(
    bridge: Bridge,
    state_path: PathBuf,
    window: &mut Window,
    cx: &mut GpuApp,
) -> Entity<WorkbenchApp> {
    actions::bind_keys(cx);

    let settings_lang = bridge.session.core().settings().lang;
    let ui = state::load_seeded(&state_path, settings_lang);
    let localizer = cx.new(|_| Localizer::new(ui.lang));
    let language = cx.new(|cx| LanguagePicker::new(ui.lang, cx));
    let visibility = cx.new(|_| PanelVisibility::from_closed(ui.closed_panels.clone()));

    let snapshot = bridge.session.snapshot();
    let view = cx.new(|_| SessionView::new(snapshot));
    let package = cx.new(|cx| {
        PackageUi::new(
            view.clone(),
            localizer.clone(),
            bridge.session.clone(),
            window,
            cx,
        )
    });
    let panel_parts = PanelParts {
        view: view.clone(),
        localizer: localizer.clone(),
        visibility: visibility.clone(),
        session: bridge.session.clone(),
        package: package.clone(),
    };

    panels::register(cx, &panel_parts);
    let (dock, skin) = DockSkin::dock_area("main", Some(1), window, cx);
    skin.set_panel_style(PanelStyle::TabBar, cx);
    skin.set_close_button_visible(true, cx);

    cx.new(|cx| {
        WorkbenchApp::new(
            bridge,
            WorkbenchAppParts {
                view,
                localizer,
                visibility,
                dock,
                language,
                package,
                ui,
                state_path,
            },
            window,
            cx,
        )
    })
}
