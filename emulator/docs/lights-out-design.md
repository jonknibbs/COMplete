# Lights Out ROM design and patching notes

These notes describe the supplied Game.com *Lights Out* cartridge as observed
through disassembly and this repository's emulator. They are a reverse-engineered
working model, not recovered source code or a verified hardware specification.
All addresses and bytes below are hexadecimal unless stated otherwise.

## Summary

- The cartridge is organized as BIOS-dispatched modes, with separate title,
  puzzle-selection, and active-play paths. It relies heavily on BIOS services
  for drawing, touch input, timers, and display-page switching.
- The active puzzle is a 6-by-6 grid represented by six bytes. The ordinary
  move toggles the chosen light and its in-bounds orthogonal neighbors.
- Gameplay does **not** continuously redraw at a fixed low frame rate in the
  observed idle states. The CPU polls rapidly and redraws when state changes.
  Optimizing gameplay is therefore more likely to involve input latency or
  redraw work than simply removing a global frame limiter.
- A one-byte change approximately doubled the existing **title animation's
  page-flip rate** in this emulator. It also makes that animation run faster;
  it does not raise the hardware LCD refresh rate, add intermediate frames, or
  establish that gameplay runs more smoothly.

## Identity and evidence

These addresses and the patch are specific to
[`Lights Out (1997) (71-735).tgc`](<../../Roms/Lights Out (1997) (71-735).tgc>):

| Property | Value |
|---|---|
| Size | 32,768 bytes |
| Header title | `Light Out` |
| Header game ID | `0917` |
| Cartridge CRC32 | `496EFA62` |
| Cartridge SHA-256 | `055CF2B460AD8E5C427B172FBE15AD8B163A471E2F00C4684A63B367129FF470` |
| BIOS used, internal / external CRC32 | `A0CEC361` / `E235A589` |

The emulator models a 5,529,600 Hz processor and approximately 59.732155
vertical blanks per second. Its [hardware model](hardware.md),
[technical reference](technical-reference.md), and
[compatibility notes](mame-compat.md) describe the implementation and its
limitations. In particular, modeled timings, DMA, touch, audio, and LCD behavior
must not be assumed to match physical hardware exactly.

The mode dispatch, routines, and lookup usage below combine static disassembly
with bank-aware execution traces. The board and timing examples are dynamic
observations from the named ROM and BIOS. Naming of less-tested modes and the
purpose of some state fields remain hypotheses; those are marked explicitly.

## Addressing: banks matter

The CPU address is **not** by itself a unique ROM location. In the emulator,
the windows `2000-3FFF`, `4000-5FFF`, `6000-7FFF`, and `8000-9FFF` are
independently mapped in 8 KiB units. MMU values below `20` select kernel
storage; values at or above `20` select a cartridge in the P3-selected slot.
The loader mirrors this 32 KiB cartridge into a 2 MiB image. For a
cartridge-mapped window, the corresponding byte in the original file is:

```text
file_offset = ((mmu_value << 13) + (cpu_address - window_start)) % 0x8000
```

For example, `MMU2=40`, `PC=4317` maps to file offset `0317`. Conversely,
`PC=56BA` with `MMU2=05` is kernel offset `B6BA`, whereas the same PC with
`MMU2=40` is cartridge offset `16BA`. Those are different instructions.
Always record the MMU values and cartridge slot alongside a PC.

DMA uses a separate convention: `DMBR` banks are 16 KiB units, not the MMU's
8 KiB units. In an observed drawing path, cartridge DMA bank `21` mirrors to
file offset `4000`. Graphics and code coexist in the image; unexecuted or
apparently empty bytes should not be assumed to be safe patch space.

The current [CLI](../crates/gc-cli/src/main.rs) has important debugging
limitations:

- Breakpoints, `--from-pc`, and PCs in write logs are not bank-qualified. A
  matching PC can therefore stop in BIOS/kernel code rather than the game.
- `trace` disassembles after executing an instruction. If that instruction
  changes an MMU mapping, the displayed instruction can be decoded from the
  **new** bank instead of the bank actually executed.
- `--log-writes` logs independently of the usual trace frame/break filters.
  Filter the resulting write log explicitly when measuring a time window.

For high-confidence tracing, capture the pre-instruction PC, MMUs, slot, and
bytes together, then compute file offsets. The bank-qualified findings here
used a temporary probe built against `gc-core`; the current CLI alone does not
qualify those addresses. A useful tooling improvement would be to add
bank-qualified breakpoints and pre-instruction byte/MMU logging to the CLI.
The bank-switch and cartridge rules are implemented in
[bus/mod.rs](../crates/gc-core/src/bus/mod.rs) and
[cart.rs](../crates/gc-core/src/cart.rs).

