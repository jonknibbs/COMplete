# CastleVania: Symphony of the Night (Prototype): frame pacing and high-refresh notes

Analysis of 2026-12-18 for a higher-frame-rate enhancement. These notes are a
reverse-engineered working model of the cartridge (CRC32 `EEC4E8E3`, 2 MiB)
in this emulator, not recovered source. Addresses are hex. Code addresses are
`bank:addr` in 8 KiB cartridge banks (bank `20` = cart offset `0x40000`); the
profiler prints the same code as `cart1:0<offset>` (for example `24:6324` =
`cart1:048324`). No patch is included: candidate 1 below was built only as a
prototype (see [What a prototype found](#what-a-prototype-found)).

## Summary

- **Paced by the system tick, 12 ticks per update.** The main loop at
  `20:4092` starts every pass with a busy-wait at `21:643A` that spins until
  the tick counter `$0112` has advanced 12 since the last exit (`$021D`).
  The tick is Timer 1 at about 203 Hz (3.4 per vblank), so the game updates at
  **16.9 per second**, alternating 3 and 4 vblanks per update (judder). It does
  not wait for vblank and never halts.
- **No catch-up.** The wait stores the current tick as the new start, so an
  overrun delays every later update. With DMA timing the forest costs about
  421,000 cycles per update (4.5 vblanks at 1x), so the game drops to 13.1
  updates/s; 1.5x restores 16.9. Voice samples (Timer 1 turned into an 8 kHz
  PCM streamer) take about 42% of the CPU while they play: the jump's first
  updates took 17 and 31 ticks at 1x, 15 at 2x.
- **Everything moves a fixed amount per update, from data.** Player motion is
  root motion from the animation records (4 px per update walking, -5 px
  rising and +9 px falling in a jump, one animation frame per update). Global
  animation cadence and countdown timers also tick once per update. Nothing is
  time-scaled and positions have no sub-pixel part.
- **Rendering is most of the cost.** The background list renderer `24:6324` is
  55% of all cycles at 1x (66% with DMA timing); its piece list writes only
  scratch, but its tail handles room-object pickups (see Rendering).
  Logic (actor scripts, player collision, room logic) is about a quarter.
- **Recommendation: keep logic at 16.9 Hz and add interpolated extra renders**
  in the wait loop, as `batman-and-robin/high-refresh` and the Williams
  patches do. The camera is a single word pair (`$C8`/`$CA`) read by the one
  blit routine every world sprite uses (`21:600D`), so most of the smoothing is
  one value. For 60 fps in the forest it needs about **4x** with instant DMA
  and about **5x** with DMA timing (4x gives about 50 fps there). The castle
  rooms are cheaper. A 30 fps version needs about 2.5x.
- **Shortening the wait is not a practical route.** Halving it (`0C` to `06`
  at cart `0x42457`) doubles the game's speed, and the per-update deltas are
  odd numbers inside animation data (5, 9), so they cannot be halved without
  rewriting every animation table.

## Identity and evidence

| | |
|---|---|
| Cart | `CastleVania - Symphony of the Night (Prototype).tgc` (not included; use your own dump), CRC32 `EEC4E8E3` |
| Fixtures | `castlevania-{title,menu,prologue,level1,entrance,corridor,lower-room}` |
| Main measurement fixture | `castlevania-level1` (forest before the gate, frame 7400) |
| Input in fixtures | `--press` frames count from the fixture's end state (use `10:right:280`, not `7410:...`) |

Controls seen: Right walks, C jumps, A attacks (it stops the walk). Holding
Right from `castlevania-level1` reaches the castle entrance at about vblank
230.

## Addressing

Bank `20` (cart `0x40000`) stays mapped at `4000`-`5FFF` in play and holds the
main loop, the trampolines, the Timer 1 handlers and the BIOS service stubs.
The `6000`-`7FFF` window (MMU3) is switched by trampolines that load an index
into `$D5` and call through a word table:

| Trampolines | MMU3 bank | Table | Example |
|---|---|---|---|
| `20:4138`-`41EA` | `21` | `20:41FE` | `20:4197` (index `28`) -> `21:600D`; `20:4174` -> `21:643A`; `20:418D` -> `21:646B` |
| `20:424A`-`4289` | `24` | `20:429D` | `20:424A` -> `24:6324`; `20:424F` -> `24:6FBA`; `20:4254` -> `24:60CA`; `20:425E` -> `24:7574` |
| `20:477B`, `20:47C5`, ... | `22`, `23` | | `20:477B` -> `22:60CA`; `20:47C5` -> `23:6000` |

MMU4 (`8000`-`9FFF`) is mostly bank `25` (image headers) and is switched for
data tables.

## Main loop and frame pacing

`20:4092` (reached by `jmp $4092` at `20:4135`; it is not a called routine, so
profiles show its callees as roots):

| Call | Target | Role | Share of cycles (level1, 1x) |
|---|---|---|---:|
| `20:4092` | `20:4174` -> `21:643A` | **Update wait** (12 ticks) | 10.5% (idle) |
| `20:4095` | `21:646B` | Per-update countdown timers | 0.3% |
| `20:4098` | `24:60CA` | Global update counter and cadence flags | 0.3% |
| `20:409E` | `20:5400` | Input (BIOS service `2F`, get event) | 2.6% |
| `20:40B0`.. | `21:631A` and others | Menus, state checks | small |
| `20:40D1` | `20:424A` -> `24:6324` | **Background list render** | 55.2% |
| `20:40D7` | `20:477B` -> `22:60CA` | **Actors**: logic and drawing (player via `23:6000`) | 22.9% |
| `20:40DA`-`40F8` | `20:47E6`.. `4816` | Other actor groups | about 1% |
| `20:40FB` | `20:424F` -> `24:6FBA` | Foreground list render, then HUD and room logic (`24:6E8F`) | 4.6% |
| `20:412A` | `20:549B` | **Page flip**: BIOS service `57`, skipped while `$CC` bit 7 is set | |

The wait (`21:643A`):

```text
643A: mov r1,$0112 ; mov r2,$021D        ; tick now, tick at last exit
6447: bbs r1,#1,$6454                     ; on ticks with bit 1 clear:
644A: inc $021C                           ;   count idle spins (random seed)
6454: sub r1,r2 ; cmp r1,#$0C ; br nc,$645D
645B: br $643A                            ; spin until 12 ticks have passed
645D: mov $021D,$0112                     ; restart from now (no catch-up)
6465: bbs $A8,#0,$646A ; bset $D4,#7      ; free the sound-effect slot
646A: ret
```

The 12 is the immediate at cart `0x42457`. (`21:6442`-`6444` compute
`r3 = $021D + 0C`, which is never used.)

`$0112` is the system tick. The cartridge installs its own Timer 1 handler
(`$0102` = `4D94`, a copy of the BIOS tick: key repeat, `$0112`, software
timers). While a voice sample plays the vector is `4D18`: a 4-bit ADPCM
streamer that runs the tick body every 40 samples (`$AD`), so the tick rate
stays at about 203 Hz.

Evidence (`ram-trace --fixture castlevania-level1 --vblank --addresses 0112,021C-021D`):

```text
frame,ram_112,ram_21C,ram_21D
7401,46,47,41
7402,4A,47,41
7403,4D,48,4D     <- wait exited: 021D = 0112
7404,50,48,4D
7405,54,48,4D
7406,57,48,4D
7407,5B,3C,59     <- next exit, 12 ticks later
```

Ticks between page flips walking right: `12 12 12 ...` at 1x; with DMA timing
`16 15 16 15 ...` (the work no longer fits), and `12` again at 1.5x and up.

Profile summary (`profile --fixture castlevania-level1 --frames 600`):

| Fixture | Flips/s 1x | 2x, 3x, 4x | Work per update 1x | With DMA timing |
|---|---:|---:|---:|---:|
| `castlevania-level1` | 16.9 | 17.0 | 292,000 cycles (3.2 vblanks) | 421,000 (4.5), 13.1 flips/s |
| `castlevania-entrance` | 16.9 | 17.0 | 168,000 | 253,000, 16.5 flips/s |
| `castlevania-corridor` | 16.9 | 17.0 | 144,000 | 232,000, 16.9 flips/s |
| `castlevania-lower-room` | 16.9 | 16.9 | 172,000 | 257,000, 16.9 flips/s |

One vblank is about 92,600 cycles at 1x. Work per update is total cycles
minus the wait loop's, divided by flips.

## Per-update deltas

All of these advance once per update (16.9 Hz) and would run faster in real
time if the wait were shortened.

| What | Where | Per update |
|---|---|---|
| Player X, Y (world, 16-bit) | `$0284`/`$0286` | Walk +4 px; jump -5 px rising (up to 13 updates while C is held), +9 px falling, last step trimmed to land |
| Player step of this update | `$020B` (dx), `$020C` (dy), signed bytes | Written at `24:7574` from the animation record |
| Player hitbox | `$020F`-`$0219` | Derived from position each update |
| Animation frame / jump counter | `$0289` | +1 (walk cycles 0-7) |
| Camera X, Y (world, 16-bit) | `$C8`/`$CA` | Follows the player: X = player X + step - `5A` (or `6E` facing left), clamped to the room (`24:74B5`-`7567`) |
| Global update counter | `$027E` | +1, wraps at 120 (`24:60CA`) |
| Cadence flags | `$D0` | Bit n set when `$027E` is divisible by `2,3,4,5,6,8,10,12` (table cart `0x48103`) |
| Countdown timers | `$021E`, `$021F`, `$0220`, `$028A`, `$0292`, `$029A`, `$02A2`, `$02AA`, `$02B2` | -1 each, expiry flags in `$CE` (`21:646B`) |
| Random seed | `$021C` | Idle spins in the wait, plus `23:7675`; depends on spare CPU time |

Trace walking right (`ram-trace --press 10:right:140`, one row per flip):

```text
frame,ram_112,ram_C8,ram_C9,ram_20B,ram_284,ram_285,ram_27E,ram_289
7423,93,01,25,04,01,8E,5D,01
7427,9F,01,25,04,01,92,5E,02
7430,AB,01,28,04,01,96,5F,03
7434,B7,01,2C,04,01,9A,60,04
```

Jump (`--press 30:c:60`): `$0287` goes `5F 5A 55 50 ... 19` (-5 per update),
then `22 2B 34 ... 4F 5F` (+9, last step +10).

### How actor motion works

`23:6000` is a generic animation-script engine, called once per actor per
update from the actor manager `22:60CA`. The state in `$DE` and a frame index
select a 6-byte frame record in a ROM table (bank in MMU4); the record's first
bytes are the frame's dx and dy, negated for facing (`23:6069`-`607B`). The
engine passes them in `rr2` to `24:7574` (via `20:425E` at `23:60E9`), which
moves the player, tests the room's piece list for collisions (the same
310-entry list the renderer draws) and sets the camera. The engine then draws
the actor through `21:600D`. Motion is therefore root motion from animation
data, one frame per update.

## Rendering

All world drawing goes through `21:600D` (reached by `20:4197`): it reads an
image header from bank `25`, subtracts the camera `$C8`/`$CA` from the
16-bit world position in `rr8`/`rr10`, clips to 200x160 and starts a DMA
blit. Drawing order in one update:

1. `24:6324`: the room's background piece list (8-byte records: flags, X, Y,
   image), picked by room `$0242`/`$0243` (`24:76FB`). About 310 records are
   tested and about 25 blitted per update in the forest. The list itself
   writes scratch only (`0089`-`009D`, `C0`, `C6`-`C7`, `D5`, `012A`-`012B`),
   but its tail (`24:6390`-`639C`) calls the room objects: `6A41` draws
   pickups and handles collecting them (health `$0275`/`$0276`, sounds through
   service `33`/`34` and the voice start at `20:4E56`), `66FB` animates them
   and `6728` draws more. So the routine is not pure.
