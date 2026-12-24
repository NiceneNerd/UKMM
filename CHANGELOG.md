# Changelog

All notable changes to UKMM will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

- UKMM caches original mod archives after installation. Reinstall a mod from
  its context menu or with `ukmm reinstall <index>`; its options, enabled state,
  and load order are preserved. Folder installs are not cached.
- The update preference is available in both frontends. Release checks honor
  that preference and choose the highest available version.
- Fixed installing BNPs whose drop logs target actors the mod adds itself
  (e.g. Second Wind, which failed with "File … not in vanilla files").

## [0.20.0-beta.1] 2026-12-22

- The default `ukmm` binary now uses the GPUI frontend: a dock-based workbench
  with a standalone Settings window, a theme picker (Fluent Dark by default,
  Sheikah Slate opt-in), a window opacity setting (shown as 100% and disabled
  where the compositor cannot provide a frosted backdrop), and hover-fade
  scrollbars. The separate `ukmm-legacy` binary provides the EGUI/OpenGL
  frontend as a fallback for systems without a usable Vulkan driver.

**Added**

- Switch dumps can now be read directly from plain NSP/XCI packages. Select a
  base package, update and DLC NSPs, and `prod.keys` in either frontend. UKMM
  applies the highest valid update with its BKTR/AES-CTR-EX patch data and reads
  DLC without extracting the packages. NSZ, XCZ, and split XCI files are not
  supported.
- Zoom setting (UI scale), for making the program bigger or smaller: zoom in
  up to 2x, or out to 0.1x. It is applied on top of your monitor's scale
  settings and stored in the per-frontend UI state (`ui-egui.json`), not in
  `settings.yml`.
  - Localization for this setting was machine-translated. It's probably
    garbage. If you hate it, please help out by submitting a change to it.
- `ukmm --json`: machine-readable output — every session event as one JSON
  line plus a snapshot line per revision (progress messages go to stderr).
- New CLI subcommands covering the full session command surface: `list`,
  `open`, `one-click`, `install-batch`, `enable`/`disable`, `options`, `move`,
  `apply`, `cancel-pending`, `reset-pending`, `add-to-profile`, `profiles`,
  `profile-switch`/`-create`/`-duplicate`/`-rename`/`-delete`, `update-from`,
  `dev-update`, `extract`, `reload`, `import-cemu`, `migrate-bcml`,
  `parse-meta`, `check-updates`, `launch-emulator`, `open-folder`,
  `register-url`, `save-settings`.
- `UKMM_CONFIG_DIR` environment variable to override the config folder
  (useful for tests and portable setups).
- `ukmm options <index>` with no paths now lists the mod's option groups and
  their paths (with the current selection marked); unknown option paths are
  rejected with a list of the valid ones instead of being silently ignored.
- `ukmm update-from` accepts `-m`/`--meta` for legacy update archives, and a
  legacy archive now replaces the mod in place instead of installing a second
  copy.
- The user book now documents the command-line interface (`book/src/cli.md`).

**Changed**

- Enable/disable, reorder, option changes, send-to-profile, dev update, mod
  update, and uninstall now save the profile immediately, so the change
  survives a restart even if you never Apply.
- Saving settings now wipes the old deploy output **before** saving and treats
  a failed wipe as an error: if the old output could not be removed, the new
  settings are not saved (previously the save silently continued with a stale
  merged output left behind).
- Changing the storage folder no longer moves existing mods/profiles; a
  warning is logged instead.
- The UI language moved out of `settings.yml` into the per-frontend UI state
  file (`ui-egui.json` in the config folder; `settings.yml` is now format v2).
  Existing settings are migrated automatically on first launch.
