# Homebrew studio plan ("GB Studio for the Game.com")

Goal: let someone with no assembly knowledge build a Game.com game by drawing
scenes, placing actors and wiring up events, then press Play to run it in an
embedded emulator and Export to get a `.tgc` that runs in emulators and, through
a flash cart, on real hardware.

Status: research and plan (2026-11-29). Nothing built yet.

## 1. What exists today

| Piece | State | Use to us |
|---|---|---|
| [Tpot-SSL/GameComHDK](https://github.com/Tpot-SSL/GameComHDK) (MIT, last push 2018) | Image converters (C#) plus Tiger's own leaked DOS tools (`ASM8521.EXE`, `LINK8521.EXE`, `HEX8521.EXE`, `CHECKSUM.EXE`) run under DOSBox | Proves homebrew works. The toolchain is proprietary and we cannot ship it, so the community still has **no open assembler** |
| [as85](https://www.kodewerx.org/wiki/As85) | Old hobby assembler. Its own notes say its addressing-mode encoding is not settled | Reference only |
| [simontime/gcdocs](https://github.com/simontime/gcdocs/blob/main/cart.md) + [gcimagetool](https://github.com/simontime/gcimagetool) | Full cart header, both security checks, icon RLE format | This is everything the ROM packer needs (section 3.2) |
| [zwenergy/game.flash](https://github.com/zwenergy/game.flash) (GPL-3, active 2026) | Open 2 MiB flash cart plus an Arduino Mega flasher | The path to real hardware. Buy or build one early |
| Homebrew demos (Tetris_GameCOM, GameCOM-FMV, about 25 on a community Discord) | Hand-written assembly | Test ROMs for us, and a sign of who our users are |
| This repo | Accurate emulator, disassembler (`gc-core/src/cpu/disasm.rs`), a BIOS map with all 133 system calls (`docs/bios-map.md`), a scenario test harness, real-hardware reference videos | The foundation. Nobody else has the emulator, the BIOS knowledge and the test harness together |

The [GB Studio](https://gbstudio.dev/docs/) model we are copying: a hand-written
engine (C and assembly on GBDK-2020) plus a bytecode VM (GBVM). The editor
compiles each visual event into VM instructions, packs assets into banks and
links them with the prebuilt engine. Users never touch the engine.

## 2. Hardware constraints that shape the design

These differ from the Game Boy enough that we can't copy GB Studio's engine
design:

- **No tiles, no sprites, no hardware scroll.** The display is a 200x160,
  2bpp framebuffer in two 8 KiB VRAM pages (column-major, 4 pixels per byte).
  Everything on screen is drawn by the **DMA blitter**, which copies rectangles
  from cart ROM, kernel ROM, extended RAM or VRAM into VRAM, with transparency
  and palette remapping. VRAM is write-only to the CPU.
  → The engine is a software compositor built on DMA: double buffering with
  the two pages, a background restored from ROM under each moving actor, and
  actors blitted with transparency.
- **The cost of DMA is still uncertain.** Our model charges about 1 cycle per
  pixel (fitted to Batman and Robin). A full-screen redraw is about 32,000
  pixels, roughly a third to a half of a frame. Flip-screen scenes plus
  dirty rectangles are safe. Smooth full-screen scrolling at 30 fps needs a
  hardware measurement before we promise it (see phase 2).
- **RAM is tiny.** On-chip RAM is 1 KiB (registers, I/O and the BIOS's state
  at `0080-03FF`). Extended RAM is 8 KiB at `E000-FFFF`, and the BIOS keeps
  battery-backed data at `F800-FFFF`. That leaves the engine about 6 KiB for
  VM state, actors, variables and the dirty-rectangle list.
- **ROM is plentiful.** Up to about 1.75 MiB, in 8 KiB banks mapped through
  four MMU windows (`2000-9FFF`). Assets and scripts live in ROM and are paged
  in.
- **Saving is limited.** The BIOS save mechanism (service `4C`) is one 64-byte
  record per game id, in 10 slots of console battery RAM shared by every game.
  "Save game" means a small set of variables, not a snapshot.
- **Input** is a D-pad, A/B/C/D, Menu/Pause/Sound, and a **touch screen**
  (13x10 grid of cells). Touch fits point-and-click and menu-driven games
  well, which the GB Studio model doesn't cover.
- **Sound**: two 32-step 4-bit wavetable channels, one noise channel, and a
  4-bit DAC for samples and speech.
- **CPU**: SM8521 at about 5 MHz. It has a register file in RAM, 16-bit ops,
  mul/div and rich addressing modes, which makes it pleasant for a VM
  interpreter.

## 3. Architecture

```
 Editor (web UI)  ──project.json + PNG/WAV/tracker files──►  gc-studio compiler (Rust)
     ▲                                                          │  events → VM bytecode
     │ Play                                                     │  images → 2bpp image banks
     │                                                          │  music  → driver data
 gc-core emulator (WASM) ◄──── .tgc ◄── gc-pack (header, checks, banks) ◄── engine.bin (gc-asm)
```

### 3.1 `gc-asm`: an open SM8521 assembler and linker (Rust)

- Built from the same opcode tables as our disassembler, so encoding and
  decoding can't drift apart.
- **Verification for free:** disassemble every reachable instruction in the 22
  commercial carts and the kernel, reassemble, and require identical bytes.
  This is the test as85 never had.
- Features: labels, expressions, macros, includes, sections with a bank and
  address (`.bank $21`, `.org $4000`), far-call and far-data helpers, and a
  symbol file our debugger can load.
- Accepting Tiger's `ASM8521` syntax as an alternative would let existing
  homebrew build without DOSBox. Worth it if cheap, and it brings in the
  current community.
- Ships as a crate plus a `gc-cli asm` command. It is useful on its own, and
  is the first thing worth releasing to the community.

### 3.2 `gc-pack`: ROM builder

Writes the header from gcdocs: entry bank and address (`4020`), slot flags,
`TigerDMGC`, icon (64x64, uncompressed or RLE), a 9-character name, the
program id, and the checksum (the id bytes summed, XOR `A5`). It then fills
the three ROM bytes picked by `checksum & 0xF` so they sum to `5A`, and pads
to a real chip size (256 KiB, 512 KiB, 1 MiB, or 2 MiB with the leading
256 KiB gap). First step: make our `cart.rs` parse all of these fields, and
check them against all 22 carts.

### 3.3 Engine runtime ("gcvm"), in SM8521 assembly

A prebuilt binary that every exported game shares. Only the data banks
differ between games.

- **Boot:** the standard cart entry (BIOS calls `4020` with message r2), and
  exit through service `6E`.
- **Uses little of the BIOS.** It drives DMA, LCD, sound and input registers
  itself. From the BIOS it uses only the entry, exit, IRQ-vector and IRQ-tail
  conventions (`0100-010F`, `jmp $2142`), and the high-score save call. Why:
  (a) timing is under our control and doesn't depend on the BIOS blit routine
  masking interrupts; (b) a small **open replacement BIOS** can then boot
  studio-made games in the embedded emulator, so users don't need a BIOS
  dump (section 3.6). It also needs its own font, which avoids Tiger assets.
- **Frame loop:** read input → run VM threads → move actors and collide →
  redraw dirty rectangles on the back page → flip pages on vblank → step the
  sound driver from Timer1.
- **VM:** a stack-based bytecode in the style of GBVM, with several
  cooperative threads (one per actor script plus the scene script). Opcodes
  cover variables and flags, arithmetic, compare and jump, actor
  move/animate/face, show text and choices, change scene, wait for frames or
  input, play music or a sound effect, touch regions, save and load.
  Variables live in extended RAM.
- **Scene types**, added in stages: top-down adventure (flip-screen first),
  point-and-click/menu (touch-driven), then platformer and shmup.
- **Drawing:** backgrounds are full-screen images in ROM image banks
  (256x256 2bpp pages, the format the DMA reads directly). Actors are
  animation frames in the same banks, with transparency. Restoring a dirty
  rectangle is one DMA from the scene's ROM background.

### 3.4 `gc-studio` compiler (Rust)

- Project format: a folder with `project.json`, scenes, actors, scripts and
  plain asset files (PNG, WAV, tracker). It diffs well in git, like GB
  Studio's.
- Converters: PNG → 4-level 2bpp, rotated and flipped to Game.com layout,
  packed into image banks (port of gcimagetool's logic). Colours are
  quantised to the 4 pens, with a preview of the LCD colours. WAV → 4-bit DAC
  samples. A simple tracker format → wavetable instruments and patterns for
  the sound driver.
- Events → bytecode, banked with far jumps. It reports errors per event
  ("scene 'Cave' uses 7.1 KiB of variables; limit 6 KiB").
- The output is engine.bin + data banks → `gc-pack` → `.tgc`, plus a symbol
  map so the debugger can show VM state.
- Same crate behind `gc-cli studio build <project>` and the editor (compiled
  to WASM).

### 3.5 Editor

Recommendation: a **web app** (TypeScript + React, canvas scene editor), with
the compiler and `gc-core` compiled to WASM. Anyone can open it with nothing
to install. Wrap it in **Tauri** later for a desktop build with file-system
projects. `gc-core` has no dependencies, and file access is limited to a few
loader functions (`bios.rs`, `cart.rs`, `savestate.rs`). Gating those
functions behind a feature should be enough for a WASM build. This needs a
spike to confirm.

The UI follows GB Studio closely, because it works: a world map of scenes, a
scene canvas with actors and triggers, an event list (dropdown events, not
free text), sprite and background managers, a music editor, and a Play
button that runs the embedded emulator. Game.com additions: touch-region
triggers drawn on the scene, and a live "DMA budget" bar per scene.

### 3.6 Open BIOS (for the emulator only)

`bios-map.md` §7 already lists what a replacement needs. Studio games need
only a subset: the boot handshake, the cart launch through `@$017A`, the IRQ
dispatch and tail, the vblank and timer tick, `6E` and `4C`. Shipping that
subset with the studio lets Play work out of the box. Real hardware keeps
its real BIOS, so the engine must also be tested against the Tiger BIOS (our
normal emulator config).

## 4. Phases

Each phase ends with something usable, so the project helps the community
before the editor exists.

| # | Deliverable | Done when |
|---|---|---|
| 0 | Header fields in `cart.rs`, a `gc-cli cartinfo` report, and a hand-assembled "hello" ROM | All 22 carts pass both security checks; the hello ROM boots in our emulator |
| 1 | `gc-asm` + `gc-pack` + `gc-cli asm` | Round-trip test across all carts and the kernel passes; a hello-world written in source boots in our emulator, and on hardware through game.flash |
| 2 | Hardware calibration ROMs (DMA throughput by size and source, timer clock, vblank rate) | Measured on hardware and fed back into the emulator. This settles the DMA budget the engine is designed around, and makes the emulator more accurate |
| 3 | Engine v0: boot, double-buffered compositor, actors, input, VM with about 25 opcodes, font and text box, one flip-screen top-down scene type | A hand-written bytecode demo (walk, talk to an NPC, change room) passes a `tests/scenarios` check |
| 4 | `gc-studio` compiler + `gc-cli studio build`, an example project, image and sample converters | The example project builds into a `.tgc` that matches a blessed scenario |
| 5 | Editor MVP (web): scenes, actors, events, Play in WASM, Export | Someone new makes a two-room game without reading any docs |
| 6 | Sound driver + tracker editor; touch / point-and-click scene type; save/load | |
| 7 | Platformer and shmup scene types; scrolling if phase 2 shows it fits | |
| 8 | Open BIOS subset; Tauri desktop build; docs site and tutorials | Play works with no BIOS files present |

Phases 1-2 are worth releasing separately: an open assembler plus calibration
data are the two things the Game.com scene lacks most.

## 5. Testing

- Assembler: the round-trip test over every commercial ROM, plus unit tests
  for each addressing mode.
- Engine and compiler: scenarios in `tests/scenarios` against the example
  projects. `smoke` gets a "studio examples" set so engine regressions show
  up like cart regressions.
- Hardware: the game.flash cart for each phase deliverable. Calibration
  ROMs print their results on screen, so a phone photo is enough.

## 6. Risks and open questions

- **The DMA budget** is the biggest unknown for what the engine can draw each
  frame. Phase 2 resolves it. Until then, design for flip-screen and dirty
  rectangles.
- **Real hardware differs from the emulator** in places that are only partly
  known (SG2 noise, LCD refresh: 59.7 Hz for us against about 75 Hz derived
  in the FPGA core, CPU clock). The engine should time itself from vblank or
  Timer1, never from instruction counts.
- **The 64-byte save** may push some games towards password systems; the
  engine could offer a password generator event.
- **Legal:** the engine, font, open BIOS and sample assets must be
  clean-room. Use the BIOS map's behaviour descriptions, never Tiger code or
  graphics, and don't ship or depend on Tiger's leaked SDK tools.
- **Is a C compiler wanted?** GB Studio power users drop down to GBDK C.
  There is no C compiler for the SM8521 (SDCC and LLVM don't support it).
  Recommendation: assembly plus a "raw VM script" event for now, and decide
  after phase 5 whether a backend (vbcc or SDCC) is worth it.
