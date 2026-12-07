# Williams Arcade Classics: Robotron 2084 timing and a path to 60 fps

Scratch analysis by the game-analyst agent (not the shared design doc). Cart
`Williams Arcade Classics (1997) (71-722).tgc`, CRC32 `F894065D`, 1 MiB. Addresses are
`bank:cpu`; the file offset is `(bank-80)*0x2000 + (cpu - window)`. In Robotron, bank `85` is
mapped at `6000` (file `0A000-0BFFF`), bank `83` at `8000` (file `06000-07FFF`) and the shared
shell bank `80` at `4000`. Profile names `cart1:10XXXX` are `(bank<<13)+offset`; for example
`cart1:10B189` is `85:7189`. Scratch output is in `target/agents/game-analyst/rob/`.

## Summary

- **This is not a frame-loop game.** Robotron is event-driven, on a coarse **23 x 13 grid of 8 px
  cells**. Every object moves one whole cell (8 px) per step. Nothing scales a step by time. There
  are three movement clocks:
  1. **Shots** step on BIOS software timer `$D2` (service 31, 1 unit = 10 system ticks, about
     49 ms, so **20.4 Hz**).
  2. **Robots** step on software timer `$D7` (2 units, about 98 ms, 10.2 Hz), divided per class by
     counters `$D3-$D6`. In wave 1 a grunt steps about 2 times a second (about 16 px/s).
  3. **The player** steps once per **main-loop pass** while the d-pad is held. This is
     **CPU-bound**: about 12-17 steps/s (100-130 px/s) at 1x with DMA timing, and about 24/s at
     1x with instant DMA.
- **Rendering.** After any pass that changed something, `85:7189` redraws the whole playfield and
  the HUD. It costs 135k cycles (wave 1), 200k (wave 10) and 290k (wave 20) with DMA timing, which
  is 1.5-3.2 vblanks. The game never flips pages (0 flips). The HUD text alone is about 60% of a
  wave-1 render.
- **Idle rate.** With the player still, about 28.5 renders/s, set by the timers. The rate does not
  change with overclock (1x-4x measured).
- **Crowds slow everything.** At wave 20, 1x, DMA timing, one pass (render plus collision) costs
  about 330k cycles, more than a shot tick (49 ms = 270k cycles). The timers are one-shot and
  restarted after each event, so all clocks stretch: 20 shot ticks per 120 frames against 41 when
  uncrowded, i.e. the game runs at half speed. At 2x the rate is back to 39/41.
- **Walking starves the timers (BIOS quirk).** Each step starts the walk sample (cart sound `15`).
  Starting a sample runs kernel `210C`, which resets the 10-tick divider `$B4` to 10. When steps
  come in under 10 ticks, no software timer ever expires, and robots and shots freeze while the
  player walks. With DMA timing at 1x this happens in part (shot ticks fall to about 40%). With
  instant DMA, or **any overclock of 1.5x or more**, they stop completely.
- **Overclock alone is therefore not safe.** The player gets faster (89 cells/s = 714 px/s at 3x)
  and the robots freeze while you walk. It does fix crowded-wave slowdown.