2. `22:60CA`: actors, each drawn by `23:6000` after its move.
3. `24:6FBA`-`7019`: the room's foreground piece list (about 8 blits).
4. `24:6E8F`: HUD by BIOS `draw_image` (service `1D`), plus room-exit logic
   that writes `$0242`-`$0257` and the player position. Not draw-only.
5. Page flip by service `57` (`$94`, `$0206`, LCDC bit 6).

The background is drawn before the actors move, so it uses the **previous**
update's camera; actors and the foreground use the new one. While scrolling,
the background lags the sprites by one 4 px step in the stock game. For
interpolation this is useful: the background's next camera is already in
`$C8`/`$CA` when the wait starts.

`routine_profile` (level1 state, Right held, 300 vblanks, DMA timing on):

```text
300 vblanks, 27771978 cycles, 2738 blits, 64 page flips
24:6324 calls 61  65.3% (297271/call) blits 1543
22:60CA calls 62  18.9% ( 84627/call) blits  186
23:6000 calls 67  16.5% ( 68193/call) blits  186
24:7574 calls 62  12.9% ( 58004/call) blits    0
24:6FBA calls 62   4.2% ( 18905/call) blits  496
24:60CA calls 63   0.5% (  2152/call)
```

## Overclocking alone

Overclocking cannot raise the update rate (the wait is on the real-time tick),
and it does not change game speed. It does remove the slow-downs: DMA-timed
forest updates (13.1/s at 1x, 16.6 at 1.25x, 16.9 at 1.5x) and the voice-sample
hitches (31-tick update at 1x, 15 at 2x). No cycle-counted busy-wait was found
in play, so higher clocks are safe. The only side effect is the random seed
`$021C`, which counts idle spins and so differs from stock at any other speed.

