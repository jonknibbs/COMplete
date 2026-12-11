# Williams Arcade Classics: performance report and a path to 60 fps

Report of 2026-12-07. It covers all five games on the cartridge: what limits each one's frame rate,
how its speeds compare with the original arcade game, and the recommended patch route.
The numbers are measurements from this emulator, not from a physical console. Addresses are hex
`bank:addr`. The detailed per-game analyses, with every address, RAM variable and measurement,
are in [`williams-arcade-classics/`](williams-arcade-classics/):

| Game | Detail | Fixture |
|---|---|---|
| Defender | [defender.md](williams-arcade-classics/defender.md) | `williams-defender-play` |
| Defender II (Stargate) | [defender2.md](williams-arcade-classics/defender2.md) | `williams-defender2-play` |
| Joust | [joust.md](williams-arcade-classics/joust.md) | `williams-joust-play` |
| Robotron: 2084 | [robotron.md](williams-arcade-classics/robotron.md) | `williams-robotron-play` |
| Sinistar | [sinistar.md](williams-arcade-classics/sinistar.md) | `williams-sinistar-play` |
| Original arcade hardware | [arcade-original-timing.md](williams-arcade-classics/arcade-original-timing.md) | — |

(Those notes mention scratch files under `target/agents/`, which is not committed; rerun the
measurements from the fixtures to regenerate them.)

## Summary

- **None of the five games is CPU-bound in normal play.** The compat entry's "CPU-bound" label
  is wrong. Four of them (Defender, Defender II, Joust and Sinistar) cap their logic rate with a
  BIOS software timer: they check service 50, re-arm the timer with service 31, and busy-poll
  input in between. Robotron runs on three BIOS timers plus one CPU-paced clock.
- **Native logic rates are far below 60 Hz:** about 20 Hz for Defender, Defender II and Sinistar,
  and about 11.5 Hz for Joust. Robotron's robots step at about 10 Hz and its shots at about 20 Hz.
  The arcade originals update most objects at 60 Hz.
- **Movement is a fixed whole number of pixels per update** in every game. No game scales by
  elapsed time, and positions have no sub-pixel part. Running the logic at 60 Hz therefore makes
  the game 3x faster (5x for Joust); the analysts confirmed this with test patches.
  Joust lost every life within about 3 s.
