# Williams Arcade Classics: Joust timing and routes to 60 fps

These are working notes from the emulator, not recovered source. Addresses and
bytes are hex. Banks are cartridge MMU values. During Joust gameplay MMU2 = `80`
(window `4000`), MMU3 = `82` (`6000`) and MMU4 = `83` (`8000`). For this 1 MiB
cart, `file = ((bank << 13) % 0x100000) + (addr - window)`, so `82:6680` is at
file `004680`, `80:5FE0` at `001FE0` and `83:84D1` at `0064D1`.

Start state: fixture `williams-joust-play` (frame 2940, hash `598A9648`). A
cold boot with `--tap 1200:30:40:60 --tap 2350:25:50:20 --press 2700:a:20`
reproduces it to frame 2940 (same CRC), which is how the patched states below
were made. Fixtures cannot be combined with `--patch`, and a patched cart's
CRC does not match the fixture's state.

Scratch for everything quoted here is in `target/agents/game-analyst/joust/`
(profiles, CSVs, sheets, `exp-patches.toml`).

## Summary

- **Joust is timer-paced, not CPU-bound.** Each game update is gated by a
  2-unit BIOS software timer (service 31/50). That gives **about 11.5 updates
  per second** (5-6 vblanks per update), with exactly one page flip per update.
  Each update costs only about 0.9 vblank at 1x (about 1.1 with DMA timing). The
  rest of the time is a busy poll.
- **Overclock alone changes nothing.** At 4x there are still 115 flips in 600
  vblanks, the same as 1x. The emulator's compat note for this cart
  ("pacing: CPU-bound") and the warning "updates once per loop, so at Nx it
  plays faster" are **wrong for Joust**. They may still be true for Defender II
  or Sinistar.
- **Movement is fixed per update, in whole pixels.** Positions are single
  bytes stepped by velocity tables (enemies ±2..±4 px, player ±1..±3 px per
  update) with no sub-pixel part. Game speed therefore scales directly with
  the update rate. A 1-unit timer doubles it (verified), and a vblank gate makes
  it about 5.2x faster (verified: game over within seconds).
- **Recommended route: (b) Batman-style interpolated extra renders.** Every
  update redraws the whole screen into the back page, clears it and flips, so
  the render is a separable block of calls. Route (a), 60 logic updates/s at
  arcade speed, would need the movement rewritten to fixed point and every
  per-update timer scaled by about 5.2. That is a large ROM hack, not a
  constants patch.

## 1. Main loop

Gameplay is state `$C4 = 5` of the bank-82 state machine. The cart entry
`82:6000` with `r2=1` goes to `82:6024`. That calls the RNG `83:9201` (it mixes
`TM1D`) and jumps through `82:602F[$C4]` to `82:642E`. Every path ends
`jmp $6024`, so the loop never returns to the BIOS:

```text
642E: call $65FB      ; input poll every pass (83:93BC -> BIOS 2F/7A/7B), edges in $C1/$C3
6431: call $659D ; br c,$64A7   ; pause/2P checks
6436: call $666E      ; update gate (below); sets $D1 bit 0 on an update pass
6439: bbc $D1,#0,$64A4          ; not yet: jmp $6024 (busy loop, ~2,300 cycles/pass)
643C: call 6660 / 66B1 / 749C / 6AC5 / 80:5AE3 / 80:5C51 / 80:5DC5 / 708F / 72FE / 7308 / 64E1   ; LOGIC
645D: $DF state checks (death, wave end ...); if $C8 bit 7: 6278, 63C2 (2-player)
647A: call 6BB4 / 7E84 / 6A16 / 69C4 / 729E / 80:5A70 / 80:5A3E   ; RENDER to back page
648F: call 80:4950    ; BIOS service 57: page flip (kernel 05:5B60, LCDC bit 6)
6492: call 80:5322    ; clear the new back page (one full-screen kernel blit 160x200 from kernel 010000)
6495: call 71E0 / 723F / 7349   ; HUD: score digits, lives (kernel 8x8 font)
649E: call 80:43E0    ; score / high-score bookkeeping (0216-021C, FC63-FC75)
64A1: call 80:599A
64A4: jmp $6024
```

