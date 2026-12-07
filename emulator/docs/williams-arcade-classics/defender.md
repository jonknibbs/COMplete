# Williams Arcade Classics: Defender (original), timing and a path to 60 fps

Game-analyst findings, 2026-12-07. These are observations from this emulator (instant DMA unless
stated), not from hardware. Addresses are hex, `bank:addr`. Scratch data is in
`target/agents/game-analyst/def/` (profiles, ram-trace CSVs, folded stacks, routine_profile output,
linear disassembly of banks 80/81/83). Items marked **(unverified)** are inferences that were not
checked with a trace.

## Summary

- Defender is **timer-gated at 20.1 updates/s**, not vblank-gated and not free-running. The main loop
  polls the BIOS software timer (service `50`, `timer_expired`) and restarts a 1-unit timer each time it
  expires. One unit = 10 system ticks; the system tick measured 201.3/s, so the gate is a 20.1 Hz beat.
- One logic update = one render = one page flip. Usual cadence: 3 vblanks per update.
- Movement is **fixed per update** (no elapsed-time scaling). Overclock does **not** change game speed
  in normal play (1x/2x/4x/8x: 66-69 flips per 200 vblanks, same end camera).
- At 1x the render (~131k cycles incl. IRQs, ~149k with `--dma-timing`) is 1.4-1.6 vblanks, so the
  game is only partly CPU-bound: 5-13% of updates are late with instant DMA, 14-31% with DMA timing
  (game slows below 20 Hz, e.g. 15.3 flips/s idle with DMA timing).
- **Four effect sequences are ungated** (render as fast as the CPU allows): ship explosion, hyperspace,
  a `$D1` bit 1 sequence, and the wave-end sequence (255 passes). Overclock shortens them (ship
  explosion: about 34 vblanks at 1x, about 5 at 4x). Any overclock-based patch must gate these.
- **Collision detection is done inside the renderer** (ship vs enemy/shot/humanoid, laser vs enemy),
  and the renderer consumes RNG and advances explosion states. Extra renders must suppress collisions
  and roll back RAM.
- Bank 81 code (main loop and renderer) is **shared with Defender II** (`$BE=3`, entry `81:7D82`, which
  jumps into the same loop `81:60FA`). Defender is `$BE=1`, entry `81:6000`.
- Recommendation: Batman-style high refresh (native 20 Hz logic + interpolated extra renders at each
  vblank, overclock about 4x) plus gating the ungated effect sequences. A Frogger-style 60 Hz logic
  gate would run the game 3x fast and needs dozens of per-update constants rescaled to fractions;
  not recommended.

## Loop and dispatch

`80:42B8` maps the per-game bank from the table at `80:42D9` (`81 82 81 84 85`, indexed by `$BE-1`)
and jumps through `80:42DE` (`6000 6000 7D82 6000 6000`). Defender: `$BE=1` -> `81:6000` (r2=1 ->
`81:6025`). In play (`$D0` bit 2 set) it reaches the gameplay loop:

```text
81:60FA call $620A        ; input/event poll (83:93BC, sys2F get_event, sys7A/7B); carry -> exit loop
        ...               ; 6100-6134: special states (all branch to the render at 6124, see below)
81:6152 call $6224        ; GATE: bclr $D0,#0; if $034E==FF start timer; else call 80:4911 (svc 50)
                          ;       expired -> bset $D0,#0; jmp 6BBE (restart 1-unit timer, svc 31/32)
81:6155 bbc $D0,#0,$60FA  ; not expired -> spin (poll input again)
81:6158 ...               ; once-per-update: score/bonus bookkeeping (78A1, 7FB6)
81:6187 $0366 += $20      ; per-update animation counter
81:6192 call $61B3        ; input -> $C0-$C3
81:6195 call 80:$506E     ; enemy spawning / list maintenance (writes 0220-025B, 02E9-..)
81:6198 call $623B        ; humanoid census (14 records at 02E9, step 5)
81:619B call 80:$4D86     ; SHIP + shots: $D3 velocity, camera $D4, $FB/$FC, shots 02BC-02E5
81:619E call $626D        ; enemy round-robin: 1/5 of the enemy list per update ($0353 = 0..4)
81:61A1 call $69E8        ; humanoids (02E9+)
81:61A4 call $6B63        ; RENDER + page flip (80:4950 = svc 57) + collisions
81:61A7 call $6CFB / 61AA call $6D2A (writes 02BC-02C0)
81:61AD jmp  $6DC4        ; wave-clear test (sets $D0 bit 4), then jmp $60FA
```

