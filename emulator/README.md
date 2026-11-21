# Game.com emulator

A Rust emulator for the Tiger Game.com and its Sharp SM8521 CPU. The current
goal is instruction-level compatibility with MAME so CPU traces can be compared.
The repository does not include BIOS dumps or cartridge ROMs; provide your own.

## Requirements

- Rust and Cargo (edition 2024).
- A Game.com internal BIOS image (4 KiB) and external BIOS image (256 KiB).
- Optional `.tgc` cartridge images in `Roms\` or another directory.

Set `GC_ROM_DIR` to the directory containing the BIOS images. BIOS selection
prefers known-good CRCs when more than one image of a matching size is present.

```powershell
$env:GC_ROM_DIR = (Resolve-Path ..\Roms).Path
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p gc-cli -- bios
```

ROM-backed integration tests are skipped when the required BIOS or cartridge
images are absent. With the known images, they check the main-menu framebuffer
and that the BIOS enters cartridge code for representative ROM layouts.

## Command line

Run commands from this directory. `GC_ROM_DIR` can also be supplied with the
global `--roms <directory>` option.

```text
cargo run -p gc-cli -- bios
cargo run -p gc-cli -- scan
cargo run -p gc-cli -- info "..\Roms\Lights Out (1997) (71-735).tgc"
cargo run -p gc-cli -- run --cart "..\Roms\Lights Out (1997) (71-735).tgc" --frames 1200
cargo run -p gc-cli -- run --cart "..\Roms\Lights Out (1997) (71-735).tgc" --frames 1800 --tap 1200:30:40:60 --screenshot lights-out.ppm
cargo run -p gc-cli -- run --cart "..\Roms\Lights Out (1997) (71-735).tgc" --frames 600 --save-state lights-out.gcs
cargo run -p gc-cli -- run --cart "..\Roms\Lights Out (1997) (71-735).tgc" --load-state lights-out.gcs --frames 600 --save-state lights-out-next.gcs
cargo run -p gc-cli -- state lights-out.gcs
cargo run -p gc-cli -- trace --steps 100000 --from-frame 100 --out trace.txt
```

`run` supports scripted controller input (`--press FRAME:BUTTON[:FRAMES]`),
stylus input (`--tap FRAME:X:Y[:FRAMES]`, screen pixels), breakpoints, and PPM
screenshots. Both `run` and `trace` accept `--load-state FILE` and
`--save-state FILE`; the BIOS and cartridge images (including their slots)
must match the state. State files contain no ROM data. `run --frames N` counts
vblank boundaries after the starting state, so the first frame can be partial.
Scripted input frame numbers and `trace --from-frame` are relative to that
starting frame; scripted input replaces the input restored from the state.
`state FILE` validates a state and prints its machine identity and saved
position. `trace` supports the same scripted input along with write watches
and instruction-level output. Use `gc-cli --help` and
`gc-cli <command> --help` for the complete option list.

## Desktop app

```powershell
cargo run -p gc-desktop
```

The app loads BIOS images from `GC_ROM_DIR` on startup, or lets you choose the
internal and external BIOS files. It can load/eject a cartridge, display the
200×160 screen, and provides keyboard/mouse controller input plus a debugger
with register values, disassembly, stepping, reset, pause/run, and breakpoints.
The left mouse button held over the screen drives the stylus.

To launch a cartridge, load it and wait for the BIOS main menu, then select
**Launch cart**. This holds the stylus on the Cartridge icon for one emulated
second; selecting it before the main menu appears will not launch the game.
Alternatively, press and hold the Cartridge icon with the mouse for about a
second. A brief click can be missed because the BIOS polls the touch grid
infrequently; the A key alone is not a reliable way to launch a cartridge.

The toolbar includes an FPS monitor. **Emu** is the number of
emulated Game.com frames per second (target 59.73, also shown as a percentage)
and **UI** is the number of window repaints per second. Both values are
averaged over half a second.

Default controls:

| Game.com input | Desktop input |
|---|---|
| Direction pad | Arrow keys |
| A / B / C / D | Z / X / A / S |
| Menu / Pause / Sound / Power | Enter / Space / M / P |
| Stylus | Hold left mouse button on the screen |
| Run or pause | F5 |
| Single-step | F10 |
| Reset | F2 |
| Save/load selected state slot | F6 / F9 |

Select **Controls...** in the toolbar to view or change any Game.com button.
Click its current key and press the replacement; Escape cancels. Assigning a
key already in use swaps the two bindings. **Restore defaults** resets all
bindings. Tab is reserved for interface navigation, and F2, F5, and F10 are
reserved for debugger shortcuts; F6 and F9 are reserved for save states.
Bindings use single logical keys, not modifier keys or combinations.

The **States** menu selects one of nine per-game slots. F6 saves to the
selected slot and F9 loads it; **Save state as…** and **Load state…** provide
file dialogs. Slot files are stored under a `states` directory alongside the
keyboard settings, grouped by cartridge title and CRC. States require the same
BIOS images and cartridge layout when loaded. Loading restores the emulated
framebuffer and machine state while keeping the current pause/run and debugger
settings.

Changes are saved immediately and restored on the next launch. On Windows,
the settings file is `%APPDATA%\Game.com Emulator\controls.txt`; on macOS it
is `~/Library/Application Support/Game.com Emulator/controls.txt`; on Linux
it is `$XDG_CONFIG_HOME/gamecom-emulator/controls.txt`, or
`~/.config/gamecom-emulator/controls.txt` if `XDG_CONFIG_HOME` is unset or
not absolute.
The app displays an error if settings cannot be read or saved.

Game keyboard and stylus input are disabled while the controls window is open,
but emulation continues unless paused. Keyboard input and debugger shortcuts
are also disabled while an interface widget has keyboard focus; click outside
it or press Escape to return to the game.

## Project notes

- The core and hardware model are summarized in [docs/hardware.md](docs/hardware.md).
- Compatibility decisions and known limitations are in
  [docs/mame-compat.md](docs/mame-compat.md).
- The implementation milestones are tracked in [PLAN.md](PLAN.md).