## Overall structure

The BIOS launches the cartridge at bank/address `40:4020`. The cartridge's
entry code dispatches on `r2`; title and puzzle paths return through BIOS
services, and the cartridge can subsequently be re-entered:

```text
BIOS / cartridge launch
  -> 4020: dispatch on r2
       0 -> 4072: title / initialization and animation
       1 -> 456B: puzzle dispatcher
            r12=0 -> 4585: setup
            r12=1 -> 45A2: puzzle-selection loop
            r12=2 -> 47D1: active-play loop
                       -> input and move handling
                       -> dirty redraw and solved check
       2 -> 4038: auxiliary entry, semantics not yet established
       3 -> 4064: auxiliary entry, semantics not yet established
```

In one fresh boot, entry `r2=3` was observed around frame 1258, `r2=0` at
frame 1553, and `r2=1` after title selection around frame 1928. These are
observations of one input sequence, not fixed transition deadlines. The
puzzle dispatcher restores its state before using `r12`: `5AA6` saves `rr12`
at `01BA` and `rr14` at `01B8`, while `5A9D` restores them.

### Useful cartridge routines

The offsets in this table assume `MMU2=40` and the `4000-5FFF` window:

| CPU address | File offset | Working interpretation |
|---|---:|---|
| `4020` | `0020` | Cartridge entry and `r2` dispatcher |
| `4317` | `0317` | Initialize a title-animation timer |
| `44B9` | `04B9` | Poll that timer before continuing the title loop |
| `456B` | `056B` | Dispatch puzzle states by `r12` |
| `45A2` | `05A2` | Puzzle-selection loop |
| `47D1` | `07D1` | Active-play loop |
| `47DF` / `4805` | `07DF` / `0805` | Branch and processing path for a cleared board |
| `4D3C` | `0D3C` | BIOS drawing-service wrapper, service `1D` |
| `4D79` | `0D79` | BIOS input-service wrapper, service `2F` |
| `4D85` | `0D85` | BIOS timer-creation wrapper, service `31` |
| `4E07` | `0E07` | BIOS page-flip wrapper, service `57` |
| `55D0` | `15D0` | Test dirty flags and redraw the board |
| `5AB1` | `1AB1` | Input-handling path |
| `5BCE` | `1BCE` | Resolve a selected position using row/bit tables |
| `5C28` | `1C28` | Normal, edge-bounded cross toggle |
| `5C5B` | `1C5B` | Alternate toggle pattern; mode-specific behavior needs study |
| `5C87` | `1C87` | OR the six rows to test for a cleared board |
| `5CAA` | `1CAA` | Solved/progress bookkeeping path |
| `5F33` / `5F89` | `1F33` / `1F89` | Configure / restore a Timer 1 callback path |

The wrappers enter the BIOS dispatcher through `20F1`; the listed service
numbers are BIOS service identifiers, not cartridge offsets. The page-flip
service toggles LCDC bit `40` in kernel code at `5B60`.

## Puzzle state and update flow

The active grid occupies direct addresses `C7-CC`, one byte per row. The low
six bits represent the six cells, with a set bit indicating a lit cell.
The normal move uses row and bit-mask lookup tables beginning at ROM offsets
`1BD9` and `1BFE`. Conceptually:

```text
on accepted cell (row, column):
    toggle (row, column)
    toggle each existing neighbor above, below, left, and right
    increment the move counter unless it is already FF
    mark the display dirty

if OR(all six row bytes) == 0:
    enter the solved / progress path
```

`C1` behaves as the move counter in the tested puzzle. `D9` contains dirty
flags: the drawing path tests bit `01` and subsequently clears flags at
`5823`. A set `r13` bit `04` selects the different toggle path at `5C5B`
instead of the normal cross at `5C28`, so the normal-cross description must
not be generalized to every game variant.

One reproducible regular puzzle began with row bytes
`[35, 15, 00, 00, 00, 00]`. A tap at screen coordinate `(18,18)` changed
the first two rows to `[36, 14]` and `C1` from `00` to `01`. In the same
emulated input sequence, taps at `(68,18)` and `(118,18)` then completed
puzzle 1; the display advanced to puzzle 2, and the observed rows were
`[00, 20, 00, 00, 00, 00]`. The displayed puzzle number changed from 1 to 2,
and `01BC` also changed from `01` to `02`. This supports a progress role for
that field, but persistence across power cycles has not been established.
These coordinates are emulator test inputs, not a fully verified physical
touch-grid specification.