The update gate `82:666E`:

```text
666E: bclr $D1,#1 / bclr $D1,#0
6672: call $659D ; br c -> return
6679: mov r1,$D5 ; cmp r1,#FF ; br z,$6693       ; $D5 = timer handle
6680: call $4911      ; 80:4911 = BIOS service 50 "timer r1 expired?" -> carry
6683: br c,$6688 ; return
6688: bset $D1,#0     ; this pass is an update
668A: $D6 += 1 (0..10; at 10: bset $D1,#1, $D6=0) ; $DE += 1
6693: movw rr0,#$0002 ; call $4873   ; BIOS service 31: start a 2-unit timer
6699: mov $D5,r0
66AA: mov r0,#3 ; call $4879         ; BIOS service 32 (mode 3) on that handle
```

The software timer lives in slot `$D5` (0 in the samples) at `0150 + 3*$D5`
(state, 16-bit count). The cart's own Timer 1 handler `80:4C6F` / `80:4B01`
(RAM vector `0102` -> `80:4C6F`) decrements it once every 10 interrupts
(divider `$B4`, reloaded with `0A`). That is the same scheme as Batman's gate.

**Rate.** In the profile, 600 vblanks gave 115 flips (11.4/s), gaps of 5
vblanks 88 times and 6 vblanks 25 times. The Timer 1 handler ran 2,303 times,
which is 229/s and gives 22.9 timer units/s, or 11.5 updates/s. Flips equal
updates: the render `82:6BB4` and the flip wrapper `80:4950` each ran 115 times.

**Quirk (from the code, rate not measured separately).** The cart sets
`TM1D = $15` when it starts its wave/sample sound (`80:4D35`) and restores
`TM1D = $18` when that stops (`80:4C14`, `82:73AF`). So the tick, and with it
the game speed, is about 14% faster while that sound runs. The estimate is
about 11.6 vs 10.2 updates/s. `$A8` was `0B` (sound on) in almost every sample.

## 2. Movement per update (fixed, in whole pixels)

The object records are 7 bytes from `0220`. `[0]` is the state (`FF` = empty),
`[1]` X, `[2]` Y, `[3]` animation/flags, `[4]` low nibble the X-velocity index,
`[5]` low nibble the Y-velocity index (its high nibble counts down by `$10`
each update), and `[6]` flags. Ranges: `0220-0257` enemies,
`0258-0273` another class (movement skipped at `6ADB`, probably eggs;
unverified), `0274-02AB`, and players `02AC` (P1) and `02B3` (P2). The draw
loop `82:6BB4` walks `0220-02AB` with `r15=01` and `02AC-02B9` with `r15=11`,
calling `80:59CC` for each record.

The position writers were confirmed with a write trace (`trace --until-write ... --log-writes`):

| Object | Write | Code | Table |
|---|---|---|---|
| Enemy X | `82:6B5C` | `x += [83:84D1 + rec[4]&0F]`. Wraps at `C3`/`C7` (`6B52`) | `03 03 FD FD 00 FC 00 04 FE 02 04 ...` |
| Enemy Y | `82:6B80` | `y += [83:84CB + rec[5]&0F]`. `>=A0` becomes 0 | `00 01 02 FF FE 03` |
| Enemy/player Y fix-up | `82:6CF6` | platform landing correction | |
| Player X | `82:7474` | `x += [83:8A50 + 02B0]` | `FD FD FD FE FF 00 01 02 03 03 03` (index 5 = stop) |
| Player Y | `82:73FA` | `y += [83:8A5B + 02B1]` | `FE FE FE FF FF 00 01 01 02 02 02` |
| Player landing reset | `82:7401` | from `83:8A66` | `09 08 07 ... 00` |

There are no fractional bytes. The RAM trace while holding Right and tapping A
(`rt2.csv`) shows this:

