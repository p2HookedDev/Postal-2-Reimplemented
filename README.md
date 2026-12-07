# P2Reimplemented

<p align="center">
  <img src="https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/223470/logo.png" alt="POSTAL 2 logo" width="420">
</p>

<p align="center">
  An open reimplementation of the POSTAL 2 engine in Rust and Bevy.<br>
  It runs the original game from your own install, including its UnrealScript, on a new engine.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-0.5.1-blue" alt="Version 0.5.1">
  <img src="https://img.shields.io/badge/status-nearly%20complete-yellowgreen" alt="Status: nearly complete">
  <img src="https://img.shields.io/badge/rust-1.99.1-b7410e?logo=rust" alt="Rust 1.99.1">
  <img src="https://img.shields.io/badge/bevy-0.20-232326" alt="Bevy 0.20">
  <img src="https://img.shields.io/badge/renderer-Vulkan-a41e22?logo=vulkan" alt="Renderer: Vulkan">
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Windows-supported-0078d6?logo=windows" alt="Windows: supported">
  <img src="https://img.shields.io/badge/Linux-coming%20soon-lightgrey?logo=linux" alt="Linux: coming soon">
  <img src="https://img.shields.io/badge/macOS-coming%20soon-lightgrey?logo=apple" alt="macOS: coming soon">
</p>

> **No game files are included.** You need your own copy of POSTAL 2 (Steam or GOG).
>
> The game can be played from start to finish. Some polish is still in progress.

## Motivation

POSTAL 2 came out in 2003 on Unreal Engine 2 with Karma physics. It deserves to keep running well on modern machines.

This project keeps the game and replaces the engine under it: a new script engine, a new renderer and new physics. The
game plays the same; the engine under it is new, faster and fixed.

## Features

- **Your game, as it is:** runs straight from your POSTAL 2 install. Nothing is converted, and the original stays
  untouched.
- **Plays like the original:** the game's own scripts run as they did, so weapons, AI, physics and events behave the same.
- **64-bit:** no more 32-bit memory limits.
- **Fixed crashes:** crashes, hangs and broken edge cases of the original game are fixed.
- **Modern screens:** any resolution, widescreen and ultrawide.
- **High frame rates:** drawing is no longer tied to the game's tick rate.
- **New physics:** ragdolls and props rebuilt on [Rapier](https://rapier.rs). Bodies settle and rest on every visible
  surface.
- **Liquid blood:** blood pools, spreads, runs down slopes, drips off edges and leaves footprints.
- **Optional modern graphics:** reflections, real glass, better shadows, ambient occlusion, bounce light, god rays,
  bloom, anti-aliasing and more, each with its own quality setting. The original look stays the default.
- **Photo mode:** with its own camera and image controls.
- **Easy start:** a launcher finds your Steam or GOG install. Settings and saves are kept outside the game folder.

## Platforms

| Platform                  | State       |
| ------------------------- | ----------- |
| Windows 10 and 11, 64-bit | Supported   |
| Linux, 64-bit             | Coming soon |
| macOS                     | Coming soon |

## System requirements

Minimum:

- Windows 10 or 11, 64-bit
- A graphics card with Vulkan support and 6 GB of video memory
- 8 GB of RAM
- A CPU with 4 threads
- POSTAL 2 installed (Steam or GOG)

## Build and run

### Download

Each version has a Windows build on the repository's Releases page. Unzip it anywhere and run
`Postal2Reimplemented.exe`. A launcher opens and finds your install, or asks for the folder.

### From source

You need:

- [rustup](https://rustup.rs); `rust-toolchain.toml` selects the Rust version
- Visual Studio Build Tools with the C++ workload
- POSTAL 2 installed
- About 10 GB of free disk space for build output

Then:

```
git clone https://github.com/p2HookedDev/Postal-2-Reimplemented.git
cd Postal-2-Reimplemented
cargo run -p p2-game
```

The first build takes a while. An optional argument names the start map:

```
cargo run -p p2-game -- Church
```

Other programs:

```
cargo run -p p2-viewer
cargo run -p p2-dump -- <package file>
```

In the game, Esc releases the mouse, F10 opens the diagnostics overlay, F11 saves a diagnostics dump and F7 records a
performance trace.

### Tests

```
cargo clippy --workspace --all-targets
cargo test --workspace
```

Tests that need game data read the install path from the environment variable `P2_GAME_DIR`, and skip when it is unset.

## Progress

| Milestone       | State       |
| --------------- | ----------- |
| Package reader  | Done        |
| Asset viewer    | Done        |
| UnrealScript VM | Done        |
| Map rendering   | Nearly done |
| Playable        | Nearly done |
| Full game       | Nearly done |

## Coming soon

- Mod support
- Linux
- macOS

## AI disclosure

AI tools are used throughout this project. They do the reverse engineering of the shipped game: reading its DLLs and
working out what each system does. A large part of the code was written by hand, with AI assistance for finding bugs
and cleaning up code.

## Rules for changes

Never commit game files (packages, maps, textures, sounds, binaries) or decompiled code. Assets load from the install at
run time.

## Credits

- [NVForever](https://github.com/LootJunkieAzza/NVForever) by LootJunkieAzza, a Rust and Bevy reimplementation of
  Fallout: New Vegas (GPL-3.0-or-later). The modern look's ambient occlusion, bounce light, god rays and terrain
  layer blending, the GPU poll thread, the mesh index and the single-threaded schedule setup are adapted from its
  code. Each adapted file names it at the top or above the adapted function.
- [Bevy](https://bevy.org) and [Rapier](https://rapier.rs), the engine and physics this project is built on.

## License

[GPL-3.0-or-later](LICENSE), copyright (c) 2026. It covers this source code only, not POSTAL 2 or its data.

POSTAL 2 and its logo are trademarks of their owners. The logo above is loaded from Steam and is not part of this
repository. This project is not affiliated with or endorsed by them.