## Patch candidates

Ranked by likely result for the effort.

### 1. High refresh with interpolated extra renders (recommended)

Runtime enhancement in `gc-enhance`, no ROM edits, built on
`high_refresh.rs` (`DrawOnlyCall`, `TickClock`, `GateTimer`-style phase).

- **Hook:** the wait loop `21:643A` (check MMU3 maps bank `21`). On a spin
  where a vblank has passed since the last flip and the update is not due
  within the cost of a render, run an extra render. Only in gameplay: the last
  pass took the `20:40D1` path (`$CC` bit 0 set, `$CD` bit 1 and `$DA` bit 0
  clear) and `$CC` bit 7 is clear.
- **Phase** comes straight from the game: `(($0112 - $021D) & FF + Timer 1
  fraction) / 12`. It is exact, which the Batman patch had to estimate.
- **Extra render:**
  1. Background: call `24:6324` (via `20:424A`) as a `DrawOnlyCall` with
     `$C8`/`$CA` set between the camera the last background used and the
     current one. This is interpolation, not prediction, because of the
     one-update lag above. Its writes are undone; its tail's pickup code also
     plays sounds, which extra frames must not (see the prototype section).
  2. Actors and foreground: replay the `21:600D` calls recorded during the
     last real update from `22:60CA` and `24:6FBA` (registers `rr4` image,
     `rr8`/`rr10` world X/Y, `r15` flags, `DMPL`, MMU4), in order, with the
     camera carried on by the phase. Offset the player by the phase times
     `$020B`/`$020C`; key other actors by caller and order, as
     `robotron-high-refresh` does, and carry on their last step. Do not run
     `22:60CA` or `23:6000` again: they hold all the actor logic.
  3. HUD: replay the recorded `draw_image` calls made under `24:6E8F`
     (screen-space, so no offset), not the routine itself (it has room logic).
  4. Flip with service `57` so `$94`/`$0206` stay in step, and keep the page
     state when undoing RAM.
