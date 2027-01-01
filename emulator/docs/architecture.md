# Emulator architecture

2026-12-08 · Describes the code at `4afd37d`, after the architecture refactor, the later
moves of the enhancement lifecycle and presentation out of `System`, the
enhancement save-state contract and the desktop split.

## Summary

The emulator is a Rust workspace of six crates, with a parser fuzzer (`fuzz/`)
outside it. `gc-core` models the Tiger
Game.com hardware and knows nothing about individual games. `gc-enhance`
holds every game-specific feature: BIOS colour, Sonic Jam's physics and
high-refresh modes, Batman and Robin's high refresh, and the Williams Arcade
Classics high-refresh patches, the Robotron walk, 60 fps presentation and HUD skip.
Cartridge colouring, Lights Out included, is a colour pack instead. These features plug into the core
through one `Enhancement` trait. `gc-cli` and `gc-desktop` are frontends that
drive `gc_core::System` through a narrow public API.

Five rules hold the design together:

1. **The core never names a game.** A cartridge patch names an enhancement
   id; a registry installed by the frontend builds it.
2. **Accuracy is the default.** With no enhancement patches enabled, the CPU
   step is the plain interpreter step behind one flag check, and output
   matches MAME's `gamecom` driver as closely as the core can.
3. **Machine state is separate from host state.** `Machine` is exactly what
   a save state records. `System` adds the host-side settings around it:
   debugger, cheats, speed and enhancements.
