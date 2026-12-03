# System requirements

UKMM supports Windows 10 or newer, macOS 15 or newer, and current Linux
distributions.

The primary `ukmm` frontend uses GPUI. On Linux, GPUI requires a working
Vulkan loader and driver. Most current desktop distributions provide these by
default, but virtual machines, remote desktops, and older GPUs may not have a
usable Vulkan driver.

Release archives also contain `ukmm-legacy`, the EGUI/OpenGL frontend. On
Linux, run `ukmm-legacy` if `ukmm` does not open a window or reports a Vulkan
initialization error. Both frontends use the same configuration and mod
folders, so they can be used interchangeably.
