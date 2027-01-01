# COMplete

An emulator for the Tiger Game.com (1997), written in Rust. It emulates the
handheld's Sharp SM8521 CPU, LCD, sound, touch screen, cartridge slots and link
port. It aims for instruction-level agreement with MAME.

<p align="center">
  <img src="emulator/docs/screenshots/device-frame.png" width="600"
       alt="The COMplete desktop app showing the demo cart inside a drawn Game.com handheld frame">
</p>

<p align="center">
  <img src="emulator/docs/screenshots/demo-gameplay.gif" width="400"
       alt="Animated: the demo cart's hero walks to an old man, talks to him, and walks through the door into the garden">
</p>

All screenshots on this page use only the open BIOS and the demo cart in
[`emulator/demo/`](emulator/demo/README.md), so you can reproduce them from a
fresh clone.

## Features

### Playing games

<p align="center">
  <img src="emulator/docs/screenshots/game-library.png" width="440"
       alt="The game library home screen with the demo cart's thumbnail">
  <img src="emulator/docs/screenshots/light-theme.png" width="360"
       alt="The main window in the light theme with the Paper palette">
</p>

- **Game library**: a home screen of your cartridges with thumbnails,
  favourites, search and sorting (Ctrl+L).
- **Save states**: nine slots per game, each with a thumbnail and save time
  (F6 saves, F9 loads), plus **rewind** (Backspace).
- **Input**: keyboard, game controllers, and the mouse or a controller stick as
  the stylus on the touch screen. Rebindable keys, per-game input profiles,
  and typing on a cart's on-screen keyboard from your real one.
- **Speed**: fast-forward (up to 8×), slow motion and frame advance; a CPU
  overclock from 1× to 8× that keeps sound and timers at real speed; and
  real-hardware DMA timing so games run at their original pace.
- **Two cartridge slots**, soft patches (IPS or BPS files beside a cartridge),
  built-in per-game patches and cheats.
- **Dark and light themes**, fullscreen, and Fit, Integer or Stretch scaling.

### The screen

![The same part of the demo screen with five looks: the Game.com LCD palette, Greyscale, Paper, the pixel grid and the Smooth edges filter](emulator/docs/screenshots/screen-looks.png)

- **Palettes**: the Game.com LCD's colours, Greyscale, Paper and more, or
  your own.
- **Filters**: Pixels, Sharp bilinear, Soft and Smooth edges (Scale2x).
- **LCD effects**: a pixel grid and ghosting fitted to the real LCD's
  response, plus brightness, contrast and gamma.
- **Smooth motion**: frames lock to 60, 120 and 240 Hz displays, and
  optional frame blending evens out motion on 144 Hz ones.
- **Device frame**: a drawn handheld around the screen (shown at the top of
  this page).
- **Colour**: optional colour packs for cartridges, and the **Colourizer**
  for painting your own. Colour attaches to the ROM artwork, so it follows
  each sprite and tile wherever the game draws it.

### Enhancements

Optional high-refresh (about 60 fps) modes for some games, and fixes for
flicker and slowdown. All are off unless you turn them on. See
[`emulator/docs/enhancement-status.md`](emulator/docs/enhancement-status.md).

### Link port

A mock online service for the Game.com Internet cartridge (a Hayes modem that
answers every number), and a host for the Tiger Web Link cartridge.

### Developer tools

![Developer mode: the game screen beside the debugger with registers, a breakpoint field and disassembly, with the cartridge slots and run controls](emulator/docs/screenshots/developer-mode.png)

**Tools → Developer mode** adds:

- a debugger with registers, disassembly, stepping and breakpoints
- a memory viewer with hex, heat-map, VRAM-pixel and value-search views, and
  write watches
- a graphics viewer that logs each frame's DMA blits
- a live CPU profiler

### Headless CLI

`gc-cli` runs games without a window, for scripted runs, screenshots, contact
sheets, video and audio recording, traces, profiles and a scenario test suite.
This contact sheet is one command:

```sh
cd emulator
cargo run --release -p gc-cli -- --roms demo run --cart demo/carts/demo.tgc --frames 1400 --press 300:a:8 \
  --press 754:up:18 --press 779:right:100 --press 894:a:8 --press 1004:a:8 \
  --press 1074:a:8 --press 1144:a:8 --press 1244:down:22 --press 1269:right:120 \
  --sheet sheet.png --every 100
```

