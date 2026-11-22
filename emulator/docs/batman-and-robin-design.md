# Batman and Robin ROM design and timing notes

These notes describe the supplied Game.com *Batman and Robin* cartridge as
observed in this emulator. They are a reverse-engineered working model, not
recovered source code or a verified hardware specification. Addresses, bank
numbers, and bytes are hexadecimal unless otherwise stated. Gameplay and patch
analysis remain incomplete. The only ROM modification described is the
optional, experimental `batman-and-robin/vblank-gate` patch.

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
  the cartridge's Timer 1 handler every tenth interrupt. The experimental
  `batman-and-robin/vblank-gate` patch replaces it with a vblank poll. With a
  CPU overclock of 1.5× (2.5× with DMA timing) the game then updates on every
  vblank (59.7/s), but it plays about 3× as fast as hardware. See
  [Update gate and the 60 fps patch](#update-gate-and-the-60-fps-patch).
- **Real hardware is about half as fast as instant DMA.** A recording of the
  physical console shows about 20 updates per second (2.8-2.9 vblanks per
  update) in a scrolling scene with enemies. With the optional DMA timing (on
  by default in the desktop, 1.0 cycle per pixel) the emulator's scenes with
  enemies run 2.8-3.2 vblanks per update; the lighter first scene runs about
  2.5. The vblank-gate patch then needs a 2.5× overclock for 60 updates per
  second. See [Speed on real hardware](#speed-on-real-hardware).

## Identity and evidence

The findings apply to
[`Batman and Robin (1997) (71-709).tgc`](<../../Roms/Batman and Robin (1997) (71-709).tgc>).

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
| `20:41F7` | `0401F7` | Update gate and per-update counters: runs an update only when its BIOS software timer (slot `$021C` of the table at `0150`) has expired, then starts a new one through service `31`; see [Update gate](#update-gate-and-the-60-fps-patch) |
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

- **Overclocking alone** ([PLAN.md](../PLAN.md) item 15, now implemented)
  was measured from `game.gcs` with no input. Page flips rose from 38.8/s at
  1× to 45.8/s at 1.5×, then levelled off at 46.4–47.0/s from 2× to 4×. Main
  loop passes grew from 39/s to about 2,100/s at 3×, mostly cheap passes that
  did not flip. With Right held for 180 frames, the 1× and 3× screenshots show
  almost the same scroll position, so game speed does not race. The game
  therefore has its own pacing gate above about 46 updates per second; see
  [Update gate](#update-gate-and-the-60-fps-patch). (These figures predate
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

## Update gate and the 60 fps patch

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
still latched at every vblank, as in MAME's model. This is what the patch
polls.

### The `batman-and-robin/vblank-gate` patch

One 10-byte edit at file offset `0401FD` replaces the timer test:

| CPU address | Original | Patched |
|---|---|---|
| `41FD` | `38 98 02 1C` `mov r3,$021C` | `88 12 03` `bbs IR0,#0,$4203` |
| `4200` | ... | `98 42 96` `jmp $4296` (no update this pass) |
| `4203` | ... | `A0 12` `bclr IR0,#0` (acknowledge the vblank) |
| `4205` | `4D 03` ... | `D8 1C` `br $4223` (run the update) |

Original bytes `38 98 02 1C 00 02 4D 03 02 38`; patched bytes
`88 12 03 98 42 96 A0 12 D8 1C`. The bytes after `4207` are left in place but
are no longer reached. The patched image has CRC32 `780F0679`. The software
timer slot is simply no longer used, and other timers at `0150` keep their
normal rate.

The patch is off by default and marked experimental. Enable it with
`--patch batman-and-robin/vblank-gate` or **Cartridge > Patches**. Because it
changes ROM bytes it takes effect at the next power cycle, and its save states
are separate from the unpatched image's.

### Measurements

All results start from a gameplay state at frame 3700, made with the
[documented inputs](#reproduce-the-checks) and the matching image. They cover
300 vblanks with the `cartridge_timing` example. Updates were cross-checked by
counting writes to the per-update counter `0288`.

| Image | CPU | Input | Updates (page flips)/s | Vblank gaps between flips |
|---|---:|---|---:|---|
| Stock | 1× | Idle | 38.6 | 1: 89, 2: 104 |
| Stock | 1.5× | Idle | 45.6 | 1: 157, 2: 71 |
| Stock | 3× | Idle | 46.4 | 1: 166, 2: 66 |
| Patched | 1× | Idle | 39.8 | 1: 99, 2: 100 |
| Patched | 1.5× | Right | 59.9 | 0: 15, 1: 271, 2: 14 |
| Patched | 1.75×-4× | Idle or Right | 59.9 | 1: 299 (plus one at the start) |

These use instant DMA. With DMA timing (the desktop default, 1.0 machine
cycle per pixel) the flip rates over the same 300 idle vblanks were:

| CPU | 1× | 1.5× | 1.75× | 2× | 2.5× | 3× | 3.5× | 4× |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Stock | 23.5 | 36.4 | 42.8 | 47.4 | 47.4 | 47.2 | 47.0 | 47.2 |
| Patched | 23.7 | 36.6 | 43.0 | 49.6 | 59.5 | 59.5 | 59.5 | 59.5 |

This first scene is lighter than later ones (see
[Speed on real hardware](#speed-on-real-hardware)), so at 1× it runs about
2.5 vblanks per update rather than 3. With the earlier 1.5 cycles per pixel
the patched game needed 3× for 59.7 updates/s.

From 1.75× the patched game produces exactly one update per vblank. At 1× it
behaves almost like the stock game. The vblank poll removes the wait for the
next ten-interrupt tick, which adds about 3%.

Because the game advances a fixed step per update (see
[Game speed is per loop](#game-speed-is-per-loop)), 59.7 updates/s plays
about **1.54× as fast** as the stock game at 1×, and about 1.29× as fast as
the stock overclocked cap. Movement, animation, enemy timers and the
per-update counters all speed up together. Sound and the software timers at
`0150` keep real time. A 3,000-frame 2× run with scripted Right/A/B input
progressed through the level, lost lives, reached GAME OVER and returned to the
title screen normally. The ROM-backed test
`batman_vblank_gate_locks_updates_to_vblank` checks the image CRC, the
frame-3700 gameplay framebuffer (`23213EE6`; `F5B47601` before the timer-clock
fix and `6CC0506C` before interrupts were latched) and the vblank lock at
1.5×, and at 2.5× with DMA timing.

The measurements above were made while the timers ran about 2.2 times too
fast. With the corrected 5 MHz timer clock the stock game is held by its
gate at about 21 updates per second (54 flips in 150 vblanks in the first
scene, with either DMA model), close to the hardware recording's 20. The
patched game at 1× now runs about twice as fast as hardware with instant
DMA and about 1.15× with DMA timing; it locks to every vblank at 1.5×
(2.5× with DMA timing) and then plays about 3× as fast as hardware.

Playing at the original speed and 60 fps would still need either interpolated
frames, as described above, or rescaling every per-update velocity and timer
by about 0.65.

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
`--dma-timing`, desktop **System → Speed → Real-hardware DMA timing**) each
transfer costs 1.0 machine cycle per pixel, charged as bus contention that
slows main-level code after the blit (interrupt handlers run at full speed;
see "Hero-select power-off"). Most of the difference turned out to be the
timer clock, though: the emulator's timers ran about 2.2 times too fast, and
the game's update gate is a Timer1 software timer (see
[Update gate](#update-gate-and-the-60-fps-patch)). With the corrected clock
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

## No-damage and infinite-lives cheats

Player health is the byte at RAM `02C0`. It is `14` (20) when a life starts
and counts down as Batman is hit; at `00` a life is lost and it resets to
`14`. The life counter shown in the HUD is the next byte, `02C1` (`03` at the
start). Both were found by idling from the frame-3700 gameplay state beside
the first enemy: `02C0` fell from `11` to `00` over about 800 frames, then
`02C1` went from `03` to `02`.

The built-in cheat `batman-and-robin/no-damage` holds `02C0` at `14`
(desktop **Cartridge → Cheats** menu, or CLI `--cheat batman-and-robin/no-damage`). A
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