- **Budget** (one render is about 300,000 cycles with DMA timing in the forest,
  about 180,000 without; an update about 421,000 / 292,000): 60 fps needs
  about 3.5 renders per 3.5 vblanks. Forest: about 4x without DMA timing, 5x
  with it (4x gives roughly 3 frames per update, about 50 fps). Castle rooms
  (renders of about 120,000 cycles) reach 60 at 3-4x. A 30 fps setting (one
  extra at phase 1/2) fits in 2.5x.
- **What breaks or needs care:** the random seed (`$021C`) changes, as it does
  with any overclock. The picture is shown one update late for the
  background and extrapolated for sprites, so stops, turns and the jump apex
  overshoot by under one step for a vblank (sprites only). Room changes
  (`$0242`/`$0243` change, `$CC` bit 4) and teleports must reset the slide.
  The stock background/sprite 4 px skew while scrolling remains on real
  frames unless the patch also redraws the real frame (see 2).
  Save states need a section for the recorded draw list and clock, as in
  `williams/state.rs`.
- **Risk:** medium. The renderer is nearly pure and there is one camera and one blit
  routine, which makes it simpler than Sonic. The new part is replaying a
  recorded blit list instead of calling a game routine.

### 2. Optional: fix the background lag on real frames

In the same enhancement, skip the game's own flip at `20:412A` (or let the
game render as usual and draw an extra straight after it, as the Sinistar
patch does) so that every shown frame uses one camera. Low risk once 1
exists; cost is one more render per update.

