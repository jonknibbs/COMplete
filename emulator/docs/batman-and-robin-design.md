# Batman and Robin ROM design and timing notes

These notes describe the supplied Game.com *Batman and Robin* cartridge as
observed in this emulator. They are a reverse-engineered working model, not
recovered source code or a verified hardware specification. Addresses, bank
numbers, and bytes are hexadecimal unless otherwise stated. Gameplay and patch
analysis remain incomplete. No ROM modification is described. The optional,
emulator-only `batman-and-robin/high-refresh` enhancement leaves the ROM
unchanged; see [the enhancement](#the-batman-and-robinhigh-refresh-enhancement-prototype).

## Summary

- The BIOS header points to cartridge bank `20`, CPU address `402F`. In a
  traced boot, the entry was reached with `r2=3` and then `r2=0`; static
  disassembly also shows an `r2=1` path. The default path returns zero.
- In the tested sequence, A opens the title menu, A selects Start, A selects
  the initial hero, and a touch at `(82, 135)` selects Start on the equipment
  screen. Holding Right in gameplay changed the displayed scene.
- During one idle gameplay sample, the LCD display-page bit changed 117 times
  in 300 modeled vblanks, approximately 23.3 changes per second between the
  first and last observed changes. This is not a measurement of simulation
  updates, unique animation frames, or physical LCD refresh.
- Two BIOS service wrappers were the last cartridge instructions before those
  sampled gameplay page changes. The main cartridge path also polls input and
  checks timer state, but no particular wait has yet been proven to be a safe
  frame-rate patch.
- A later profile, made while the emulator's timers ran about 2.2 times too
  fast, found gameplay **CPU-bound, with one game update per page flip** at
  about 38.8 updates per second, rising to about 46 with a 1.5× overclock.
  See [Frame-limiter profile](#frame-limiter-profile). With the corrected
  5 MHz timer clock the game's own pacing gate caps it at about 21 updates
  per second at any speed, close to the 20 per second seen on hardware.
- That gate is a BIOS software timer checked at `20:41F7` and counted down by
  the cartridge's Timer 1 handler every tenth interrupt. See
  [Update gate](#update-gate). The `batman-and-robin/high-refresh`
  enhancement keeps that gate and draws extra frames between updates, giving
  about 60 frames per second at the original game speed.
- **Real hardware is about half as fast as instant DMA.** A recording of the
  physical console shows about 20 updates per second (2.8-2.9 vblanks per
  update) in a scrolling scene with enemies. With the optional DMA timing (on
  by default in the desktop, 1.0 cycle per pixel) the emulator's scenes with
  enemies run 2.8-3.2 vblanks per update; the lighter first scene runs about
  2.5. See [Speed on real hardware](#speed-on-real-hardware).

## Identity and evidence

The findings apply to
`Batman and Robin (1997) (71-709).tgc` (not included; use your own dump).

| Property | Value |
|---|---|
| Size | 2,097,152 bytes |
| Header title / ID | `Batman` / `0A31` |
| Header location in image | `040000` |
| Header entry bank / address | `20:402F` |
| Cartridge CRC32 | `B336E530` |
| Cartridge SHA-256 | `30B889C30EDE7F5994D96CF6A4CCCBB5BC2B78864758F0A3ED5147555C768C47` |
| Internal / external BIOS CRC32 | `A0CEC361` / `E235A589` |

The header parser labels its entry fields tentative, but this particular entry
was independently observed in a bank-qualified trace. The modeled CPU rate is
5,529,600 Hz, with approximately 59.732155 vblanks per second. Refer to the
[hardware model](hardware.md) and [compatibility notes](mame-compat.md) for
emulator limitations. In particular, sound is incomplete and the touch-grid
mapping is tentative; neither timing nor compatibility with physical
hardware is established by these observations.

## Addressing and observed dispatch

This image is the full 2 MiB cartridge size, so in the modeled cartridge
window its normalized offset is also its original file offset:

```text
file_offset = (MMU_value << 13) + (CPU_address - window_start)
```

For example, `MMU2=20`, CPU `402F` is file offset `04002F`, and
`MMU3=2A`, CPU `6000` is offset `054000`. This calculation applies only
when the bank actually maps this cartridge in the relevant window. BIOS
banks, the selected cartridge slot, and instructions spanning windows must be
handled separately. Do not copy this formula unchanged to the 1.75 MiB images:
their loader placement differs.

The initial BIOS-menu probe held the Cartridge icon from frame 1200 through
1259. A temporary `gc-core` probe recorded the mapping before each instruction
and excluded steps that took an interrupt before executing the instruction:

| Frame | Entry | `r2` |
|---:|---|---:|
| 1258 | `20:402F` | `03` |
| 1552 | `20:402F` | `00` |

Those frame numbers describe one boot and input sequence, not guaranteed
deadlines. The entry compares `r2` with zero, one, and two:

```text
20:402F entry
  r2=0 -> 20:406D
  r2=1 -> 20:40CF
  r2=2 -> 20:4042
  otherwise -> return r0=0
```

Static disassembly establishes the branches; it does not by itself establish
the meaning of every mode. In the scripted menu-to-game run, `20:40CF` was
repeatedly executed, but no further `20:402F` entry was observed between
frames 1800 and 3700. The game therefore must not be described as necessarily
re-entering the header entry on every loop iteration.

### Selected routines and state

These addresses use `MMU2=20` unless the table specifies another window.
Interpretations are limited to what was observed in the tested run or read
directly from the disassembly.

| Location | Original file offset | Observation |
|---|---:|---|
| `20:402F` | `04002F` | `r2`-based entry dispatch |
| `20:406D` | `04006D` | Mode-zero initialization path; configures banks and calls BIOS wrappers |
| `20:40CF` | `0400CF` | Repeated path in the tested title/menu/game sequence; calls `2A:6000` with `MMU3=2A` |
| `20:411B` | `04011B` | Selects banks and an indirect target using state and lookup data |
| `20:4143` | `040143` | Reads input and updates bit fields at `C2` and `C3` |
| `20:41F7` | `0401F7` | Update gate and per-update counters: runs an update only when its BIOS software timer (slot `$021C` of the table at `0150`) has expired, then starts a new one through service `31`; see [Update gate](#update-gate) |
| `20:4B76` | `040B76` | Compares values at `02B0`, `02B8`, and `02BA` against fields addressed by `rr10`; returns carry according to the comparisons |
| `20:5073` | `041073` | BIOS input-service wrapper, service `2F` |
| `20:507F` | `04107F` | BIOS timer-service wrapper, service `31` |
| `20:5132` / `20:5139` | `041132` / `041139` | BIOS service `54` / `55` wrappers |
| `20:57D0` | `0417D0` | Timer 1 interrupt handler (installed at `0102` by `20:44A1`); every tenth interrupt it counts down the software timers at `0150` |
| `20:58F6` | `0418F6` | Decrement-and-branch loop using `rr0`; seen during the sampled title interval |
| `2A:6000` | `054000` | Called from `20:40D9` after setting `MMU3=2A`; branches on state flags |
| `2A:6628` | `054628` | Secondary `r2` dispatcher, reached from the cartridge's `20:40C7` path |

The `20:4B76` comparisons resemble bounds tests, but the roles of the
coordinates and objects have not been independently verified. Similarly,
individual bits in `C2`, `C3`, `C0`, and `D0` should not yet be treated as a
complete gameplay-state map. The busy loop at `20:58F6` is not established as
the gameplay frame limiter; its nearby code also accesses sound registers.

## Repeatable input and screen checkpoints

Starting from cold boot, use these inputs:

1. Hold the BIOS Cartridge icon at `(30, 40)` for frames 1200-1259.
2. Hold A for frames 2100-2159, 2800-2859, and 3000-3059.
3. Hold the stylus at `(82, 135)` for frames 3300-3359.

Frame numbers are relative to the cold start. In the observed sequence, the
first A opens the animated title's menu, the second selects Start, the third
selects the initial hero, and the touch activates Start on the equipment
screen. Different emulator or BIOS behavior could require different timing.

### Getting deeper: controls and fixtures

In play, B punches, C fires the grappling hook (up to a rooftop and back
down), and D throws the weapon chosen on the equipment screen. Thrown weapons
knock enemies down reliably; punches thrown while walking into an enemy mostly
miss, so holding Right with B stalls at the car in level 1. Enemies also come
from behind, so the route alternates facing left and right.

The fixtures below boot with the no-damage and infinite-lives cheats on from
power-on (a fixture built on another keeps its parent's cheats and may add
more), so a route of
repeated input always gets through. Each 100-frame cycle is: Left for 3
frames, D twice, then Right for 40 frames (walking) with D twice.

| Fixture | Frame from power-on | Where |
|---|---:|---|
| `batman-cheats` | 3,700 | Level 1, first scene (as `batman-level1`, plus cheats) |
| `batman-museum` | 36,000 | End of the street stage, at the Gotham City Museum (score about 46,000) |
| `batman-sewer` | 45,000 | The sewer stage: a fixed spotlight vignette over the scrolling wall |

`batman-hr-cheats`, `batman-hr-museum` and `batman-hr-sewer` are the same
input with the high-refresh patch. The patch's timing shifts the route, so they
end in different places (with the current build, `batman-hr-museum` ends in
the street before the museum and `batman-hr-sewer` in the sewer), and changes
to the patch's rendering shift this again. They take a few minutes to build,
mostly the gameplay at 6x CPU. On the
way the street stage passes the car, a shopfront, a "GO" arrow into an alley
with a truck and scaffolding, a stone-walled street and a row of parked cars.
None of these scenes, nor the sewer, uses the renderer's alternate path
(`$C1` bit 3 stayed clear).

Later stages are reached by setting the stage number (`$C8`) on the stage card
with the fixtures' `poke` key; see [Beyond level 1](#beyond-level-1).

| Fixture | Where |
|---|---|
| `batman-stage10`, `batman-hr-stage10` | Stage 10, a crosshair stage (stock, patched) |
| `batman-hr-stage6` | Stage 6, the elevator (alternate render path) |
| `batman-hr-stage13` | Stage 13, the last, at Mr. Freeze's machine |
| `batman-hr-robin` | Level 1 as Robin (Right on the hero-select screen, A at frame 3100) |

The sewer's spotlight is a fixed vignette: its edges are at the same columns
in every frame, stock or high refresh, and the pen counts barely change
between frames, so it does not flicker. An apparent tone flicker in a
downscaled contact sheet came from the dithered wall scrolling under it, 1 px
per frame with high refresh against 2 px every two or three frames in stock.

| Frame | Observed screen / checkpoint | Framebuffer CRC32 |
|---:|---|---|
| 1600 | Batman and Robin logo | `EFE1EEF8` |
| 2000 | Animated bat signal / title background | `EF5D5D2B` |
| 2100 | Title background, just before first A | `BC89259F` |
| 2700 | Start / Options / Exit menu | `E34D539D` |
| 2900 | Hero-selection screen | `7EDB58F6` |
| 3200 | Equipment / Start screen | `8BEEDFB0` |
| 3500 | Transition, blank light screen | `DAE893CB` |
| 3700 | First gameplay scene | `8F5541BD` |
| 3800 | First gameplay scene | `8EBEDB38` |
| 4000 | Gameplay, no further input | `D157EBEB` |

As a control experiment, holding Right for frames 3800-3919 changes the
frame-4000 framebuffer CRC to `AA4C7D15`; the character is visibly displaced
in the captured scene. This is a useful input regression, not a complete
control or gameplay test.

## Page and loop timing observations

Using the above cold-boot sequence, two separate save states were made: title
at frame 1800 and gameplay at frame 3700. With no further input, the probe
counted changes to LCDC bit `40`, and compared framebuffer CRCs at each
vblank. Each interval is start-inclusive, end-exclusive.

| Interval | Page-bit changes | Mean gap, CPU cycles | Rate between first and last | Vblanks with changed framebuffer CRC |
|---|---:|---:|---:|---:|
| Title, frames 1800-2099 | 6 | 3,509,027 | 1.576/s | 6 |
| Gameplay, frames 3700-3999 | 117 | 237,153 | 23.317/s | 98 |

In the gameplay sample, the smallest and largest gaps between consecutive
changes were 199,440 and 289,911 modeled cycles. There were 99 distinct
framebuffer CRC values including the starting framebuffer; CRC collisions
are possible, and different CRCs are not necessarily different simulation
states. The title result is based on only six changes and is especially
scenario-dependent. A page selection, a presented image, a gameplay update,
and physical LCD refresh are different quantities.

In the 300-frame gameplay sample, the instrumented pre-instruction trace
counted 2,301 executions each of `20:40CF`, `20:4143`, and `20:41F7`.
These counts exclude steps where an interrupt was taken before instruction
execution. They indicate frequent execution of those paths, not 2,301 game
updates. `20:4B76` was reached 28,344 times in the same window, so the
comparison routine is worth profiling, but the count alone does not establish
whether it is a bottleneck.

Every sampled gameplay page change was written by kernel bank `02` at CPU
`2AE3` or `2AEA`. The most recent cartridge instruction before each was the
`jmp 20F1` at `20:5136` or `20:513D`, respectively; the associated wrappers
select BIOS service `54` or `55`. This is evidence for the observed call path,
not proof that these are the only paths that can change pages in other modes.
The existing CLI write log does not include bank mappings, so the kernel
mapping and preceding cartridge instructions were checked separately with
the probe.

## Frame-limiter profile

This profile was made after later emulator changes. The same cold-boot input
sequence now gives framebuffer CRC `2048D0DA` at frame 3700 instead of
`8F5541BD`, so the checkpoint CRCs and the 23.3/s rate above are historical.
The profile ran from that frame-3700 state for 300 vblanks. The
`cartridge_timing` example gave these results:

| Input | Halted | Page flips | Flips/s | Cycle gap per flip | Vblank gaps |
|---|---:|---:|---:|---|---|
| Idle | 0.19% | 194 | 38.7 | 135,340-153,387 | 1: 89, 2: 104 |
| Right | 0.19% | 195 | 38.8 | 136,020-154,711 | 1: 90, 2: 104 |

A temporary out-of-tree probe kept a bank-qualified shadow call stack built
from decoded calls, taken interrupts, and stack-pointer returns. It found that
the main-loop entries `20:40CF`, `20:4143`, and `20:41F7` ran once per flip
interval in 192 of 194 intervals, and twice in the other two. Gameplay is
therefore **CPU-bound**: there is no vblank wait or timer cap to remove, and
each loop costs about 142,000 cycles. A 60 Hz loop has about 92,600 cycles.

The profile below holds Right. Percentages are of all cycles. Inclusive costs
overlap.

| Routine | Inclusive | Calls per flip | Notes |
|---|---:|---:|---|
| `20:43C9` -> `28:6017` | 80.9% | 1 | Gameplay frame, reached through the `$BE` state table at `20:4020`/`4025` |
| `28:620B` | 46.0% | 5 | Under `28:6017` |
| `28:6226` / `28:6287` | 42.1% / 38.2% | 1 | Under `28:6017` |
| `28:6B28` / `28:6D52` | 39.4% / 35.5% | 44 / 26 | Hottest exclusive code (`28:6D52`, 10.6%) |
| `20:5006` | 17.8% | 28 | Calls the BIOS blit wrappers |
| `K02:31EB` + `K02:31F6` | 12.6% | 68 | 13,301 calls, equal to the DMA blit count; emulated DMA itself takes no time |
| `IRQ1012` (Timer 1) | 9.6% | 11.4 | Probably sound |
| `20:5073` -> `K05:441A` | 6.3% | 1 | BIOS input service, service `2F` |
| `20:43DF` -> `24:6134`, `20:43D4` -> `26:6000` | 6.2%, 5.9% | 1 each | Other per-frame passes |

DMA requests averaged about 68 blits and 89,000 pixels per loop, roughly 2.8
screens. Physical hardware spends time on DMA, and its update rate is about
half this emulator's 38.8/s; see [Speed on real hardware](#speed-on-real-hardware).

### Game speed is per loop

The main loop does not check the carry result of `20:41F7`. Every pass polls
input, runs `20:41F7`, which decrements loop-counted timers at `0288`, `020F`,
`02CC`, `02E1`, and `02E3` by one, and then dispatches on `$BE`. The `0288`
counter reloads with `0C` and advances `D1`, an animation phase.

A RAM-delta probe holding Right compared RAM at every flip. `00B9`, probably a
scroll or horizontal position, changed by `+2` in 180 of 194 loops, and `0288`
changed by `-1` in 178 of 194. These steps did not depend on whether a loop
took one or two vblanks. Simulation therefore advances a fixed step per loop.

This has the following consequences for higher refresh rates:

- **Overclocking alone** (now implemented)
  was measured from `game.gcs` with no input. Page flips rose from 38.8/s at
  1× to 45.8/s at 1.5×, then levelled off at 46.4–47.0/s from 2× to 4×. Main
  loop passes grew from 39/s to about 2,100/s at 3×, mostly cheap passes that
  did not flip. With Right held for 180 frames, the 1× and 3× screenshots show
  almost the same scroll position, so game speed does not race. The game
  therefore has its own pacing gate above about 46 updates per second; see
  [Update gate](#update-gate). (These figures predate
  the timer-clock fix; the gate now sits at about 21 updates per second, below
  the CPU-bound rate, so overclocking no longer adds frames.) Below that gate the
  per-loop analysis above holds. Overclocking at 1.5× gave about 18% more
  frames at normal speed; higher multipliers added nothing.
- **Overclock plus pacing** at the service `54`/`55` flip can make every loop
  take exactly two vblanks, a steady 29.9 Hz at about 0.77 times the current
  speed. Alternatively, a mixed 1-2 vblank cadence can hold the current average
  rate steady. Both remove judder but add no frames.
- **True 60 Hz at native game speed** needs synthesized frames: keep the
  simulation at its native rate and present interpolated camera and object
  positions. This requires mapping the object table and camera (`00B9` and
  `00BB` are starting candidates) and separating `28:6017`'s logic from its
  drawing.
- Cutting about 35% of a loop's cycles, for example by reducing BIOS blit-call
  overhead, would still require retuning every per-loop velocity and timer to
  keep the original speed.

## Update gate

### How the game paces itself

Every main-loop pass (`20:40CF`) calls `20:41F7`, which decides whether this
pass is a game update:

```text
41F7: bclr $D0,#4 / bclr $D0,#7 / bclr $C0,#4
41FD: mov r3,$021C ; clr r2 ; mult rr2,#3
4206: mov r1,$0150(rr2) ; cmp r1,#0
420D: jmp nz,$4296          ; timer still running: no update this pass
4210: movw rr0,#1 ; call $507F   ; BIOS service 31: start a 1-unit timer
421D: mov $021C,r0          ; remember its slot
4223: bset $C0,#4           ; update flag; then per-update counters
```

The gameplay routine `28:6017` returns at once unless `$C0` bit 4 is set,
and the per-update counters (`0288`, `020F`, `02CC`, `02E1`, `02E3`) are only
decremented after `4223`. The software-timer table at `0150` has eight
three-byte slots (state, 16-bit count). The cartridge's Timer 1 handler at
`20:57D0` decrements every active count once per ten interrupts (`$B4`
reloaded with `0A`) and frees or reposts expired slots. With the timers
running about 2.2 times too fast (about 444 interrupts per second in
gameplay), a one-unit timer allowed roughly 44-46 updates per second, which
only mattered when overclocked. With the corrected 5 MHz timer clock it
allows about 21 per second; each update costs about 1.5 vblanks at 1× with
instant DMA, so the gate now sets the rate in both DMA modes, matching the
roughly 20 updates per second of the hardware recording.

The game never enables the LCDC (vblank) interrupt. Its request bit IR0.0 is
still latched at every vblank, as in MAME's model.

### Removed: the `batman-and-robin/vblank-gate` patch

An earlier experimental ROM patch replaced the timer test at file offset
`0401FD` with a poll of IR0.0, allowing one update per vblank. With enough
overclock (1.5×, or 2.5× with DMA timing) it reached 59.7 updates per second.
Because the game advances a fixed step per update (see
[Game speed is per loop](#game-speed-is-per-loop)), it then played about 3×
as fast as hardware. It was removed in favour of the
[`batman-and-robin/high-refresh` enhancement](#the-batman-and-robinhigh-refresh-enhancement-prototype),
which keeps the stock gate and the original speed. Save states made with the
patched image (CRC32 `780F0679`) no longer load.

### Speed on real hardware

A camera recording of a physical Game.com (an 18-second, 29.8 fps clip from a
longplay, in a later scene with a truck and a sun emblem) was compared with
the emulator:

- The background scrolled at about 36-37 game pixels per second while Batman
  walked at a fixed screen position, measured by tracking the emblem over
  1.9 s. Nearly every third video frame repeats the previous one, consistent
  with about 20 updates per second.
- In the emulator with instant DMA, Batman walks about 70.6 pixels per second
  (39 pixels over 33 vblanks), 1.82 pixels per update at 38.7 updates/s. The
  same step at 20 updates/s gives about 36 pixels per second, matching the
  recording. The emulator was therefore running the game about twice as fast.

This clip is now `reference/batmand_&_robin.mp4` in the reference-video
toolkit (keyframes `bat-*`). Template tracking there gives 38.4 pixels per
second in the first scroll and about 40 in the second. At 1.89 pixels per
update these are 2.94 and 2.82 vblanks per update; see
[hardware-reference-videos.md](hardware-reference-videos.md#batman-and-robin-scroll-batmand__robinmp4-quad-bat-truck-a).

The difference was first attributed to DMA time. The blit wrapper at kernel `34AE` saves the
interrupt enables, enables only the DMA interrupt, starts the transfer and
halts until the DMA interrupt, so the CPU waits for every blit. The emulator,
like MAME, completed each blit instantly. With `System::set_dma_timing` (CLI
`--dma-timing`, desktop **Emulation → Speed → Real-hardware DMA timing**) each
transfer costs 1.0 machine cycle per pixel, charged as bus contention that
slows main-level code after the blit (interrupt handlers run at full speed;
see "Hero-select power-off"). Most of the difference turned out to be the
timer clock, though: the emulator's timers ran about 2.2 times too fast, and
the game's update gate is a Timer1 software timer (see
[Update gate](#update-gate)). With the corrected clock
the game runs at about 21 updates per second even with instant DMA.

#### Fitting the DMA cost

The cost was first fitted at 1.5 cycles per pixel to give 3 vblanks per update
in the first gameplay scene (the frame-3700 state). The recording, however,
shows a later scene with enemies, and the first scene is the lightest in the
level. The gameplay loop redraws the whole background every update, so walking
does not change the blit load; enemies do. A probe recorded every blit's
size and mode per update, holding Right, from states reached by walking right
and jumping with lives (`02C1`) frozen:

| Scene | Pixels per update | Of which transparent | Instant DMA (vblanks/update) | 1.5 cycles/px | 1.0 cycle/px |
|---|---:|---:|---:|---:|---:|
| First scene, Batman and one thug | 86,000 | 32,000 | 1.50 | 3.00 | 2.52 |
| Parked car, two enemies | 107,000 | 56,000 | 1.56-1.62 | 3.43-3.53 | 2.83-2.88 |
| "Tiger" graffiti, three enemies | 118,000 | 54,000 | 1.69-1.76 | 3.75-3.87 | 3.08-3.16 |

Blit count (about 64-76 per update) and the wide opaque background blits
are nearly constant; the extra pixels are sprites. At 1.5 cycles per pixel
every scene with enemies ran 15-35% slower than the recording. A sweep from
0.8 to 1.5 cycles per pixel gave 2.86 vblanks per update in the three-enemy
scene at 0.8 and 3.16 at 1.0, and 2.70-2.75 in the car scene at 0.9.
At 1.0 cycle per pixel the scenes with enemies span 2.83-3.16 vblanks per
update (about 19-21 updates per second), which brackets the recording's
2.82-2.94, so 1.0 is used. The recorded truck scene itself (score about
18,000) could not be reached with scripted play, so its exact load is unknown.
The fit is still not a measured hardware figure, and it was made while the
timers ran about 2.2 times too fast. With the corrected timer clock the game
is capped by its Timer1 software timer: the ROM-backed test
`batman_matches_hardware_update_rate` measures 54 updates in 150 vblanks
in the first scene with either DMA model, and 104 (instant) or 101 (DMA
timing) in 300 vblanks in the three-enemy scene, all close to the
recording's 20 per second. Batman therefore no longer constrains the DMA
cost.

Fighters MegaMix's round timer, the other calibration point, barely moved
over this range: from its first round, the mean tick was 43.5 frames at 1.5
cycles per pixel and 37.6 at 1.0, against about 55 on hardware, with many
ticks of 21-22 frames. With the corrected timer clock it is about 47 frames
per tick with DMA timing and 49 with instant DMA, with no fast ticks left.
See [hardware-reference-videos.md](hardware-reference-videos.md#follow-up-batman-dma-refit).

Earlier fits: with MAME's interrupt handling and a delayed DMA interrupt,
the first scene snapped to one update every third vblank for any cost between
about 1.65 and 2.4 cycles per pixel. With latched interrupts it measured 2.92
vblanks at 1.4 cycles per pixel and 3.11 at 1.6.

### Timer 1 re-entrancy freeze

Delaying the DMA interrupt, as the first model did, froze gameplay after
roughly 10,000-17,000 frames of play: the screen stopped updating while the
CPU kept running. The update gate at `41F7` waits on the software timer in
slot `$021C` (3) of the table at `0150`. That slot was left in state `01`
with a count that had wrapped past zero (`FE1D` in the reported state), so
it would only expire again after about 24 minutes.

The cause was a nested Timer 1 interrupt. During a full-screen blit
(about 48,000 cycles, four Timer 1 periods) kernel `34AE` masks everything
but DMA, so Timer 1 requests latched and were delivered late, close to the
next one. The handler at `20:57D0` sets `PS0` to `48` and executes `EI`, so
the next request nested inside it. Both copies use the same register bank,
and the nested one overwrote `rr2`/`r4` in the slot loop at `5825`-`5874`.
The expiry step at `5840` then skipped the slot, which kept state `01` at
count 0 and was decremented to `FFFF`.

Random-input runs from the frame-3700 state wrapped a slot within 25,000
frames on every seed with latched interrupts and the delayed DMA interrupt,
and never with instant DMA or MAME's interrupt handling. With bus contention,
four seeds ran 25,000 frames each without a wrap. A state saved after the
wrap stays frozen until the count runs out; load an earlier state.

### Hero-select power-off

With the first bus-contention model, the route through the hero-select and
equipment screens could end in a black screen instead of LEVEL 1 STAGE 1.
The screen is the BIOS power-off routine (kernel `26C5`, looping on `stop` at
`2708`), entered because the key dispatcher (`7E1A`/`4683`) read the key code
`0x88`. No key produced that code. The kernel key-event queue holds 16-bit
words in `0130`-`014F`, and its read pointer (`$B8`/`$B9`) had become odd, so
the reader (`43D1`-`43DD`) read a misaligned word.

The pointer was decremented by the software-timer loop of the game tick
(`5825`-`583E`, the `movw $0001(rr2), rr0` at `583A`), running with `rr2` in
internal RAM instead of the timer table near `8A0E`. While a PCM sound
effect plays, the Timer 1 vector `$0102` points at the PCM handler at `5755`
(about every 174 cycles), which chains to the game tick `57D0` every 40 ticks
(divider `$AD`). The game tick runs on register bank `48` with interrupts
enabled. That contention model also charged contention to interrupt handlers.
The PCM handler, about 100 of every 174 cycles at full speed, then took most
of its period, so the game tick did not finish before the next chained one,
which reused bank `48` and overwrote the outer loop's `rr2` and `r4`. The 1.5
cycle-per-pixel cost was also exposed to this race; the 1.0 refit only made
the documented route reach it.

On hardware the CPU waits in the blit routine while the transfer runs, so
interrupt handlers that run later are not slowed by it. The emulator now
tracks the interrupt nesting depth (incremented when an interrupt is taken,
decremented by `iret`) and charges no contention while it is non-zero.
Handlers run at full speed and the outstanding time is paid only by
main-level code or halted time. The update rates hardly change: 59 updates
in 150 vblanks in the first scene and 95 in 300 in the three-enemy scene.
`batman_hero_select_survives_timed_dma` follows the route with DMA timing from
boot and checks that gameplay starts and keeps updating.

## High-refresh analysis (towards a Sonic-style 60 fps enhancement)

The removed vblank-gate patch reached 60 updates per second only by running
the game three times too fast. A high-refresh enhancement like
`sonic-jam/high-refresh-movement` would keep game logic at its native rate
(the Timer 1 gate, about 21 per second) and redraw on every vblank in between.
This section maps the gameplay loop for that purpose.

Measured with the
[`routine_profile`](../crates/gc-enhance/examples/routine_profile.rs) example from
the `batman-level1` fixture (frame 3700, DMA timing on), holding Right for
300 vblanks. That is 107 updates and 725 main-loop passes. "Writes" are
main-level RAM writes, with interrupt handlers, the register file, SFRs and the
stack page excluded.

```text
cargo run --release -q -p gc-enhance --example routine_profile -- ../Roms \
  "../Roms/Batman and Robin (1997) (71-709).tgc" target/fixtures/batman-level1-*.gcs \
  300 100 1 right 21:6000,21:63A4,26:6000,24:765B,28:6017,28:620B,28:6DDF
```

### Gameplay loop

The `$BE` dispatch at `20:411B` jumps (it does not call) to the gameplay state
main `21:6000`, which ends with `jmp $40CF`. Every pass runs:

| Call | Target | Cycles | Blits | Main-level writes | Role |
|---|---|---:|---:|---|---|
| `20:40F2` | `20:5073` (BIOS input) | 4.8% | 0 | `B6`-`BD`, key queue | Input |
| `20:40F8` | `20:41F7` | 0.6% | 0 | `C0`, `D0`-`D1`, `0150`-`0155`, `021C`, `0288` | Update gate; sets `$C0` bit 4 |
| `21:6006` | `21:63A4` | 1.2% | 0 | `C9`, `CD`, `021B`, `02B0`-`02B7` | Player movement |
| `21:600C` | `20:43D4` -> `26:6000` | 3.0% | 0 | `EE`-`FE`, `F801`-`F94E` | Object update; returns at once unless `$C0` bit 4 |
| `21:6012` | `20:440A` -> `24:765B` | 4.4% | 0 | `BE`, `C1`, `C9`, `CC`-`CF`, `0210`-`021A`, `02B0`-`02BB`, `02C0`, `02C8` | Player/collision logic |
| `21:6015` | `20:4415` -> `24:7198` | 1.1% | 0 | (none in sample) | Gated on `$C0` bit 4 and `$C1` bit 3 |
| `21:601B` | `20:43C9` -> `28:6017` | **77.8%** | **7,208** | see below | **Renderer**; returns at once unless `$C0` bit 4 |
| `21:601E` | `20:4AD3` | 0.4% | 0 | `A6`, `A8`, `C1`, `0102`-`0103`, `02C8` | Sound/PCM vector |

Player position is the 16-bit pair `02B0` (X) / `02B2` (Y). In the sample, X
advanced by 2 per update and stopped at `0076` against the first thug. The
camera is `$C4` (X) / `$C6` (Y), which the renderer subtracts from world
coordinates (`28:6068`, `28:6B28`, `28:70DC`). It stayed at `0000`/`00EF`
until that thug was beaten, so scrolling still needs a combat route to
measure.

### The renderer is almost pure

`28:6017` does all of the drawing and nearly none of the game logic:

```text
6017: bbs $C0,#4 / ret          ; only on update passes
601E: call 63AB                 ; 2.1%, 3 blits
6021: for r6 = 0..4:            ; five depth layers, back to front
        call 620B               ; 48.4%, about 6 blits per layer (background)
        call 6103               ; 8.3%; at layer $020B-1 also 24:6134 (player, 6.2%) and 6120
6030: call 6D71                 ; nothing in sample
6033: call 6DDF                 ; 19.4%, about 29 blits (objects/sprites)
6036: call 7097                 ; 0.2%, counts $02CA down (effect timer), sets $C1 bit 6
6039: optional line draws via 6068 (F944 table, 0289)
6062: call 6B19                 ; page flip through BIOS service 54/55; toggles $D0 bit 0
6065: bclr $C1,#6
```

Its main-level writes are only `0087`-`008A`, `0091`-`0096`, `009D`-`009E`,
`F1`-`FE` (drawing scratch), `C1`, `D0` (bit 0: draw page), `0206`, and `012A`
(BIOS). The only per-update state it advances is the `7097` timer at `$02CA`.
Sonic's renderer, by contrast, had enemy AI inside the object draw pass and
needed a RAM rollback after every extra render. Here an extra render can run
`28:6017` as is, undo every write except `$D0` bit 0 and the BIOS page state,
and leave the logic untouched.

### Budget

Machine cycles per full render (one update), timed DMA:

| CPU | Render | Vblanks |
|---:|---:|---:|
| 1× | about 202,000 | 2.2 |
| 4× | about 50,000 | 0.54 |
| 8× | about 25,000 | 0.27 |

The update rate stayed at 107-108 per 300 vblanks at 1×, 4× and 8×, with
either DMA model. The Timer 1 gate already keeps game speed independent of the
overclock, so, unlike Sonic, nothing needs movement substeps to keep the
original speed.

### The `batman-and-robin/high-refresh` enhancement (prototype)

Implemented in [`gc-enhance/src/batman.rs`](../crates/gc-enhance/src/batman.rs).
It is a runtime patch, so the ROM and its CRC are unchanged. It is off by
default and marked experimental. Enable it with
`--patch batman-and-robin/high-refresh` or **Emulation > Patches**.

1. **CPU speed.** In gameplay the CPU runs at 6× (the enhancement's
   `overclock`); vblank, timers and sound stay at real time. Everywhere else
   it runs at stock speed: the title, menus, stage cards and the crosshair
   stages 9-11, which have their own main loop without an update gate and
   so would run faster. Gameplay counts as left once 8 vblanks pass without
   a main-loop pass through `21:601B` (at stock speed one comes every three
   or so vblanks). The enhancement decides this at each vblank and the core
   re-reads its speed then, so a loaded state resumes at the same speed.
2. **Native logic.** The stock gate stays in place. Logic and the native
   render run on every gated update, as in the unpatched game.
3. **Extra renders.** The hook is at `21:601B` (`call $43C9`). On a pass that
   is not an update, if a vblank has gone by since the last page flip, it sets
   `$C0` bit 4 for that call only, which runs only the renderer. The other
   logic (`26:6000`, `24:7198` and the counters in `41F7`) has already been
   skipped on that pass. The render's RAM writes are recorded and undone on
   return, apart from the page state (`$D0` bit 0, BIOS byte `0094`). The flag
   is then cleared again.
4. **Skipping wasted renders.** An extra render is skipped when the game's
   Timer 1 tick divider `$B4` is 2 or less, because the update is then less
   than about half a vblank away. Without this, 67 of 300 vblanks flipped
   twice: an extra render followed by the update's own render. With it, 23
   did. A threshold of 3 or more left some vblanks with no new picture.
5. **Interpolation.** Positions are drawn part-way between updates:
   - the camera, `$C4`/`$C6`;
   - Batman, `02B0`/`02B2`. He is not in the object list.
   - each record in the live-object list at `F90E`. The list holds big-endian
     pointers ending in `0000` or `FFFF`. Each record is
     `[animation] [X word] [Y word] [flags]`, so X and Y are at offsets +1
     and +3. In the first scene the list holds the ground thug (`F801`) and
     the man on the ledge (`F8CD`).
   - the knock-down streak (see "What the renderer draws" below), a sprite
     at a screen X byte. Only its X is smoothed, and only while it is shown
     at both updates; it has its own 64 px step limit because it moves 40-50
     px per update.

   Each native render draws the previous update's positions. Extra renders
   slide towards the current ones by the fraction of the game's own update
   gate that has run (see "Timing slides from the update gate" below), or,
   when that cannot be read, by the time elapsed as a fraction of the last
   update period. The true values are written back when the
   renderer returns. The picture therefore lags the game by one update
   (about 50 ms), as with Sonic's high refresh. Steps over 24 px, new
   objects and gaps over about 10 vblanks are not smoothed.
6. **Save states.** Every save writes a `batman-and-robin` section (layout
   version 4). It holds the last flip, the page, the update clock, the gate
   timer's history (last interrupt, interrupt period, last tick and slide
   start), the last two updates' positions, any render in progress with its
   start time and true positions, and (version 4) the vblanks since the last
   gameplay pass with the gameplay-speed flag. Older sections count as in
   gameplay when they hold an update. A load restores that run history, so extra renders and
   smoothing resume as they would in the uninterrupted run. A render in
   progress puts the true positions back on its return. The core saves the
   undo log of an extra render in progress (format 14) and restores it when
   this section resumes one, so the render's writes are undone on return as
   in the uninterrupted run. From older states the log is gone, and such a
   render keeps its few writes (scratch and the `$02CA` effect timer).

Results from the `batman-level1` state, walking right for 120 vblanks with
DMA timing (`batman_high_refresh_keeps_game_speed`):

| | Game updates | Batman X at end | Page flips | Distinct frames |
|---|---:|---:|---:|---:|
| Stock | 43 | `0076` | 43 | 41 |
| High refresh | 43 | `0076` | 111 | 82 |

Batman's drawn X runs `50, 51, 52, 52, 53, 54, 54, …`, as against his true X
of 2 px per update at about one update every three vblanks. Some repeated
frames are unavoidable, because motion of 0.67 px per vblank does not give a
new whole-pixel position every frame. The scenario `batman-high-refresh`
walks, fights and scrolls past the first thug.

### What the renderer draws

`28:601E` (the normal path, `$C1` bit 3 clear) draws, in order:

| Call | What | Position source | Smoothed by |
|---|---|---|---|
| `63AB` | Background | camera | camera |
| `620B` ×5 | Five layers through the table at `621C`: `6226` (the `$027A` list and the `$021E` table), `626D` (the `$0285` list), `6237`/`6249`/`625B` (lists before `$0285`). Batman is drawn in his layer by `6103` (`43DF`) | ROM scenery lists in bank `$027E`; Batman at `02B0`/`02B2` | camera, Batman |
| `6D71` | Knock-down streak: shown while `$020C` bit 7 is set, at screen X `$020D`, Y `$020E` | screen bytes | the streak entry |
| `6DDF` | HUD: health (`$02C0`), score, lives | fixed screen | not needed |
| `7097` | Hit effect while `$02CA` counts down, at the ROM position indexed by `$02C9` | ROM table `$029C` | camera |
| `6B19` | Page flip | | |

The `$021E` table (`$0279` entries of three bytes: flags, sprite index into
`$027C`, position index into `$029C`) holds the level's fixed props and
pickups, such as the crate in level 1. Their positions come from ROM, so they
move only with the camera. Code at `603B-605F`, which the renderer skips,
draws rectangles from `F944` and `0289` and looks like leftover debug output.

The streak runs for two or three updates when a thug is knocked down. Its X
went `78`, `A0`, then `C8` (off screen) in one stock run, and `6A`, `92`,
`C4`, `C8` in a high-refresh run. Scenario `batman-hr-streak` covers it.

See [Beyond level 1](#beyond-level-1) for the other stages, the bosses,
Robin and the alternate render path. Some positions change outside the update passes: the camera X right after
the `batman-hr-sewer` state loads, and Batman's and the camera's Y in the
fight at the car and during the grappling-hook climb. The patch records
positions only at update renders, so the next update used to draw a position
the extra renders had already passed (the camera went `A8`, `A6`, `AA`). An
extra render that finds positions different from the last update's now starts
a new slide, like an update. Scenario `batman-hr-off-update-moves` covers it.
(The game also skips an update's render while `$CA` bit 7 is set, at
`21:6018`, but no pass took that path in 25,000 frames of the fixture route.)

### Timing slides from the update gate

Updates are not evenly spaced: the gate waits for a BIOS software timer, and
some updates take 5-6 vblanks instead of 3 (during a knock-down, for
example). Slides timed by the last update period therefore reached the new
positions early and held them for the remaining vblanks. Extra renders now
predict when the next update will come from the game's own state:

- At each update `20:41F7` starts a 1-unit timer. Its slot number is in
  `$021C`, and the slot is 3 bytes in the table at `$0150` (state, then a
  big-endian count). The Timer 1 handler counts the timers down once every
  10 interrupts; `$B4` holds the interrupts left until that tick.
- The patch watches `$B4`: a single decrement gives the interrupt period
  (about 23,800 cycles), and a reload marks a tick.
- Interrupts left until the gate opens = `(count - 1) * 10 + $B4` (0 once
  the slot is free or its count is 0). With the last interrupt's time this
  gives the gate's end. A slide runs from the last tick before the update
  (or, for an off-update move, from that render) to that end.

On the `batman-hr-cheats` route (2,119 extra renders), extra renders that
held a position already reached while the game was still before its next
update fell from 72 to 0, and renders far behind the truth from 74 to 0.

### Beyond level 1

The stage number is `$C8`, 0-13 (14 and up lead to the "DATA FOUND" save
prompt). Writing it while the stage card shows, after Start on the equipment
screen has cleared it (frame 3450 or later on the fixture route), loads that
stage. The fixtures below do it with the `poke` fixture key (frame 3500).
Stages seen that way, each measured from its start with the cheats on,
holding Right and punching:

| `$C8` | Scene | `$C1` | Extra renders (flips in 300 vblanks walking right, stock → patch) |
|---:|---|---|---|
| 0 | Level 1 street | 00 | 111 → 314 |
| 1 | Sewer | 00 | 96 → 306 |
| 2 | Laboratory with refrigerators | 01 | 111 → 324 |
| 3 | Observatory, fountain | 01 | 112 → 339 |
| 4 | Vault, three thugs (Batman held in a fight; little moves) | 00 | 113 → 342 |
| 5 | Street with fire escape | 00 | 82 → 295 |
| 6 | Elevator, floor counter (**alternate path**) | 08 | 112 → 353 |
| 7 | Hotel lobby | 01 | 85 → 297 |
| 8 | Greenhouse, large thug (one object in the list) | 00 | 111 → 347 |
| 9-11 | Crosshair stages: Batman in the foreground, enemies on a dock | | 100, 83, 81 (unchanged) |
| 12 | Poison Ivy boss on a fixed screen | 20 | 101 → 306 |
| 13 | Mr. Freeze's machine (last stage) | 00 | 110 → 363 |

All the side-scrolling stages and bosses go through the same gameplay main
(`21:6000`) and renderer, so the hook, the gate timing and the smoothing
apply unchanged. Each boss checked (stages 8 and 13) is a single record in
the `F90E` list and slides like any other object. Stage 6 is the only one
seen with `$C1` bit 3 set, and it is set for the whole stage: `28:6017` takes
the alternate path at `28:6000` (`6226`, `626D`, `62A1`, no layer loop),
which still ends in the page flip, so extra renders work there as well.
Stage 4's fight and stage 12's fixed screen have little to slide, so they gain
few new pictures.

Stages 9-11 run a different main loop (most time in `2A:57CA`, drawing
through `2A:5067`), with `$C3` = 1. It is CPU-bound: about 18 updates per
second stock, two vblanks each, with no timer gate. At 6× they ran about
three times too fast (856 flips in 300 vblanks), and so did the title and
menus. Since the patch now returns to stock speed outside `21:601B`, those
stages and screens match the unpatched game frame for frame
(`batman-hr-crosshair-stage` keeps `batman-crosshair-stage`'s hashes). They
get no extra frames; a gated high refresh for them would need that loop
mapped first.

Robin (Right on the hero-select screen) plays the same stages through the same
code: 107 → 324 flips, with his X at the end the same as stock.

Host cost: 1,200 vblanks of gameplay at 6× took 11-15 s headless on the
development machine in level 1 and the later stages alike (1.3-1.8× real
time), against about 3 s at stock speed, nearly all of it the 6× CPU.

Scenarios: `batman-hr-elevator` (stage 6), `batman-hr-final-stage` (13),
`batman-hr-robin`, and the crosshair pair above.

### Where the original code is slow (for a ROM-only patch)

On real hardware no ROM patch reaches 60 fps. About 89,000-118,000 DMA pixels
per update (about 1.0-1.3 vblanks of transfer at the fitted 1.0 cycle per
pixel) already exceed the 92,600-cycle frame. The costs worth attacking, in
order:

- **Background layers (`28:620B` ×5, 48% of cycles).** The whole
  background is redrawn every update, in five back-to-front passes with heavy
  overdraw (about 2.8 screens of pixels for one screen). Most of the image
  does not change between updates while the camera is still. A dirty-rect
  approach (copying the previous page and redrawing only the strips under
  moving sprites) would remove most of it.
- **BIOS blit overhead (kernel `31EB`/`31F6`, about 12.6%; 68 calls per
  update).** Every blit goes through the BIOS service, which saves the
  interrupt enables, starts DMA and halts. A cartridge blit routine that
  writes the DMA registers directly would remove the service-call overhead.
- **Object pass (`28:6DDF`, 19%).** Per-object clipping (`6B28`) and blit
  setup for about 29 sprites.
- **Input service (`20:5073`, 4.8%) runs on every main-loop pass**, about
  seven times per update. Calling it only on update passes would save CPU
  time, though at 1× that time is mostly idle waiting for the gate.

These would make the stock game run closer to its gate. They would not add
frames, because the gate and the per-update velocities fix the speed. In the
emulator the overclocked high-refresh enhancement above is the route to
60 fps.

## No-damage and infinite-lives cheats

Player health is the byte at RAM `02C0`. It is `14` (20) when a life starts
and counts down as Batman is hit; at `00` a life is lost and it resets to
`14`. The life counter shown in the HUD is the next byte, `02C1` (`03` at the
start). Both were found by idling from the frame-3700 gameplay state beside
the first enemy: `02C0` fell from `11` to `00` over about 800 frames, then
`02C1` went from `03` to `02`.

The built-in cheat `batman-and-robin/no-damage` holds `02C0` at `14`
(desktop **Emulation → Cheats** menu, or CLI `--cheat batman-and-robin/no-damage`). A
5,000-frame scripted run from that state (Right, B and A every 100 frames)
lost a life without the cheat and ended with full health and three lives
with it, in a later rooftop scene. Damage
that kills without going through the health counter (for example falls, if
the game has them) has not been checked.

The built-in cheat `batman-and-robin/infinite-lives` holds `02C1` at `03`
instead (CLI `--cheat batman-and-robin/infinite-lives`). Health still drains
and Batman still dies, but every lost life is restored, so the counter never
reaches zero. A 10,000-frame idle run from the gameplay state ended with three
lives, against one without the cheat. The ROM-backed test
`batman_cheats_keep_health_and_lives` checks both cheats; for this one it
requires at least one death during the run.

## Reproduce the checks

Run from the `emulator` directory. The script verifies the ROM's SHA-256,
creates new states and logs in a unique temporary directory, and leaves the
original image untouched. The BIOS directory must contain the two BIOS
revisions listed above; `bios` prints the selected CRCs. Build a release CLI
first if needed.

```powershell
$ErrorActionPreference = 'Stop'
$romDir = (Resolve-Path '..\Roms').Path
$cart = Join-Path $romDir 'Batman and Robin (1997) (71-709).tgc'
$expected = '30B889C30EDE7F5994D96CF6A4CCCBB5BC2B78864758F0A3ED5147555C768C47'
if ((Get-FileHash -LiteralPath $cart -Algorithm SHA256).Hash -ne $expected) {
    throw 'Cartridge SHA-256 does not match the analyzed revision.'
}
$cli = '.\target\release\gc-cli.exe'
& $cli --roms $romDir bios
if ($LASTEXITCODE -ne 0) { throw 'BIOS selection failed.' }
$dir = Join-Path $env:TEMP ('batman-analysis-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $dir | Out-Null
$title = Join-Path $dir 'title.gcs'
$game = Join-Path $dir 'game.gcs'

& $cli --roms $romDir run --cart $cart --frames 1800 `
    --tap 1200:30:40:60 --save-state $title
if ($LASTEXITCODE -ne 0) { throw 'Title state creation failed.' }
& $cli --roms $romDir run --cart $cart --frames 3700 `
    --tap 1200:30:40:60 --press 2100:a:60 --press 2800:a:60 `
    --press 3000:a:60 --tap 3300:82:135:60 --save-state $game
if ($LASTEXITCODE -ne 0) { throw 'Gameplay state creation failed.' }

foreach ($test in @(
    @{ Name = 'title'; State = $title; Start = 1800; End = 2100 },
    @{ Name = 'game'; State = $game; Start = 3700; End = 4000 }
)) {
    $log = Join-Path $dir ($test.Name + '-lcdc.log')
    & $cli --roms $romDir trace --cart $cart --load-state $test.State `
        --steps 10000000 --until-write 30 --log-writes --out $log
    if ($LASTEXITCODE -ne 0) { throw "Trace failed: $($test.Name)" }
    $writes = @(foreach ($line in (Get-Content -LiteralPath $log)) {
        if ($line -match '^\s*(\d+)\s+frame\s+(\d+)\s+pc\s+(2AE3|2AEA)\s+\[0030\]\s+<-\s+(F0|B0)') {
            [pscustomobject]@{
                Cycle = [long]$Matches[1]; Frame = [int]$Matches[2]
                Value = $Matches[4]
            }
        }
    })
    if ($writes.Count -eq 0 -or $writes[-1].Frame -lt $test.End) {
        throw "Trace did not demonstrate coverage beyond frame $($test.End)."
    }
    $hits = @($writes | Where-Object {
        $_.Frame -ge $test.Start -and $_.Frame -lt $test.End
    })
    if ($hits.Count -lt 2) { throw "Too few page writes: $($test.Name)" }
    $gaps = @(for ($i = 1; $i -lt $hits.Count; $i++) {
        if ($hits[$i].Value -eq $hits[$i - 1].Value) {
            throw "Page writes did not alternate: $($test.Name)"
        }
        $hits[$i].Cycle - $hits[$i - 1].Cycle
    })
    $mean = ($gaps | Measure-Object -Average).Average
    '{0}: {1} writes, {2:N0} cycles/gap, {3:N3}/s' -f `
        $test.Name, $hits.Count, $mean, (5529600 / $mean)
}
Write-Host "States and logs: $dir"
```

The trace command runs a fixed number of instructions, not a fixed number of
frames. Its `--log-writes` mode ignores the normal trace frame filters, so the
script explicitly filters by frame and checks that the log extends beyond the
measurement interval. The bank-unqualified CLI PCs alone cannot establish
which kernel or cartridge bank executed.

## Patching status and remaining work

No patch has been validated for this game. Before proposing one, trace the
timers and state transitions that actually govern gameplay updates, profile
rendering and DMA separately from page selection, and test active movement,
combat, scrolling, pause, transitions, and multiple scenes. A shorter wait
could accelerate gameplay rather than add intermediate frames; patches must
be verified against the exact ROM hash and tested for sound and hardware
compatibility. Never apply the Lights Out patch offsets to this image.
