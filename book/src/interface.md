# Interface

![The main UKMM interface](images/ui.png) The main UKMM interface

## General Use

The UKMM interface is largely divided into docked, tabbed sections. These can be
moved and resized into whatever arrangement you like (and you can use the Reset
button under the Window menu if you end up not liking it). Let's cover a few of
the most important parts.

Along the very top is the toolbar: the menus on the left, and on the right the
profile pill (with the mod count), a button to show or hide the Log panel (also
under the Window menu), the Settings gear, and the platform indicator. The
window's title bar, drawn by your window manager, carries the app's name. Along
the very bottom is
the status bar: the current profile and any pending change count on the left,
and on the right an update notice if one is available, a warning if the game
dump is not found, and the UKMM version.

### Mods Tab

Most of your real business is done here. Along the top bar of the mods tab you
can switch, add, or manage mod profiles. 

The profile manager opens as a sheet with the profiles listed down the left and
the selected profile's details on the right. Selecting a profile in the list
only previews it — the profile you are editing does not change until you click
**Switch to this profile**. Rename, Duplicate, and Delete act on the profile
you have selected, and the list shows how many mods each profile holds and
which one is in use.

Beneath is a table with all installed mods in the current profile. You can sort
it by name, category, version, etc. by clicking on the respective headers. Mods
can be enabled or disabled using the toggle boxes on their left.

Mods can be dragged and dropped to change their priority order. Hold Shift or
Control to select multiple mods. Right-clicking a mod exposes a few other
options.

No changes made on the mod list take effect until you apply them, which brings
us to…

### Pending Changes Window

Any and all changes made to your mod collection will be queued for application.
When changes are pending, the Pending Changes window will appear in the bottom
right of the screen. 

- If you click Cancel, all changes will be undone and your mod profile will
  revert to its last saved state. 
- If you click Apply, your new mod settings will be saved, and all game files
  affected by the accumulated changes will be preprocessed and merged. (Note:
  This can take some time if very large mods are involved.)

### Info Tab

This is Captain Obvious, here to inform you that the Info tab shows information
about the currently selected mod. There's not a great deal to say about this
except for two potentially noteworthy features:

- **Option Settings**: If you have a mod which includes configurable options,
  the Info tab will show which options are currently enabled. It will also have
  an icon button to change the enabled options. If you change options, those
  changes will be queued in the Pending Changes window per usual.
- **Manifest**: For reference and perhaps debugging, the Info tab will also show
  a manifest listing what files are edited by the current mod. Can potentially
  be useful if tracking down some unexpected mod behavior.

The description and the manifest are both collapsible. The description starts
open, since it is usually what you are looking for; the manifest starts closed,
since it is a long file list. Click either heading to fold it away, and click
again to bring it back.

The description is never cut off: its box takes as much height as the text
needs, and the panel itself scrolls when there is more to read. The panel's
scrollbar fades in when you point at the panel or scroll it, and fades away
once it is left alone, so a paragraph that runs past the bottom edge never
looks like the end of the text.

The Info panel starts with a title card. The mod's picture fills the card, and
the mod's name and version sit over the bottom of it on a dark fade, so the
picture is the first thing you see and the title stays readable over it. A mod
without a picture gets the same card with a faint placeholder instead.

Below it, the panel's details are laid out to fit: the columns stack in a
narrow side panel, and the title card narrows with them rather than squeezing
when the panel is dragged very narrow.

### Install Tab

For convenience, UKMM also includes a file browser tab for quick mod
installation. Use it if you want, or don't; it's up to you. 

## More

- The window itself is translucent. UKMM asks the platform for a frosted
  backdrop: COSMIC's Frosted Glass through `ext-background-effect-v1` (or the
  older KDE blur protocol on compositors that only speak it) on Wayland, the
  native vibrancy effect on macOS, and the acrylic backdrop on Windows. The
  platform owns the effect — on COSMIC it follows the desktop's appearance
  settings, so the window looks like the rest of your desktop. X11 has no
  equivalent, so the window stays opaque there.
- How opaque the window's panels are over that backdrop is a setting:
  **Settings → General → Window opacity**. It defaults to 50%, so half of
  the frosted backdrop shows through the panels. This setting doesn't change
  the opacity of cards, buttons, or text fields.
- Choose a theme under **Settings → General → Theme**.
  **Fluent Dark** is the default: calm neutral surfaces with a blue accent.
  Every blue in it comes from one hue — the accent, selected rows, text
  selection, drag indicators, and chart colors — so a panel reads as one color
  rather than several. The accent is the softer member of that family: primary
  actions stay calm while selection carries the saturation.
  **Fluent Light** is its counterpart on Windows' light neutral surfaces.
  **Material Light** and **Material Dark** paint the same workbench from
  Material 3's baseline palettes: tonal surfaces, a purple primary, and
  rounded corners. Cards use Material's 12 px radius, dialogs 28 px, and a
  selected row takes the primary container's color with its matching text
  color. Where Roboto is installed, the interface uses it.
  **Sheikah Slate** is modelled on the Sheikah Slate from Breath of the Wild:
  a near-black blue ground with a sparse, low-contrast grid behind the chrome,
  squared-off corners, muted stone hairlines between surfaces, and cyan for
  whatever is live — the selected page, the active tab, and the accent on
  buttons.
  **Windows 9x** is the classic desktop: silver surfaces, solid navy selection
  with white text, square corners, and no soft shadows. UKMM's own panels,
  table headers, and field areas carry the era's two-step raised and sunken
  edges, and the mod list's checkboxes are white sunken squares with a navy
  check. Where Tahoma is installed, the interface uses it.
  **System** uses the desktop's light or dark palette and accent where
  available, or a platform preset if they can't be read. It updates as the
  desktop reports appearance changes, without changing UKMM's fonts or window
  opacity setting. The selected theme applies to every UKMM window and is
  remembered between sessions.

  The GPUI frontend uses system fonts throughout; no font files are bundled.
  Each theme names a family with the platform's CJK faces behind it, so a
  family you don't have installed falls back to the system UI font.
- Most of the Packaging tab is self-explanatory if you understand [packaging
  UKMM mods](./mod_format.md).
- Settings is not a docked tab: it opens in its own window from the gear
  button in the toolbar or the Settings item under the Window menu. The window
  has a sidebar with three pages — General, Wii U Config, and Switch Config —
  and shows one page at a time. Most of what you need to know about it goes
  back to [Configuration](setup/configuration.md). Each platform page shows a
  status pill summarizing its game dump setup, and dump paths warn inline
  when they are empty or do not exist.
- On a first run, or when the active platform has no configuration, the GPUI
  frontend opens a full-window setup wizard instead of the workbench. It guides
  you through platform, game files, and deployment, and verifies each selected
  platform before saving its configuration. You can configure Wii U, Switch, or
  both. **Set up later** returns to the workbench without marking setup
  complete. You can run the wizard again from **Help → Setup wizard**.
- The Deploy tab shows your current deployment settings. If you don't have
  automatic deployment turned on, you will need to click the Deploy button here
  to deploy your mods to their final destination. The tab is a compact summary
  of the settings — the deployment method, whether automatic deployment is on,
  and the output folder, which you can click to open.
- The Log tab is pretty much what it says on the tin. If you need to track down
  some error or problem, check here. You can collapse or hide the panel entirely
  with the toggle button in the top toolbar (or the Log item under the Window
  menu). If the default logging information isn't
  enough, you can enable verbose logging in the Help menu. If you don't care
  about performance and *really* need to dig deep, you can try setting the
  environment variable `RUST_LOG=trace`, but be warned, **this is extreme
  logging that will slow down most operations**.