Timer facts (ram-trace of `$0112` over 100 flips): 1005 ticks in 27.6M cycles = 201.3 ticks/s;
`$B4` is the 10-tick divider (values 4-9 at flips), so the 1-unit timer expires at each 10-tick
boundary. Restarting after detection keeps the beat phase-locked unless an update overruns a whole
50 ms period, in which case a beat is lost and the game slows.

Profile, idle, 300 vblanks from the fixture (instant DMA): `page flips: 100 (19.9/s); vblanks per
update 1:2 2:9 3:75 4+:13`. Per-update cost (folded stacks, cycles include interrupts):

| Routine | Per update | Role |
|---|---:|---|
| `81:6B63` render | 124.7k (149.4k DMA timing) | all drawing, collisions, flip |
| `81:620A` + `81:6224` | 105.9k + 19.1k | **idle wait** (input poll + timer poll) |
| `81:626D` | 11.2k | enemy round-robin |
| `81:61B3`, `81:69E8`, `81:6D2A`, `80:4D86` | 4.5k, 2.7k, 1.5k, 3.5k | input, humanoids, shots, ship |

So about 45% of the CPU is spent waiting at 1x/instant; the real budget is about 150k cycles of work
per 276k-cycle beat. Timer 1 interrupts are 6.4 kHz (107/vblank, sound streaming) and take
16.6% of all cycles.

### Renderer `81:6B63` (routine_profile, Right held, 300 vblanks, instant DMA)

| Call at | Target | cycles/call | blits/call | Notes |
|---|---|---:|---:|---|
| 6B63 | 7178 | 3.5k | 2 | terrain/mountains from camera `$D4/$D5` (tables 8F24/8F2A) (unverified role) |
| 6B66 | 7205 | 4.0k | 2 | |
| 6B6C | 75B4 | 2.2k | 1 | |
| 6B72 | 76BB | 3.2k | 2 | |
| 6B75 | **72C8** | **38.7k** | 13 | enemies (0220+4n to `$0350`); **calls 6839 = collisions** (ship 16x8 at `$FB,$FC` via 6991, laser hit 6870/68E2), RNG `$CA-$CC`, explosion states (7483/74D1 for state 1/2) |
| 6B78 | 7745 | 3.9k | 1 | shots 02BC-02E8 (3-byte X,Y,active, screen space); **calls 6977 = ship/shot collision** -> 7F52 sound, `$D0` bit 3, `$FA` bit 2 |
| 6B7B | 777F | - | 0 | pickup at 0361 vs ship -> sets `$D1` bit 1 (77C8) |
| 6B7E | **77CB** | **33.7k** | 12 | humanoids 02E9-032E (5-byte records), calls 7844 (collision, unverified) |
| 6B84 | 7922 | 12.3k | 5.6 | (unverified: scanner/stars) |
| 6B87 | 6F40 | 15.6k | 8 | HUD/scanner frame (unverified) |
| 6B8A | 70FB | 14.2k | 6 | score digits (writes 0209-021C) |
| 6B8D | 80:4950 | | | **page flip**, svc 57 -> kernel 05:5B60 |
| 6B90 | 713F | - | 0 | `$0360` flash counter (state) |
| 6B96 | 80:5322 | 1.6k | 1 | drawn after the flip (unverified purpose) |

Main-level RAM the render writes besides BIOS gfx scratch (0080-009F, 012A): `CA` (RNG), `D0`
(bit 3 death), `D6-D7` (scratch), `FA`, `A6/A8/AC-AD/B0/BC/0102-0103` (sound start through 7F52),
`0206/0217-021C`, and object records `022C-022D/0230-0231/0248-0249` (explosion states).

## Movement per update (native 20.1 Hz)

All values from ram-trace at flips (`def/right20.csv`, `def/move.csv`).

