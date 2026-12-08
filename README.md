# COMplete

An emulator for the Tiger Game.com (1997), written in Rust. It emulates the
handheld's Sharp SM8521 CPU, LCD, sound, touch screen, cartridge slots and link
port. It aims for instruction-level agreement with MAME.

- **Desktop app**: a game library, save states, rewind, fast-forward, a
  game controller, mouse or stylus input, screen filters and LCD effects. It
  also has a debugger, memory, graphics and CPU-profiler views, cheats and
  per-game patches.
- **Enhancements**: optional colour packs, high-refresh (about 60 fps) modes
  for some games, and fixes for flicker and slowdown, all off unless you choose
  them.
- **Link port**: a mock online service for the Game.com Internet cartridge, and
  a host for the Tiger Web Link cartridge.
- **Headless CLI** (`gc-cli`): scripted runs, screenshots and contact sheets,
  traces, profiles and a scenario test suite.

## Getting started

You need [Rust](https://rustup.rs) 1.89 or newer. On Linux, the desktop app
also needs `libudev-dev`, `libasound2-dev` and `pkg-config`.

```sh
cd emulator
cargo run --release -p gc-desktop
```

**BIOS and games are not included.** The console's two BIOS images (internal,
4 KiB; external, 256 KiB) and cartridge images (`.tgc`) must come from your own
hardware. Put them in a `Roms/` folder beside `emulator/`, set `GC_ROM_DIR`, or
choose them in the app.

**No dumps?** [`emulator/demo/`](emulator/demo/README.md) has an open BIOS and
a demo cart from the COMplete homebrew studio, written without any Tiger code:

```sh
cd emulator
cargo run --release -p gc-cli -- --roms demo run --cart demo/carts/demo.tgc --frames 600 --screenshot demo.png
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