```text
frame 2AD(x) 2AE(y) 2B0 2B1   enemy 221(x)
2964   1E     72    05  05       C0
2975   1F     72    07  05       BC      x speed index ramps 5->0A, +1 per update
2985   24     72    09  05       B8
2996   2A     71    0A  04       B4      +3 px/update at full speed, -2 px/update rising
3007   30     6F    0A  03       B0      enemy steady -2 px/update
```

The player's speed index `02B0` steps by 1 per update, so acceleration is per
update. Gravity steps `02B1` when the high nibble of `02B2` runs out (reload
`$30` at `7437`, decremented by `$10` per update at `7452`).

At 11.5 updates/s that gives these speeds:

| | px/update | px/s |
|---|---:|---:|
| Player, full horizontal speed | 3 | ~34 |
| Player rise (flapping) / max fall | 2 | ~23 |
| Bounder seen in sample | 2 | ~23 |
| Fastest enemy table entry | 4 | ~46 |

The playfield wraps at X `C3` (195 px). Arcade per-frame speeds were not
checked. There is no Joust hardware recording in `reference/`, so the
Game.com hardware rate is also unverified. The timer model was validated
against Batman's hardware video, which uses the same BIOS timer scheme.

Per-update counters that a faster logic rate would also speed up include
`$DE` (+1 per update), `$D6`/`$D1` bit 1 (every 10 updates), enemy `rec[5]`
high nibble, player `02B2` high nibble, `02B0` acceleration, plus spawn, egg,
wave and pterodactyl timers. Those were not traced. Treat this list as
incomplete.

## 3. CPU budget

`routine_profile` over 600 vblanks from the fixture, idle, cycles per call:

| Block | Routines (cycles/call, instant DMA → DMA timing) |
|---|---|
| Logic, ~35k | `6AC5` 19.9k (enemy movement/AI, writes `0221-023B`), `80:5AE3` 6.1k (enemy-enemy collision), `80:5C51` 3.4k, `749C` 3.1k→3.4k (player; also 0.7-0.9 blits/update, unexplained), `66B1` 1.8k, `80:5DC5` 0.6k, `708F` 0.6k |
| Render, ~32k → ~46k | `6BB4` 10.8k→11.6k (objects, 6.5 blits), `69C4` 11.0k→20.5k (9 blits), `729E` 5.0k→5.1k, `6A16` 3.7k→6.4k, `80:5A3E` 2.0k |
| Flip and after, ~12k → ~23k | `80:4950` 0.2k, `80:5322` 1.0k→1.3k (full clear), `7349` 7.7k→15.3k (HUD, 6 blits), `80:43E0` 3.2k→6.4k |
| Idle poll | `65FB` 2.1-2.3k per pass, 65% of all cycles |

A trace of six updates measured 63k-88k cycles from `643C` to `64A4`
(1 vblank = 92,573). So one update fits in 1 vblank at 1x with instant DMA,
and needs about 1.1 vblanks with DMA timing. Total "running" is 100%, but that
is the busy poll. Interrupts take 6%, mostly the Timer 1 sound streamer.

What overclock does to stock (no patch):

- 1x, 2x and 4x all give 115 flips in 600 vblanks: the game speed does not
  change.
- The game still diverges. `83:9201` mixes `TM1D` into the RNG on every loop
  pass, and the pass count depends on CPU speed. Framebuffers at 300 vblanks
  differ between 1x, 2x and 4x.
- The Timer 1 handler `80:4C6F` has cycle-counted DAC pulse delays
  (`80:4CED mov r1,#$0E` / `4CEF dbnz` and `80:4CFE mov r1,#$3E` / `4D00
  dbnz`), which shrink under overclock. In the first 2.5 s the audio RMS was
  17.7k at 1x, 2x and 4x alike (`a1/a2/a4.wav`), so the level shows no
  obvious change. The timbre is unverified.

## 4a. Vblank gate + overclock (Frogger style): tested, not sufficient alone

This experimental patch is in `joust/exp-patches.toml` (loaded with
`--patch-defs`, id `joust-exp/vblank-gate`):

