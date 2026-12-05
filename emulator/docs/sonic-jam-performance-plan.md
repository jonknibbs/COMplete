# Sonic Jam high-refresh renderer investigation

## Status and scope

The proposed interpolation approach has been dropped. The renderer probe still
replays part of the game's drawing sequence in a separate emulated machine.
An optional `sonic-jam/high-refresh-movement` prototype uses machine-time
movement substeps, paces player/scene animations and object updates, and removes the physics prototype's
page-flip pacing. CPU speed remains a separate opt-in setting.

This is a non-interpolated proof of concept, not a finished speed-preserving
patch. Sonic's controlled movement is substepped; native spring forces, scene
animation clocks, and the object dispatcher are paced independently of drawing.
Full-game speed preservation and compatibility across all levels are not established.

Related research: [Sonic Jam design](sonic-jam-design.md) and
[physics patch](sonic-jam-physics-plan.md).

## Experiment

The `sonic_renderer_probe` example (removed on 2026-12-04; see the note
below) boots the known BIOS and Sonic cartridge, enters gameplay with scripted input,
holds Right, and captures the machine at a selected routine entry. The default
entry is `20:4C64`; `--routine BANK:PC` selects another entry reached by the
live game loop. It then:

1. Restores that snapshot into a separate machine and executes until the
   routine returns.
2. Checks that the live machine was untouched while the separate machine ran.
3. Runs the live routine and compares its result with the replay at the same
   CPU multiplier.
4. Repeats the isolated run at 2x, 4x, and 8x and compares VRAM.
5. Continues each run to the `20:55BD` page-flip stub and compares VRAM again.
   The tail may contain game logic; executing it in isolation is not proof
   that it is render-only.

The snapshot contains both VRAM pages and the state already prepared before
the selected routine. The probe does not yet recreate an entire frame
independently from a verified render-only input structure. It checks slot 0,
the supplied ROM revision (CRC32 `8B4A63F9`, size `0x200000`), and the known
BIOS pair.

> **Removed.** The probe compiled against core internals and had to be
> ported with every core refactor, so it was deleted in step 1 of
> [architecture-review.md](architecture-review.md). Its findings below stand.
> To rerun it, check out a commit that still has it:
> `git show 52457e1:emulator/crates/gc-core/examples/sonic_renderer_probe.rs`.
> For routine costs today, use `gc-cli profile --fixture sonic-jam-level1`;
> the `sonic-jam-hr-*` scenarios cover high-refresh behaviour.

It was run from the `emulator` directory as:

```powershell
cargo run --release -p gc-core --example sonic_renderer_probe -- '..\Roms' --samples 3
cargo run --release -p gc-core --example sonic_renderer_probe -- '..\Roms' --dma-timing --samples 3
cargo run --release -p gc-core --example sonic_renderer_probe -- '..\Roms' --physics --dma-timing --samples 3
cargo run --release -p gc-core --example sonic_renderer_probe -- '..\Roms' --routine 24:601E --dma-timing --samples 3
cargo run --release -p gc-core --example sonic_renderer_probe -- '..\Roms' --routine 24:67D6 --dma-timing --samples 1
cargo run --release -p gc-core --example sonic_renderer_probe -- '..\Roms' --high-refresh --rate-check 60
cargo run --release -p gc-core --example sonic_renderer_probe -- '..\Roms' --high-refresh --dma-timing --rate-check 60
```

`--samples` accepts 1-100; `--rate-check` accepts 1-300 vblanks to keep the
bounded emulation run within its instruction limit. Without `--dma-timing`,
DMA is instant. With
`--physics`, the existing physics patch and a 2x live CPU are used. These
are samples of the opening gameplay area, not coverage of all levels, player
states, or BIOS/cartridge revisions.
`--rate-check VBLANKS` compares page flips and Sonic's `$FC:$FD` position at
1× and 8× over the same elapsed emulated time. It can be combined with
`--high-refresh` and `--dma-timing`; page-flip counts can exceed the LCD's
59.7 Hz refresh because the game may flip more than once between vblanks.
Position is sampled at the page-flip stub after temporary collision/drawing
offsets have been restored. The probe also counts player animation changes
and ticks. Both rate-check runs use the selected patches; 1× is not an
unpatched reference when patches are selected.