## Graphics and timing

The emulator models two 8 KiB VRAM pages and a 200-by-160 display. Pixels
are packed four vertical 2-bit pixels per byte, 40 bytes per screen column.
It renders the selected page at vertical blank; drawing operations can use
DMA, during which the modeled CPU is halted. This is a useful analysis model,
not proof of physical LCD response or ghosting behavior.

In the sampled title path, the page-flip BIOS call itself took only a few
hundred modeled cycles; the much longer interval between flips was dominated
by the animation's timer-controlled loop. During one measured gameplay move,
the dirty redraw made 36 calls to the drawing wrapper and started DMA 37
times. A targeted dirty-cell redraw is therefore a possible optimization,
but it has not been implemented or proven safe. In particular, both display
pages, all visual states, transitions, and variant rules must remain
consistent.

### Idle and input observations

| Sample | Over 120 emulated frames |
|---|---|
| Puzzle selection, starting at frame 2500 | 16,325 visits to `45A2`; no framebuffer changes; no DMA starts |
| Active play, starting at frame 2620 | 15,101 visits to `47D1`; no framebuffer changes; no DMA starts |

Both samples recorded 452 Timer 1 interrupts and no taken LCD interrupt;
at the sampled state, `IE0=00`, `IE1=50`, and `LCDC=B0`. These are
state-specific observations, not claims about every screen. The visit counts
are polling-loop iterations, **not** rendered frames or simulation ticks.

For one top-left tap beginning at frame 2621, framebuffer changes appeared
at frames 2631 and 2632. This single sample does not establish a fixed
debounce or input-latency guarantee.

The cartridge also configures Timer 1 and a callback at `5DF8`, apparently
in a sound-related path, and later restores timer settings. Timer behavior
can affect more than rendering; globally speeding Timer 1 is not a justified
or safe FPS patch. The emulator does not establish complete audible-output
behavior, so sound and timing need independent validation.

## Board redraw flicker and the no-flicker display patch

When a move changes the board, and especially when a puzzle is solved, the
lower lights can appear to flicker. This is the game's own drawing, not an
emulation fault: the cartridge routine at `40:55D0` clears and redraws the
board top to bottom on the **visible** VRAM page (no LCDC page flips occur
during play, so there is no double buffering). A redraw takes about 54,000
modeled cycles, roughly 0.6 frame, so the image captured at the next vertical
blank can show the lower rows blank. These cycles use instant DMA (the core
default), so real hardware is not faster; with DMA timing the redraw is longer. A real LCD's slow response would
soften the effect; the emulator shows each captured frame sharply. `55D0` is
also called on every input poll and returns quickly when nothing is dirty.

The built-in patch `lights-out/no-flicker` (off by default) holds the last
completed image on screen while `55D0` runs in bank `40` of this cartridge,
then shows the finished board at the next vertical blank. It does not change
ROM bytes, CPU state, timing or save states. The hold is capped at four frames.
At most it delays an unrelated screen change by one frame. In the frame
2600-3000 solve sequence the unpatched run shows more than ten half-drawn
frames and the patched run shows none, while the final framebuffer and save
state match the unpatched run (see the `lights_out_*` tests in
[`rom_boot.rs`](../crates/gc-core/tests/rom_boot.rs)). A true ROM fix would
draw to the hidden page and flip, which needs free ROM space and knowledge of
the BIOS page-target selection that have not been established.

The hand-coded `lights-out/colour` presentation patch (removed on
2026-12-05 in favour of the `lights-out.gcpack` colour pack) coloured every screen the
known Lights Out cartridge draws on the supported BIOS: the copyright notice,
title, setup editor, puzzle-number keypad, exit dialog and gameplay, including
HELP-pressed and half-drawn frames. The board buttons start at `(6, 7)` and the
title marquee at `(1, 6)`. Both repeat every 25 pixels, and their 23-by-23
artwork has chamfered corners. The patch identifies screens from the presented
pixels: the panel "PUZZLE" label and separator, dialog frames, the title button
grid and an exact copyright-screen CRC. It never reads puzzle RAM, and it
classifies each button on its own, so a covered or cleared button uses a
neutral colour. Unidentified screens keep the LCD palette. The patch can be
combined with `lights-out/no-flicker`. See
the pack repository's `docs/lights-out-colour-plan.md` for the screen audit and
the detection rules.

Enable it with `gc-cli run --patch lights-out/no-flicker ...` or the desktop
menu **Emulation > Patches**. The title-animation experiment below is also
built in as `lights-out/fast-title`; the manual copy procedure remains for
testing outside this emulator.

## Experimental patch: faster title animation