| Quantity | RAM | Per update | Per second |
|---|---|---|---|
| Camera (world X, 16-bit BE word, world wraps at `0x600`: 80:4F3E `inc $D4; cmp #6`) | `$D4:$D5` | 0..8 px from velocity | max about 161 px/s |
| Ship horizontal velocity | `$D3` | +1 thrusting (cap `0x21` after 33 updates, 1.6 s); -2 coasting | |
| Ship screen X | `$FB` | +1 while thrusting (21 -> 48); +5/+6 during the reverse sweep (21 -> A0 in about 23 updates; camera moves -6/update meanwhile) | 20-120 px/s |
| Ship screen Y | `$FC` | 2 px up/down | 40 px/s |
| Enemy shots (screen space) | 02BC+3n (X, Y, active) | 2 px X and 2 px Y | 40 px/s per axis |
| Enemies (world X 12-bit in byte1 low nibble + byte2, Y byte3) | 0220+4n | 5-7 px per step, but each enemy steps only every 5th update (round-robin `$0353`) | about 23-28 px/s, in 4 Hz jumps |
| Humanoids | 02E9+5n | -1 X every few updates | slow |
| Animation counters | `$0358` (+0x14), `$0366` (+0x20), `$0353`/`$0364` (mod 5) | per update | |

Camera-to-speed table: `$D3`=1..9 -> +1, 0x0A..0x14 -> +2, about 0x15..0x1E -> +4, 0x21 -> +8 (from the
trace; exact table in 80:4D86 not read).

Laser (A): 02C4 grew +6/update with `$D2` bit 3 set (unverified that this is the laser).

**Load vs rate.** With instant DMA the rate held 19.5-20.3 flips/s in four 300-vblank windows of play
(late updates 5-11%). With DMA timing it was 10.2-20.3 flips/s; the drops coincide with the ship
explosion and respawn rather than enemy count (wave 1 never had more than about six enemies on
screen). The enemy draw (72C8) and humanoid draw (77CB) are the costs that grow with object count.

## Overclock

| Run (300 vblanks unless noted) | Flips | Histogram |
|---|---:|---|
| 1x, idle, 600 vbl, DMA timing | 154 | `2:12 3:96 4+:45` |
| 2x, idle, 600 vbl, DMA timing | 202 | `1:1 2:11 3:184 4+:5` |
| 4x, idle, 600 vbl, DMA timing | 174 | `2:9 3:161 4+:3` |
| 1x/2x/4x/8x, scripted up/down/reverse, 200 vbl | 66/67/69/68 | same end camera `01C5` |

Overclocking alone keeps 20 Hz and removes the slowdown; it never reaches 60 updates/s because
the timer gate holds. (Flip totals differ between runs because deaths, which do not flip at 20 Hz,
land in different places.)

**What breaks: ungated loops.** These paths go `60FA -> 620A -> 6100 -> ... -> 6124 (render) -> 60FA`
and skip the gate at 6152:

| Trigger | Path | Steps | Effect |
|---|---|---|---|
| `$FA` bit 2 (ship hit, set by 6869/698E) | `611B` -> `6218` (`$0354 += 0x14`, carry after 13) -> 6124 | 13 renders, then 81:7BDF | ship explosion |
| `$FA` bit 4 (hyperspace, 80:4F47) | `612A` -> same counter | 13 renders | hyperspace |
| `$D1` bit 1 (777F/77C8) | `6134` -> `7F72` (`$0365 += 3` to 0x40) | 22 renders | (unverified: pickup/humanoid effect; `$0365` also modulates draw masks) |
| `$D0` bit 4 (wave clear, 6DE1) | `6115` -> `6E09` (`$0367` to 0xFF) -> 6E2C (light render + flip) | 255 passes | wave-end sequence (length at 1x not measured) |

Measured ship explosion (`$0354` 00 -> F0): 1x 34 vblanks, 1x DMA timing 53, 4x 5, 4x DMA timing 6.
The 1.5 s pause after it uses a real timer (`7C14: rr0=#$1E; call 7D5F`), so it is unaffected.

## Patch candidates (ranked)

### 1. Overclock + gate the effect sequences (low risk, small)

Gives a steady 20 Hz (no slowdown), no smoothness gain. The prerequisite for candidate 2.

- Overclock 2x (DMA timing) or more.
- Gate the four ungated sequences to the 20 Hz timer. Runtime-hook option: at `81:611E`, `81:612D`,
  `81:6137` and `81:6118` (the `jmp $6E09`), if the timer in `$034E` has not expired, resume at `81:60FA`
  (the loop keeps polling input). ROM option: a stub in bank 80's padding (`80:5F51-5FFF`, 175 bytes of
  FF; bank 80 stays mapped at 4000) that does `call 81:6224; bbc $D0,#0 -> back to 60FA`, called from
  those four sites. Bank 81 has only 14 free bytes (`81:7FF2`).
- Choice: the gate gives about 3 vblanks per step, close to stock 1x/instant (34 vblanks for the
  explosion); stock with DMA timing was slower (53). Which matches hardware is **unverified**.