## Routine profiling results

The fixed-input opening gameplay sample has a useful rendering decomposition.
The routines below are entered in the live program flow and can each be
replayed from an entry snapshot. They are **candidates**, not yet certified
render-only: compare output at the next page flip and investigate their RAM
writes and helper calls before integrating them.

| Leaf routine | Observed work | Observed isolated cost with timed DMA, 1× / 4× | Interpretation |
|---|---:|---:|---|
| `24:601E` | 130 blits; 10,818 changed screen pixels in this sample | 170,333 / 53,447 machine cycles | Level-tile/background pass. Its disassembly reads `$FA` and `$F8` camera words and screen-clips tile blits. |
| `24:67D6` (through wrapper `20:4C9A`) | 38 blits; 1,253 changed pixels | 56,136 / 20,704 cycles | A drawing-heavy object/UI pass. The wrapper may also call `25:6E71` when a separate condition is set; that branch was not reached. |
| `20:4FBD` (through wrapper `20:4CB9`) | 6 blits; 4,620 changed pixels | 25,106 / 5,953 cycles | Secondary draw work, dispatched through `20:4466`. |
| `25:603A` | 2 blits; 469 changed pixels | 3,543 / 891 cycles | Conditional small draw pass. Other states can take a different path. |

These are emulated machine-cycle timings from one opening-gameplay state,
not host wall-clock measurements. Wrapper and leaf counts overlap; do not
double count `4C9A` with `67D6`, or `4CB9` with `4FBD`. Their leaf blit counts
sum to 176, the 130 blits in `20:4C64` plus 46 after its return observed in
the default probe. This match is strong evidence for the sampled frame's
draw decomposition, not proof that all levels/states use the same path.
`24:6245`, `24:6494`, `24:6525`, `24:6307`, `24:6B1C`, `24:66C6`,
`24:6717`, `25:6375`, `20:4E0D`, and `20:4D5A` produced no blits when
probed at their reached entries in this state; several do change RAM and
should be treated as game/setup logic, not called speculatively as renderers.

The root `20:4C64` replay plus its continuation to the flip took 133,557
machine cycles at 4× with timed DMA (104,516 + 29,041), about 1.44 modeled
vblank periods. Starting at `24:601E`, the complete remaining path took
125,254 cycles at 4× (53,447 + 71,807), about 1.35 vblanks. With instant DMA,
the default `20:4C64`-to-flip path took about 84,217 cycles at 4×, below one
vblank, but excludes work before `4C64` and has little margin. Thus simply
replaying the sampled full path at 4× is not a robust 60 Hz budget with timed
DMA. The emulator now supports a maximum of 8×; results at that speed follow.
Host wall-clock throughput remains unmeasured.

## 8x support and measurement

The core, CLI, and desktop now accept 100-800% CPU speed. The desktop slider
uses the same shared limit and remains in 0.25× steps. Existing saved settings
and the 1× default are unchanged; no game or patch automatically selects 8×.
CPU speed is still a host setting: a load keeps the running speed. Format 13
states record the speed and its sub-cycle remainder. Timers, audio,
and vblank retain the original machine clock. Ordinary whole-game overclock
can still accelerate gameplay.

With timed DMA, the three stock-reference snapshots replayed at 8× produced:

| Snapshot | `20:4C64` cycles | Tail cycles | Combined cycles | Cycle-based throughput |
|---|---:|---:|---:|---:|
| 1 | 60,939 | 22,304 | 83,243 | 66.4 frames/s |
| 2 | 60,946 | 22,408 | 83,354 | 66.3 frames/s |
| 3 | 60,986 | 22,377 | 83,363 | 66.3 frames/s |

All three replayed VRAM images matched the reference byte-for-byte. The
combined path fits within the approximately 92,573-cycle refresh interval
with about 10% spare budget. This is not an 82 fps result from linear
extrapolation of 4×: waiting, outstanding DMA work, and interrupt timing
need not halve when the CPU multiplier doubles.

This is only the measured `4C64`-to-flip path, not a complete render-only
pipeline or host-performance guarantee. Other scenes, setup work, and the
problem of obtaining more frequent visual state remain open. Display refresh
is still approximately 59.732 Hz; the movement-substep prototype below is the
first attempt to create new visual state without interpolation.