### 3. 1.5x-2x overclock in the compat database (exists)

Already recommended at 1.5x. 2x also removes most of the voice-sample hitch
(31 ticks to 15). No change to game speed. Very low risk.

### 4. Shorter wait with scaled deltas (not recommended)

Change the `0C` at cart `0x42457` to `06` (33.8 Hz) or `04` (50.8 Hz). The
game then runs 2x or 3x too fast: walk, jump, animation, cadence flags
(`$027E`/`$D0`), the countdown timers at `21:646B` and every enemy all scale
with it. Compensating means halving dx/dy in every 6-byte animation record and
doubling every frame's duration; the jump uses 5 and 9 px steps, which have no
whole-pixel half, and the camera clamp and collision run per update.
High risk, large data patch; only useful as an optional "turbo" mode with
`0A` (20.3 Hz, 20% faster), which keeps the 3-vblank cadence and removes the
3/4 judder at the cost of tempo.

## What a prototype found

A prototype of candidate 1 (2026-12-18, 6x CPU) ran from the wait at `21:643A`.
It is not in this repository, but these findings apply to any such patch:

- **The drawing blocks are not pure.** The HUD code (`24:6E8F`) toggles the
  gauge blink (`$CD` bit 0) and counts health up, and the background's tail
  animates pickups. Run again in extra frames, the HUD blinked at the frame
  rate. The prototype recorded which bytes each real run changed, and put the
  old values back before drawing that block again.
- **Silence the services.** The stubs at `20:5400`-`54C6` for input, timers,
  sound, high score, power-off and app messages have to return at once. A
  pickup's voice sample started in an extra frame left Timer 1 at 8 kHz after
  the undo, and the next update came 4 ticks late.
- **Take steps from the actor's position, not its drawn position.** `23:6000`
  adds the animation frame's offset at `23:61DD` and `23:61E4`. Alucard's walk
  cycle moves his drawn X by +8, -12, +10 while he walks 4 px, so carrying the
  drawn step on made him bob.
- **Average two updates.** A zombie walks 0 and 2 px on alternate updates;
  carrying the last step on ran it ahead and then back. Carry an actor on by its
  move against the camera, so the one the camera follows holds still.
- **Move the scenery by even pixels.** The camera moves 4 px at a time, so the
  dithered art always lands on the same pattern. 1 px steps made it shimmer;
  2 px steps did not.
- **Draw the overlays too:** `20:4AFA` (the room-name banner, while `$CD` bit 3
  is set), `20:4179` and `20:41CE`. Without them the room name blinked. Skip
  the room-exit call at `24:702F`, and do not run `20:427C`, which spawns
  enemies.

With right held, jumps and attacks over 400 vblanks, a new frame showed on 99%
of vblanks in the forest and 100% in three castle rooms with instant DMA, and
92% and 99-100% with DMA timing (29% without the prototype). Updates stayed
exactly 12 ticks apart. At 4x CPU the forest gave 82% and 72%, at 5x 88% and
80%. Boss rooms and the map were not tested.

## Reproduce

From `emulator/`:

```text
tools/agent-cli.sh profile --fixture castlevania-level1 --frames 600 --top 25 [--dma-timing] [--overclock N]
tools/agent-cli.sh ram-trace --fixture castlevania-level1 --frames 150 --press 10:right:140 \
  --addresses 0112,C8-CB,020B-020C,0284-0287,027E,D0,0289 -o walk.csv
tools/agent-cli.sh ram-trace --fixture castlevania-level1 --frames 120 --press 30:c:60 \
  --addresses 0112,020B-020C,0284-0287,0289 -o jump.csv
cargo run --release -q -p gc-enhance --example routine_profile -- ../Roms \
  "../Roms/CastleVania - Symphony of the Night (Prototype).tgc" target/fixtures/castlevania-level1-*.gcs \
  300 100 1 right 24:6324,22:60CA,23:6000,24:7574,24:6FBA,24:60CA
```

Not yet checked: enemy actor records (no enemies in the forest fixture; the
castle fixtures have few), boss rooms, and whether other states (menus, map)
use the same wait.