| File | CPU | Original | Patched |
|---|---|---|---|
| `001FE0` | `80:5FE0` (bank 80 is `FF` padding from at least `5F80`) | `FF`×7 | `80 12 FD  A0 12  FC  F8` = wait IR0.0, clear it, `setc`, `ret` |
| `004680` | `82:6680` | `49 49 11` call `$4911` | `49 5F E0` call `$5FE0` |
| `004696` | `82:6696` | `49 48 73` (start timer) | `C0 00 FF` (r0=0, nop) |
| `0046AC` | `82:66AC` | `49 48 79` (timer mode) | `FF FF FF` |

The game does not enable the LCDC interrupt in gameplay. The stub saw the
latched IR0.0 as Frogger's does.

Updates per 160 vblanks from game start (patched state at frame 2700, A pressed):

| Setup | Updates/160 |
|---|---:|
| 1x, instant DMA | 143 |
| 1x, DMA timing | 99 |
| 2x, instant | 145 |
| 2x, DMA timing | 145 (gap 1 vblank in 143 of 144 intervals) |

So 2x reaches one update per vblank (1.5x is probably enough). However, the
enemy moved 16 px per 8 vblanks, and the player lost every life and reached
GAME OVER within about 3 seconds (`joust/gate.png`): the game runs about 5.2x
too fast. A 1-unit timer (`004693`: `78 00 02` -> `78 00 01`, id
`joust-exp/timer1`) gave 220 updates per 600 vblanks (21.9/s), confirming the
linear speed-up.

**To make 60 Hz logic play at the original speed**, every per-update delta
would need to be divided by about 5.2. That means:

1. Making X and Y 8.8 fixed point. The 7-byte records have no free byte, so
   the fractions would need a parallel table. Free RAM for one has not been
   found: `0300-03CF` was all zero in the samples but sits in the stack page
   (SP about `03F3`), so it is risky.
2. Rescaling the velocity tables `83:84CB`, `83:84D1`, `83:8A50` and
   `83:8A5B`, and the code that adds them (`82:6B4C`, `6B73`, `73F6`, `7470`),
   plus the wrap and landing code (`6B52`, `747D`, `6CF6`, `7401`).
3. Multiplying every per-update countdown by about 5: acceleration (`02B0`
   step), gravity (`02B2` reload `$30` at `82:7437`), enemy `rec[5]`, `$D6`,
   and spawn, egg, wave and pterodactyl timers (not yet located).
4. Re-checking collisions. They assume 2-4 px steps; at sub-pixel steps they
   would mostly behave the same, but this is unverified.

Risk: high. It is a ROM rewrite of movement in an un-annotated game, and
divergence would only show in long play.

Partial variant (also not recommended): a 1-unit timer (23 Hz) with halved
deltas. The ±3 px player and enemy entries cannot be halved in whole pixels.

## 4b. Interpolated extra renders (Batman `high-refresh` style): recommended

Why it fits:

- The whole frame is redrawn every update. The back page is cleared by
  `80:5322` right after the flip, so it holds no state, and objects and
  platforms are drawn fresh by `647A-648C`. There are no dirty rectangles to
  maintain.
- Logic and render are separate call lists in one routine (`82:643C-645A`
  vs `82:647A-649B`).
- Objects are one flat array (`0220-02B9`, stride 7, X/Y at +1/+2). The
  renderer reads positions from it.
- The native gate stays in place, so overclock does not change game speed.

Proposed design:

- **Hook.** At `82:64A4` (`jmp $6024`), when `$D1` bit 0 is clear (an idle
  poll pass), the last flip is at least a vblank old, and the gate fraction
  is below about 0.8, run the render block `82:647A`-`649B` as an extra
  render. That block is `6BB4, 7E84, 6A16, 69C4, 729E, 80:5A70, 80:5A3E,
  80:4950` (flip), `80:5322` (clear), `71E0, 723F, 7349`. Skip `80:43E0`,
  which is score bookkeeping, and `599A`.