## High-refresh movement prototype

The optional `sonic-jam/high-refresh-movement` runtime patch reuses the
experimental Sonic movement hooks. Acceleration, gravity, and displacement
use elapsed emulated machine cycles relative to the physics model's
five-vblank step, not the reciprocal CPU multiplier. Logical speed stays in
the game's velocity bytes; fractional displacement is supplied separately to
the original collision/integration calls. This prevents substep distances
from being mistaken for the player's speed.

The verified player animation routine at `23:6028` advances at most once per
five vblanks. Extra renders do not advance `$E6`/`$E7`. A repeated jump launch
call during the same animation does not restart the high-refresh arc.
Movement bypasses the animation's move-once gates for controlled running
and airborne states, allowing genuine intermediate positions without interpolation.
For ROM-owned arcs (springs/knockback), `29:676A` and `29:6980` retain the original
forces but run only on native ticks. This avoids consuming the spring impulse
at the accelerated render rate, without applying the physics jump-release cap
to a spring. The jump launch (`$DF` 07) is excluded from that gate: `23:616B` marks
Sonic airborne before the `29:68A0` jump hook takes the arc, so skipping the path on
an extra render let the floor snap (`23:7260`-`7292`) cancel the jump into the ROM's
own arc, whose air code zeroed a slow run's speed.

The game's own spin dash (Down+A, released as `$DF` 09, then rolling in `$DF`
0A) is not part of the shared movement model: its launch speed comes from the
motion table store at `29:6831`. Under high refresh that store is boosted by
20% (speed 20 to 24, flags kept), so the dash travels about a fifth further.
The death sequence (`23:7EBD`, `$DF` 0D) is a self-contained step/draw/flip
loop through `20:55BD`. Its arc rises with `$E4 -= 6; $E9 -= $E4` until `$E9` <=
0x14, then falls from 0 with `$E4 += 0x0A; $E9 += $E4` until `$E9` >= 0xBA. Under
high refresh the step, carry test, and loop checks (`7EDA`/`7EDD`/`7EEE` and
`7EF3`/`7EF7`/`7F08`) are hooked: whole steps happen every five vblanks of
machine time with the game's exact values, and renders in between draw `$E9`
part of the way to the next step. The fall's first step slides from the
rise's apex, since the game restarts `$E9` at 0, and the apex keeps its full
step, so the arc has the original length. The rest of the sequence keeps the
physics patch's five-vblank flip pacing, so it does not run several times faster. The native tick is latched at `23:6053` for the whole loop, so crossing
a vblank during rendering does not change which logic is due.

The object dispatcher (`26:602E`) both advances and draws enemies: its
per-object handlers (`6A70`, `749E`) issue the sprite blits. Extra renders
still run it, so enemies are drawn every render, but every RAM write it makes
outside interrupt handlers (on-chip `0x80`-`0x3FF` and extended RAM) is undone
when it returns. Enemy AI, collisions, and animation therefore advance only on
native ticks, as if the call had been skipped, while its VRAM output remains.
An earlier version skipped the call outright, which made enemies flicker
because they were drawn on only one render in five or more.

Enemies still move in whole native steps (for example 4 or 8 px), and the
dispatcher draws each object before moving it, so a native tick shows the old
position and later renders the new one. To make that motion continuous, each
native run records the world position (`$F4`/`$F6`, the current object's X/Y
while it blits) of every object it draws, in drawing order. On extra renders
the emulator offsets that object's DMA destinations from the new position back
towards the recorded one, by the fraction of the native period still to go,
clipping at the page edges. Blit Y is world X minus camera `$F8`; blit X is
world Y minus camera `$FA`. The slide ends exactly where the next native tick
draws the object, so the shown position matches the unpatched game at each
tick. Steps over 16 px (spawns, respawns, or objects whose drawing order
changed) are drawn unshifted. This is presentation only: no game RAM changes.