- Risk: low. Shared with Defender II (same loop), which probably also benefits; check its fixture.

### 2. High refresh: native 20 Hz logic + interpolated extra renders (recommended, medium-high)

Same scheme as `batman-and-robin/high-refresh`:

- **Hook:** at `81:6155` (after the gate call), when `$D0` bit 0 is clear (no update due) and a vblank
  has passed since the last flip, run `81:6B63` as an extra render. Skip it when the next beat is less
  than about half a vblank away. `$B4` (10-tick divider) and the timer slot for handle `$034E`
  (table `0150`) give the phase, as Batman's `fraction()` does. The Timer 1 rate differs from
  Batman's (about 32 IRQs per system tick here, kernel divider `$AC`), so use `$B4`/`$0112` instead
  of counting IRQs.
- **Suppress logic in extra renders:** force an immediate return at `81:6839` (enemy-vs-ship/laser
  collisions, called at 735B) and `81:6977` (shot collision, from 776F). Also check `81:7844`
  (humanoid collision) and the `777F` pickup test (sets `$D1` bit 1). Skip `81:713F` (`$0360`
  counter).
- **Roll back** every RAM write of the extra render except the page state (`$0206`, BIOS `$94`,
  LCDC). That covers RNG `$CA-$CC`, explosion states in 0220+ records, and `$D6/$D7`. The extra
  render must make no sound I/O, which suppressing 6839/6977 guarantees (7F52 is reached only from
  collisions; unverified that nothing else in 6B63 touches SG registers).