4. **Frontends cannot break invariants.** `System`'s fields are private.
   Frontends read through accessors and change only input, memory (through
   the CPU's view), audio buffers and debugger settings.
5. **Adding a game feature never changes the core state format.** Each
   enhancement saves a tagged section that the core stores without
   interpreting it.

## 1. Crates

```text
          gc-cli                         gc-desktop
     (clap, hound, toml_edit)  (eframe/egui, rfd, png, ureq+rustls)
         |     \                            /     |
         |      \  System::with_registry(bios, gc_enhance::REGISTRY)
         |       v                          v     |
         |  gc-enhance  ── Enhancement impls ──>  gc-core
         |  (BIOS colour, Sonic Jam,              (no third-party crates)
         |   Batman, Williams, Robotron)             ^
         v                                           |
      gc-host: link peers, typing, cheats, colour --+
               packs, soft patches, audio output, PNG
         |
         v
      gc-link: link-play protocol and hardware-adapter logic
               (no_std, no dependencies; gc-cli uses it too)
```

| Crate | Lines | Tests | Role |
|---|---:|---:|---|
| `gc-core` | 13,307 | 144 | CPU, bus, peripherals, LCD, audio, save states, the patch mechanism, instrumentation (profiler, graphics trace, colour provenance), hook points for enhancements and colourisers, size-capped file reads. Names no game |
| `gc-enhance` | 8,320 | 101 | Every per-game feature behind `Enhancement`, the built-in patch table and the compatibility database |
| `gc-cli` | 6,389 | 29 | Inspection, headless runs, traces, scenario checks, smoke runs |
| `gc-desktop` | 25,159 | 252 | Interactive frontend and debugger |
| `gc-host` | 7,643 | 81 | What a frontend plugs in around the console: link-cable peers (`LinkPeer` with its handshake lines, `LinkPort`, modem and mock online service, Web Link PC, link play over the network), on-screen typing and its profiles (per cart, and for the BIOS apps and the COMplete open BIOS), cheat definitions, colour packs and sprite-frame sheets, IPS/BPS soft patches, audio output stages, PNG encoding |
| `gc-link` | 841 | 7 | The link-play event protocol (encoder, byte-at-a-time decoder) and the hardware adapter's logic behind a `Board` trait. `no_std` and dependency-free, so adapter firmware can use it |

Lines are the `src/` line counts at 2026-12-10, test modules in `src/`
included; `gc-desktop`'s `src/tests/` folder is left out. Tests are the
`#[test]` functions in each crate, its `tests/` folder included (614 in all).

`gc-core` depends on no other workspace crate, even for tests. The ROM
helpers in `gc-core/tests/common/roms.rs` are shared with the `gc-enhance`
and `gc-host` ROM tests via `#[path]`; their `skip()` fails the test instead
when `GC_REQUIRE_ROMS` is set, as fullcheck does when a ROM folder exists.
The `gc-enhance` high-refresh ROM tests are one file per game
(`batman_sonic_high_refresh.rs`, `williams_high_refresh.rs`,
`robotron_high_refresh.rs`) sharing `tests/high_refresh_common/`, so nextest
runs them in parallel. No crate uses `unsafe` (the workspace denies
`unsafe_code`) except the Windows stderr redirect in `gc-desktop/src/app_log.rs`,
which allows it at the one call. `fuzz/` (`gc-fuzz`) has its own
`[workspace]`, so it is not a member: normal builds never compile it, and
fullcheck lints it (section 7).

## 2. gc-core

### 2.1 Machine and System

```text
System (pub)                                  host-side, never saved
├── machine: Machine (crate-private)          everything a save state records
│   ├── cpu: Cpu                              registers, PC, PS0/PS1, IRQ depth
│   ├── bus: GameComBus                       RAM, VRAM, ext RAM, MMU, timers, DMA,
│   │                                         input, audio, carts, BIOS, link-port
│   │                                         UART (uart.rs; its in-flight bytes and
│   │                                         host queues are not saved)
│   ├── cycles, frame                         machine clock and vblank count
│   ├── framebuffer                           200×160 pen indices (0–4)
│   └── launch, frame_owner                   who drew the presented frame
├── breakpoints, break_on_unknown             debugger
├── cheats, freezes                           cheats and the auto power-off override as
│                                             RAM writes before matching code (one list)
├── display_holds, display_hold               patch-driven "keep last frame"
├── overclock, overclock_setting, ...         CPU speed (machine clock unchanged)
├── dma_timing, auto_power_off                host options
├── presenter: Presenter                      presentation.rs: frames_since_launch,
│                                             last_bios_frame, colouriser, lcd_pens
├── enhancements: Enhancements                enhance/set.rs: registry, active, keys,
│                                             retiring, cpu_hooks
└── profiler                                  optional CPU profiler
```

The split is internal: frontends see only `System`, so the layout can change
without touching them. In the source, `system.rs` holds stepping and timing,
`system/access.rs` the accessors and debugging hooks,
`system/auto_power_off.rs` the option that keeps an idle console on and whether
it is switched off, and
`system/diagnostics.rs` the host-only tracing and profiler hooks.

The far end of the link cable is a host-side peer in `gc_host::link` that
frontends drive between frames through `link_mut()`. Every peer implements
`LinkPeer`: `frame(uart)` exchanges bytes, `unplug()` forgets the session, and
`handshake()` gives the levels of its DTR and RTS lines (default high, as with no
cable; the console reads them on P3.2/P3.3). `ModemPeer` (a Hayes modem with the
mock online service behind it) holds both lines low, and `WebLinkPc` (the PC end
of Tiger Web Link) uses the default. A `LinkPort` kept next to the peer unplugs it
when the frame counter goes backwards (reset, rewind, state load), in the CLI and
the desktop alike. `LinkPort::plug` sets the peer's lines before the first frame
and `frame_completed` after each one; the desktop windows call `rewound` and set
the lines themselves. `gc-cli --link-send` is not a peer: it queues scripted
bytes before a frame. A link to another console has to exchange inside a frame,
so it is driven differently: `System::run_frame_linked` calls the link before each
stretch of the frame, and the link says where to stop next, or to wait (lockstep);
waiting returns with the frame unfinished. There, `Cable` (two consoles in one
process) or `NetLink` (one end of a network link, real time or lockstep) replays
the other console's bytes and line changes from its UART wire log.

### 2.2 Public API

`System`'s fields are private. The API is grouped by purpose.

| Purpose | Methods |
|---|---|
| Build | `new(bios)` (no enhancements), `with_registry(bios, registry)` |
| Read the machine | `cpu()`, `bus()` (fields are crate-private; read accessors such as `ram()`, `vram()`, `carts()`, `banks()`, `bios()`), `framebuffer()`, `cycles()`, `frame()`, `frame_owner()`, `machine_id()` |
| Change what a frontend legitimately changes | `input_mut()`, `audio_mut()`, `peek(addr)`, `poke(addr, value)` |
| Debugger | `breakpoints()`, `set_breakpoints`, `breakpoints_mut`, `set_break_on_unknown`, `set_write_watches`, `add_write_watch`, `write_watches`, `watch_hit`, `take_watch_hit` |
| Instrumentation logs | `set_write_log`/`take_write_log` (every watched write), `set_kernel_read_log`/`take_kernel_reads` (kernel ROM reads), `with_banks(banks, f)` (read through a recorded bank mapping) |
| Host peers and battery | `link_mut()` (link-port UART), `set_battery_ram`, `battery_ram`, `ext_ram`, `load_ext_ram` |
| Run | `step`, `run_frame`, `run_frame_linked`, `run_until`, `power_on`, `reset` |
| Carts and enhancements | `insert_cart`, `eject_cart`, `requested_enhancements`, `active_enhancements`, `patch_overclock` |
| Host options | `set_overclock`, `set_dma_timing`, `set_irq_latch`, `set_blit_irq_loss` (experimental; an enhancement can also request it), `set_auto_power_off_disabled`, `set_cheats`, `set_colouriser` (a colour pack: `gc_host::colour_pack::install`), colour-tracking methods |
| Output | `framebuffer_rgba()`, `framebuffer_rgba_with_bios_colour(bool)`, `bios_colour_supported()` |
| Save states | `save_state()`, `load_state(&[u8])`, `twin()` (a second console in the same state, for local link play) |
| Files the user opens | `file::read_capped(path, limit)`: checks the size and reads through the limit. Used for carts, the BIOS, save states, remembered carts, IPS/BPS files and Web Link records; colour packs use it too. Patch definition files and the cheats file are read through `file::read_text_capped`. `file::write_atomic(path, data)` writes through a temporary file and a rename; save states, the desktop's settings files and its PNGs use it |
| Profiler rankings | `profiler::rank_by_self`, `rank_by_inclusive`, `rank_hot`: the orders the CLI and the desktop CPU window both show, with ties broken so a report is deterministic |
| Escape hatch (tests only) | `cpu_mut()`, `bus_mut()`, `parts_mut()`: compiled only under `cfg(test)` or the `test-support` feature, which other crates enable as a dev-dependency |
| Test support (doc-hidden) | `test_set_frame`, `test_set_cycles`, `test_framebuffer_mut` |

The homebrew studio (github.com/jonknibbs/gamecom-studio) depends on `gc-core`
through git at a release tag. Besides `System`, `Bios` and `Cart`, it uses
`cpu::{decode, disasm, Instr, Flow}`, `bios::default_rom_dir`,
`Bios::find_paths_in_dir`, `bus::{BankSource, button}`, `system::lcd_palette`,
`regs` (`name` and the register constants) and `audio::SAMPLE_RATE`. Keep these
public even where nothing in this workspace uses them.

`poke` writes through `Cpu::write_byte`, as the CPU would. That keeps the
CPU's copy of the register file (`00–0F`) and its SYS/SP/PS0 latches in step
with memory. The desktop memory editor uses it. No production code uses
the escape hatch; the compiler enforces that, because a normal build does not
have it.

The debug state behind the logs and watches (write watches and logs,
kernel-read log, graphics trace, colour provenance, the enhancement undo log)
lives in one `Probes` value on the bus (`bus/probes.rs`). Its setters keep
an `active` flag current, so the bus's read and write paths check one flag
however many tools exist.

### 2.3 The step and its hook points

`System::step` runs one CPU instruction, or one halted slice, and advances
the machine clock. Enhancement hooks sit at fixed points:

```text
step_inner
 ├─ note launch-tracking start (PC, SP)
 ├─ bus.undo_paused = (irq_depth != 0)
 ├─ if cpu_hooks:                                   ── only when an enhancement asks
 │    ├─ before_step(ctx) for each CPU-hook enhancement
 │    │     first non-Run answer wins: Run | Wait | Replace(opcode)
 │    ├─ Run      → cpu.step(bus)
 │    │  Wait     → cpu.step_waiting(bus)           (idle until an interrupt)
 │    │  Replace  → cpu.step_with_opcode(bus, opcode, |cpu, bus| enhancement.execute(..))
 │    └─ after_step(ctx, info) for each CPU-hook enhancement
 │  else: cpu.step(bus)                             ── the plain path
 ├─ track cartridge launch; graphics trace bookkeeping
 ├─ if halted:
 │    ├─ if cpu_hooks and DMC bit 7 (DMA pending): before_dma(ctx)
 │    └─ bus.handle_dma()   (copies by byte; by pixel within VRAM or while tracing or tagging)
 ├─ convert CPU cycles to machine cycles (overclock), DMA contention
 ├─ timers, audio, cycle counter, interrupts, display holds
 │    (timer and audio cycles add up until something can happen: `bus/timers.rs`,
 │    `audio/deferred.rs`; the end of the run passes the rest)
 └─ vblank when the frame boundary is crossed
      (render, then at_vblank for every enhancement: the bus reads the
      key matrix as the player's input with their combined InputMap)
```

`StepCtx` gives the hooks `&mut Cpu`, a `GameView` of the bus and the
current `cycles` and `frame`. `GameView` is the whole of what an enhancement
may touch on the bus: `ram()`/`ram_mut()`, `ext_ram()`/`ext_ram_mut()`,
`bank(window)`, and the two generic mechanisms that the hooks build on:

- **Write undo.** `begin_undo`, `undo_writes` and `discard_undo` record
  general-RAM writes and can roll them back. Writes inside interrupt
  handlers are not recorded.
- **Blit shift.** `shift_next_blit(Some((dx, dy)))` moves the next VRAM
  blit's destination, clipped to the page. It affects presentation only.

### 2.4 Presentation

`framebuffer_rgba_with_bios_colour(bios_colour)` turns pens into RGBA:

```text
rgba = LCD palette (presentation::lcd_rgba)
if any enhancements:
    claimed = first enhancement whose present(ctx, rgba) returns true
              (BIOS colour is always first, so BIOS scenes take precedence)
    finish(ctx, rgba) for every enhancement        (e.g. launch carry-over)
if not claimed, a colouriser is installed and the frame is the cartridge's:
    colouriser.colour(rgba, framebuffer, provenance tags)
if any enhancements:
    overlay(ctx, rgba) for every enhancement       (e.g. the Duke automap)
```

**Colour provenance** (`provenance.rs`) is what makes colour packs
possible. While a colouriser is installed, every VRAM and extended-RAM
pixel carries a tag naming where it came from: the source artwork (cart or
kernel ROM offset) or the drawing routine that wrote it. DMA copies tags
with the pixels. Tags are host-only: emulated code never reads them, they
are not in save states, and tracking cannot change machine behaviour. A tag
holds no colour; the installed `Colouriser` (`System::set_colouriser`, a
trait in `presentation.rs`) maps tags to colours. The one in use is a
colour pack, `gc_host::colour_pack`.

`PresentCtx` carries the framebuffer, the BIOS identity, the frame owner,
the host's BIOS colour flag, the last BIOS-drawn frame and the number of
frames since the cartridge launched.

The core keeps only what launch tracking needs, in `presentation.rs`:
`FrameOwner`, the BIOS main-menu signature, `bios_colour_supported` and the
LCD palette. The menu signature tells the core when the BIOS is back in
charge, and that state is saved.

A frontend can shorten the BIOS boot with `System::arm_boot_shortcut`
(`system/boot_shortcut.rs`). It takes a list of `BootRedirect`s: a kernel ROM
offset, RAM bytes to write and the address to continue at. Each is taken once,
while the BIOS owns the machine, and all are dropped at the hand-over to a
cartridge, at power-on, at reset and when a state is loaded. The core holds
no BIOS addresses: `gc_enhance::direct_launch` has the two redirects for the
original BIOS (leave out the intro; start the Cartridge application as a
touch on its icon does). The BIOS still runs its own start-up and its own
launch, so a cart starts in the same state as from the menu.

`gc_enhance::direct_launch::arm` is what frontends call (the desktop's Boot
into game, `gc-cli --direct-launch`). It arms those redirects on the original
BIOS. On the COMplete open BIOS, recognised by the name at the start of its
kernel bank 2, it instead switches on that BIOS's own two settings in battery
RAM (start with the cartridge in slot 1, no intro; the open BIOS's guide
documents them for emulators). The `DirectLaunch` it returns puts the
player's settings back in `finish`, which the desktop calls at the hand-over
and whenever the launch is abandoned, before battery RAM is saved. For any
other BIOS `arm` returns `None` and changes nothing.

### 2.5 Patches and the registry

A `Patch` (`gc_core::patches`) is pure data, matched to a cartridge by
CRC-32 and size. The core holds the type and applies patches
(`Cart::with_patches`, in the order given). The built-in table names games,
so it lives in `gc-enhance/src/patches.rs` (the sound patches in
`patches/sound.rs`) next to the enhancements it turns on, with `find`, `resolve` (table order) and `available(&cart)`; the
per-cart compatibility database is beside it in `gc-enhance/src/compat.rs`.
A `Patch` has these fields:

| Field | Effect |
|---|---|
| `rom_edits` | Verified byte replacements; a wrong ROM is refused |
| `display_holds` | Keep the last frame on screen while a routine runs |
| `overclock: Option<u32>` | CPU speed while the cart is inserted (used by `frogger/vblank-gate` and `duke-nukem-3d/performance`) |
| `enhancement: Option<&str>` | Id of an enhancement to build while the cart is inserted |
| `runtime: bool` | The enhancement changes how the game runs (a label for the UI and CLI) |

| Patch | Enhancement id |
|---|---|
| `sonic-jam/physics` | `sonic-jam/physics` |
| `sonic-jam/high-refresh-movement` | `sonic-jam/high-refresh` |
| `batman-and-robin/high-refresh` | `batman-and-robin/high-refresh` |
| `williams-arcade-classics/{defender,joust,sinistar,robotron}-high-refresh` | same as the patch id |
| `williams-arcade-classics/robotron-hud-skip` | same as the patch id (HUD-only mode of `robotron.rs`) |
| `duke-nukem-3d/touch-aim` | same as the patch id (input map only, `duke/touch_aim.rs`) |
| `duke-nukem-3d/automap` | same as the patch id (overlay only, `duke/automap/`) |
| `duke-nukem-3d/music-under-samples`, `fighters-megamix/music-under-samples` | `music-and-samples` (with ROM edits that keep the music running; Duke's also plays a sound the game would skip) |
| `mortal-kombat-trilogy/overlapping-sounds` | `sample-overlap` (with a ROM edit that starts a line the game would hold back) |
| `lights-out/no-flicker`, `lights-out/fast-title`, `duke-nukem-3d/no-flicker`, `duke-nukem-3d/voice-priority`, `duke-nukem-3d/music-resume`, `duke-nukem-3d/performance`, `fighters-megamix/music-resume`, `frogger/vblank-gate`, `williams-arcade-classics/robotron-timed-walk`, `monopoly/compete-menu` | none (ROM edits, display holds or a CPU speed only) |

Each `System` holds the `Registry` it was built with. Frontends build
systems with `System::with_registry(bios, gc_enhance::REGISTRY)`;
`System::new(bios)` uses `Registry::NONE` (no enhancements), which suits
homebrew and accuracy tests. The enhancement registry is not process-wide
state, so two systems (or two tests) can use different registries. Neither
are patch definitions loaded from files (`gc_host::patch_defs`): each
frontend keeps its own `gc_enhance::patches::PatchSet`.

```rust
#[derive(Clone, Copy)]
pub struct Registry {
    pub create: fn(&Request) -> Option<Box<dyn Enhancement>>,
    pub always_on: &'static [&'static str],   // ["bios/colour"]
    pub ids: &'static [&'static str],         // every id `create` can build
}
pub struct Request<'a> {
    pub id: &'static str,
    pub slot: Option<usize>,                  // None for always-on ids
    pub requested: &'a [&'static str],        // everything requested, for precedence
}
```

`System::refresh_enhancements` runs at construction and on every
`insert_cart` or `eject_cart`. It does the following:

1. List the always-on ids, then each inserted cart's patch ids, with their
   slot and without duplicates.
2. Ask the registry to build each id. The registry may decline: Sonic Jam
   physics is superseded when high refresh is also requested.
3. Reuse an existing instance with the same `(id, slot)`, so toggling an
   unrelated patch keeps an enhancement's state. A detached instance still
   finishing a render is taken back (`reattach()`) rather than built afresh.
4. Detach a dropped enhancement that is mid-render and let it finish (see
   3.1); with no draw-only render still running, clear any undo log or blit
   shift.
5. Recompute which enhancements use CPU hooks, and the CPU-speed override.

Without a registry nothing is built. That is the state in core unit tests,
which install a small stub registry where they need one.

### 2.6 Save states (format 16)

```text
"GCSTATE\x1A" | u32 version (16) | u32 payload length
payload:
  machine identity (BIOS CRCs, cart size+CRC per slot)
  CPU, RAM, VRAM, ext RAM, MMU/slot, timers, clock timer, input, IRQs,
  audio generators, outstanding DMA time, IRQ depth,
  cycles, frame, framebuffer, launch state, frame owner,
  overclock percent and sub-cycle remainder (u16 each),
  undo log and blit shift of a draw-only render (version 14),
  key-matrix select and latched input (version 15),
  open blit interrupt-loss window (version 16)
  u8 section count
  per section: u8 tag length, tag (UTF-8), u32 data length, data
u32 CRC-32 of everything before
```

- **Saving.** Each enhancement whose `save_state()` returns
  `Some((tag, bytes))` contributes one section. Sonic Jam writes
  `sonic-jam`: 76 bytes in the layout version 11 used. Batman and Robin
  writes `batman-and-robin` (layout version 2) on every save. An enhancement
  still finishing a render saves as `retiring:<slot or ->:<id>` (see 3.1).
- **Loading** is all or nothing:
  1. Parse and validate the envelope and machine fields.
  2. Check the BIOS and cart identities.
  3. Call `check_state` on every enhancement.
  4. Only then change the machine, and call `load_state` on each
     enhancement.

  A bad section leaves the machine untouched. The contract every
  enhancement keeps: `check_state` rejects any section of its own that
  `load_state` could not use, and `load_state` never panics; it treats an
  unusable section as missing and starts fresh. A test in `gc-enhance`
  feeds every registered enhancement truncated and random sections.
- **Unknown tags** are ignored, so a state from a build with more
  enhancements still loads.
- **Older versions.** Versions 2–14 still load. Versions 7–11 stored Sonic
  Jam's fields after the machine fields; the core passes those bytes on
  uninterpreted as a `legacy` section, along with the file version, and
  Sonic Jam parses them with its old per-version rules. Version-11 files
  saved before the refactor resume to identical frames.

Breakpoints, watches, cheats, DMA timing, auto power-off and colour packs are
host settings. They are not saved and survive a load. The overclock is also a
host setting: format 13 records it with its sub-cycle remainder, but a load
keeps the running overclock and restores the remainder only when they match.

## 3. gc-enhance

### 3.1 The Enhancement trait

The trait is defined in `gc-core/src/enhance.rs`, beside `StepCtx`,
`StepAction` and `StateSection`. `gc-enhance` implements it. Its doc comments
state the save-state contract, which every enhancement keeps:

```rust
pub trait Enhancement: Send {
    fn id(&self) -> &'static str;

    // CPU step (only if uses_cpu_hooks() is true when built)
    fn uses_cpu_hooks(&self) -> bool { false }
    fn before_step(&mut self, ctx: &mut StepCtx) -> StepAction { Run }
    fn execute(&mut self, ctx: &mut StepCtx) {}
    fn after_step(&mut self, ctx: &mut StepCtx, info: &StepInfo) {}
    fn before_dma(&mut self, ctx: &mut StepCtx) {}
    fn overclock(&self) -> Option<u32> { None }

    // input, once a vblank: buttons to hold, stylus to hide from the game
    fn at_vblank(&mut self, ctx: &VblankCtx) {}  // RAM, player input, its cart's ROM
    fn input_map(&self) -> InputMap { InputMap::default() }

    // audio (read when built)
    fn mixes_dac_with_tones(&self) -> bool { false }
    fn overlaps_samples(&self) -> bool { false }

    // timing (read when built)
    fn blit_irq_loss(&self) -> bool { false }

    // presentation
    fn present(&self, ctx: &PresentCtx, rgba: &mut [u8]) -> bool { false }
    fn finish(&self, ctx: &PresentCtx, rgba: &mut [u8]) {}
    fn overlay(&self, ctx: &PresentCtx, rgba: &mut [u8]) {}  // after any colour pack

    // lifecycle and save states
    fn reset(&mut self) {}
    fn save_state(&self) -> Option<(&'static str, Vec<u8>)> { None }
    fn state_tag(&self) -> Option<&'static str> { /* save_state's tag */ }
    fn check_state(&self, sections: &[StateSection], frame: u64, cycles: u64) -> Result<(), String> { Ok(()) }
    fn load_state(&mut self, sections: &[StateSection], frame: u64, cycles: u64) {}
    fn resumes_draw_only(&self) -> bool { false }

    // switched off mid-render
    fn busy(&self) -> bool { false }
    fn detach(&mut self) {}
    fn reattach(&mut self) {}
}
```

An enhancement dropped while `busy()` (a render in progress) is not dropped at
once: the core calls `detach()`, keeps its step hooks running so the render
finishes as usual (an extra render's writes undone, true positions put back),
and drops it when it is no longer busy. It no longer sets the CPU speed. A
state whose section belongs to an enhancement that is not active (its patch
is off) is handled the same way: the core builds that enhancement from the
registry (`Registry::ids`), loads the section, and retires it once its render
ends. A detached enhancement's `before_step` must return `Run` (checked in
debug builds).

A state saved while an enhancement is finishing keeps its section under the
tag `retiring:<slot or ->:<id>`, since it may share its own tag with an active
enhancement (Sonic Jam physics and high refresh both use `sonic-jam`). On
load, an active enhancement with that id (in any slot) takes the section in place
of its own and carries on with the render; otherwise the core builds the
enhancement detached, as above. A load also drops any enhancement that was
still finishing a render in the running machine, since the RAM it would put
back is replaced.

### 3.2 The enhancements

| Module | Id | Hooks used | What it does |
|---|---|---|---|
| `bios_colour/` (`mod.rs`, `solitaire.rs`) | `bios/colour` (always on) | `present`, `finish` | Colours the intro, logo, main menu, built-in apps (Solitaire felt and cards included) and the Exit dialog when the host option is on. `finish` carries coloured BIOS columns across the first frames after a cartridge launch. |
| `sonic_jam/` (`mod.rs`, `hooks.rs`, `sonic_physics.rs`, `state.rs`) | `sonic-jam/physics`, `sonic-jam/high-refresh` | all CPU hooks, `overclock`, `reset`, state | Fixed-point momentum physics through ROM hooks. High refresh adds machine-time substeps at 8x CPU, native-cadence logic, extra draw-only renders (dispatcher writes undone, enemy motion smoothed with blit shifts) and a substepped death arc. Physics-only mode paces gameplay to at least 5 vblanks per loop. |
| `batman.rs` | `batman-and-robin/high-refresh` | `before_step`, `after_step`, `at_vblank`, `overclock`, state | Extra renders between the game's ~21 Hz updates at 6x CPU in gameplay (stock speed in menus and the crosshair stages, decided each vblank), with every RAM write undone except the page state, and the camera, Batman and objects drawn part-way between updates. Its run history is saved in states, and the core saves the undo log of a render in progress. |
| `williams.rs` | `williams-arcade-classics/{defender,joust,sinistar}-high-refresh` | `before_step`, `after_step`, `overclock`, `save_state`, `check_state`, `load_state` | One `Spec` per game, in `williams/games.rs` (hook, render block, overlays, flip call, skipped calls, timer slot, positions); the state section is in `williams/state.rs`. Extra renders between the game's ~11–20 Hz updates at 4x (Defender, Defender II), 3x (Joust) and 5x (Sinistar) CPU, with RAM writes undone apart from the page flip. Sinistar's renders are placed within its two-update motion. The specs are in `williams/games.rs` and the state codec in `williams/state.rs`; each game has its own state section. The Robotron walk patch is a ROM edit with no engine code. |
| `robotron.rs` | `williams-arcade-classics/robotron-high-refresh`, `williams-arcade-classics/robotron-hud-skip` | `before_step`, `after_step`, `overclock`, `reset`, `save_state`, `check_state`, `load_state`, `state_tag`, `detach`, `reattach` | Robotron's sprite draws (`85:717F`) take their pixel position from a per-sprite glide: a one-cell move is chased at 9/8 of a cell per step interval, and the offset goes into `r8`/`r9` for the draw only. While anything slides, an extra playfield render (`7189` to `71B6`) runs once a vblank at the end of a gameplay pass, with its RAM writes undone. The HUD skip (`85:71F5`) jumps over the HUD text redraw while its inputs match the last full draw, drawing only the lives icons; a full draw runs at least every 30 vblanks. The player steps on shot ticks, as the walk patch does. High refresh is 4x CPU; the HUD skip alone has no overclock. Its state is one section: `williams-robotron` (version 2, glide and HUD cache) in high refresh, `williams-robotron-hud` for the HUD skip alone. |
| `music_and_samples.rs` | `music-and-samples` | `mixes_dac_with_tones`, `overlaps_samples` | For any game a patch changes to leave its music on while a sample plays. The core then hears the DAC whenever SGC bits 7 and 3 are set, mixed with the enabled tone channels, instead of only in exclusive DAC mode (`SGC & 0x8f == 0x88`), and a sample the BIOS player cuts off finishes under the new one, as with `sample-overlap`. No state, no CPU hooks; the ROM edits that keep the music running are in the game's patch. |
| `sample_overlap.rs` | `sample-overlap` | `overlaps_samples` | For any game a patch makes start sounds over one another. A sample the BIOS player cuts off keeps playing in the speaker signal under the new one (technical-reference.md, the sound section). No state, no CPU hooks. |
| `blit_irq_loss.rs` | `blit-irq-loss` | `blit_irq_loss` | For any game a patch needs hardware-like timer loss during blits (Fighters MegaMix's round timer). Turns on the core's blit interrupt-loss model (`System::set_blit_irq_loss`, technical-reference.md 6.2) while the enhancement is active. No state, no CPU hooks. |

`high_refresh.rs` holds the technique the high-refresh enhancements use:
`DrawOnlyCall` follows a call to the game's drawing routine and undoes its
RAM writes on return (through `GameView`'s undo log), `TickClock` times the
native updates and gives how far an extra render is towards the next, and
`offset_back` turns that into how far back from the new position to draw.
`cart_bank_mapped` recognises the game's routines by their mapped ROM bank.
`GateTimer` (moved here from `batman.rs`) times the slide for games paced by
a BIOS software timer; Batman and the Williams games both use it.
How each game's routines are found and what is interpolated stay in the
game's module.

`state_io.rs` holds the big-endian `Reader` and `put_option` that the
Batman, Williams and Robotron state codecs share; each checks its own
lengths and versions on top.

`detect.rs` holds the shared frame-recognition helpers: one `Rect`, the
`Palette` type and the block-CRC signature matching from the core. Both
colour enhancements use them.

### 3.3 How Sonic Jam maps onto the hooks

| Old code in `System::step` | Hook now |
|---|---|
| Release vertical-arc ownership, start of a dispatcher run, hook selection by PC and bank, flip pacing | `before_step` → `Wait` (pacing), `Replace(opcode)` (hooked instruction) or `Run` |
| The 23-variant `SonicPhysicsHook` match inside `step_with_opcode` | `execute` |
| Recording the paced frame; dispatcher return (undo writes or keep the positions it drew) | `after_step` |
| Enemy blit smoothing | `before_dma` → `bus.shift_next_blit` |
| High-refresh 8x CPU override | `overclock()` |
| Reset on power-on and reset | `reset()`; a patch change builds a fresh instance, or detaches or reattaches one mid-render (see 3.1) |
| Save-state fields (versions 7–11) | `sonic-jam` section and `state.rs` codec |

### 3.4 Adding a new enhancement

1. Implement `Enhancement` in a new `gc-enhance/src/<game>.rs`, using only
   the hooks you need.
2. Add an arm for its id to `gc_enhance::create` and add the id to `IDS`.
   The unit test `every_patch_enhancement_is_known` checks that every patch
   id is buildable.
3. Add or extend a `Patch` in `gc-enhance/src/patches.rs` (or
   `patches/sound.rs` for a sound patch) with
   `enhancement: Some("<id>")`, and `runtime: true` if it changes gameplay.
4. If it keeps state, return a tagged section from `save_state` and
   validate it in `check_state`, which must reject anything `load_state`
   cannot use; `load_state` must never panic. No core format change is needed. Also
   override `state_tag` to return the same tag as a constant: the core
   asks for it on every load, and the default encodes the whole state to
   find it.
5. Add a scenario in `emulator/tests/scenarios/`. Use `rgba_hash` for
   colour features; it pins the presented RGBA frame rather than the pens.

## 4. gc-cli

```text
main.rs          Cli/Cmd (clap) and dispatch; installs gc_enhance
args.rs          StateArgs, PatchArgs, Press/Tap, value parsers, AnyResult
harness.rs       start_system* (fixtures, patches, cheats, options, --load-state),
                 apply_input, finish_state, rom_dir
fixture.rs       cached boot fixtures (tests/fixtures/*.toml → target/fixtures/);
                 build.rs hashes the source they depend on into the cache key
roms.rs          the carts in a ROM folder with their CRC32 (read once per run);
                 resolve() finds a scenario's or fixture's cart by CRC32
cmd/info.rs      bios, info, scan, patches, cheats, state
cmd/disasm.rs    disasm
cmd/run.rs       run: screenshots, contact sheets, audio, colour tooling, blit log
cmd/link.rs      link: two consoles over a Compete.com cable with a delay, or over localhost TCP (A|B sheets, signal log)
cmd/trace.rs     trace
cmd/dump.rs      dump
cmd/ram_trace.rs ram-trace
cmd/audio_profile.rs  audio-profile
cmd/coverage.rs  coverage: which kernel (external BIOS) code runs, entry and exit
                 points from cartridge code; --map merges byte maps across runs
cmd/profile.rs   profile: routines by cycles, syscalls, interrupts, hot instructions
cmd/question_pack.rs  question-pack: new questions for a quiz cart, built into a patch
cmd/bench.rs     bench: host time per frame with the Original and Enhanced sound
cmd/check/       check: scenario runner (mod.rs), fixture and scenario
                 selection (select.rs), how one starts (setup.rs), tests.rs
cmd/smoke.rs     smoke: every cart against tests/smoke-baseline.tsv
```

Each larger subcommand owns a clap `Args` struct, and `main.rs` only
dispatches. When `--roms` is not given, the ROM directory comes from
`gc_core::bios::default_rom_dir()`: `$GC_ROM_DIR`, else the repository's
`Roms` folder.

**Scenarios.** A scenario is a TOML file in `tests/scenarios/`. It
describes a cart, scripted input, patches and options, plus checkpoints.
Each checkpoint can check:

| Check | Meaning |
|---|---|
| `hash` | Pen-framebuffer CRC |
| `rgba_hash` | Presented RGBA CRC, colour included; opt-in, and `--bless` only updates it where present |
| `ram` | Byte values at addresses |
| `not_blank` | The screen is not a single pen |
| `moving` | The screen changed recently |

Top-level keys set up the run: `bios_colour`, `colour_pack` (a path
relative to the scenario file), `patches`/`no_patches`, `cheats`,
`overclock`, `dma_timing`, `load_state`, `modem` (attach the mock online
service), `link_send` (scripted link bytes, checked with `link_sent`) and
`type` (text for the on-screen keyboard). A scenario can start from a
cached fixture.

## 5. gc-host

What a frontend plugs in around the console. None of it needs core
internals: it goes through `System`'s public API, and several modules name
games, which the core must not.

| Module | What it does |
|---|---|
| `link/` | The far end of the link cable (section 2.1): `LinkPeer` (bytes and handshake lines), `LinkPort`, `ModemPeer`. `modem.rs` is a Hayes modem driven by AT commands, as the Game.com Internet cart expects; `online_service.rs` is the mock dial-up service behind it (login, mail, a small text web, news), offline and deterministic, with mail capped at 40 body lines a draft and 50 messages in the mailbox; `web_link.rs` is the PC end of Tiger Web Link; `cable.rs` joins two consoles (a Compete.com cable with an adjustable delay), or more in a ring, and `clock.rs` runs their frames, exchanging every slice (`gc-cli link`, and the desktop's Link play > Play here); `net.rs` is link play over the network (`NetLink` and `NetHost` over TCP, speaking `gc_link::protocol`) |
| `typing.rs`, `typing/profiles.rs` | Types text on a cart's on-screen keyboard: a `Profile` per keyboard (per cart, or per BIOS app) recognises each keyboard screen from small LCD regions and knows which touch cell types which character; a `Typist` drives the stylus. Used by `run --type`, scenario `type` and desktop keyboard typing |
| `cheats.rs` | The cheat text format, its parser and the built-in list. The core only applies a `Cheat` (1 to 16 bytes frozen while cart code runs). See `docs/cheats.md` |
| `colour_pack.rs`, `colour_pack/text.rs`, `sprite_frames.rs` | Colour packs: colour ramps attached to a cart's source artwork and drawing routines, applied through provenance tags (section 2.4); `install`, `coverage` and probes for the colouriser tooling. `colour_pack/text.rs` reads, parses and writes the pack text format. A pack file over 64 MiB is refused and never read past that limit. `sprite_frames.rs` groups a sprite's animation frames from the ROM blits the game makes, so a pack can colour every frame of a character at once |
| `patch_defs.rs` | Patch definition files: built-in style patches (ROM edits with expected bytes, display holds) in TOML, parsed into `gc_core::patches::Patch` values. Each frontend (and each `gc-cli check` scenario) adds them to its own `gc_enhance::patches::PatchSet`, whose `find`, `resolve` and `available` offer them after the built-in table; the free functions of the same names cover built-ins only, and nothing is process-wide. Used by `--patch-defs`, scenario `patch_defs` and the desktop's `patches/` folder |
| `softpatch.rs` | IPS and BPS patch files (translations, hacks, fixes) applied in memory before a `Cart` exists. The result has its own CRC-32, so save states, built-in patches and the compatibility database treat it as a different cart. BPS checks source and target CRCs; IPS cannot. `create_bps` makes a BPS patch |
| `audio_output.rs` | Turns the emulated speaker signal into PCM for the host: `Accurate` (AC coupling, hard clipping), `Speaker` (the console speaker's response measured from recordings) or `Clean`, per side of a stereo frame. Runs after emulation and never changes machine state or save states |
| `sound_choice.rs` | The host sound options and the Original and Enhanced sets of them, shared by the desktop's sound styles and `gc-cli bench` |
| `png.rs` | PNG encoding for screenshots and contact sheets |
| `question_pack.rs`, `question_pack/` | Question packs for the quiz carts: the text format, shared by all games, and `quiz_wiz.rs`, which encodes, lays out and reads back Quiz Wiz's questions. `gc-cli question-pack` builds them into a BPS patch |

The per-cart compatibility database is not here: it sits in
`gc-enhance/src/compat.rs`, beside the patch table it refers to. It records
how each dumped cart paces its updates (so what overclocking does to it), a
recommended CPU speed where one is known, and known issues.

## 6. gc-desktop

```text
main.rs            DesktopApp (18 fields: the sub-states below, settings, the
                   window structs, startup), constructors, argument parsing, main()
app_state.rs       DesktopApp's sub-states: Session (machine, carts, states,
                   battery, audio, frame clocks, status, cheats, patches, BIOS
                   problem, focus pause, game speed), Input (bindings, controllers, stylus,
                   typing), Display (screen texture, presenter, layout,
                   fullscreen), plus AudioState, SaveStates, CartSlots,
                   ControlsState, Debugger and ConfigFile<T>
ui.rs              update_ui: the frame as a list of phases (tool windows, keyboard,
                   stylus, run controls, emulation and audio, status bar, screen);
                   ui/layout.rs (scaling, screen rectangle), ui/debugger_panel.rs
menus.rs           show_toolbar → Vec<ToolbarRequest>, one method per menu
                   (File, Emulation, Video, Audio, Input, Tools, Help)
fullscreen.rs      borderless fullscreen (F11, Alt+Enter, Esc), bar overlay and
                   cursor hiding; closing leaves fullscreen first, so the
                   windowed geometry is what is saved
player_status.rs   status bar cart name and state icons, paused overlay,
                   pause in background
bios_source.rs     the built-in open BIOS, startup lookup and the BIOS file dialogs
session.rs         BIOS install, cart slots and prompt,
                   auto-launch; session/states.rs: save-state slots, quick
                   save/load, previews, rewind
cart_panel.rs      cartridge slot panel (Developer mode), patches, cheats
cart_start.rs      the startup choice: BIOS menu, auto-launch or boot
                   straight into the game
options.rs         CPU speed, DMA timing, auto power-off, settings persistence
input.rs           controls window, key capture
stylus.rs          mouse and pad stylus on the screen, touch grid
controls.rs        key bindings model and file format
gamepad.rs         game controllers (gilrs): hot-plugging, pad bindings (gamepad.txt),
                   default layout, right-stick stylus cursor and tap buttons, and
                   the triggers for fast-forward and slow motion
input_profile.rs   per-game key and controller bindings in profiles/<CRC32>/
hotkeys.rs         the Hotkey table (key handling, menu text, tooltips); Help > Keyboard
                   shortcuts window and printable HTML page
toast.rs           toast notifications: results of player actions, bottom-right, click-through
explain.rs         plain-language BIOS, cartridge and save-state errors, with a next step
welcome.rs         first-run welcome guide (BIOS, games folder, controls)
state_picker.rs    File > Save states window: slot cards with thumbnails and save times
settings.rs        settings file; settings/parse.rs reads it line by line (a bad
                   line costs only itself)
preferences.rs     File > Preferences: seven pages, search, Restore defaults
setting_widgets.rs one widget per setting, shared by the menus and Preferences
sibling_patch.rs   patch files beside a cartridge: apply, ask or ignore; the status-bar badge
app_log.rs         Windows release builds: stderr goes to logs/gc-desktop.log
crash.rs           panic reports in crashes/, and the offer to open that folder
instance.rs        one window: a second launch hands its cartridge to the running one
memory_viewer/     MemoryViewer (own state), heatmap.rs, tabs.rs (heat map,
                   VRAM, search tabs), pending.rs (edits, watches, searches)
graphics_viewer.rs, audio.rs, state_preview.rs
colourizer.rs      Tools > Colourizer: edits colour packs directly
colourizer/        frames.rs (sprite-frame brush), sheet.rs (artwork sheets),
                   canvas.rs (screen canvas and paint tools), pack_file.rs
                   (Save, Revert, Save As, Open)
graphics_viewer/   browser.rs (memory decoded as pixels)
palettes.rs        Video > Palette: LCD shade colours, built-in and user palettes
presentation.rs    Output stage from the frame to the screen texture: Video > Filter,
                   Picture, LCD effects (pixel grid, ghosting) and the crossfades of
                   Smooth transitions. Screenshots and previews bypass it.
pacing.rs          FramePacer: when each emulated frame runs against the display
                   refresh (PresentClock), and Video > Frame pacing > Sync to display;
                   its speed() sets the audio output's playback rate. set_rate() is
                   the game speed: sync is waived while it is not 1x.
speed.rs           game speed: fast-forward (2x-8x, silent), slow motion (1/2 or 1/4,
                   with sound) and its Emulation menu items; GameSpeed (Session) holds
                   what is switched on or held, and sets the pacer's rate. Frame
                   advance (F12) is a ToolbarRequest handled in main.rs. Off while
                   linked to a remote machine.
frame_blend.rs     Video > Frame pacing > Frame blending: mixes the last two frames
                   by the pacer's phase before presentation.rs.
screen_frame.rs    Preferences > Video > Device frame: the handheld shell around the screen, and the
                   eased move when scaling or the frame changes. The screen rect stays
                   the stylus area.
theme.rs           Handheld LCD theme: dark/light Tokens, egui styles, fonts (theme choice in Preferences > General)
about.rs           Help > About: version, build commit, licences
whats_new.rs       Help > What's new: the embedded CHANGELOG.md; opens once after an update
version.rs         major.minor.patch release versions and their order
net.rs             HTTPS requests to GitHub (ureq + rustls with ring)
update_check.rs    the daily and Help > Check for updates checks (on a thread), the question whether to check, the offer of a newer version
input_indicator.rs Status bar indicator of held buttons and the stylus cell
typing.rs          PC keyboard typed through the cart's on-screen keyboard
cpu_window.rs      Tools > Developer mode > CPU Profiler (live gc_core::profiler view)
modem_window.rs    Tools > Modem (Hayes modem and mock online service)
link_play_window.rs Tools > Link play (host or join a network link cable, real time or lockstep; gc_host::link::net; Play here)
local_link.rs      Play here: one to three more consoles beside the first, joined by the in-process cable or ring (gc_host::link::clock)
rewind.rs          rewind: in-memory save states every couple of seconds,
                   the last half minute kept; hold Backspace to step back
web_link_window.rs Tools > Web Link PC (drives gc_host::link::web_link over the UART)
battery.rs         battery-backed extended RAM file (System::set_battery_ram)
keep_data.rs       answers the BIOS question about saved data at power-on, out of sight
library/mod.rs     game library: cart list from the ROM folder, play
                   log (library.txt), search, filters and sorting
library/view.rs    File > Game library home screen (Ctrl+L): grid and list, box art
                   menu, thumbnails (methods on Library); opening, closing and
                   launching (DesktopApp, as they need the session too)
library/thumbs.rs  thumbnail worker (boots carts without a picture on a background
                   thread), box art PNGs in library/covers and library/thumbnails
library/homebrew.rs Get homebrew games: the games in emulator/homebrew.txt (read from the
                   main branch, else the built-in copy), from their latest GitHub releases
tests/             egui harness (mod.rs) + one file per feature
```

- **Memory viewer.** This is the one panel that owns its state. It talks to
  the rest of the app only through `MemoryHost { system, running,
  states_dir }`, built by `DesktopApp::memory_and_host()`.
- **App state** is grouped into sub-states in `app_state.rs`. `session`
  holds the machine and what runs it, with `audio`, `states` (save slots,
  preview, rewind) and `carts` (slots, prompt, auto-launch) inside it.
  `input` holds `controls` (bindings, keys held, Controls window), the
  gamepads, the stylus and typing. `display` holds the screen, its layout
  and fullscreen. `debugger` holds the breakpoint entry and the Memory,
  Graphics and CPU windows. The files the app keeps (settings, key bindings,
  controller bindings, cheats) are each a `ConfigFile<T>`: the value (it
  derefs to it), the path, and the error to show, with one `load` and one
  `store`.
- **Who touches what.** Each feature's `impl DesktopApp` block touches at
  most one sub-state. What spans several (running a frame, power-cycling,
  loading a state, applying a toolbar request, the stylus) is a short router
  method in `main.rs` or `ui.rs`, which hands each part what it needs. The
  setting widgets, the option setters and the Preferences rows take a
  `SettingsContext` (the settings and the session, borrowed together) in
  place of the whole app; `DesktopApp::settings_ctx()` makes one. The tool
  windows take `&System` and return what they want done (`CartAction`,
  `MemoryJump`, `PromptChoice`).
- **Toolbar.** The menus change only view state themselves (checkbox
  values, which windows are open). Everything else is a `ToolbarRequest`,
  which `apply_toolbar_request` applies after the toolbar (or the
  Preferences window) is drawn. Developer mode
  (`developer_mode=`) gates the debugger panel, the cartridge slot panel, the
  run controls and the inspection windows; turning it off closes them and
  clears breakpoints, write watches and profiling.
- **BIOS at startup.** The desktop tries `default_rom_dir()` (`$GC_ROM_DIR`,
  else the repository's `Roms` folder), then the BIOS files last loaded, then
  the open BIOS built in from `demo/`; `open_bios=true` (File > BIOS > Use the
  open BIOS) puts that one first. Files last loaded that no longer load are
  reported, not replaced, since save states need the BIOS they were made with.

## 7. Verification

How to run these checks, when, and how to investigate a failure is in [testing.md](testing.md).

| Check | Command | Covers |
|---|---|---|
| Scenarios | `gc-cli check` (76 scenario files, 112 fixtures) | Among them: BIOS boot and colour (intro, menu, Solitaire, launch carry-over), the Batman, Lights Out and MKT colour packs (skipped when the pack repository is absent; `rectangles.gcpack` covers the path; the per-game colour scenarios are in the pack repository), Sonic Jam and Batman high refresh, on-screen typing, the modem and Web Link, patch definition files |
| Fixtures | `gc-cli check --fixtures` | Builds and restores every fixture, including ones no scenario uses, and checks each end state against the fixture's `[end]` table (about 3 min cold) |
| Smoke | `gc-cli smoke` | All 23 carts against `tests/smoke-baseline.tsv` |
| Unit and integration tests | `cargo nextest run --workspace --release` (or `cargo test`) | `#[test]` functions: core 144, enhance 101, CLI 29, desktop 252, host 81, link 7. A test running past 60 s is killed (`.config/nextest.toml`) |
| Quick check | `tools/quickcheck.sh` (Stop hook) | Build, `cargo check --workspace --all-targets`, check (without `slow = true` scenarios) and smoke after source changes |
| Full check | `tools/fullcheck.sh` (before each commit) | A source-size stage (no file over 1,000 lines before its tests), quickcheck, the tests in release under nextest (a skipped ROM test fails when a ROM folder exists), `check --fixtures` when a crate it builds on or a fixture changed since its last pass, clippy with `-D warnings`, and a clippy pass on the `fuzz/` crate (`fuzz` stage) |
| Fuzzing | `fuzz/target/release/gc-fuzz run <target> --seconds 300` (see `technical-reference.md`) | Mutation runs of the five file parsers (savestate, softpatch, colour_pack, cheats, patch_defs) and the link protocol decoder (link), not part of fullcheck |

Every refactor step kept all scenario hashes and the smoke baseline
unchanged. Each enhancement got a scenario before it moved.

## 8. Known limitations and follow-ups

- **High-refresh Sonic is about 7% slower** than before the refactor: 14.5 s
  against 13.6 s for the same 1,000-frame run, from indirect hook calls on
  every instruction. Other games are unaffected. At 8x this leaves about
  13% headroom over real time instead of about 19%. A profiler run is the
  next step.
- **The Sonic death arc** moved unchanged, and no scenario reaches it yet.
- **`check` time.** Scenarios run in parallel, longest first by the longest
  time each has taken before (`target/check-times-scenarios.tsv`). After a
  rebuild every fixture is rebuilt from boot, so the cold run is the one that
  matters: about 1:30 for all scenarios and 50 s for quickcheck's
  `--skip-slow` set (warm: about 30 s). Thirteen scenarios are marked
  `slow = true`, so only fullcheck runs them: the three Batman ones (fixture
  chains of up to 45,000 frames, or 6x CPU), the three Sonic Jam high-refresh
  and infinite-lives ones (8x CPU), and the seven Williams high-refresh, HUD-skip
  and timed-walk ones (about 80 s each cold, under load). Most per-game colour
  scenarios moved to the colour packs repository on 2026-12-09 (its
  `tools/check.py` runs them with `gc-cli check --dir`); five stay here to test
  the colour pipeline: `bios-colour`, `bios-colour-launch`, `batman-colour`,
  `lights-out-colour` and `mkt-colour`. The timings above were measured before the move.
- **Desktop panels.** Many panels are still `impl DesktopApp` blocks. Since
  the desktop split, each one outside main.rs and ui.rs touches only one sub-state
  (session, input or display), and settings reach them through `SettingsContext`.
  What needs only its own state is a method on that state: the library's home
  screen and thumbnails are on `Library`, and save-state slot paths, the slot
  preview, rewind capture, the fast-launch test, the cartridge prompt, the
  cartridge title and the pause reason are on `Session`. New code follows that
  (CLAUDE.md: no new fields on `DesktopApp`).
- **Colour plans.** The per-game colour plans live in the pack repository
  ([COMplete-colour-packs](https://github.com/jonknibbs/COMplete-colour-packs), `docs/`), separate from `colour-pack-plan.md`.

## 9. History

| Commit | Change |
|---|---|
| `a4f3ef8` | gc-cli split into `args`, `harness`, `cmd/*` |
| `5276ec8` | `rgba_hash` checks; Lights Out colour scenario |
| `eb0dcf6` | `Enhancement` trait; Lights Out colour moved to `gc-enhance` |
| `1e42d30` | BIOS colour scenarios |
| `69d424f` | BIOS colour and Solitaire moved; shared detection helpers |
| `d693255` | Sonic Jam physics and high-refresh scenarios and fixtures |
| `19bb44e` | Sonic Jam moved behind CPU-step hooks; save-state format 12 with sections |
| `af85cdd` | `System` fields private behind a narrow API |
| `398b7ca` | Internal `Machine` struct |
| `0d9a3dd` | Desktop memory viewer extracted with its own state |
| `43cffb3` | Desktop split into feature modules and per-feature tests |
| `be60425` | Shared `default_rom_dir` |
| `0aece50` | Technical reference updated |
| `ac73b33` | Desktop uses the repository's `Roms`; `HANDOFF.md` removed |
| `3c9d658` | Size-capped file reads (`file::read_capped`), checked BPS offsets, mock mail limits |
| `1516058` | One enhancement save-state contract, documented on `Enhancement` and tested |
| `9e2ee59` | Sibling patch files: status-bar badge and Apply / Ask first / Ignore |
| `a3d2fde` | Parser fuzzing (`fuzz/`, `gc-fuzz`); colour packs read size-capped |
| `46df5e3` | Desktop split: `Session` sub-state (`03bb399` added cheats, patch set, BIOS problem and focus pause) |
| `c1209e9` | Desktop split: `Input` sub-state |
| `3ad1c64` | Desktop split: `Display` sub-state |
| `4afd37d` | Desktop split: large files split along their concerns |
