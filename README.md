<h1 align="center">Imperialism II on full display.</h1>
<h2 align="center">Pun intended.</h2>

<img src="docs/images/map-imp2plus-builder.webp" width="100%" alt="Imperialism II with Imp2Plus in fullscreen: the map around Madrid fills a screen of 1920 by 1080 pixels, and the panel for the selected builder shows the available lumber and cast iron">

# Imp2Plus

Imperialism II forces your monitor to a lower resolution, 800x600. This unofficial patch forces the game to
the resolution your monitor is set to.

| Original: 800x600 | Imp2Plus: 1920x1080 |
| --- | --- |
| <img src="docs/images/map-original.webp" width="335" alt="The main map filling a display of 800 by 600 pixels, with the south of Sweden around Stockholm"> | <img src="docs/images/map-imp2plus-wide.webp" width="447" alt="The same map filling a screen of 1920 by 1080 pixels, with the land and sea around Stockholm in view as far as London and Florence"> |

## Features

- The map fills the whole screen.
- The builder's panel shows the construction materials you have available, lumber and cast iron.
- The host of a multiplayer game sees all addresses that guests can use.
  [Each one is checked](documentation/multiplayer.md#how-the-addresses-are-checked) first.
- The patcher checks whether a DLL that the game needs is missing, and explains how to get it.
- Imp2Plus writes a log, which helps to find the cause of a problem. See [Report a problem](#report-a-problem).

## Bug fixes

These are bugs in the original game or in the GOG release:

- The game no longer crashes when the map opens on PCs where Windows' Data Execution Prevention (DEP) is on for
  all programs.
- The game no longer shows a tiny or cut-off picture on PCs where Windows doesn't offer 800x600.
- The game no longer minimises itself when another program takes the focus, even for a moment. It stays on
  screen, also behind the window of another program.
- The host of a multiplayer game sees the PC's address on the local network. The game could show only the address
  of a virtual network or the external one instead.
- Players can join a multiplayer game when a router is wrong about its own address, for example because it is
  behind the provider's router. The game found no games to join then, even between two PCs in the same house. All
  players need Imp2Plus for this.
- The map's own music starts when the map opens. The menu's music could go on for up to two minutes.
- Battle music no longer plays on the map, and the music for a lost game no longer follows a won battle.
- The game no longer keeps a processor core busy while it waits for you.
- The game no longer warns about low disk space when there is plenty.
- Units that attack facing left are drawn completely. The game cuts off their left edge, such as the tip of a
  spear.

The [list of known bugs](documentation/known-problems.md) also has those that Imp2Plus doesn't fix.

## Install

You need the GOG release of the game. Download `Imperialism2Plus.exe` from the
[latest release](https://github.com/jjalexander/Imp2Plus/releases/latest), put it in the game folder and
double-click it. It is not code-signed, so Windows may show a warning.

To update, close the game, replace the old `Imperialism2Plus.exe` with the new one and double-click it.

To remove the patch, open a command line in the game folder and run:

```
.\Imperialism2Plus uninstall
```

Tested on Windows 11 only.

## Report a problem

[Open an issue](https://github.com/jjalexander/Imp2Plus/issues/new?template=problem.yml) and attach the file
`Imp2Plus-log.txt`. It is in the game folder, next to `Imperialism II.exe`. If Windows doesn't let the game write
there, it is in `%LOCALAPPDATA%\Imp2Plus`: press Windows+R, enter that and press Enter.

The log stays on your PC; Imp2Plus never sends it anywhere. It says when you played, which screens and turns the game
showed, its settings, what went wrong, and which Windows, graphics card, monitors and additional DLLs, such as
overlays, you have. For a multiplayer game, it also says what kinds of networks you are in, and whether Windows
Firewall and your router let guests in. It is made to leave out the names of people and computers, IP addresses,
folder paths and chat. Issues and the files in them are public, so look at the log first if you are unsure.

## Build

With [Rust](https://rustup.rs) 1.88 or later:

```
rustup target add i686-pc-windows-msvc
cargo build --release
```

This makes `target/release/Imperialism2Plus`.

## How it works

The patcher (`src/`) adds `Imp2Plus.dll` (`dll/`) to the game folder and changes 87 bytes of the exe, so that
the game loads the DLL and measures the free disk space correctly.

The DLL changes the game in memory while it runs:

- It keeps the game from changing the resolution, enlarges the map to the size of the monitor and scales the
  other screens to fit. The game can't draw a map much larger than 1920x1200, so on larger monitors the map is
  scaled too.
- It adds the lumber and cast iron to the builder's panel, and the other addresses to the multiplayer screen.
- It fixes the crash when the map opens, the minimising, the address and the joining in multiplayer, the music,
  the busy processor core, and the units that are cut off.
- It writes the log.

## License

The code is copyright (C) 2026 jjalexander and licensed under the
[GNU General Public License, version 3](LICENSE).

Not affiliated with the makers or publishers of Imperialism II.