- **Interpolation.** For each record with `rec[0] != FF`, draw X/Y at
  `prev + f*(cur - prev)`. Do not smooth across wrap (|dx| > 24), new or
  freed slots, or type changes. Take `f` from the gate:
  `remaining ticks = (count-1)*10 + $B4`, with the count word at
  `0151 + 3*$D5`, and `f = 1 - remaining/20`. The gate fraction is preferred
  over wall time because `TM1D` changes with sound.
- **Undo.** Undo every main-level write of the extra render except the page
  state. Candidates are BIOS `0094`, `0206` and `012A-012B` (written by
  `80:4950`) and LCDC. Batman kept `0094`. The render also writes `$D7`
  (by `80:5A3E`), `$F6`, `$F8-$FB`, `0216-021C` and `CD-CF`/`E2-E3` scratch,
  so the undo is required.
- **Budget.** An extra render costs about 45k cycles instant or about 62k
  with DMA timing. An update vblank costs about 35k logic plus about 62k
  render. 2x overclock (as in the gate test) should give one picture per
  vblank. Measure that before choosing 1.5x.

Risks and open questions:

- **Latency.** Logic stays at 11.5 Hz. Interpolating between the last two
  updates adds one update of lag (about 87 ms) on top of the native
  0-87 ms. For Joust's flap timing this is noticeable. Extrapolation is an
  option to evaluate. This route does **not** make the game play like the
  60 Hz arcade; it only looks smoother.
- `82:749C` (player logic) issues about 0.7-0.9 blits per update during
  *logic*, so something is drawn outside the render block (spawn or
  materialise effect? unverified). Extra renders may lack or duplicate it.
- The `$C8` bit 7 (2-player) path `6278`/`63C2` runs between logic and render
  and was not checked.
- The `0258-0273` and `0274-02AB` record classes and the 2-player record
  `02B3` were not observed live.
- The render's animation frame comes from `rec[3]`, which changes per update,
  so animation stays at 11.5 Hz. That is acceptable.
- The two kernel 16x16 / full-screen blits at the start of the sample
  (`blits.tsv` frame 5-26) are unexplained, possibly a HUD/lives redraw.

## Ranked patch candidates

| # | Candidate | Gives | Risk |
|---|---|---|---|
| 1 | 4b: gc-enhance runtime enhancement, hook `82:64A4`, render block `82:647A-649B`, interpolate `0220-02B9` +1/+2, gate fraction from slot `$D5` and `$B4`, 2x CPU | ~60 distinct frames/s at native game speed | Medium: Batman infrastructure exists, but the unexplained `749C` blits, latency and 2P path need checking |
| 2 | Fix the compat/overclock note for Joust ("CPU-bound", "plays faster when overclocked") | Correct UI warning | Low (Defender II and Sinistar still need their own check) |
| 3 | 4a vblank gate (`80:5FE0` stub, `82:6680/6696/66AC`), as tested | 60 logic updates/s | **Unplayable alone**: 5.2x speed |
| 4 | 4a plus a fixed-point movement and timer rewrite | 60 Hz logic at original speed, the arcade-like goal | High: large ROM hack, many unlocated timers |

## Reproduce

```sh
tools/agent-cli.sh profile --fixture williams-joust-play --frames 600 --top 30
tools/agent-cli.sh ram-trace --fixture williams-joust-play --frames 320 \
  --addresses 80-FF,200-23F,2AC-2C1 --press 20:right:300 --press 10:a:3:10:30 -o rt2.csv
tools/agent-cli.sh trace --fixture williams-joust-play --steps 3000000 \
  --until-write 02AD-02AE --log-writes --press 0:right:200 -o w2AD.txt
# patched: boot with --patch-defs joust/exp-patches.toml --patch joust-exp/vblank-gate
#   --tap 1200:30:40:60 --tap 2350:25:50:20 --frames 2700 --save-state pre-gate.gcs
```

## Native 60 fps feasibility (research, 2026-12-07)