- The command-line interface was rewritten on the same application layer as
  the GUI (`uk-app`'s session), now living in the `uk-cli` crate; installing
  via CLI enables the mod and merges immediately, as before.
- CLI mod indices (e.g. `ukmm uninstall 1`) are now 1-based, matching the
  numbering printed by `list` (previously the positional index was 0-based
  while the list was 1-based).
- Changed scaling behavior: the app no longer forces a 1.0 scale on Wayland;
  it now follows the desktop environment scale everywhere, with the zoom
  setting applied on top.
- Added Arabic font fallback to both frontends.

**Fixed**

- A full remerge now stages deleted files for removal from Copy/HardLink deploy
  output, so disabling a mod and remerging no longer leaves its old files deployed.
- Older BNPs that use `rules.txt` and contain only conversion logs are recognized
  and converted instead of being rejected as invalid ZIP files.
- Older BNPs packaged with a `.7z` extension are recognized as BNPs, so their
  conversion logs are applied and every SARC is inflated with the base game's
  files. Previously they went through the legacy converter, which ignored the
  logs and left partial packs that broke the game.
- A corrupt base game SARC now fails BNP conversion instead of silently leaving
  the mod pack uninflated.
- Extracting a packed UKMM mod now decompresses resources with UKMM's Zstandard
  dictionary, matching the packer and normal mod reader.
- Applying or remerging a fresh profile no longer fails when its merged folder has
  not been created yet.
- Merging messages preserves the MSBT label-group count instead of replacing it
  with the entry count.
- Deleted entries in merge collections no longer truncate owned iteration or count as
  live values during lookup. Map lookups that restore a deleted entry now make it live
  again.
- Merging loads stock resources only from the location selected by the vanilla
  file map. A broken mapped resource fails instead of substituting another
  vanilla copy or treating a mod diff as the stock base.
- An unreadable or corrupt resource in an installed mod now fails the merge with
  the resource and mod identified instead of being treated as absent.
- Adding a mod to another profile now keeps the mod's options and whether it
  is enabled. Adding a mod the profile already has is no longer an error.
- Converting a BNP now inflates every SARC in it with the base game's files,
  not just the ones listed in `logs/packs.json`. BNPs that leave a SARC out of
  the pack log kept a stripped pack, which could leave the game broken.
- Disabling an option in a mod no longer leaves the option's files in the
  deploy output. The files are removed the next time the changes are applied,
  without needing a full re-merge.
- Deploying no longer discards the pending staged files from the Pending
  Changes tracking (deploy only copies the merged output; it does not merge).
- Interactive CLI `uninstall` no longer applied an empty change set (the mod
  list was shadowed before use).
- The dump endianness for unpacked game dumps is now derived from the selected
  platform (Wii U = big endian, Switch = little endian) instead of guessing
  from the folder name, so a Switch dump under a folder named `content` is no
  longer misdetected.
- Startup no longer aborts when a mod archive cannot be opened or a profile's
  `profile.yml` cannot be read or parsed. UKMM skips the archive with a warning;
  the profile loads empty with a warning.
- Fixed game dump validation only checking the base game folder. UKMM now
  fails to save your settings if any of the content/update/DLC paths is
  wrong, not just the first one.
- Fixed importing BNPs with languages that your dump doesn't have.
- Fixed finding the Cemu settings file when using a portable install of Cemu.
- Security: bumped `zip` to 9.9.0 and `rustls` to 0.23.46. The minimum
  supported Rust version is now 1.92.

## [0.17.4] 2026-12-24 Merry Christmas, Reinstall Your Mods

Note that this update will likely pop up for users of 0.20.0-beta.1 - this is
because, as of this writing, 0.20.0-beta.1 serves the most recent update, not the
highest version. If you are on 0.20.0-beta.1, you may wish to stay there until its
changes are ready for the standard beta releases.

Among other things, this update aims to provide a more holistic approach to app zoom
scaling. It should now always respond to your monitor's scaling settings, plus
a new setting to apply app-specific scaling *on top of* your monitor's scaling.

Note that this update also adds a mod archive cache, which will contain nothing.
You don't need to reinstall your mods on this version, but it is a good idea to,
because it will make fixing your mods when 0.18.0 comes out *really easy*.

**Added**

- Zoom setting, for making the program bigger or smaller. Can be zoomed in up to 2x,
  or zoomed out up to 10x (for Steam Deck users, in case egui still sets default
  scaling to 10.0)
  - Localization for this setting was machine-translated. It's probably garbage. If
    you hate it, please help out by submitting a change to it.
- The Update Check setting has finally been added. It always existed as a setting in
  the config file, but now you can finally change it in the settings tab! Note that
  I didn't generate localization for this setting, because I couldn't figure out
  how to word the translation request in a way where I was sure that it would be
  understandable in the language it was translating to. Sorry about that.
  - Pro tip: If you are getting bugged by updates, and you don't want them, set
    your Update Preference to None. You'll stop getting update popups!
- Mod archive cache: Whenever you install a mod, it's first copied to UKMM internal
  storage before being converted. If a future update says you installed the mod with
  an old version, just right-click on the mod and select to reinstall. It will
  rebuild the mod from the original archive, so you don't have to go searching the
  internet for it again!
  - On this branch, reinstalling preserves enabled options, enabled state, and
    load order.
- Switch NSP/XCI support! Adapted from `gui2` using Rust `libhac`, you can now
  specify NSP/XCI files for your Switch dumps instead of unpacked RomFS

**Changed**

- Changed scaling behavior. App no longer blanket scales to 1.0 on Wayland, now
  it scales by desktop environment scale in all DEs

**Fixed**

- Converting a BNP now inflates every SARC in it with the base game's files,
  not just the ones listed in `logs/packs.json`. BNPs that leave a SARC out of
  the pack log kept a stripped pack, which could leave the game broken.
- Fixed game dump validation only working for the base game folder. UKMM will now
  fail to save your settings if any of your paths is wrong, not just the first one.
- Fixed importing BNPs with languages that your dump doesn't have.
- Fixed not being able to scroll the mod list when dragging mods.
- Updated zip reader to latest version (this solves some security issues but doesn't
  really change anything about the program functionality)
- Updated rustls to latest version (this solves some security issues but doesn't
  really change anything about the program functionality)
  - rustls governs UKMM's ability to handle One-Click mods. This should work fine
    still, but since browsers refuse to send One-Click links to my computer's MIME
    handler, I can't completely test this. Running the command that the browser
    *should* run works fine, though, so I assume people with browsers that aren't
    throwing tantrums should still be able to use One-Click links just fine.
- Fixed finding the Cemu settings file when using a portable install of Cemu
- Fixed pre-release opt-in checks so that UKMM won't ask you to update to a
  pre-release if your settings indicate you don't want them
- Disabling a mod option no longer leaves any files from that option inside the
  merge location, so you no longer have to Tools -> Refresh merge when disabling
  options sometimes
- All SARCs are now inflated during BNP conversion, not just those that are in the
  SARC log. This mirrors BCML's behavior of *completely ignoring the SARC log*, and
  should fix installation of several mods that were made by hand to take advantage
  of that quirk.

## [0.17.3] 2026-11-05

**Fixed**

- Fixed RSTB calculations that I broke in 0.17.2. Whoops!

## [0.17.2] 2026-11-04

**Added**

- Mod list filter! Type something in the box, filter your mods.

**Changed**

- Expanded drag-and-drop BNP detection to include decompressed folders
- Reworded "Open mod" to "Install mod" in the File dropdown for clarity
  (English only)
- No longer strips DLC identifier when sourcing files from a game dump when
  installing mods from BNP files. (In plain English: allows BNP installations
  to find files in your game dumps. Mods probably didn't install correctly
  without this. You probably want to reinstall all the mods you installed from
  BNPs, just to be sure they're not missing any data)
- Updated the GUI to modern egui
  - Known issue: Dragging mods no longer shows the mods you're dragging. They still
    get dragged, though, so this is only a visual change. I wanted to fix this
    before release, but the macOS version won't work with the previous version of
    egui anymore, so this is what we get, for now

**Fixed**

- Updated ARM64 build flags, so the program will build on macOS higher than 14
  - Thanks @emiyl and @hstriepe
- Fixes shift-selecting multiple mods when mods are filtered or not sorted by
  priority
- Fixed Cemu importer setting the wrong path to the graphics pack folder on Windows
  for non-portable installs
- Fixed installing extracted non-bnp mods directly from folder
- Fixed mod list sorting not persisting between program sessions
- Fixed (via roead) an error where mods with strings longer than 598 bytes in an
  AAMP file would fail to install
- Fixed RSTB calculating wrong values for terrain files
- Fixed RSTB calculating wrong values for mubin (map) files

## [0.17.1] 2026-07-01

**Added**

- Added experimental support for converting map-mod bnps when dlc is not installed

**Changed**

- Cleaned up Cemu importer code a bit. Should be slightly faster and less prone
  to running in circles in rare cases when looking for/reading the title list cache
- Replaced several bare unwraps with custom panic messages. It's still not the most
  clear, but it's better than "called Option::unwrap() on a None value"
- Made RSTB calculation not fail if AI Programs got a little wonky
  - This is technically not a fix, because it's just allowing "broken" AI Programs
    through. The AI Programs in question are ones where the merger adds values, but
    doesn't delete any that should be deleted. This is technically a bug, but fixing
    it would require a breaking change. Since the AI Programs don't cause unintended
    behavior in the game, I'm letting this one go for now, and will fix it when I
    eventually rewrite *every* merger (or at least most of them)

**Fixed**

- Fixed the Open Emulator button on Windows... again...
  - Will probably need to tweak it further in a future patch, so that people who
    don't use any CLI switches don't have issues with possible spaces in the paths
- Make ZArchive opening panic-safe and validate archives on load
  - Thanks @emiyl

## [0.17.0-1] 2026-04-10

This release is a hotfix for 0.17.0, which fixes conversions from the old pending
deployment log format to the new one.

**Fixed**

- Fixed a crash on program bootup, related to path traversal when converting
  old pending logs to new ones when the old logs contain an empty path

## [0.17.0] - 2026-04-09

This release includes multiple *breaking changes* to the UKMM mod format. This means
that you will need to reinstall and/or repackage all existing UKMM mods that edit
map files or AnimSeq ("animation sequence," or bas) files, to avoid errors.

**Added**

- MainField Static merger. Fixes various issues with installing bnps that edit
  the file, including the disappearance of safe zones around the game world
  - This is a breaking change. Any mod that edits Map/MainField/Static.smubin
    will need to be reinstalled from a loose file or bnp package.
- New AnimSeq merger. Runs on highest-priority-wins rules, to avoid as many issues
  as possible. Compatibility patches should be made for animation-changing mods.
  Also contains several checks for AnimSeq files to ensure they are not missing data
  or crash due to cyclic or index-out-of-bounds errors.
  - This is a breaking change. Any mod that edits any Actor/AS/<some_name>.bas file
    will need to be reinstalled from a loose file or bnp package.
- Support for mods packaged as rar files
- Thanks @Clonephaze for 2 new features:
  - Russian, Japanese, Korean, Arabic, Viet localization. All of these were done
    with AI, so if you don't like the translations, feel free to open a PR
    - Note: Localization is the only thing AI will ever be used for in this project
  - UI breadcrumbs, for pointing the user toward the settings tab, if they somehow
    miss the intro dialog popup

**Changed**

- Changed cemu settings importer to populate the emulator executable path with
  a path that will boot directly into BotW, skipping the game list, if the dump
  is in the unpacked format. Otherwise, it will populate it with a path that will
  open cemu to the game list
- Added quotes to the executable command on Windows or when the path has spaces in
  it, to ensure that Powershell doesn't vomit all over a completely valid path
- Rewrote the file subsystem. Files will now only be searched for once, in the
  exact location they're supposed to be located at
- Logs have been cleaned up considerably. Only one log file will be used, and it
  will only store info from the current or most recent session. Various changes have
  been made to reduce the amount of unnecessary log spam
- Added context to unwraps during merging, in case they fail
- Added context to various bnp map rebuild operations, in case they fail
- Set top-level error message to tell the user to expand the details, so that people
  stop thinking that all errors are the same error just because the top-level message
  is the same
- Better support for detecting meta information for 7z and rar packaged mods
- Better support for detecting mod root directories for zip, 7z, and rar mods
- Made missing loc keys pull from English instead of displaying the loc key, itself.
  - This will become more important as I try to replace further messages, like error
    messages, with localized strings. ETA on that is TBD.
- Changed intro dialog window write-up, for more clarity on first usage or when
  settings have not yet been set
  - Thanks @Clonephaze
- Gracefully handle IPC socket claim errors. Allows multiple instances of UKMM to
  run at the same time, though I'm not sure why you'd ever want to do that

**Fixed**

- Fixed profile validation when dual-booting multiple operating systems, where
  both systems are reading from the same effective storage folder. For example,
  if Windows reads from %LocalAppData%/ukmm, and another operating system has
  a symbolic link to read from that same folder, then UKMM will reconstruct mod
  paths on boot, to ensure that you can properly merge from both systems
- Fixed the program displaying at the wrong DPI when using Wayland, e.g. on steamOS
- Reordered bnp map conversions, so modifications apply to the right map instances
- Made sure DeleteSets actually deleted the things marked for deletion. Whoops!
  Fixes various merge errors in BoneControl, ActorLink, and other files
- Fixed copy mode trying to copy folders using code for copying files
- Fixed hard link mode trying to hard link folders
- Fixed how partial deployment determines if a file is changed, so that only files
  that were actually changed are updated
- Fixes a rare error where some files with no header in their format would be
  recognized as byml files instead of binary
- Fixed various deployment errors, reimplemented partial deployment
- Fixed egui assertion failures in debug mode caused by invalid widget sizes
  (NaN or negative values). All size values passed to egui are now validated
  to ensure they are finite and non-negative

## [0.16.0] - 2025-01-27

This release includes a *breaking change* to the UKMM mod format, specifically to
the merging of the LevelSensor.sbyml file. This means that you will need to
reinstall and/or repackage all existing UKMM mods that edit that file, to avoid
errors. The file is located inside Bootup.pack, so it may not be obvious from the
Info tab.

**Changed**

- Made the Deploy button always visible, so that you don't need to remerge to deploy
  when auto deploy is turned on, e.g. when switching profiles. Auto deploy still
  works as before, where you don't need to click the button unless it gives you a
  message telling you to.
- Set logger file at program open, to avoid initializing it twice

**Fixed**

- Fixed an error with the --debug switch that would cause the app to crash. If you
  want to view debug strings, you still need to use the Log Levels dropdown in the
  Log tab
- Fixed an error with merging LevelSensor.sbyml which would cause scaled enemies
  to spawn out of order if new enemy actors were added to an existing species
  - This is a breaking change to the format of LevelSensor.byml inside Bootup.pack,
  and any mods that edit this file will need to be reinstalled
- Fixed the Open Emulator button on Windows. Again. Fourth time, now? Please kill me
- Fixed multiple errors that would cause UKMM to fail to boot if the storage folders
  were tampered with since the last time UKMM booted. It's still a bad idea to do so
  because your load order may remove some mods, or have some mods out of order, but
  at least UKMM will boot under those conditions

## [0.15.3] - 2025-01-17

Special Mipha's Grace beta release edition

**Added**

- Added extra context to profile initialization errors
- Multiple language localization! Currently supported languages are: English,
  Dutch, French, German, Italian, and Simplified Chinese. Spanish and Russian
  are on the way.
  - Looking for translators to translate: Japanese, Korean

**Changed**

- When a mod is installed in the wrong mode (i.e. a WiiU mod in Switch mode or
  a Switch mod in WiiU mode) the error message will now be more straightforward
- When installing a mod with no metadata, the message will be more clear, and the
  archive name will be put in the mod name field by default

**Fixed**

- Fixed a crash that could occur if you loaded a profile that you had duplicated,
  and hadn't restarted ukmm since you'd done that duplication
- Fixed an error with installing bnps that had deepmerge logs so large that they
  had to be stored as text (looking at you, Miss Graceful Fish...)

## [0.15.2] - 2025-01-02

**Fixed**

- Fixed Cemu settings importer on Linux
- Fixed Copy mode deployment sometimes attempting to use file copier to copy folders
- Fixed a regression that caused bnps that added new actors to crash
- Fixed Open Emulator button not opening emulator properly on Windows

## [0.15.1] - 2024-12-01

**Added**

- Added Deploy Layout settings option, to give more control over deploy output
  location
- Added extra context to various BNP conversion errors
- Added option to install unpacked loose file mods via rules.txt

**Changed**

- Reworked RSTB calculation, for more efficient file sizes and fewer panic moons
- Reworked deployment, to better support Switch emulators
- Reworked deployment config validation, to ensure you don't accidentally leave
  behind a bunch of useless links or files when the effective output location changes
- Updated tooltip for deploy method, to give more clarity inside the app
- Enabled vertical scrolling in package dependency window, for long mod lists

**Fixed**

- Fixed mods that include multiple occurrences of the same option in their bnp
  throwing errors on trying to add those options to the UKMM zip
- Fixed merging CDungeon/Static.smubin, fixes warping in over a chasm and
  repeatedly dying in one of the DLC shrines
- Fixed a bug where Copy mode on Windows did not copy files
- Fixed various (but not all) errors when importing improperly-made BCML mods,
  related to mod authors adding diff logs for files with no vanilla counterpart
- Fixed various bugs related to BCML migration
- Fixed a rare bug where a mod might not be properly marked for merging
- Fixed a bug where some mods that were part of a profile could not be reinstalled
  after deleting that profile
- Fixed Cemu settings import
- Fixed a bug where mods with text changes may not apply those changes, depending
  on the language chosen in the settings and what languages other mods contained
- Fixed a bug where a different language than the one chosen in the settings would
  be used for the final merge, when mods contained too many languages

## [0.15.0] - 2024-08-29

This release is fairly significant and includes *multiple breaking changes* to
the UKMM mod format. This means there is a *high likelihood* that you will need to
reinstall and/or repackage existing UKMM mods to avoid errors. Ideally, this
should be the last breaking release before stabilization.

**Added**

- Added support for new Cemu config paths
- Experimental support for arm64 macOS
- Added support for complex emulator command lines

**Changed**

- Switched to symlink deployment by default for Cemu
- Minor performance improvements

**Fixed**

- Fixed settings refresh after BCML migration
- Fixed broken symlink on switching profiles
- Fixed issues with language differences in text merging
- Fixed issues with StatusEffectList and LevelSensor mergers. **This is a
  breaking change which requires reinstalling mods which modify StatusEffectList
  or LevelSensor.**
- Reverted msyt version to fix BNP compatibility. **This is a reversion of an
  unintentional breaking change in the last release. It will require
  reinstalling mods which modify game texts.**

**Removed**

- Removed merging for actor recipes (`.brecipe`). Diffs will be stored whole and
  merging will simply overwrite with the highest priority. **This is a breaking
  change which requires reinstalling all mods which modify recipe files.**

## [0.13.0] - 2024-07-28

**Added**

- Added full GameBanana 1-click and "open mod with UKMM" support
- Added Refresh button to file picker
- Added specific error about mods made with old roead versions

**Fixed**

- Fixed crash when reopening tabs closed by their buttons
- Fixed rare race condition with mod packaging

**Removed**

- Removed everything related to the mod editor tool, which will probably never
  be finished

## [0.12.1] - 2024-07-04

**Added**

- Added `cargo dist` integration to provide simpler install and update methods

**Fixed**

- Restored missing Package button to Window menu
- Fixed option descriptions not showing on multiple choice
- Fixed misidentification of Switch BNPs with a `rules.txt` as Wii U mods


## [0.12.0]

**Added**

- Added experimental "binary override," as-is storage of technically invalid
  resources for mods which work despite minor "errors"

**Changed**

- Completely reworked logger using `egui_logger`, hopefully more performant and
  maintainable
- Switched some `Arc`s to `Rc`s where possible

## [0.11.1]

**Changed**

- Stopped caching open directory contents so the file picker is accurate after
  the app restarts

**Fixed**

- Fixed serious issues with reinflating BNPs with options
- Fixed parsing numeric strings in BCML 2.*x* `deepmerge.yml` files

## [0.11.0]

**Added**

- Added update mod button for developers
- Added GUI error message for startup panics

**Changed**

- Switched back from a custom fork of egui to the latest official version.
  This brings some minor unwanted UI changes, but nothing, I think, that
  affects anything functionally.

**Fixed**

- Fixed possible errors with missing game languages

## [0.10.1]

**Added**

- Added open folder buttons to tool menu
- Added button to open emulator per-deployment config

**Changed**

- Use dictionary for ZSTD compression

**Fixed**

- Fixed missing `AocMainField.pack` in some map mods
- Minor patches to gamedata handling

## [0.10.0]

**Added**

- Added button to extract mods back into full files (graphic pack/RomFS)
- Added mod API versioning to better handle format changes across versions

**Changed**

- **Breaking change**: Updated to the newest version of roead, which supports
  BYML versions 5-7. This means *all mods that edit BYML files* may need to be
  reinstalled, which is perhaps a majority of mods. (The good news is this will
  make TotK support easier to add in the future.)
- Updated to work on the stable Rust compiler, nightly no longer required.

**Fixed**

- Fixed "no base or DLC content folder" on some Switch mods
- Fixed panic parsing map logs with deletions in BNPs
- Fixed weird gamedata flag issue on some BNPs
- Updated RSTB library to fix mystery panics

## [0.9.0]

**Added**

- Added "Send to Profile" option for mods

**Changed**

- **Breaking change**: Deeper model data merging. This is a *breaking change*
  which will require reinstalling all mods that edit model lists (`.bmodellist`).
- Specially flag nested lookup error
- Even more workarounds for malformed recipe/drop table files

**Fixed**
- Fix BFARC and BLARC merging new files
- Removed almost all possible panics in content merging

## [0.8.2]

**Changed**

- Workaround for mods with incorrect drop or recipe `ColumnNum` values
- Workaround for mods with incorrect drop/recipe numbered names (e.g. `ItemNum001`)
- Queue errors for end of batch install
- More error details, especially to identify mods in batch operations
- Clearer "no base version" error

**Fixed**

- Hacky fix for low Switch RSTB values

## [0.8.1]

## Fixed

- Temporarily disabled complex RSTB estimates to fix crashes
- Fixed issue with handling empty `AocMainField.pack`

## [0.8.0]

**Added**

- Added CLI package command (@ArchLeaders)
- Added support for updating mods with newer versions
- Added indicator for current platform on top menu
- Added Shift-Click mod range selection

**Changed**

- Reject keyboard input under modals
- **Breaking change**: Reworked CookData merger (@GingerAvalanche).
  This will require reinstalling any mods that modify `CookData.sbyml`.
- Improved some warnings
- Ignore `AocMainField.pack` when converting BNPs
- Tolerate bad BNP version fields

**Fixed**

- Fixed panics when iterating corrupted SARCs
- Fixed default scale on Steam Deck
- Fixed GUI flag handling
- Fixed older macOS (<12) support
- Fixed packaging the contents of handled SARCs separately
- Fixed loading nested files with WUA dump

## [0.7.1]

**Changed**

- Automatically enable new mods
- Catch panic errors on manual threads

**Fixed**

- Fixed running GUI with args
- Fixed default dock/tab settings

**Removed**

- Removed "Unpack mods" setting

## [0.7.0]

**Added**

- Added drag-and-drop installation
- Now saves tab/dock layout

**Changed**

- **Breaking Change**: Make BFARC files mergeable. All mods which edit UI game
  fonts will need to be reinstalled.
- Ignore invalid gamedata flags
- Switch to folder selector for Cemu

**Fixed**

- Fixed updater
- Fixed parsing `meta.yml` for autofill
- Fixed CLI on Windows (closes #62)

## [0.6.0] - 2023-03-10

**Added**

- Added meta autofill when packaging source contains meta file
- Added setting to control system 7z
- Added macOS release

**Changed**

- Skip copying mod on install if already stored from another profile
- More error details with `anyhow_ext`

**Fixed**

- Fixed profile corruption when uninstalling a mod used by multiple profiles
- Fixed thumbnail compression issue with unpack mods setting
- Fixed unpacked ROM optional DLC folder check
- Fixed font loading on macOS and certain Linux distros
- Experimental fix for BNPs with `UNDERRIDE_CONST` in drop logs

## [0.5.0] - 2023-03-02

**Added**

- Added mod preview image packaging. You can include a preview image in a mod by
  placing it in the root folder and naming it `thumb.jpg` or similar (all
  options listed in docs).
- Added more error details

**Changed**

- _[Breaking change]_ Made BLARCs mergeable. All mods which contain
  `Bootup.pack` will need to be repackaged/reinstalled.
- Ignore zero byte when processing mods
- Further improved mod filename sanitation
- Switched to safe error for potential issues with BNP text logs
- Updated roead for macOS support progress
- Various UI tweaks (courtesy of ArchLeaders)

**Fixed**

- Fixed handling `required` field for BNP options
- Fixed BCML settings path on Windows
- Fixed parsing empty dump folder settings in BCML migration
- Minor fixes to logging

## [0.4.0] - 2023-02-27

**Added**

- Added "Reset Pending" option to menu
- Added experimental BCML migration tool
- Added log file and panic details

**Changed**

- Moved `rules.txt` setting to deployment config
- Improved message pack processing to report the paths of problem files and
  filter for only MSBTs (should fix Zelda's Ballad compatibility)

**Fixed**

- Exclude bootup language packs from BNP pack converter to solve cross-region
  issues
- Fixed panic on zero-length mod files
- Fixed cross-region bootup language pack deployment

## [0.3.1] - 2023-02-22

**Changed**

- Default to portable storage folder in portable mode
- Clear resource cache on settings change
- Update deps to improve binary size

**Fixed**

- Fixed missing non-US languages in nested SARC map

## [0.3.0] - 2023-02-19

**Added**

- Added experimental updater
- Added support for BCML 2.x BNPs
- Added basic cross-region language support

**Changed**

- Strip and compress release builds

## [0.2.6] - 2023-02-15

**Added**

- Added GitHub workflow for potential Steam Deck support

**Changed**

- Improve editor UI file tree
- Implement `NamedEnumerate` for slight perf boost
- Added scrolling to options selection dialog

**Fixed**

- Fixed crash from bad damage param RSTB
- Fixed missing parent folder with BNP logs
- Fixed `required` field parsing for BNP mod options
- Matching fix for certain AS nodes
- Fixed max width for busy dialog
- Fixed edit UI for `ElementParams`
- Fixed font loading on Linux

## [0.2.5] - 2023-02-11

**Added**

- More mod categories
- Install multiple mods at once

**Fixed**

- Fixed parent folder creation for BNP SARCs
- Fixed portable mode flag
- Statically link OpenSSL for Steam Deck support
- Fixed SARC inflation for BNP options
- Fixed repeated None radio for mod options

**Changed**

- Show BNPs in file browser
- Support reading UKMM ZIPs with compressed metadata
- Updated roead for more flexible param types
- More error details for some content

## [0.2.4] - 2023-02-09

**Added**

- Added welcome/changelog popup on new version

**Fixed**

- Fixed BNP SARC inflation for edge cases
- Fixed issue with optional BNP option fields
- Fixed platform detection for "graphic pack" mods
- Fixed AI program serialization
- Fixed illegitimate RSTB entries causing crashes in-game (probably fixing #23)

**Changed**

- Significant pointless changes to AS merger
- Fixed mod meta issues by switching to YAML
- Modified progress message to improve performance

## [0.2.3] - 2023-02-02

**Added**

- More docs
- Cross-platform mods (experimental)
- Initial theme support

## [0.2.2] - 2023-02-01

**Added**

- Added required setting for option groups
- Added support for converting BNP options

**Fixed**

- Fixed BNP conversion missing dump reference
- Fixed mod option descriptions
- Updated roead to fix SARC debugging
- Fixed BNP SARC inflation (partially fixes #23)

**Changed**

- Added alignment to SARC info

## [0.2.1] - 2023-01-30

**Changed**

- Fixed mod option default display
- Fixed problem with delete collection length
- Fixed BNP temp file and improved temp file cleanup
- Fixed some tooltip formatting

## [0.2.0] - 2023-01-28

**Added**

- Readme
- Support for converting and installing BNPs (no option support yet)

**Changed**

- Switched mod versions to semantic version strings
- Fixed various mod option UI limitations
