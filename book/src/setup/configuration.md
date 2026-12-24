# Configuration

When you first run UKMM, the GPUI frontend opens a guided setup wizard. Choose
Wii U, Switch, or both, then enter each selected platform's game dump and
deployment destination. Use the platform checkboxes to choose what to configure;
when both are selected, the **Settings for** tabs switch between their options.
Configuring both platforms is optional; you can set up the other one later by
running the wizard again.

The wizard checks each platform independently. It verifies that the required
dump resources and selected game language are readable, that UKMM can write to
its storage and deployment folders, and that the selected deployment method
works. DLC is optional. If a link method is not available, choose **Use Copy
instead**. When both platforms are configured, choose which one UKMM should use
at startup on the review page.

You can go back without losing your entries, or choose **Set up later** to
configure UKMM through Settings instead. A successful setup verifies what UKMM
can check on your computer; your emulator or console may still require an
activation step of its own.

You can reopen the wizard from **Help → Setup wizard**. The wizard is currently
specific to the GPUI frontend; `ukmm-legacy` uses the Settings tab.

## General Settings

Settings under the General category apply to UKMM as a whole, not specifically
Wii U or Switch mode.

- **Current Mode**: Specifies whether to operate in Wii U or Switch mode. If
  using an emulator, go with the mode of your emulator's platform,[^1] so Wii U
  for Cemu or Switch for Yuzu/Ryujinx.
- **Storage Folder**: Where to store mods, profiles, mod projects, etc. Defaults
  to `~/.local/share/ukmm` on Linux or `%LOCALAPPDATA%\ukmm` on Windows. Make
  sure to change this setting if you want to store mods and merges on a
  different partition or external drive.
- **Unpack Mods**: By default UKMM stores mods as ZIP files with ZSTD
  compression. Turn on this option to unpack and decompress them instead,
  potentially improving performance at the cost of disk space.
- **Show Changelog**: Whether to show a changelog after UKMM updates. Simple
  enough, right?
- **Update Preference**: Choose **None**, **Stable**, or **Beta** to control
  which releases UKMM offers. **Beta** includes prereleases.

## Platform-Specific Settings

Most other settings apply independently to Switch or Wii U mode. The simplest of
these is below:

- **Language**: The language and region matching your game dump and play
  settings. If you for any reason do not set this correctly, you will probably
  not see any of changes any of your mods make to in-game text (dialogue, item
  descriptions, etc.).

The rest of the platform-specific settings will be covered in more detail in
the next two sections.

---

[^1]: Should I really have to specify this? Probably not. Does *someone
somewhere* need me to? Yes.