- **Overclocking alone changes almost nothing,** because the timer gates are on the real-time
  clock. It does cure the slowdowns where an update overruns its slot (with DMA timing, or on
  crowded Robotron waves). Its side effects are listed under [Quick wins](#quick-wins).
- **This port is a re-implementation, not the arcade code.** It uses 8-direction steps, a grid of
  8 px cells in Robotron, and motion at 10 Hz in Sinistar. The arcade's 60 Hz logic cannot be
  restored with a constants patch.

**Recommendation:** the 60 fps goal is reachable for all five games, but as **60 fps
presentation**: keep each game's native logic and draw interpolated frames in between, as the
`batman-and-robin/high-refresh` enhancement does. Four games share the same kernel-timer gate,
so one generic interpolation framework can serve them all. Separately, an optional **"arcade
tempo"** patch per game can bring the speeds closer to the arcade. Both are described below,
with an implementation order.

## Implementation status

Implemented on 2026-12-07 (all experimental, off by default; enable per game in Patches):

| Patch | Game(s) | What it does | Result (emulator) |
|---|---|---|---|
| `williams-arcade-classics/defender-high-refresh` | Defender, Defender II | Extra render on each waiting pass once a vblank has gone by; camera, ship and enemy shots carried on along their last step by the gate-timer phase; collisions, pickup and flash-counter calls skipped; the explosion, hyperspace and wave-clear sequences held to stock length. CPU 4x. | 59.7 and 58.4 flips/s (stock 20). Scroll moves 1–2 px every vblank instead of 4 px every third. Extra renders leave game RAM untouched. |
| `williams-arcade-classics/joust-high-refresh` | Joust | Same engine; every rider record carried on; the `$EB` animation drawn by the player logic is repeated as an overlay; extras run with the update flag set (the STAGE banner draws only then) and undo everything after the flip as well. CPU 3x. | 57.5 flips/s (stock 11.5). |
| `williams-arcade-classics/sinistar-high-refresh` | Sinistar | Same engine, in its `Period` mode. Motion happens only on every second update (`$035D` bit 6), so one motion spans two updates. The game's own render still runs (the collision checks are in it), but its flip is skipped and an extra render straight after it is shown instead, so every frame on screen is drawn at its place in the two-update motion. Stars and planetoids (background) carry on along their last motion. Objects, crystals and Sinistar's position (actors, whose AI picks a new 4–7 px step each move) get the scroll (the commonest background step) carried on and their own part of the motion drawn one motion late, so a change of course never overshoots. Crystal pickup calls are skipped in extras. The back-page clear at `61A0` runs as an overlay. CPU 5x. | 59.9 flips/s (stock 20); the playfield changes on 116 of 119 vblanks (stock 1 in 6), and a planetoid moves exactly 1 px per frame while flying. Sprite direction reversals over 120 busy frames: 25 in 644 moves, mostly 1 px seams where the scroll speed changes (the first version, which carried the AI step on, had 94 in 422 and visibly wobbled). The game makes the same number of updates as stock (204 against 199 in 600 vblanks; stock loses a few to overruns). |
| `williams-arcade-classics/robotron-timed-walk` | Robotron | ROM patch P1: `85:654E` jumps to a 17-byte stub at `85:7AA0` that lets the player step only on passes carrying a shot tick (and drops the move request otherwise, so no redraw). CPU 3x. | About 14 cells/s while walking (stock: 24 at 1x with instant DMA, 157 at 3x), inside the 12–17 estimated for hardware. Robots keep their ~10 Hz while the player walks; at 3x stock they stopped completely. |
| `williams-arcade-classics/robotron-hud-skip` | Robotron | P2, no ROM edits (part of `robotron.rs`; also built into `robotron-high-refresh`). The cache lives in the enhancement, so no free game RAM is needed. At `85:71F5` in the game's own render, when the HUD's text inputs (lives `$C6`/`$037B`, both scores `0208`–`0215`) match its last full draw and every pass since was gameplay (state `$C4` = 7, checked at the dispatch `6033`), it jumps to the two lives icons at `725D` (they animate with `$D4` bit 0 and are cheap), first putting back what the full HUD leaves for them: its digit strings `0216`–`021C` (other code also uses them as scratch), `r0`–`r7`, the BIOS colours `$9A`/`$9B` and the flags. Leaving gameplay (death, wave change) forgets the cache, and the HUD is drawn in full at least every 30 vblanks anyway: a state load clears a colour pack's pixel tags, and a full draw is what brings the HUD's back. Shorter passes make the CPU-bound player faster (alone at 1x it walked a cell every vblank), so the standalone patch also applies the timed walk's rule at `654E` (harmless with the ROM patch on too). | Render cost falls by about 63% in wave 1 (the renderer's share of all cycles drops from 13.7% to 5.2% at 3x with the timed walk, for 139 renders against 135). A ROM test compares 220 consecutive renders against stock from the same state, through score changes and a lost life: LCD, registers, flags and RAM match exactly (bar the interrupt requests and timer counters, which follow time). In `robotron-high-refresh` it removes a five-vblank stall in the walk measured before; 3x is still not enough there (15 of 26 vblanks change against 21 at 4x), so it stays at 4x. |
| `williams-arcade-classics/robotron-high-refresh` | Robotron | P4, no ROM edits (`crates/gc-enhance/src/robotron.rs`). The game keeps its 8 px grid and logic; every sprite draw goes through `85:717F` with its pixel position in `r8`/`r9`, and each draw is told apart by its caller (return address) and its order among that caller's draws in the render. A sprite that moves one cell is shown chasing it at 9/8 of a cell per its averaged step interval (2–6 vblanks), never more than a cell behind; a bigger jump (spawn, death) is shown at once. When a sprite leaves a caller's list, the later draws of that caller shift down one key: a neighbour within a cell of the one that left then glides over from its place for one step interval (display only). The offset goes into `r8`/`r9` at `717F` and is put back when it returns. While anything is sliding, an extra render runs once a vblank at the end of a gameplay pass (`65FA`): `7189` up to the playfield copy (`71B6`), without the borders and HUD; its RAM writes are undone and the registers put back. The player steps only on passes with a shot tick, as `robotron-timed-walk` does (checked at `85:654E` at run time, so the two patches can be on together). CPU 4x. | Walking up, the playfield changes on 24 of 26 vblanks (timed walk: 10); the player moves about 2 px every vblank instead of 8 px every 3–5, arriving about 4 vblanks (70 ms) later. About one vblank in nine repeats, when the game's step comes a vblank late; with the chase at exactly a cell per interval those became 4 px catch-ups instead. Shots glide the same way; robots glide over about 4 vblanks after each step. |

