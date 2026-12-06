# Williams Arcade Classics: design, timing, and a path to 60 Hz

These notes cover the supplied Game.com *Williams Arcade Classics* cartridge.
They are observations from this emulator, not recovered source code or
measurements on the physical console. Addresses and bank numbers are
hexadecimal. No ROM patch has been established or applied.

## Summary

- The cartridge contains Joust, Defender II, and Sinistar. All three reached
  their respective gameplay screens using the scripted inputs below.
- In one 300-vblank Joust gameplay sample, the display-page bit changed about
  **22.3 times per second**, but the framebuffer changed at 139 of the 300
  vblanks. Page flips are therefore not equivalent to visible frames or
  necessarily to simulation updates.
- Defender II and Sinistar also flip well below 60 times per second in these
  samples, but the scenes and workload change during measurement. Holding
  Right returned Defender II to its menu and took Sinistar to an instructional
  screen; their full-window rates are not sustained gameplay FPS.
- A 60 Hz output needs more than a faster display refresh. Preserving game
  speed while adding genuinely new images requires identifying each game's
  simulation and render state, then interpolating or re-rendering presentation
  without advancing the original simulation. The proposed steps and
  acceptance tests are [below](#path-to-60-hz); this is not yet implemented.

## Identity and model

The measurements use
[`Williams Arcade Classics (1997) (71-722).tgc`](<../../Roms/Williams Arcade Classics (1997) (71-722).tgc>)
and the following BIOS images:

| Property | Value |
|---|---|
| Cartridge size | 1,048,576 bytes |
| Header title / ID | `ARCADE CL` / `1A15` |
| Header location | File offset `000000` |
| Header entry bank / address | `80:4020` |
| Cartridge CRC32 | `F894065D` |
| Cartridge SHA-256 | `53C07D5D086D0A4A435907271880FAE5C718A8BDF8A7B95552C89FBCF49B53F2` |
| Internal / external BIOS CRC32 | `A0CEC361` / `E235A589` |

The modeled CPU is 5,529,600 Hz and the LCD is approximately 59.732155
vblanks per second, or about 92,573 CPU cycles per vblank. The core renders a
snapshot at vblank; its DMA currently completes without modeled elapsed time.
Timer, audio, LCD, touch and DMA behavior are approximations; see the
[hardware model](hardware.md) and [compatibility notes](mame-compat.md).
These measurements do not establish physical hardware timing.

## Cartridge organization

In the emulator, this 1 MiB image is mirrored into a 2 MiB cartridge space.
For a window actually mapped to this cart, its original file offset is
`((bank << 13) + (pc - window_start)) % 0x100000`. Bank `80:4020`, for
example, maps to file offset `000020`. CPU addresses alone do not identify
the executing ROM: BIOS/kernel banks and cartridge selection matter.

Static disassembly at `80:4020` dispatches on `r2`: `0` to `403B`, `1` to
`407E`, `2` to `4066`, and `3` to `4063`; other values return `r0=3`.
The code at `407E` uses `$BF` as an index into a table of state handlers.
The path at `80:42B8` selects a bank and jumps through a table indexed by
`$BE`. In the idle timing samples, bank-qualified tracing observed this
dispatch with `$BE=3`, bank `81`, `r2=1` 138 times for Defender II, and with
`$BE=4`, bank `84`, `r2=1` 149 times for Sinistar. This is not a complete
map of either game: the same dispatch was not observed during the Joust
sample, which executed cartridge code in banks `82` and `83`.

The cartridge has BIOS-service wrappers including `80:4950` for service
`57`, which reaches kernel `05:5B60` and toggles LCDC bit `40`. In the
six timing samples below, each observed display-page change occurred at that
kernel instruction. The service itself does not wait for vblank; this alone
does **not** prove that the games have no other busy-wait or pacing mechanism.
The common cartridge trampoline at `80:491B` is not a unique game-loop entry.

## Reproducible game entry

Starting from cold boot, hold the BIOS cartridge icon at `(30,40)` for frames
1200-1259. At frame 2005 choose a game as follows, then hold A during frames
2450-2479 to select the one-player option:

| Game | Selection at frame 2005 | Frame 3100 screen | Framebuffer CRC32 |
|---|---|---|---|
| Defender II | A for 30 frames | Ship, terrain and scanner | `94DF8EE6` |
| Joust | Touch `(25,50)` for 30 frames | Platforms and riders | `E0AE08E3` |
| Sinistar | Touch `(170,50)` for 30 frames | Ship, playfield and HUD | `7B865369` |

The initial menu at frame 2000 has CRC `3C02B261`. These are snapshots of
one BIOS/emulator configuration, not proof of complete playability. The
timing starts from the frame-3100 saved state, with either no buttons or Right
held for the next 300 vblanks.

## Timing observations

The [timing example](../crates/gc-enhance/examples/cartridge_timing.rs) steps
the complete machine, compares LCDC bit `40` after every step, compares
framebuffer CRCs at consecutive vblanks, and collects optional DMA
diagnostics. Intervals are from frame 3100 to frame 3400. Rates below are
the total number of page changes divided by the **entire** interval, not just
the span between first and last changes. The example also reports the latter
for comparison.

| Game / input | Page changes | Page changes/s | Vblanks with different framebuffer CRC | Changes in each successive 100-vblank window |
|---|---:|---:|---:|---|
| Defender II / idle | 141 | 28.07 | 122 | 49, 59, 33 |
| Defender II / Right | 58 | 11.55 | 54 | 46, 12, 0 |
| Joust / idle | 112 | 22.30 | 139 | 38, 37, 37 |
| Joust / Right | 116 | 23.10 | 153 | 40, 38, 38 |
| Sinistar / idle | 190 | 37.83 | 61 | 58, 72, 60 |
| Sinistar / Right | 86 | 17.12 | 19 | 28, 29, 29 |

By frame 3400 the Defender II Right run is back at its title menu and the
Sinistar Right run shows instructions about Sinibombs. In that latter run
the last 100 vblanks had **zero** changed framebuffer CRCs despite 29 page
changes. Conversely, Joust's idle framebuffer changed more often than its
page bit, so some changes occurred without a page switch. Different pages can
contain identical pixels, and a displayed page or palette can change without
a switch. CRC changes are a useful screen-change proxy, not a count of
independently rendered animation frames.

For Joust idle, consecutive page changes were 204,085-282,443 modeled cycles
apart: 36 gaps spanned two vblanks and 75 spanned three. This is about
2.2-3.1 vblank budgets per observed page interval, but it does not isolate
rendering time or rule out software waits. It is not a proven required CPU
multiplier.

Across each complete 300-vblank sample, the CPU reported halted for 0.05%
to 0.19% of modeled cycles, and no unknown opcodes or LCDC interrupts were
taken. The Timer 1 vector `1012` was taken 2,242 times in Joust idle,
38,108 in Defender II idle, and 19,411 in Sinistar idle. A low halted fraction
does not rule out a busy-wait or establish CPU utilization on real hardware.

| Idle sample | DMA transfers | Requested pixels |
|---|---:|---:|
| Defender II | 10,434 | 6,262,176 |
| Joust | 3,438 | 5,100,688 |
| Sinistar | 12,917 | 7,185,253 |

Requested pixels are transfer width times height, including transparent or
clipped pixels; they are not unique drawn pixels. Graphics tracing starts at
the saved instruction boundary, so its first captured frame can be partial.
As modeled DMA has no duration, these totals cannot predict physical-console
rendering time.

## Path to 60 Hz

| Approach | What it provides | Limitation |
|---|---|---|
| Present the unchanged framebuffer at 60 host Hz | Smooth host presentation cadence | Repeated images are not new animation frames; the native LCD model runs at 59.732 Hz. |
| Increase emulated CPU speed | An experiment to test CPU headroom | Not yet tested here; may change simulation speed, timers, audio, input and game behavior. It does not by itself prove a faithful 60 Hz result. |
| Patch a wait or force a page flip | Potentially faster execution or different cadence | No safe wait or patch has been identified, and page flips are not a reliable gameplay-frame signal. |
| Preserve native simulation and synthesize presentation | New intermediate images without intentionally speeding up game logic | Requires game-specific object/camera mapping, draw ordering, transitions and timing; not implemented. |

Recommended implementation sequence:

1. **Establish gameplay baselines.** Record longer, separately scripted active
   play for all three games, including movement, collisions, death, menus,
   pause, audio and game-over transitions. Identify simulation tick boundaries
   independently of page flips and validate positions and game-time counters.
2. **Investigate pacing before modifying it.** Profile busy loops, timer
   polling and rendering separately. If adding a CPU multiplier, decouple it
   from peripheral clocks, make it opt-in, and compare state evolution and
   audio against the native run. Do not assume that a 2.2-3.1× multiplier
   follows from Joust's flip intervals.
3. **Prototype Joust presentation first.** Trace its banks `82`/`83` to map
   player, enemies, platforms and animation states; identify draw operations
   and camera/coordinate transforms. Keep the unmodified native simulation
   authoritative. At host presentation times, re-render matching objects at
   interpolated positions between consecutive simulation snapshots. Keep
   static layers and HUD stable; handle sprite identity, transparency,
   occlusion and changing animation frames explicitly.
4. **Handle discontinuities and latency.** Use native images or snap at
   spawns, deaths, collisions, scene changes and unrecognized states rather
   than interpolating across them. Two-snapshot interpolation normally adds a
   simulation interval of latency; measure that and input responsiveness.
   Never write interpolated state back into the emulated machine.
5. **Validate and generalize separately.** With enhancement disabled, require
   identical native state, audio and framebuffer checkpoints. With it enabled,
   compare native simulation state at matching times, demonstrate genuinely
   intermediate positions during motion, verify at least 60 host
   presentations per second under load, and inspect transitions for artifacts.
   Only then repeat the mapping for Defender II and Sinistar.

The physical model's 59.732155 Hz is not exactly 60 Hz: simply presenting its
unchanged vblank images on a 60 Hz host repeats roughly one image every
3.7 seconds. A 60 Hz synthesis schedule should use timestamps, not change the
emulated hardware clock to 60 Hz or silently alter game speed.

## Reproduce the measurements

From `emulator`, with the identified BIOS and cartridge in `..\Roms`, the
following builds the CLI and timing example, verifies the three gameplay
checkpoints, and measures idle and Right from each saved state. The temporary
directory contains save states only, not ROM data; its path is printed for
later inspection or removal.

```powershell
$ErrorActionPreference = 'Stop'
$romDir = (Resolve-Path '..\Roms').Path
$cart = Join-Path $romDir 'Williams Arcade Classics (1997) (71-722).tgc'
$sha = '53C07D5D086D0A4A435907271880FAE5C718A8BDF8A7B95552C89FBCF49B53F2'
if ((Get-FileHash -LiteralPath $cart -Algorithm SHA256).Hash -ne $sha) {
    throw 'Cartridge SHA-256 does not match the analyzed revision.'
}
cargo build --release -p gc-cli
if ($LASTEXITCODE -ne 0) { throw 'CLI build failed.' }
cargo build --release -p gc-enhance --example cartridge_timing
if ($LASTEXITCODE -ne 0) { throw 'Timing example build failed.' }
$cli = '.\target\release\gc-cli.exe'
& $cli --roms $romDir bios
if ($LASTEXITCODE -ne 0) { throw 'BIOS selection failed.' }
$dir = Join-Path $env:TEMP ('williams-analysis-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $dir | Out-Null
$cases = @(
    @{ Name = 'defender'; Selection = @('--press', '2005:a:30'); Crc = '94DF8EE6' },
    @{ Name = 'joust'; Selection = @('--tap', '2005:25:50:30'); Crc = 'E0AE08E3' },
    @{ Name = 'sinistar'; Selection = @('--tap', '2005:170:50:30'); Crc = '7B865369' }
)
foreach ($case in $cases) {
    $state = Join-Path $dir ($case.Name + '.gcs')
    $args = @('--roms', $romDir, 'run', '--cart', $cart, '--frames', '3100',
              '--tap', '1200:30:40:60') + $case.Selection +
            @('--press', '2450:a:30', '--save-state', $state)
    $out = & $cli @args
    if ($LASTEXITCODE -ne 0) { throw "$($case.Name): gameplay run failed." }
    if (-not ($out -match "framebuffer crc32 $($case.Crc)")) {
        throw "$($case.Name): unexpected gameplay framebuffer."
    }
    foreach ($input in @('idle', 'right')) {
        Write-Host "`n$($case.Name) / $input"
        & .\target\release\examples\cartridge_timing.exe $romDir $cart $state $input
        if ($LASTEXITCODE -ne 0) { throw "$($case.Name): timing run failed." }
    }
}
Write-Host "States saved in $dir"
```

Different emulator revisions may legitimately change checkpoints or timing.
The game-specific bank observations were obtained with an additional
pre-instruction, bank-qualified probe; the timing example does not report them.