- **Interpolate** (write before the render, restore after):
  - camera word `$D4` (mod `0x600`, so handle the wrap);
  - ship `$FB`/`$FC`;
  - shots: 3-byte records 02BC..02E8 (X, Y), only while active at both updates;
  - enemies 0220+4n to `($0350)`: X is 12 bits (byte1 low nibble + byte2; keep byte1's high nibble),
    Y is byte3. Each enemy steps only every 5th update, so between plain updates its position is
    constant. Either lerp each enemy across its own 5-update stride (smooth, but up to 250 ms visual
    lag vs collisions) or extrapolate from its last step (no lag, about 5 px error on turns). Choose
    by experiment; camera interpolation alone already removes most of the judder (scroll jumps up to
    8 px per update).
  - humanoids 02E9+5n: X as for enemies (verify the layout first).
  - Snap (no interpolation) across hyperspace (`$FA` bit 4, camera jumps), death, the
    ship-reverse sweep start, and when a record's type/state nibble changes.
- **Budget:** per 50 ms beat, one logic pass (about 20k) plus three renders (about 131k each at 1x
  instant, 149k with DMA timing, more during explosions) is about 0.42-0.47M cycles against 0.276M
  at 1x. Plan on a **4x** overclock (2x is the minimum; Batman uses 6x). With candidate 1's gating
  the overclock does not change game speed.
- **Risk:** medium-high. Collision code lives inside the draw routines. Draw order (enemies before
  the flip, 5322 after it) must be preserved. Defender II shares the loop, so key the patch on
  `$BE=1` or verify both games.

### 3. Frogger-style vblank gate at 60 logic updates/s (not recommended, high)

Replace the svc-50 poll at `81:6230` (`call $4911`) with a vblank-latch test (runtime hook or a stub in
`80:5F51`). That gives 60 updates/s, so everything runs **3x fast** unless rescaled. Per-update
constants that would need dividing by 3 (most are integer steps of 1-2, so they need new fractional
accumulators):

- `$D3` acceleration +1 / decay -2, and the `$D3` -> camera table in 80:4D86;
- `$FB` glide (+1, +5/+6), `$FC` 2 px;
- shots 2 px; laser growth;
- enemy steps (per-type handlers via tables at `81:6319`/`81:636C`) and the 5-way round-robin
  (`$0353`, `$0364`);
- animation counters `$0358`, `$0366`, `$0360`, `$0365`; effect counters `$0354`, `$0367`;
- spawn/wave timers in 80:506E (not mapped); humanoid fall/carry speeds (not mapped).

Several of these are spread over banks 80/81/83. The CPU cost (render 1.4 vblanks at 1x) would also
need 2-4x overclock. Only worth it if true 60 Hz simulation (arcade-style per-frame collision) is
required.

## Verification ideas for the implementer

- Scenario on `williams-defender-play`: hold Right 120 vblanks, then check that camera `$D4` advances
  the same as stock at matching update counts, that 60 distinct frames appear per second (frame-dump
  CRCs), and that score/lives match stock after a scripted fight.
- Profile before and after: the `81:6B63` call count should triple, and `81:626D`/`80:4D86` calls should
  stay the same per second.
- Check the ship explosion duration with candidate 1's gate at 1x and 4x (`$0354` trace as above).
- Check `williams-defender2-play` too: same loop.

## Native 60 fps feasibility (research, 2026-12-07)

Question: could Defender have rendered at 60 fps on a stock (1x) Game.com, and what would it
take? Method: `profile --fixture williams-defender-play --frames 600 --press 0:right`, with and
without `--dma-timing`, render cost split from folded stacks. Wave 1 only; DMA timing is our
estimate, not a hardware measurement.

**Verdict:** not as written: one render costs more than a whole vblank of CPU. With a rewritten
draw path, 60 fps is borderline; 30 fps is realistic at 1x.

### Budget per vblank (1x)

| | Cycles |
|---|---:|
| One vblank | about 92.6k |
| Timer 1 interrupt (PCM samples + system tick), 26-27% of all cycles | -24k |
| Left for the game | **about 68k** |
| Render without interrupt time (instant DMA / DMA timing) | 86k / 101k |
| One logic update | about 15k |
| Needed for 60 fps | **about 100-116k** |

The game's own work would have to shrink by about 35-40%.

### Render `81:6B63` per call (instant DMA)

| Part | Cycles |
|---|---:|
| Game code (object walks, culling, collisions) | 37k |
| BIOS `draw_image` (service `1D`), about 40 blits | 33k |
| Interrupts landing during the render | 33k |
| Other BIOS services (`0A`, `26`, `27`, text), mostly HUD/score | 16k |

With DMA timing the total is 141k (119k instant), the extra mostly DMA time inside `draw_image`.

### CPU wins (estimates, largest first)

1. **Bypass `draw_image`: about 20-25k per render.** Each call costs about 800 non-interrupt
   cycles with instant DMA: the cart wrapper (`80:47FA`), the bank-switch thunk (`20F1`), the
   generic service dispatcher (kernel `3D90`, table at `3DA4`), BIOS clipping and parameter setup
   (about 450 cycles of `draw_image` self time), and the DMA kick (kernel `34AE`: saves IE0/IE1/PS1,
   writes the DMA registers, halts until done). Only about 110 cycles program the DMA. A cart-side
   blitter writing precomputed DMA registers for on-screen sprites would plausibly cost 100-150.
2. **Redraw HUD/score only when changed: about 15-20k.** `81:6F40` (HUD/scanner frame) and
   `81:70FB` (score) cost 12-13k each per render and go through the BIOS text and fill services.
   With page flipping, a change must be drawn into both pages. Not checked: how much of each page
   the render clears every frame, which decides whether the HUD can persist.
3. **Leaner Timer 1 handler: about 5-9k per vblank (unverified).** The interrupt runs about
   160 times per vblank; two in three only `dec $AC` and return (the sample path runs when `$AC`
   reaches 0, then `mov $AC,#3`), yet each pays about 85 cycles of dispatch (`int:1076` -> `2045`
   -> `2133` save PS0/MMU2 -> `jmp @$0102`). `$0102` is a RAM vector, so a cart could install its
   own handler or run Timer 1 slower if the sample rate allows. Needs checking against sound
   output.
4. **Enemy/humanoid draw loops (`81:72C8`, `81:77CB`): a few k.** About 27k of game code per
   render, spread out with no single hot loop; one visible cost is `div rr4,#5` in `81:7414`
   (round-robin stride, about 13 per render).

Wins 1-3 together come to roughly 45-55k per frame, about the cut needed, on paper and at wave-1
load. Explosions (ungated, see Overclock) and crowded later waves would push it over budget, so a
real 60 fps cart would likely still drop frames under load.

### 30 fps at 1x

At 30 fps the game gets about 136k non-interrupt cycles per frame, which already covers render +
logic (100-116k) with some headroom; win 1 alone would make it comfortable. A 30 Hz render
interpolated between the 20 Hz logic updates (2 renders per update instead of high refresh's 3)
looks within reach of the original developers, so the 20 Hz beat was a conservative choice rather
than a hard limit. The slow Game.com LCD (ghosting) also reduces the visible benefit of 60 fps.

Scratch profiles and folded stacks: `target/agents/main/def*.{txt,folded}`.
