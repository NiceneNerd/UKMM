//! Actions used by the workbench menus and keyboard shortcuts.

use gpui_kit::{App, KeyBinding};

gpui_kit::actions!(uk_gpui, [
    OpenFile,
    Exit,
    RefreshMerge,
    ResetPending,
    OpenConfigFolder,
    OpenStorageFolder,
    OpenDeployFolder,
    ResetWindow,
    ToggleMods,
    TogglePackage,
    ToggleSettings,
    ToggleInfo,
    ToggleInstall,
    ToggleDeploy,
    ToggleLog,
    OpenDocumentation,
    RunSetupWizard,
    ShowAbout,
    CloseMenu,
]);

/// Binds the workbench's common commands to the primary modifier. In GPUI, `cmd`
/// is Command on macOS and Control elsewhere.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-o", OpenFile, None),
        KeyBinding::new("cmd-q", Exit, None),
        KeyBinding::new("cmd-r", RefreshMerge, None),
        KeyBinding::new("cmd-shift-r", ResetPending, None),
        KeyBinding::new("cmd-0", ResetWindow, None),
        KeyBinding::new("cmd-1", ToggleMods, None),
        KeyBinding::new("cmd-2", TogglePackage, None),
        KeyBinding::new("cmd-3", ToggleSettings, None),
        KeyBinding::new("cmd-4", ToggleInfo, None),
        KeyBinding::new("cmd-5", ToggleInstall, None),
        KeyBinding::new("cmd-6", ToggleDeploy, None),
        KeyBinding::new("cmd-7", ToggleLog, None),
        // Escape closes an open menu while focus is inside the menu bar.
        KeyBinding::new("escape", CloseMenu, Some("MenuBar")),
    ]);
}