At cartridge PC `4317`, file offset `0317`, the instruction
`78 00 02` loads `rr0=0002`. The subsequent wrapper invokes BIOS timer
service `31` and stores a handle in `CB`; the title loop polls that timer
using BIOS service `50`. Change only the immediate value:

| Location | Original | Experiment |
|---|---|---|
| Instruction at file offset `0317` | `78 00 02` | `78 00 01` |
| Changed byte at file offset `0319` | `02` | `01` |
| Resulting cartridge CRC32 | `496EFA62` | `A4F0D774` |
| Resulting cartridge SHA-256 | `055CF2B460AD8E5C427B172FBE15AD8B163A471E2F00C4684A63B367129FF470` | `EA629A1652DD1BF8B66B69C1EAF515E720441F2FDAE2A7AC16A9761744D8AFE1` |

With no title input during frames 1850-2100, LCDC write traces produced:

| ROM | Page flips | Mean gap | Approximate flips/sec |
|---|---:|---:|---:|
| Original | 40 | 544,314 modeled CPU cycles | 10.159 |
| Experimental | 79 | 272,263 modeled CPU cycles | 20.31 |

Consecutive flips were roughly 6 vblanks apart originally and 3 vblanks
apart with the patch (measured with the 5 MHz timer clock; earlier tables
here predate later timer and interrupt changes). These are **page flips**, not necessarily
unique displayed images. The experiment shortens a specific animation wait;
it speeds the animation instead of preserving its duration while adding
intermediate frames.

### Make a separate local test copy

The following PowerShell commands assume the current directory is
[`emulator`](..), the original ROM is in `..\Roms`, and Rust is installed at
its usual per-user Windows location. They verify the exact original image and
instruction, refuse to overwrite an existing destination, and leave the
original ROM untouched. Substitute `cargo` from your PATH if needed.

```powershell
$ErrorActionPreference = 'Stop'
$romDir = (Resolve-Path '..\Roms').Path
$original = Join-Path $romDir 'Lights Out (1997) (71-735).tgc'
$patched = Join-Path (Get-Location).Path 'Lights Out - animation test.tgc'
$expectedOriginal = '055CF2B460AD8E5C427B172FBE15AD8B163A471E2F00C4684A63B367129FF470'
$expectedPatched = 'EA629A1652DD1BF8B66B69C1EAF515E720441F2FDAE2A7AC16A9761744D8AFE1'

if (Test-Path -LiteralPath $patched) {
    throw "Refusing to overwrite: $patched"
}
if ((Get-FileHash -LiteralPath $original -Algorithm SHA256).Hash -ne $expectedOriginal) {
    throw 'Original ROM SHA-256 does not match the analyzed revision.'
}
$bytes = [System.IO.File]::ReadAllBytes($original)
if ($bytes.Length -ne 0x8000 -or $bytes[0x317] -ne 0x78 -or
    $bytes[0x318] -ne 0x00 -or $bytes[0x319] -ne 0x02) {
    throw 'ROM size or expected instruction differs; not applying patch.'
}
$bytes[0x319] = 0x01
[System.IO.File]::WriteAllBytes($patched, $bytes)
if ((Get-FileHash -LiteralPath $patched -Algorithm SHA256).Hash -ne $expectedPatched) {
    throw "Patched ROM hash mismatch; do not use $patched"
}

$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
& $cargo build --release -p gc-core -p gc-cli
if ($LASTEXITCODE -ne 0) { throw 'Release build failed.' }
$cli = '.\target\release\gc-cli.exe'
```

The patched image booted under the tested emulator BIOS without adjusting
the header. That does not prove that every BIOS, checksum scheme, flash
cartridge, or physical console accepts it. It is an experiment, not a
recommended replacement for the original.

### Reproduce screen checkpoints

Continue in the same PowerShell session after the preceding block. All taps
are specified in absolute emulated frame numbers; events after a run's
`--frames` limit have no effect. This runs both images from cold boot:

```powershell
foreach ($frames in 1900, 2500, 2620, 2680, 2920, 3000) {
    foreach ($cart in $original, $patched) {
        Write-Host "`nFrames: $frames  ROM: $cart"
        & $cli --roms $romDir run --cart $cart --frames $frames `
            --tap 1200:30:40:60 --tap 1900:100:103:60 `
            --tap 2501:180:151:20 --tap 2621:18:18:25 `
            --tap 2696:68:18:25 --tap 2771:118:18:25
        if ($LASTEXITCODE -ne 0) { throw 'Emulator run failed.' }
    }
}
```

