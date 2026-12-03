# Installation

Once you have all your prerequisites in order, you can begin to use UKMM.

UKMM's primary `ukmm` binary is self-contained, making installation over 9000
times easier than BCML. Releases also include `ukmm-legacy`, an EGUI/OpenGL
fallback for Linux systems without a usable Vulkan driver.

## Steps

- [Download the latest UKMM release for your operating system from
  GitHub](https://github.com/NiceneNerd/UKMM/releases/latest)
- On Windows, run the MSI installer or extract the ZIP archive.
- On Linux, install the Debian package or extract the tar archive.
- On macOS, open the application bundle or extract the tar archive.
- (Linux archive only) You may need to set the executable bits:
  `chmod +x ./ukmm ./ukmm-legacy`
- Run `ukmm` and follow the first-run setup wizard. You can configure Wii U,
  Switch, or both. You have UKMM ready to go!

## Configuration Storage

By default, UKMM will store your settings and similar data in an appropriate
configuration folder for your platform. On Windows this should be
`%APPDATA%\ukmm` and on Linux `~/.config/ukmm`.

You can alternatively launch UKMM with the `--portable` flag, in which case it
will use a `config` folder next to the UKMM executable.

## 

![See, that wasn't so hard!](../images/that-wasnt-so-hard.gif)