Extra renders skip the
animation updates for ring rotation (`24:6506`), spring/scenery phase (`24:6B48`),
pickup sparkles (`24:66C6`), shared phases (`23:6602`, `23:661C`), and power-up/
damage timers (`29:6E93`, `23:7FA4`). Mixed draw/update paths skip only the clock
advance: scrolling scenery (`20:4DAA`), background phase (`25:679D`), and scattered
ring lifetime (`24:6311`). Their drawing and collectible checks still run.
The ROM's per-loop friction (`29:6850`, speed -1) and airborne
decelerate-to-4 (`29:6860`) run only on native ticks where the shared movement
model does not replace them, notably the `$DF` 20 landing state. Previously
they ran once per render there, so landing with the d-pad released lost
most of Sonic's speed.
Gaps longer than ten vblanks contribute at most two physics steps to avoid
a large displacement after stalls or scene transitions.

High-refresh uses the same momentum, jump, air-control, slope, and tree-loop
hooks as the physics prototype, even when the physics option is not selected.
Enabling both does not add another layer of physics: high-refresh selects the
shared movement model with substeps and disables the physics-only five-vblank
minimum pacing. While a high-refresh patched cartridge is inserted, CPU speed
is automatically overridden to 8×. Disabling the patch or removing/replacing
the cartridge restores the configured speed, without changing the saved
preference. Desktop speed controls show the override and are disabled until
the patch is removed. Vblank, timers, sound, and movement timing remain
machine-time based.

The `sonic-jam` save-state section stores the substep clock, timing
remainder, animation phase, movement fractions, and latched native tick (the
layout version 11 states stored after the machine fields; see
[`sonic_jam/state.rs`](../crates/gc-enhance/src/sonic_jam/state.rs)). Version 10
loads its timing with the tick enabled until the next loop; version 9 and
earlier default the timing state while preserving the older physics data.

### Timing and controls regressions

The ROM-backed tests start from the same unpatched frame-3100 opening snapshot.
The reference is physics alone at 2×; the high-refresh run selects both
patches at 8×. Measurements over 60 vblanks holding Right:

| DMA mode | Reference / high-refresh flips | Reference / high-refresh travel | Reference / high-refresh animation changes |
|---|---:|---:|---:|
| Instant | 12 / 101 | 45 / 41 px | 13 / 13 |
| Timed | 12 / 81 | 45 / 42 px | 13 / 13 |

After releasing Right, the reference stopped in 59 vblanks; high-refresh stopped
in 57 with instant DMA and 58 with timed DMA. Reference stopping
distance was 39 pixels; high-refresh was 43 pixels with instant DMA and 44 with
timed DMA. Reversal tests require leftward movement within 60 vblanks and at
most 12 pixels of forward drift. The optional physics model's intentional
ground momentum is retained; its friction constants have not been retuned.

The prior CPU-ratio prototype produced 107 animation changes over the same
instant-DMA second and only 28 pixels of travel with timed DMA. The new
animation/controls regression was run against that previous behavior and
failed on animation cadence, then passed with the timing fix restored.

High-refresh alone and both patches in either order produced identical saved
states throughout the tested movement/jump run. Sonic rose 65 pixels (versus
74 in the coarse-step reference), retained air momentum, and landed on the
original floor. A mid-jump save/load preserved the sampled trajectory within
one pixel and retained the same airborne state.

Five-second high-refresh samples produced 60 player animation ticks with instant DMA
and 26 with timed DMA, both below the 61-tick ceiling including the initial
tick. Their page-flip totals were 469 and 175 respectively. Different gameplay
states can leave the player animation routine; these checks enforce
the animation time limit, not full-game motion equivalence. Collisions,
transitions, and longer scene-dependent behavior still need
measurement. Page flips are not unique LCD frames, and no universal 60 Hz or
full-game same-speed result is claimed.

### Spring and scene regressions

The spring regression executes the real `29:7440` ROM callback from the opening
snapshot, testing its default and type-3 impulses with jump released. Both runs
land at the original floor (Y=834), and a mid-arc save/load reproduces the sampled
trajectory. Under high refresh, each spring launch store (`29:73FB`, `7451`,
`7459`, `7461`, `747C`, `7810`) raises the ROM's upward `$E4` velocity by 10%
(`SPRING_LAUNCH_BOOST`), so springs rise about a fifth higher and stay in the air
about a tenth longer. The regression checks that boost (height +15% to +30%,
arc time +0% to +20%) against physics-only 2x. The table below predates the
boost and is kept as the unboosted baseline:

| DMA | Spring | Reference rise / landing vblanks | High-refresh rise / landing vblanks |
|---|---|---:|---:|
| Instant | Default | 540 / 118 | 545 / 120 |
| Instant | Type 3 | 264 / 83 | 267 / 82 |
| Timed | Default | 540 / 118 | 550 / 121 |
| Timed | Type 3 | 264 / 83 | 270 / 83 |

A separate 60-vblank stationary scene test counts actual RAM clock writes for
ring rotation, scrolling scenery, background phase, pickup sparkles, enemy
state, and scattered-ring lifetime. Reference and high-refresh counts match
exactly: `[13, 12, 24, 13, 26, 13]` with instant DMA and
`[12, 12, 24, 12, 24, 12]` with timed DMA. Rendering still produces 99/80 flips
against the reference's 12. The test activates pickup/scattered-ring counters
explicitly so inactive effects cannot give a vacuous pass.

Disabling the new native-rate gates made both regressions fail: the default
spring rose only 81 px and landed after 18 vblanks, while scene clocks advanced
up to 194 times in 60 vblanks. Restoring the gates passed both DMA modes.
These tests cover the identified update paths, not every spring orientation,
enemy type, boss, or level.

## Replay equivalence observations

On the current build, three consecutive sampled loops in each of the above
root and tile-renderer configurations produced:

- At 2×, 4×, and 8×, the sandbox VRAM matched the reference byte-for-byte after
  `20:4C64`, `24:601E`, `24:67D6`, `20:4FBD`, and `25:603A`, and through the
  next page-flip stub in the test matrix.
- With stock CPU and either DMA setting, the same-speed sandbox also matched
  the complete serialized live state at the routine return.
- With physics and timed DMA, the first same-speed replay differed by one
  machine cycle at routine return, although RAM, extended RAM, and VRAM
  matched. The remaining two samples had identical serialized state. State
  loading reset the CPU overclock fractional remainder (format 13 now saves
  it and restores it at the same speed); that was a plausible explanation, but
  the experiment did not establish the cause. A production
  isolated context must preserve or explicitly account for timing phase.
- These drawing routines change RAM as well as VRAM. Many changed bytes are
  temporary scratch, but that has not been exhaustively proved. In particular,
  `67D6` calls display/timer and counter helpers. Audit all writes and runtime
  services before treating any pass as pure or replay-safe.
 
The probe did not encounter the conditional `25:6E71` call from wrapper
`20:4C9A`; it must be reached through a different gameplay state before the
object/UI pass can be considered fully mapped. The smaller draw-pass test
matrix covered one snapshot per routine at 2×, 4×, and 8×, while the root and tile
pass were sampled over three consecutive loops per configuration.

## Next steps

1. Finish classifying the four observed drawing leaves, their memory writes,
   call dependencies, timer/IRQ behavior, and unobserved conditional paths.
   Establish which inputs are read-only and which writes are scratch.
2. Test independent replay in more scenes: jumps, scrolling, enemies, slopes,
   tree loops, damage, transitions, other games in the cartridge, and physics
   on/off. Verify page pixels, palette/masks, and no live changes.
3. Investigate the overclock phase discrepancy and avoid relying on a
   save-state reload as a complete clone of nonserialized runtime state.
4. Measure release-build host time and broader scene coverage at 8× before
   choosing a renderer budget. The extended CPU range is implemented in core,
   CLI, desktop settings, and regression tests; this is not yet a default
   performance patch policy.
5. Extend the substep experiment to other time-dependent state, especially
   the in-game timer, object motion, animation, collision, and transitions.
   Compare longer runs in both DMA modes and across levels; do not infer
   overall speed preservation from Sonic's one-second displacement alone.
6. Measure host wall-clock performance and visible vblank output, including
   dropped flips, at 8×. Promote the patch beyond experimental only after
   multi-scene speed, save/load, physics coexistence, and audio regressions
   pass.

Do not silently enable whole-game overclocking as the patch. The current
prototype explicitly scales only Sonic's hooked movement; it does not yet
prove that the rest of the game retains stock speed.