![A contact sheet of fourteen frames: the open BIOS's start-up, its menu with the demo cart, the cart's start screen, then the hero walks to the old man, talks to him, and reaches the garden](emulator/docs/screenshots/contact-sheet.png)

## Getting started

Ready-built apps for Windows, macOS, Linux and Raspberry Pi are on the
[releases page](https://github.com/jonknibbs/COMplete/releases). From 0.2.2 on, each release
has a `SHA256SUMS` file and a build attestation for checking a download (see
[SECURITY.md](SECURITY.md), which also says how to report a security problem). To build from
source, you need [Rust](https://rustup.rs) 1.89 or newer. On Linux, the desktop app
also needs `libudev-dev`, `libasound2-dev` and `pkg-config`.

**Raspberry Pi.** Download the `linux-arm64` package, made for a Raspberry Pi 4 or 5 with the
desktop version of 64-bit Raspberry Pi OS 12 (Bookworm) or later. Unpack it and run
`./COMplete`. 32-bit Raspberry Pi OS is not supported.

**Updates.** The app asks before it checks for updates. If you agree, it checks once a day at
startup; Help > Check for updates checks at any time, and Preferences > General turns the daily
check off. A check is one HTTPS request to
`github.com/jonknibbs/COMplete/releases/latest`, which answers with the latest version number.
It sends nothing beyond what any web request does (your IP address and `COMplete/<version>` as
the user agent). A newer version is offered with a link to its release page; nothing is
downloaded or installed. Help > What's new lists the changes in each version
([CHANGELOG.md](CHANGELOG.md)).

**Homebrew games.** File > Game library > Get homebrew games downloads the author's free games
(COMdemned, Lowtide, Ants vs Marbles, COMplete FPS and COMpete Against Everyone!) from their GitHub
releases into your games folder, with their colour packs. Pressing it again fetches new games and
new versions. A new version replaces the older file, which is kept beside it as a `.tgc.bak` copy
(save states need the version they were made with). The app contacts GitHub for this only when you
press the button. The list is [`emulator/homebrew.txt`](emulator/homebrew.txt).

```sh
cd emulator
cargo run --release -p gc-desktop
```

**The BIOS.** The app starts with the [COMplete open BIOS](https://github.com/jonknibbs/COMplete-open-bios)
built in, a full replacement written without any Tiger code, so it needs no dumps.
To use the console's own BIOS (internal, 4 KiB; external, 256 KiB), dumped from your
hardware, choose the two files under File > BIOS; the app then keeps to them, and
File > BIOS > Use the open BIOS goes back. A build from source also uses the
images in a `Roms/` folder beside `emulator/`, or in `GC_ROM_DIR`.

**Commercial games and the console's BIOS are not included.** Cartridge images
(`.tgc`) must come from your own cartridges.

The command line takes the open BIOS from [`emulator/demo/`](emulator/demo/README.md),
which also has a demo cart from the COMplete homebrew studio. A press of A on the BIOS's menu starts the cart:

```sh
cd emulator
cargo run --release -p gc-cli -- --roms demo run --cart demo/carts/demo.tgc --frames 1000 --press 300:a:8 --screenshot demo.png
```

## Documentation

- [`emulator/README.md`](emulator/README.md): the full guide to the desktop
  app, the command line, testing and packaging.
- [`emulator/docs/`](emulator/docs/): hardware notes, architecture, and
  per-game design notes.
- [`emulator/tests/scenarios/`](emulator/tests/scenarios/README.md): the
  scenario test format.

Two companion projects live in their own repositories and are checked out
beside this one: the **homebrew studio** (an assembler, game engine and editor
for making new Game.com games, which builds on `gc-core`) and the **colour
packs**. The emulator works without either.

## Contributing

Run `emulator/tools/fullcheck.sh` (Git Bash on Windows) before sending a change.
It builds, runs the scenarios, tests and clippy. Without BIOS dumps, the
scenarios that need them are skipped and the open-BIOS demo scenario still runs.

## Licence

MIT. See [LICENSE](LICENSE) and [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

## Disclaimer

COMplete is an independent project. It is not affiliated with, endorsed by or
connected to Tiger Electronics, Hasbro or any other rights holder. "Game.com"
and "Tiger" are trademarks of their respective owners and are used here only to
describe the hardware this software emulates. This repository contains no BIOS
images, cartridge images or other copyrighted Tiger material. Use only dumps of
hardware and cartridges you own.
