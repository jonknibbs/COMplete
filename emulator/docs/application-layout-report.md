# Application layout report

## Scope

This report maps the current Game.com emulator repository and its runtime
components. It is based on the checked-out source, project documentation, and a
workspace test run. The review is source-based; it does not claim a visual
usability assessment of the running desktop window or full hardware
compatibility.

The working tree already contained local edits when the review began. This
report describes that checkout, not a pristine commit.

## Repository map

The repository root contains three distinct areas:

- [`Roms/`](../../Roms/) — local BIOS and cartridge images used to run the
  emulator and its ROM-backed integration tests. These are deliberately
  excluded from source control by the emulator's [`.gitignore`](../.gitignore).
- [`reference/`](../../reference/) — video references and supporting material
  used for behavior and timing comparisons; not a Cargo workspace member.
- [`emulator/`](../) — the Rust application workspace, source, documentation,
  and development tools.

Within `emulator/`:

| Path | Role |
|---|---|
| [`Cargo.toml`](../Cargo.toml) | Cargo workspace manifest; members are the crates under `crates/`. |
| [`crates/gc-core/`](../crates/gc-core/) | Dependency-free emulation model and public API. |
| [`crates/gc-cli/`](../crates/gc-cli/) | Command-line frontend for inspection, execution, profiling, and tracing. |
| [`crates/gc-desktop/`](../crates/gc-desktop/) | Native eframe/egui frontend, playback controls, and debugger/visualizers. |
| [`docs/`](.) | Hardware and compatibility references, cartridge investigations, and design notes. |
| [`tools/refvideo/`](../tools/refvideo/) | Video comparison utility and its manifest. |
| [`README.md`](../README.md) | Build/run and feature documentation. |
| [`PLAN.md`](../PLAN.md) | Implementation status and remaining work. |
| [`HANDOFF.md`](../HANDOFF.md) | Development handoff snapshot. |
| [`target/`](../target/) | Cargo build output; ignored and not source. |

## Runtime shape

Both frontends use the same `gc-core` machine model. At a high level:

```text
BIOS + optional cartridge images
              |
              v
       gc_core::System
       /             \
      v               v
  gc-cli         gc-desktop
  headless       eframe/egui
  runs/traces    screen, input, audio,
  dumps/captures  debugger, visualizers
```

`System` composes the CPU and `GameComBus`, advances machine/peripheral time,
handles interrupts and DMA, renders the LCD framebuffer, and exposes stepping
and run-until stops. Frontends own file dialogs, host audio output, keyboard and
mouse input, persisted settings, and user-facing status messages. The core has
no third-party crate dependencies; the desktop frontend owns the eframe, audio,
PNG, and file-dialog dependencies.

## Crate responsibilities

### `gc-core`

The core is separated into useful hardware and support modules:

- `cpu/` — instruction decode, execution, disassembly, and CPU tests.
- `memory.rs` — address map, MMU, cartridges, I/O, timers, DMA, and input bus.
- `system.rs` — machine stepping, timing, interrupts, framebuffer production,
  breakpoints, and cross-device coordination.
- `audio.rs` — emulated sound channels and PCM generation.
- `graphics.rs` — framebuffer/DMA diagnostic capture types.
- `cart.rs`, `bios.rs`, `crc32.rs`, and `regs.rs` — image loading/identity and
  hardware definitions.
- `savestate.rs` — versioned serialization, validation, and machine identity.
- `patches.rs`, `cheats.rs`, and `presentation.rs` — cartridge-specific
  behavior and display transformations.
- `bios_color.rs` — BIOS-scene detection/color handling.

The machine model and hardware map are described in [`hardware.md`](hardware.md)
and [`technical-reference.md`](technical-reference.md). Known departures from
MAME and unverified behaviors are summarized in
[`mame-compat.md`](mame-compat.md).

### `gc-cli`

The CLI is a single binary entry point in `crates/gc-cli/src/main.rs`. It
provides BIOS and cartridge inspection, scanning, disassembly, headless runs,
audio profiling, state inspection, memory dumps, patches/cheats listing, and
instruction tracing. It shares core execution and save-state behavior with the
desktop frontend; it does not need a display or audio device for ordinary
headless use.

### `gc-desktop`

The desktop binary is also organized around a main application module, with
several substantial responsibilities already extracted:

- `controls.rs` — key bindings, capture/remapping, and keyboard state.
- `settings.rs` — persisted startup and cartridge settings.
- `audio.rs` — CPAL output stream, queue, and host playback filtering.
- `graphics_viewer.rs` — VRAM pages, memory browser, and DMA-blit viewer.
- `memory_heatmap.rs` — memory activity visualization.
- `state_preview.rs` — save-state screenshot sidecars.
- `main.rs` — application lifecycle, menus and panels, cartridge/state flows,
  debugger, memory visualizer, and coordination of the extracted modules.

The user-facing feature set includes BIOS/cartridge selection, two cartridge
slots, save-state slots, programmable controls, input/stylus display,
run/pause/step, register/disassembly debugging, memory inspection, graphics
diagnostics, patches/cheats, CPU speed and DMA settings, and host audio
controls. The project [README](../README.md) is the detailed feature reference.

## Tests and validation

The workspace has unit tests for the core, CLI, settings, controls, visualizer
helpers, and desktop behaviors, plus ROM-backed tests in
[`rom_boot.rs`](../crates/gc-core/tests/rom_boot.rs). The ROM tests need known
BIOS/cart images; when these are absent, the helper returns early, so the test
runner reports success rather than an ignored test.

Validation performed for this report:

- `cargo test --workspace --all-targets` — passed: 207 passed, 1 ignored.
- The ignored test requires a real default audio device.

The project also documents strict Clippy validation in the README and handoff
notes. The test run did not include a separate Clippy invocation.

## Documentation and evidence

- [`README.md`](../README.md) — end-user setup, controls, CLI, desktop features,
  settings, and known behavior.
- [`PLAN.md`](../PLAN.md) — implementation milestones and future work.
- [`technical-reference.md`](technical-reference.md) — architecture and
  hardware implementation details.
- [`hardware-reference-videos.md`](hardware-reference-videos.md) — measured
  comparisons against hardware recordings.
- The remaining design and color-plan documents record individual
  cartridge-specific investigations.

## Overall layout assessment

The repository has a clear product boundary: one reusable, dependency-free
emulation core with separate CLI and desktop frontends. Hardware-specific code
is mostly discoverable by domain, and the optional ROM-backed tests and
compatibility documents make the evidence base visible.

The main concentration of complexity is the desktop application module, which
contains the app shell and a large share of UI workflows. The CLI has a similar
but smaller single-file concentration. A second maintenance concern is keeping
the many compatibility/status documents synchronized: for example,
[`HANDOFF.md`](../HANDOFF.md) describes save-state version 5 and 20 core unit
tests, whereas the current
[`savestate.rs`](../crates/gc-core/src/savestate.rs) declares version 6 and
the current test run exercises substantially more tests. See
[`design-improvements-report.md`](design-improvements-report.md) for suggested
next steps.