Question: could Joust have run at 60 fps on a stock (1x) Game.com? Same method as
`defender.md`: `profile --fixture williams-joust-play --frames 600`, with and without
`--dma-timing`, while playing (Right 300 vblanks then Left 300, A for 6 of every 20 vblanks;
about six enemies on screen). Costs are split from folded stacks and averaged over 105 updates.
Wave 1 only; DMA timing is our estimate.

**Verdict:** much closer than Defender. A 60 fps *display* with the native 11.5 Hz logic
(interpolated renders, as the high-refresh patch does) fits at 1x with instant DMA and is
about 10k cycles short per logic frame with DMA timing, which small changes would cover.
True 60 Hz *logic* would also need the fixed-point movement rewrite from section 4a, but its
CPU cost is in the same range.

### Budget per vblank (1x)

Unlike Defender (Timer 1 interrupt 27% of all cycles), Joust's interrupts take only 2-6%, so
about **87-90k** cycles per vblank are left for the game.

| Part (per update) | Instant DMA | DMA timing |
|---|---:|---:|
| Logic (`643C` list; `6AC5` enemy AI 18.7k, `80:5AE3` 5.9k, `749C` 3.7k) | 33.2k | 32.7k |
| Render (`647A` list, 24 `draw_image` blits) | 30.5k | 43.3k |
| Flip + page clear (`80:4950`, `80:5322`) | 1.2k | 1.5k |
| HUD (`71E0`, `723F`, `7349`) | 7.9k | 15.8k |
| Score bookkeeping (`80:43E0`, `80:599A`) | 3.2k | 6.3k |

With DMA timing part of the DMA wait shows up as game code (render game code 11.8k -> 15.7k),
so read those columns as totals, not as a split.

- **Display at 60 fps, logic at 11.5 Hz:** each vblank needs flip + clear + render + HUD,
  39.6k (instant) / 60.6k (timed). The vblank that also runs logic + score needs 76k / 97k
  against about 88k. Interpolation and undo add a few k per extra render.
- **Logic at 60 Hz:** about 76k / 97k every vblank, the same peak but with no light frames.
  Enemy count drives `6AC5` and `80:5AE3`, so later waves would cost more.

### CPU wins (estimates, largest first)

1. **Keep the HUD between frames: 8-16k per frame.** `80:5322` clears the whole back page
   (one full-screen kernel blit) and the HUD is then redrawn every update, mostly through BIOS
   service `06` (about 5.2k per call, once per update, from `7349`) plus font and text-window
   setup. Clearing only the playfield and redrawing the HUD into each page when it changes
   would remove it from most frames.
2. **Bypass `draw_image`: about 12-15k.** 24 blits per render at about 750 cycles each (same
   BIOS overhead as in Defender: wrapper, bank thunk, dispatcher at kernel `3D90`, clipping,
   DMA kick at kernel `34AE`). A cart-side blitter would plausibly cost 100-150 per blit.
3. **Score bookkeeping only on score change: about 3-6k** on logic frames (`80:43E0`).
4. **Spread logic across vblanks** (display route only): run the enemy AI (`6AC5`, 18.7k,
   no single hot loop; the per-enemy step `6C4C` is 9.3k) for half the enemies per vblank so
   no vblank carries the whole 33k.

Wins 1-2 alone bring the timed logic frame from about 97k to about 70-77k, inside the budget,
and the light frames to about 35-40k. The existing `joust-high-refresh` patch uses 3x because
it runs the unchanged routines plus interpolation and undo, with headroom; the stock code
itself is not far off 1x.

### Compared with Defender

| | Defender | Joust |
|---|---:|---:|
| Interrupt share of CPU | 27% | 2-6% |
| Render path per frame, timed DMA (excl. interrupts) | about 101k | about 61k |
| Native logic rate | 20.1 Hz | 11.5 Hz |
| 60 fps display at 1x | needs about 40% cut | fits after wins 1-2 |

Scratch profiles and folded stacks: `target/agents/main/joust*.{txt,folded}`, sheet
`joustp.png`.