- **Recommended route** (details under [Patch candidates](#patch-candidates-ranked)):
  1. A small ROM patch that puts the player step on a real-time clock (P1).
  2. Optionally, a HUD-redraw skip (P2).
  3. About 3x overclock. This removes slowdown and keeps the native tempo.
  4. Then, if real 60 fps motion is wanted, a Batman-style emulator enhancement that re-renders on
     each vblank with sub-cell positions (P4). The renderer writes no game state, so this is
     feasible. True 60 Hz logic is not meaningful on the 8 px grid.

## Controls (twin stick on the Game.com)

Read at `83:93BC`: service 7A twice (row masks `20` and `40`), then service 7B. The d-pad nibble
goes to `$C1` bits 0-3, the fire nibble to `$C1` bits 4-7, and the buttons to `$C2`.

| Input | Action | Evidence |
|---|---|---|
| D-pad | Move, 8 ways (two directions give a diagonal through the table at `83:9234`; opposite directions are invalid, `FF`) | `mv_up.png` |
| A / B / C / D | Fire **left / up / down / right** | `btn_a/b/c/d*.png` |
| Two adjacent buttons | Diagonal fire (A+B = up-left, seen) | `btn_ab.png` |

- **Facing first.** The first pass in a new d-pad direction only turns the player (`85:6559-656B`
  compares against facing bits `$D9` 5-7). A step needs the same direction on 2 or more passes
  (`$FD`, `85:7A94`).
- **No autofire.** Fire is edge-triggered: `85:7A64` clears the fire nibble when it equals last
  pass's (`$C3`). Holding A for 60 frames fired one shot. The arcade fires continuously while the
  right stick is held, so autofire is a possible feature patch (`85:7A6E`).
- Up to 4 shots can be in flight (`$D9` bits 0-3, positions in `$DC-$E3`).

## Main loop and state machine

The shell (bank `80`) calls the game entry `85:6000`. With `r2=1` it reaches `85:602C`:

```text
602C: call $9201          ; 83: RNG stir, mixes TM1D (so overclock changes the RNG sequence)
602F: mov r5,$C4 ; sll r5 ; jmp @$6037(r5)   ; state table, 11 entries
      ; 604D 6061 60CE 6116 61B8 62E4 645B 64C2 6B39 6B4E 6BE8; gameplay is $C4=7 -> 64C2
```

Each gameplay pass (`85:64C2`) ends in `jmp $602C` (`85:65FA`):

| Step | Address | What |
|---|---|---|
| Input and event | `64DC call 83:93BC` | Keys into `$C1/$C2`, service 30 (mask 1), service 2F get_event into `$C0`. It does **not** halt; it returns `00` when idle, about every 2,000 cycles |
| Hold logic | `64DF call 85:7A64` | Fire edge, `$FD` hold count, sets `$D8` bit 5 (move) |
| Event dispatch | `64E2-6537` | `$C0 > A0`: leave to the shell. `$C0=A0`: sample ended. `87-8A`: key events. `9x`: timers. `$C0==$D2` (shot timer): restart it (`6DDF`) and set `$D8` bit 0. `$C0==$D7` (robot timer): restart it (`6DE8`), then a chain decrementing `$D3`..`$D6`; the first to reach 0 sets `$D8` bit 1..4 and is reloaded |
| Fire | `653A` / `6549 call 66D5` | Fire nibble set: `$D8` bit 6, spawn a shot, sound `12` |
| Player step | `654E-657D` | If `$D8` bit 5: sound `15` (`6551`), turn or step 1 cell (`6660`, clamp `66B4`), into `$DA/$DB` |
| Robot classes | `657F-659A` | bit 4 `671E` (empty `ret`); bit 3 `671F` (list `$0238`); bit 2 `67D4` (the moving robots in wave 1, table `0239+`); bit 1 `69C7`; bit 0 `6AD7` + `83:9443` (shots step) |
| Render | `65A7 call 85:7189` | Only if `$D8 != 0` |
| Collisions | `65AA call 85:730A` | Carry set: player hit, `$C4=9` |

Software timers: `85:6DDF` (`movw rr0,#1; call 80:4873` = service 31) puts the handle `|90` in
`$D2`. `85:6DE8` does the same with 2 units into `$D7`. The class reloads at `85:6DA0-6DDE` read
the table at `85:6D5E`, indexed by difficulty `$C9` bits 4-5 and a wave bracket (`85:6D3D`: wave
`$C5` (BCD) <6, 6-10, 11-40, 41-70, 71+), then `srl`. The wave increments at `83:92C4` and is set
to 1 at `85:6125` and `85:613D`.

### Renderer `85:7189`

The renderer is pure as far as game state goes. `routine_profile`: it writes only BIOS draw
scratch, `$CD` and the HUD digit strings `0216-021C`.

| Part | Calls |
|---|---|
| Prepare | `4843` (service 29) |
| Object lists | `6E87` (`$E4`), `6F0C` (`$0220`), `6F59` (`$0237`, table `$0239`), `7003` (`$0238`), `708B` (`$0347`, `$0348`), `7100` (shots `$DC`), `714B` (player `$DA/$DB`). All draw through `717F` (service 1D) |
| Present | `71B3 call 4956` (service 58), playfield 184 x 112 at (8,40) |
| Borders | services 26/27 (`71C2-71F2`) |
| HUD text | `7201-72A0`; `72A0`/`72B3` through text services 01/05/06 |

- Cell to pixel is `x*8` (`sll` x3) and `y*8` (`swap; srl`), e.g. `85:714B-715A` for the player
  and `85:711E-712C` for shots. Object entries are `[x | dir<<5] [y | flags]`.
- In a 12-frame per-vblank sheet of wave 10 (`tear10.png`) no partial frames were seen. That fits
  an off-screen compose followed by the service-58 copy. Unverified in detail.

## Measurements

From the `williams-robotron-play` fixture (wave 1, 10 objects), and from cold boots with a scratch
patch that changes the starting wave (`rob/waveNN.toml`: `0A125`/`0A13D` `58 01 C5` -> `58 NN C5`;
analysis only):

| Wave | Objects | Max `$0237` |
|---|---:|---:|
| 1 | 10 | `0A` |
| 5 | 30 | `1E` |
| 10 | 44 | `2C` |
| 20 | 72 | `48` |

Wave `40` overflowed the tables (118 objects, RAM below `0239` overwritten), so it is invalid.

### Rates (counts per 120 vblanks unless noted)

| Case | Renders | Shot ticks (`6AD7`) | Class steps `69C7/67D4/671F` | Player steps |
|---|---:|---:|---|---:|
| W1 idle, any oc 1-4x, either DMA model | 57 | 41 | 4/4/4 | 0 |
| W1 walk, 1x instant DMA | 49 | 1 | 0/0/0 | 48 |
| W1 walk, 1x DMA timing | 28 | 17 | 2/1/2 | 27 |
| W1 walk, 1.5x DMA timing | 67 | 1 | 0 | 66 |
| W1 walk, 3x DMA timing | 179 | 0 | 0 | 178 |
| W1 walk, 4x DMA timing | 250 | 0 | 0 | 249 |
| W10 idle, 1x DMA timing | 49 | 33 | 4/4/4 | - |
| W20 idle, 1x DMA timing | 32 | 20 | 6/3/3 | - |
| W20 idle, 2x DMA timing | 56 | 39 | 9/4/4 | - |

The crowded-wave idle rows are noisy: robot sounds and deaths also start samples, which reset
`$B4`.

Player step timing with Up held, from writes to `$DB`:

| Speed | Frames between steps |
|---|---|
| 1x | 3592, 3595, 3597, 3599, 3602, 3604 (about 2.4 vblanks per step) |
| 2x | About 0.8 vblanks per step |
| 4x | 3 steps per vblank |

Shot steps (`$DD` writes, B tapped) came at 3590/92/94/99/3602/05/08: one cell per shot tick, with
some ticks late because the fire sample reset the divider.

Kernel evidence for the timer stall (writes to `$B4` while walking):

```text
3591 3641 08   ; kernel tick, every 10 ticks scans timers at 0150
3592 2115 0A   ; 210C (called when a sample starts): TM1D=18 TM1C=81 B5=4 B4=0A
3594 3641 04
3595 2115 0A   ; reset again before reaching 0 -> no timer events (C0 saw 90 once, 91 never)
```

### Speeds at native 1x

| Object | Speed | Comment |
|---|---|---|
| Player | 12-17 cells/s = 100-130 px/s with DMA timing; about 24 cells/s = 195 px/s instant | Crosses the 184 px field in about 1.5-2 s. CPU-bound |
| Shots | 20.4 cells/s = 163 px/s | When no sample resets the divider |
| Grunts (`67D4` class, wave 1) | One cell every 30-60 vblanks, about 8-16 px/s | Faster in later brackets through `6D5E` |

The reference clip `reference/williams_arcade_robotron.mp4` was too low-contrast at 0.1 s to
track the player, so real-hardware player speed is **unverified**. The DMA-timing figures are the
best estimate; DMA timing was calibrated on Batman. Arcade speeds were not measured here.

### CPU budget per render (inclusive, cycles)

| Case | Render | HUD part | Sprites | Collision `730A` | Logic |
|---|---:|---|---|---:|---|
| W1 instant | 68k | 59% | about 25% | 0.6k | Less than 6k total |
| W1 DMA | 135k | 60% | 16-22% | - | - |
| W10 DMA | 201k | 32% | about 55% | 9k | - |
| W20 DMA | 291k | 27% | about 63% | 39k | - |
| W1 walk 1x DMA | 349k | - | - | - | - |

- The walking case includes the PCM sample interrupt. Timer 1 runs at about 23 kHz while a sample
  plays, which was 60% of all cycles with instant DMA.
- The idle pass (input plus get_event) is about 2,000-4,600 cycles. The CPU never halts in
  gameplay (halted 0.1%), so halted share is no headroom signal; count passes instead (about 10
  per vblank idle in wave 1).
- **Busy-waits.** None that overclocking breaks. Wave text, the rectangle wipe and the death
  animation are timer-paced: the same 12-frame and 29/30-frame holds appeared at 1x and 3x
  (`runs.py` on `fr1.bin`/`fr3.bin`). One service 51 (delay) is timer-based.

## Patch candidates, ranked

### P1. Player step on a real-time clock

ROM patch in bank 85. **Low-medium risk, required for any overclock.**

- **Where.** At `85:654E` (`85 D8 2E bbc $D8,#5,$657F`, file `0A54E`), jump to a stub in free
  space at `85:7AA0-7FFF` (file `0BAA0`, 1,376 bytes of `FF`).
- **What the stub does.** It honours `$D8` bit 5 only on passes where `$D8` bit 0 (the shot
  tick) is set, and only on every second such tick. That is about 10.2 steps/s = 82 px/s,
  independent of CPU speed. A free RAM bit is needed for the toggle: a high bit of `$FD` looks
  safe, since `7A94` only increments it and clears bit 3, but this is **unverified**.
- **Rate.** Every tick (20.4/s, 163 px/s) is faster than the DMA-timed hardware estimate; 1-in-2
  matches it best.
- **Responsiveness.** Optionally let the first step after a direction change through at once, so
  a tap still moves immediately.
- **It also cures the timer stall.** Steps then always land just after a tick expires, so the
  walk sample's `$B4` reset costs at most a few ticks.
- **Risks.**
  - Walking feel changes: steps quantised to about 98 ms.
  - Collision timing: the step and its render happen on the same pass as the shot step.
  - Two-player alternation is unchecked.

### P2. Skip the HUD redraw when unchanged

Status: done as the `robotron-hud-skip` enhancement (no ROM edits, cache outside game RAM); see
[the design doc](../williams-arcade-classics-design.md#implementation-status). The score is at
`0208-0215` (P1, then P2), not `0209-021F`; the HUD rows are drawn over by nothing during
gameplay as far as the ROM test reaches, and the cache is dropped whenever the game leaves
gameplay. Skipping the HUD shortens passes like an overclock does, so the patch also puts the
player's step on the shot tick (P1).

ROM patch in `85:7189`. **Low-medium risk.**

- Cache the bytes the HUD block shows: lives, score digits `0209-021F`, and `$C6`/`$037B`. Jump
  over `85:7201`..(end of the HUD block) when none changed.
- **Saving.** 60% of a wave-1 render (about 80k cycles with DMA timing); about 30% when crowded.
- **Unverified.** That nothing else draws over the HUD rows (y < 32). The service-58 copy and
  the borders cover y 32-155 in the code read.
- It also lowers the overclock that P3 and P4 need.

### P3. Overclock 2.5-3x with P1

**Low risk once P1 is in.**

- **Sizing.** At wave 20 with DMA timing a pass is about 330k cycles, against about 270k in one
  shot tick. Two renders per tick (robot tick plus shot/player tick) need about 2.5x, so 3x leaves
  margin. With P2, 2x is probably enough (unmeasured).
- **Effect.** Robot and shot speeds stay at their timer rates, so crowded waves stop slowing.
  This is a change from the stock game, which slows at about wave 10+ (the arcade also slows
  under load). Idle tempo is unchanged at 1-4x (table above).
- **What breaks without P1.** The player runs at 4-7x speed and the robots freeze while walking.
- **Side effect.** The RNG (`83:9201` mixes `TM1D`) runs on a different sequence. This is harmless
  but makes runs non-identical to stock.

### P4. 60 fps presentation by interpolated extra renders

Status: done as `williams-arcade-classics/robotron-high-refresh` (4x CPU). The design it took, which chases each new cell instead of extrapolating, is in [williams-arcade-classics-design.md](../williams-arcade-classics-design.md).

Emulator-side enhancement, Batman `high-refresh` style. **Medium-high effort and risk.**

- **Extra renders.** Run `85:7189` on vblanks with no native render, with the undo log. The
  renderer writes only scratch and `0216-021C`.
- **Hook points.** Add a sub-cell pixel offset in each draw path:

  | Path | Address |
  |---|---|
  | Player | `85:714B` |
  | Shots | `85:711E` |
  | Robot lists | `6E87`, `6F0C`, `6F59`, `7003`, `708B` (which list is which robot type is **unverified**) |

- **Slide clock.** The timer slot counts at `0150-0167` and `$B4` give the time to the next shot
  or robot tick, like Batman's gate-fraction slide. With P1, the player's next step is also on
  that clock.
- **Interpolate or extrapolate.**
  - Interpolating between the last two cells adds one step of lag: about 98 ms for the player
    and 0.5 s for wave-1 grunts. That is too much for robots near the player, since collisions
    use the true cell.
  - It is better to extrapolate along the stored facing (`dir<<5`). This is exact for shots and
    for the player while the d-pad is held. Robots change direction as they chase, so they snap
    by up to 8 px.
- **Budget.** A 60 Hz full render needs 291k / 92.5k, about 3.2x, at wave 20 with DMA timing
  without P2, plus the native passes. Plan on about 4x (3x with P2).
- **Main risks.**
  - Visual and collision mismatch (drawn position up to 1 cell off the logical cell).
  - Electrodes, spawns and deaths need snapping.
  - The HUD should be skipped on extra renders.
  - A new save-state section is needed.

### Not recommended: a vblank gate for 60 Hz logic

- There is no per-frame logic to gate. Raising the event rate only makes every object move 8 px
  more often, which plays faster rather than smoother.
- To run 60 Hz logic, positions would need sub-cell precision. The packed `[x|dir][y|flags]`
  entries make that a rewrite, not a patch.
- **Tempo knobs, if wanted.** Robots: the 2-unit timer at `85:6DE8` (`78 00 02`, file `0ADE8`)
  and the class table `85:6D5E`. Shots: 1 unit at `85:6DDF` (`78 00 01`, file `0ADDF`), already
  the minimum.

## Unverified / open

- Real-hardware player step rate. The DMA-timing estimate is 12-17 steps/s; the reference clip
  did not resolve it.
- Identity of the robot classes and lists (`69C7`, `671F`, `6E87`/`$E4`, `$0220`, `$0347`):
  hulks, brains, enforcers, family. Only `67D4` was confirmed (it moved the wave-1 walkers).
- Whether the HUD rows are touched elsewhere (for P2), and whether a high bit of `$FD` is free
  (for P1).
- The exact meaning of `$0237`/`$0238` (the start index or count of each list).
- Two-player turn handling, and the pause/menu events (`$C0 > A0` leaves to the shell at `6DF1`).

## Reproduce

All from `emulator/`, with the cart path in `$C`:

```text
tools/agent-cli.sh profile --fixture williams-robotron-play --frames 120 [--overclock N] [--dma-timing] [--press 0:up:120] --top 3000 -o f.txt
  # grep cart1:10B189 (render) 10AAD7 (shot tick) 10A9C7/10A7D4/10A71F (classes)
tools/agent-cli.sh trace --cart "$C" --load-state target/fixtures/williams-robotron-play-*.gcs --steps 3000000 \
  --overclock N --press 0:up:40 --until-write DA-DB --log-writes -o w.txt   # player steps
tools/agent-cli.sh trace ... --press 0:up:200 --until-write B4 --log-writes -o b4.txt   # divider reset at 2115
tools/agent-cli.sh run --cart "$C" --frames 3740 --tap 1200:30:40:60 --press 2350:right:10 --press 2600:right:10 \
  --press 2900:a:20 --press 3250:a:20 --patch-defs rob/wave10.toml --patch scratch/robotron-wave10 --save-state w10.gcs
target/release/examples/routine_profile.exe ../Roms "$C" STATE 150 100 1 idle 85:7189,85:730A,85:67D4,85:6AD7
```
