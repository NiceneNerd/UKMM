# Dumping Your Game

One of the most important (and most lamented) prerequisites for BOTW mod management is to have a copy of your game ROM on your PC. For emulator users (Cemu, Yuzu, or Ryujinx), this is usually already the case, but for console-only players it can be more difficult.

*You must have a modded/hacked console to dump your game.* If you do not have a modded console, you cannot legally acquire a game dump to use with UKMM.

UKMM supports only the latest version of BOTW (1.5.0 on Wii U or 1.6.0 on Switch). Supported formats include:

- Unpacked MLC ![Wii U](../images/u.png) or RomFS ![Switch](../images/nx.png) dump
- ![Wii U](../images/u.png) WUA (aka [ZArchive](https://github.com/Exzap/ZArchive), Cemu-specific)
- Plain NSP or XCI ![Switch](../images/nx.png) packages, with a `prod.keys` file dumped from your Switch

For a packaged Switch dump, select the base package, the v1.6.0 update NSP (unless the base is already updated), any DLC NSPs, and `prod.keys` in the dump settings. You do not need to extract the packages first. NSZ, XCZ, and split XCI files are not supported.

## Dumping Guides

- [Dumping Games - ZeldaMods](https://zeldamods.org/wiki/Help:Dumping_games)
- [Using Dumpling | Cemu Guide](https://cemu.cfw.guide/using-dumpling.html)
- [Switch Dump & Installing Guide - Such Meme, Many Skill's Dumping Ground](https://suchmememanyskill.github.io/guides/switchdumpguide/)