The engine for Defender, Joust and Sinistar is `crates/gc-enhance/src/williams.rs` (Robotron's is `robotron.rs`): one `Spec` per game, in `williams/games.rs` (hook,
render block, overlays, flip call, skipped calls, timer slot, positions), sharing the gate-timer
phase (`GateTimer`) with Batman. The save-state section is in `williams/state.rs`. Scenarios: `williams-{defender,defender2,joust,sinistar,robotron}-high-refresh`,
`williams-robotron-hud-skip` and `williams-robotron-timed-walk` (fixtures `williams-*-hr-play`,
`williams-robotron-hud-play`, `williams-robotron-walk-play`;
all `slow`, so they run in fullcheck only). The compat entry now names five games and points at
these patches.

Not done (see [Recommended order](#recommended-order)):

- The "arcade tempo" patches (faster native logic, e.g. Joust's 1-unit timer) are not started:
  every step is whole pixels per update, so any tempo change needs per-game speed tables and
  play-testing.
- Extrapolation overshoots by under one step for a vblank or two when something stops or turns.
  Input is still read at the native rate.

Before/after recordings (same start state and input, 12 s each, with sound) are made by
`recordings/williams/record.sh` into the git-ignored `recordings/williams/` at the repository
root: `<game>_before.mp4`, `<game>_after.mp4` and a side-by-side `<game>_compare.mp4`.

## How the games compare with the arcade

Arcade figures come from the published Williams 6809 sources and MAME
([details](williams-arcade-classics/arcade-original-timing.md)). They are scaled from 292x240 to
the 200x160 LCD (x0.685 horizontally, x0.667 vertically).

| Game | Port logic rate | Port speed (native) | Arcade speed, scaled to the LCD | Port vs arcade |
|---|---|---|---|---|
| Defender / Defender II | 20.1 Hz (timer, 1 unit) | ship scroll up to ~161 px/s; ship Y 40 px/s; enemies move in 5–7 px jumps at ~4 Hz | scroll ~247 px/s (top speed derived from the source; the 8 px/frame cap would be higher); Y ~80 lines/s; all objects at 60 Hz | scroll ~65%, climb 50%, enemies very jerky |
| Joust | ~11.5 Hz (timer, 2 units) | player ~34 px/s flat out, ~23 px/s rising and falling | top speed 2 px/frame → ~82 px/s; player updated at 60 Hz, enemies at 30–60 Hz | ~41% of arcade speed; the slowest game on the cart |
| Robotron | robots ~10 Hz, shots ~20 Hz, player once per loop pass | player 100–130 px/s in 8 px cells; wave-1 grunts 8–16 px/s; shots ~163 px/s | player 1 px/frame → ~41 px/s; shots 6 px/frame | the player is about **3x faster** than the arcade, the robots slower |
| Sinistar | 20.1 Hz, most motion only every second update (10 Hz) | scroll up to 50–60 px/s; shots ~200 px/s | task rates of 1, 2, 4, 8 or 16 frames; top speed not derived | visible motion at 10 Hz; speeds not yet compared |

The arcade games also handle overload differently. Defender and Stargate never slow down: they
cut the star count, then remove an enemy. Robotron keeps the player and the fast objects at
60 Hz and lets only the robot logic lag. Joust and Sinistar do slow down. In the port, every
game slows down when its update overruns the timer slot, and Robotron slows down badly at
high waves.

## Shared structure

- Launcher: `80:4020` dispatches on `r2`; `$BE` selects the game and its bank at `80:42B8`
  (Defender `$BE=1` → `81:6000`; Defender II `$BE=3` → `81:7D82`; Sinistar `$BE=4`, bank 84;
  Joust runs in banks 82/83; Robotron in banks 85/83).
- The page flip is BIOS service 57 through the wrapper `80:4950`, which reaches kernel `05:5B60`.
  Robotron never flips; it redraws in place.
- The timer gate (Defender, Defender II, Joust, Sinistar) works as follows. Each pass polls input,
  then calls service 50 (`80:4911`) on a timer handle. When the timer has expired, the game
  re-arms it with service 31 (`80:4873`), sets an update bit and runs one logic pass and one
  render. One timer unit is 10 kernel ticks; the kernel ticks at about 200 Hz, so a unit is about
  50 ms. The tick divider is `$B4`, and the timer slots are at `$0150 + 3*handle`. This is the
  same mechanism that paces Batman and Robin, so the update fraction can be computed the same
  way: from `$B4` and the slot, not by counting interrupts.
- Starting a sound sample resets the 10-tick divider (kernel `210C`), which delays every
  software timer. It matters most in Robotron (see below). Joust also changes `TM1D` (`$15` or
  `$18`) while samples play, which moves its native speed by about 14%.

## Per-game findings and routes

### Defender and Defender II (one engine)

Both games run the same main loop at `81:60FA` in bank 81. Defender II only sets `$D1` bit 0 for
its extras. **Every patch point below covers both games**; to limit a patch to one game, test
`$BE`.

- Loop: input `81:620A`, then the gate `81:6224` (timer handle `$034E`, re-armed at `81:6BBE`).
  An update runs player `80:4D86`, enemies `81:626D`, `69E8`, then the renderer `81:6B63` (all
  drawing plus the flip).
- Cost: about 160k cycles per update (1.7 vblanks), almost all of it rendering. With DMA timing,
  thrusting and firing drops the rate to 15–17 updates/s; a 1.5–2x overclock restores 20/s.
- **Four effect sequences skip the gate** and run at CPU speed: the explosion (`$FA` bit 2),
  hyperspace (`$FA` bit 4), a 22-render `$D1` bit 1 sequence, and the wave clear (`$D0` bit 4).
  Under overclock they play too fast (the explosion takes 34 vblanks at 1x and about 5 at 4x).
- **Collision detection runs inside the renderer** (`81:6839`, `81:6977`), so an extra render
  would also run collisions; extra renders must skip both calls.
- State to interpolate: camera `$D4:$D5` (wraps at `0x600`), ship `$FB`/`$FC`, lasers `$EE–$F9`,
  enemy shots `$02BC+3n`, enemy records `021C–02B7` (a round-robin on `$0353` moves only a
  fifth of them per update).

Route:
1. **Gate the four effect sequences** to the 20 Hz timer (gate points `81:611E`, `612D`, `6137`,
   `6118`; stub in the 175 free bytes at `80:5F51`). This is a small ROM patch, about a day of
   work. It makes overclocking safe.
2. **High-refresh interpolation** at 3–4x: on a waiting pass after a new vblank, run `81:6B63`
   with the collision calls suppressed, undo its RAM writes except the page state, and draw
   interpolated positions. Snap rather than interpolate on death, smart bomb, hyperspace and
   wave end. Enemies move only every fifth update, so either interpolate each enemy over its own
   5-update step (up to 250 ms of visual lag) or extrapolate along its motion. Moderate to hard;
   several days.
3. Optional **arcade tempo**: the camera step table at `80:504B` and the `$D3` thrust levels and
   caps set the ship's speed. Raising the top step towards about 12 px per update would match the
   arcade's scroll speed. Shortening the enemy round-robin from 5 phases to fewer at `81:627F`
   would make enemies less jerky but faster. Both change the difficulty and need play-testing.
   True 60 Hz logic (gate plus a 15-phase round-robin plus sub-steps for the player and camera
   hooked at `80:4D86`) is possible only as a runtime enhancement, and the risk is high.

### Joust

- Loop: gameplay state `$C4=5` at `82:642E`; gate `82:666E` (2-unit timer, handle `$D5`, update
  bit `$D1` bit 0). An update runs logic (`82:643C–645A`), then render (`82:647A–648C`), the flip,
  and a full clear of the back page. That gives about 11.5 updates/s, 5–6 vblanks apart.
- Cost: 63–88k cycles per update; a 4x overclock still gives 115 flips per 600 vblanks.
- Objects: 7-byte records at `0220–02B9`, with whole-byte X/Y. Player 1 is `02AC` (X `02AD`,
  Y `02AE`). Enemy steps are at `82:6B5C`/`6B80` with tables `83:84D1`/`83:84CB`; player steps at
  `82:7474`/`73FA` with tables `83:8A50`/`83:8A5B`.
- Tested: a vblank gate (stub at `80:5FE0`, edits at `82:6680/6696/66AC`) reaches 60 updates/s at
  2x, but the game runs about 5.2x too fast. A 1-unit timer doubles the rate to 21.9 updates/s and
  doubles the game speed.
- The RNG (`83:9201`) mixes in `TM1D` every pass, so overclocked runs diverge from stock runs
  (the games stay playable, but runs aren't comparable).

Route:
1. **High-refresh interpolation** (recommended; medium difficulty). Joust is the best fit of the
   five: logic and render are separate call lists, every update redraws and clears the whole
   screen, and all objects sit in one flat array. Hook `82:64A4` on idle passes, run the render
   block with interpolated X/Y, and undo its writes. Take the fraction from the gate's timer slot
   so it stays right when `TM1D` changes. Budget about 2x CPU. Costs: about 87 ms of added lag;
   the blit in the player logic at `82:749C` and the two-player path still need checking.
2. **Arcade tempo** (recommended to try, since Joust is the furthest from the arcade). Changing
   the gate's timer from 2 units to 1 doubles the game speed: the player would move at about
   68 px/s against the arcade's ~82. This is one byte at the re-arm, and it doubles the logic rate
   too (about 22 Hz), so interpolation then has less to cover. Gravity, flap and spawn pacing all
   double with it; this needs play-testing for difficulty.

### Robotron: 2084

- Controls: the d-pad moves in 8 directions; A, B, C and D fire left, up, down and right, and
  two buttons together fire diagonally. Fire triggers only on press, whereas the arcade fires
  continuously while held; autofire could be added at `85:7A64`.
- Structure: a 23x13 grid of 8 px cells; everything moves one whole cell per step. The main
  loop is at `85:602C` (gameplay state 7, `85:64C2`). The game never page-flips; any pass that
  changed something redraws everything at `85:7189`, including the HUD, which is about 60% of a
  wave-1 redraw.
- Three clocks:
  - shots: a 1-unit timer (`$D2`, re-armed at `85:6DDF`), about 20 Hz;
  - robots: a 2-unit timer (`$D7`, `85:6DE8`) with per-class step counters `$D3–$D6` reloaded
    from `85:6D5E`;
  - **the player: one cell per loop pass** (`85:654E`), so the player's speed depends on CPU
    speed: 100–130 px/s at 1x with DMA timing, about 3x the arcade's.
- **Overclock is broken here.** Each player step plays the walk sound, and each sound resets the
  timer divider. Once steps arrive faster than every 10 ticks, no timer fires, so robots and shots
  freeze while the player walks. This happens partly at 1x and fully from 1.5x up; at 3x the
  player runs at about 714 px/s while the robots stand still.
- Crowded waves are slow: a redraw costs 135k cycles on wave 1 and 290k on wave 20, so wave 20
  runs at about half speed at 1x.

Route:
1. **P1: put the player's step on the shot timer** (every second shot tick, about 10 steps/s,
   independent of CPU speed). The stub goes at `85:654E` → free space at `85:7AA0–7FFF`. This
   fixes the freeze and the player's arcade-breaking speed. About a day of work; required before
   any of the steps below.
2. **P2: skip the HUD redraw** when score and lives haven't changed (`85:7201` onwards). Saves
   30–60% of each redraw. (Done as `robotron-hud-skip`, an enhancement rather than a ROM patch;
   see Implementation status.)
3. **P3: overclock 2.5–3x** with P1. Crowded waves then hold full speed, as the arcade's player
   did.
4. **P4: 60 fps presentation** (done as `robotron-high-refresh`; it chases each new cell rather
   than extrapolating, see Implementation status). The redraw writes no game state, so extra redraws are safe. Draw
   objects offset within their cell along each object's facing (extrapolate rather than blend:
   blending two cells adds up to 0.5 s of lag); a robot that turns snaps by up to 8 px. Needs
   about 4x (3x with P2, estimated; measured, 3x with P2 is still not enough). Medium-high effort.

### Sinistar

- Loop: bank 84, `84:6170–7E63`; gate `84:7E35` (timer handle `$0342`, slot `$0150`, update bit
  `$D0` bit 0); the renderer `84:6DF1` ends with the flip.
- Native rate: 19.5 updates/s at 1x, 16.7 with DMA timing (the game then runs at about 83%
  speed), 20.1 from 2x up. Most motion happens on every second update (phase counter `$035D`), so
  visible motion is about 10 Hz. The earlier measurement of "38 flips/s" was taken when the
  emulator's timers ran too fast.
- Cost: render about 180k cycles per update, logic about 17k; the Timer 1 interrupt (PCM samples
  and the system tick) takes 37% of all cycles.
- Tested: a vblank gate (`84:7E37` → stub at `84:7FB0`) at 3x gives 59.5 updates/s, but the game
  runs 3.2x too fast, and the speech timer `$036B` fires every 3.3 s instead of every 10 s.

Route:
1. **Quick win:** with DMA timing on, a 2x overclock alone restores full stock speed. There is no
   risk, because the gate holds the rate.
2. **High-refresh interpolation** at 4x (medium difficulty). Hook the wait loop at `84:6190`; for
   an extra frame, call the page clear `84:65C6` and the renderer `84:6DF1`, then undo writes to
   `0300–03FF` and `$D0–$DB`. In extra renders, skip collisions (`84:6F40`, `84:6E57`), sample
   starts (`80:4738`) and scoring (`7F9E`). Interpolate stars `0345`, planetoids `027A`, objects
   `0220`, shots `DF–EA` and the `0310` list. Because motion is half-rate, interpolate across
   two updates or extrapolate the scroll from `$DB`/`$D7`; plain update-to-update interpolation
   would stutter.
3. True 60 Hz logic is not viable: the steps (4–7 px, `$DB`+1, 10 px) don't divide by 3, and the
   game's timers are scattered across the code.

## Quick wins

These need no new patch code, only compat-table and settings changes:

| Change | Effect |
|---|---|
| Correct the compat entry: pacing is timer-gated (not CPU-bound), there are **five** games (the note says four), and overclocking does not make Joust or Sinistar "play faster" | Accurate frontend warnings |
| Recommend a 2x overclock for Defender, Defender II and Sinistar | Removes their DMA-timing slowdown without changing game speed. In Defender the four ungated effect sequences then play faster, so ship this with the effect-sequence gate. |
| **Do not** recommend an overclock for Robotron until P1 is in | Overclocking freezes the robots |

## Recommended order

| # | Work | Games | Kind | Effort |
|---|---|---|---|---|
| 1 | Compat entry fixes, 2x recommendation | all | data | hours |
| 2 | Defender effect-sequence gate | Defender, Defender II | ROM patch | ~1 day |
| 3 | Robotron P1 (player on a real-time clock) + P2 (HUD skip): done as `robotron-timed-walk` and `robotron-hud-skip` | Robotron | ROM patch, enhancement | ~1–2 days |
| 4 | Generic **kernel-timer high-refresh** framework: phase from `$B4` and the timer slot, extra render on waiting passes, RAM undo, a per-game list of what to interpolate and which calls to skip. Generalised from `batman-and-robin/high-refresh` | shared | enhancement | several days |
| 5 | Plug in Defender/Defender II (two games for one mapping) | Defender, Defender II | enhancement | ~2–3 days |
| 6 | Plug in Joust, then try the "arcade tempo" 1-unit timer | Joust | enhancement + patch | ~2–3 days |
| 7 | Plug in Sinistar (half-rate motion) | Sinistar | enhancement | ~2–3 days |
| 8 | Robotron P4 (cell-offset extrapolation; done as `robotron-high-refresh`) | Robotron | enhancement | ~3+ days |
| 9 | Optional arcade-tempo tuning per game (speed tables), checked against arcade speeds and with play-testing | all | patches | open-ended |

Each step needs a scenario that checks two things. With the enhancement off, state and frames
must be identical to stock. With it on, the native logic state at matching times must be
unchanged, there must be genuine intermediate positions during motion, and there must be 60
distinct presented frames per second under load. Profile before and after each change, as
`testing.md` 4.2 describes.

## Limits of the 60 fps result

- **Smoothness, not responsiveness.** Interpolation draws new frames, but input is still read at
  the native 11–20 Hz, and interpolating between two updates adds up to one update of latency
  (50–90 ms). Extrapolation avoids the lag but overshoots at turns and stops.
- **Feel.** The game rules stay the port's, not the arcade's: Robotron's 8 px grid and
  Sinistar's 10 Hz motion remain underneath the smoothing.
- **Unverified:** the speeds of the port on real hardware (there are no reference videos for
  these games yet); whether the 4x budget holds on the heaviest waves of each game; Defender's
  exact arcade top speed (by my arithmetic it is 192 units per frame, below the hard cap of 256);
  Joust's arcade velocity units; Sinistar's arcade top speed.

## Identity

| Property | Value |
|---|---|
| File | `Williams Arcade Classics (1997) (71-722).tgc` |
| Size | 1,048,576 bytes (mirrored into 2 MiB of cartridge space) |
| Header title / ID | `ARCADE CL` / `1A15`, entry `80:4020` |
| CRC32 | `F894065D` |
| SHA-256 | `53C07D5D086D0A4A435907271880FAE5C718A8BDF8A7B95552C89FBCF49B53F2` |

File offset for a cart bank: `((bank << 13) + (pc - window_start)) % 0x100000`.

## Reproduce

From `emulator/`:

```
./target/release/gc-cli.exe profile --fixture williams-joust-play --frames 600 --top 15
./target/release/gc-cli.exe run --fixture williams-defender-play --frames 300 --sheet d.png --every 10
./target/release/gc-cli.exe run --fixture williams-sinistar-play --frames 300 --overclock 2 --dma-timing
```

Each per-game note has its own reproduction commands and the test patch definitions it used.

## Cheats

Each game keeps its lives at its own address, all `03` at the start: `00C6` in
Joust and Robotron, `00DB` in Defender and Defender II, and `00D5` in Sinistar.
A cheat applies to every game on the cartridge, so there is one built-in cheat
per address (`williams-arcade-classics/joust-robotron-lives`, `/defender-lives`,
`/sinistar-lives`); turn on only the one for the game being played. Scenarios:
`williams-{joust,defender,sinistar}-infinite-lives.toml`. See
[cheats.md](cheats.md).