With the specified BIOS and a fresh release build, expected framebuffer CRC32
values were (rechecked after later emulator changes; the built-in
`--patch lights-out/fast-title` gives the same Experimental column):

| Frame | Checkpoint | Original | Experimental |
|---:|---|---|---|
| 1900 | Title, before selecting a game | `BF89E09E` | `D6868D79` |
| 2500 | Puzzle selection | `12F47492` | `12F47492` |
| 2620 | Puzzle 1 started | `2A8A6B3E` | `2A8A6B3E` |
| 2680 | First move rendered | `DD747530` | `DD747530` |
| 2920 | Three moves completed; solve animation | `A41B2103` | `A41B2103` |
| 3000 | Puzzle 2 shown | `0E8F075F` | `0E8F075F` |

These use the default latched interrupts. With `--mame-irq` the title border
animation and the last boards differ: frame 1900 is `110C65DD` (original) and
`D6868D79` (experimental), frame 2920 is `1CE530F3`, and frame 3000 is
`42E5A423` (original) and `F94F2CF3` (experimental).

Matching screenshots and the tested solution are useful regressions, not a
proof that the patch preserves every gameplay, timing, or sound behavior.
Save states bind to cartridge size and CRC, so generate separate states for
the original and patched ROMs rather than loading one ROM's state into the
other.

### Reproduce the page-flip measurement

The next block creates a uniquely named temporary directory, makes separate
frame-1800 states, and logs writes to LCDC (`0030`). It measures writes at
kernel PC `5B60` during frames 1850-2100. Those PCs are not bank-qualified
in the CLI; the kernel mapping was confirmed independently in this analysis.

```powershell
$traceDir = Join-Path $env:TEMP ('lights-out-debug-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $traceDir | Out-Null
foreach ($item in @(
    @{ Name = 'original'; Cart = $original },
    @{ Name = 'patched'; Cart = $patched }
)) {
    $state = Join-Path $traceDir ($item.Name + '.gcs')
    $log = Join-Path $traceDir ($item.Name + '-lcdc.txt')
    & $cli --roms $romDir run --cart $item.Cart --frames 1800 `
        --tap 1200:30:40:60 --save-state $state
    if ($LASTEXITCODE -ne 0) { throw "Could not create $state" }
    & $cli --roms $romDir trace --cart $item.Cart --load-state $state `
        --steps 10000000 --until-write 30 --log-writes --out $log
    if ($LASTEXITCODE -ne 0) { throw "Could not trace $($item.Name)" }

    $hits = @(foreach ($line in (Get-Content -LiteralPath $log)) {
        if ($line -match '^\s*(\d+)\s+frame\s+(\d+)\s+pc\s+5B60\s+\[0030\]') {
            $frame = [int]$Matches[2]
            if ($frame -ge 1850 -and $frame -le 2100) { [long]$Matches[1] }
        }
    })
    if ($hits.Count -lt 2) { throw "Too few flips in $log" }
    $gaps = @(for ($i = 1; $i -lt $hits.Count; $i++) {
        $hits[$i] - $hits[$i - 1]
    })
    $mean = ($gaps | Measure-Object -Average).Average
    '{0}: {1} flips, {2:N0} cycles/flip, {3:N3} flips/sec' -f `
        $item.Name, $hits.Count, $mean, (5529600 / $mean)
}
Write-Host "States and trace logs: $traceDir"
```

## Next steps for smoother games

1. **Identify the actual rate to change.** Distinguish the physical LCD
   scan/response, emulator vblank, page flips, simulation updates, and input
   response. Static puzzle screens need not redraw every vblank.
2. **Measure a repeatable scenario.** Record ROM and BIOS hashes, inputs,
   screen checkpoints, bank-qualified PCs, dirty flags, DMA starts, and
   elapsed modeled cycles. Repeat on original hardware when possible.
3. **Separate speed from smoothness.** If the goal is smoother motion at the
   same game speed, investigate rendering more intermediate states while
   keeping simulation and animation duration fixed. Halving a delay merely
   runs the existing animation faster.
4. **Investigate bounded optimizations.** For gameplay, profile input
   acceptance and the 36-cell redraw first. A dirty-cell approach would need
   to update the correct VRAM page or maintain both pages coherently, and
   handle puzzle variants, selection, help, pause, transitions, and effects.
5. **Validate the whole system.** Compare original and modified builds on
   puzzle solutions, edge cells, controls, exits, timing, audio, progress,
   power-cycle persistence, other BIOS versions, and real hardware.

For another Game.com game, repeat the fingerprinting, bank mapping, tracing,
and before/after measurements rather than reusing these offsets. No general
refresh-rate patch has been established.
