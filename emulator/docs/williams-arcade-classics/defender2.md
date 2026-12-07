# Williams Arcade Classics: Defender II loop, timing and a route to 60 Hz

Analysis notes (game-analyst, scratch). Cart `Williams Arcade Classics (1997) (71-722).tgc`,
CRC32 `F894065D`, 1 MiB. Bank numbers are cart banks (`80` = file offset `0000`); bank `80`
runs in window `4000-5FFF`, bank `81` in `6000-7FFF`, bank `83` in `8000-9FFF`. File offset of
`81:XXXX` is `0x2000 + (XXXX - 0x6000)`. The profiler prints `cart1:10OOOO` = file offset `OOOO`.
Kernel addresses are `k:` offsets in the external BIOS image (`k:05645` runs at CPU `3645`).
Scratch files: `target/agents/game-analyst/d2/`.

## Summary

- **Defender and Defender II are one engine.** The `$BE` dispatcher `80:42B8` (bank table
  `80:42D9` = `81 82 81 84 85`, entry table `80:42DE`) sends `$BE=1` (Defender) to `81:6000`
  and `$BE=3` (Defender II) to `81:7D82`. Both are thin front-ends that `jmp $60FA`, the same
  main loop. Defender II sets `$D1` bit 0 (`81:7DA3 bset $D1,#0`); Defender II-only features
  (inviso `$DE`/`$036C`, the `032F-034A` table) test that bit, e.g. `80:4F7A`. Fixture
  check: `williams-defender-play` has `$BE=01, $D1=18`; `williams-defender2-play` has
  `$BE=03, $D1=19`. **Any patch at the addresses below changes both games.**
- **Logic is paced by a kernel software timer at 20.3 Hz, not by vblank and not by CPU.**
  Each pass of the main loop polls input, then `81:6224` asks BIOS service `50`
  (`timer_expired`) whether a 1-unit timer has run out; only then does it run one update
  (logic + full render + page flip) and re-arm the timer. One timer unit is 10 ticks of the
  kernel's Timer 1 tick (`$B4` divider reloaded with `#$0A` at `k:05645`), i.e. about 49 ms.
  Native idle: 34 updates per 100 vblanks, 33 of them exactly 3 vblanks apart, 0 late.
- **Overclock alone does not raise the update rate** (20.3-20.9 updates/s at 1x to 8x), because
  the timer gate is real-time. With instant DMA the native update fits easily (~1.7-1.8
  vblanks of CPU). With `--dma-timing` it costs ~2.1 vblanks and under fire/thrust drops to
  about 17 updates/s (9 of 28 updates late); 1.5x restores 20 Hz.
- **Movement is a fixed amount per update** (integer bytes, no sub-pixel fractions, no time
  scaling). At native: ship vertical 2 px/update (40.6 px/s), camera 1/2/4/8 px/update by
  thrust level (max ~162 px/s), enemies move in 5-7 px jumps **once every 5 updates**
  (round-robin, ~4 Hz per enemy).
- **A prototype vblank gate works**: patching `81:6224` to test the latched vblank request
  (Frogger style) gives one update per vblank at 3x (light scene, all 32 updates on time with
  and without DMA timing; 2x is not enough). But the whole game then runs ~2.94x fast: the
  first death came at ~55 vblanks instead of ~120.
- **Recommended route: Batman-style high refresh** (native 20 Hz logic kept, extra renders
  of the almost-pure renderer `81:6B63` on in-between vblanks with interpolated camera, ship
  and shots). It reuses the same kernel-timer gate and `$B4` phase that
  `batman-and-robin/high-refresh` already reads. True 60 Hz arcade-style logic needs every
  per-update constant cut to a third; feasible only partially (see candidates) and hard.

## Main loop (bank 81, shared by both games)

```text
60FA: call 620A        ; -> 83:93BC input/event poll (service 2F get_event, 7A/7B keys); carry = leave
60FD: br nc,6100 / ret
6100: ...              ; $D1/$D0 mode checks (6115: $D0.4 -> 6E09 wave end)
611B: bbc $FA,#2,612A  ; $FA.2 = death explosion: RENDER-ONLY path
611E:   call 6218      ;   $0354 += #$14
6121:   jmp c,7BDF     ;   after 13 renders -> death sequence (timer delays via 7D5F)
6124:   call 6B63      ;   render without logic
6127:   jmp 60FA
612A..6150             ; smart bomb / hyperspace bookkeeping (only when flags set)
6152: call 6224        ; UPDATE GATE (kernel timer)
6155: bbc $D0,#0,60FA  ; not expired: spin
6158..6183             ; per-update bookkeeping
6187: $0366 += #$20    ; animation phase
6192: call 61B3        ; key/pause events -> $C0-$C3 (joystick bits in $C3)
6195: call 80:506E
6198: call 623B
619B: call 80:4D86     ; PLAYER: ship Y/X, thrust, reverse sweep, lasers, camera scroll
619E: call 626D        ; ENEMIES: one of 5 groups per update ($0353 = 0..4)
61A1: call 69E8        ; humanoids etc. (02E9-032A, 5-byte records)
61A4: call 6B63        ; RENDER (all DMA) + page flip via 80:4950 (service 57)
61A7: call 6CFB
61AA: call 6D2A        ; enemy shots 02BC-02C9
61AD: jmp 6DC4         ; wave-end / extra-life checks, then jmp 60FA
```

The gate (`81:6224`, file `002224`):

```text
6224: bclr $D0,#0
6226: mov r1,$034E      ; timer id
622A: cmp r1,#$FF / jmp z,6BBE
6230: call 4911         ; service 50 timer_expired(r1)
6233: br c,6236 / ret
6236: bset $D0,#0
6238: jmp 6BBE          ; 6BBE: rr0=#$0001; service 31 (allocate, 1 unit) -> $034E;
                        ;       service 32 r0=3 (start)
```

Kernel timers live at `$0150 + 3*id` (`[running] [count word]`). `k:05641` decrements `$B4`;
every 10th tick (`k:05645 mov $B4,#$0A`) it decrements each running timer's count
(`k:05648-5666`). `$0112` counts the base ticks: +10 (9-11) per update in RAM traces. The
same kernel mechanism gates Batman and Robin (its doc's "`$B4` tick divider").

The death sequence (`81:7BDF`) waits with `81:7D5F` (allocate a timer of r1 units, poll service
50), so it is real-time. The 13-render explosion before it (the `$FA.2` path) is **CPU-paced**:
at 1x it takes ~23 vblanks (13 x 166k cycles), at 3x ~8 vblanks. This is the one busy-style
segment overclocking shortens.

## Profile evidence

`profile --fixture williams-defender2-play --frames 100` (idle, before the first death):

```text
# running 99.9%, halted 0.1%, in interrupts 2.7%
# page flips: 34 (20.3/s); vblanks per update 2:2 3:31 (usual 3, 0 late)
 incl%  self%  calls  routine
  48.4    0.1     34  cart1:102B63   (81:6B63 render)
  35.7    1.0   1566  cart1:10220A   (81:620A spin: input poll)
  22.0    2.1     34  cart1:1032C8   (81:72C8, inside render: terrain/objects, 1088 blits)
  19.9   11.1   2319  sys1D:draw_image
   6.4    1.0   1541  cart1:102224   (81:6224 gate)
```

About 35-40% of native time is the spin loop polling input and the timer. Over 300 vblanks
including a death, Timer 1 interrupts rose to 33% of cycles (PCM sound streaming during the
explosion), and `81:7D5F` (one call, the post-death delay) held 30%.

Overclock at native gating (100 vblanks, idle): 1x 34 flips, 1.5x 39, 2x 34, 3x 35, 4x 35,
6x 35, 8x 32 (the extra flips at 1.5x/8x come from the explosion path).

Per-update cost, `routine_profile`, right+A, 100 vblanks:

| Routine | Instant DMA | DMA timing | Writes (main level) |
|---|---:|---:|---|
| `81:6B63` render | 139-144k cycles | 169k | `0080-009F` DMA scratch, `D6-D7`, `E3`, `0169-0174`, `01A9`, `01AB`, `0206`, `0209-020E`, `0216-021C`, `025C-0261` |
| `81:626D` enemies | 10.1k | 10.1k | `CA-CD`, `D6-D9`, `0169-0175`, `01A8`, `01AA`, `0220-028F`, `02C2-02CA` |
| `80:4D86` player | 3.7k | 3.8k | `D0`, `D2-D3`, `D5`, `EE-FB`, `02BC-02E5` |
| `81:61B3`, `81:69E8`, `81:6D2A` | 2.2-3.4k, 2.0k, 1.1-3.0k | | |
| update total | ~160k (1.7 vblanks) | ~190k (2.1 vblanks) | |
| `81:620A` one spin pass | 2.1k | 3.8k | input only (`B6-C2`, `CA-CC`, `012F`, `0144-0145`) |

The renderer is almost pure: it writes no positions, only DMA scratch, the page byte, some
effect state (`0169-0174`, `01A9/01AB`, `025C-0261` - unverified what these are, likely
explosion/scanner bookkeeping) and `$E3`. Its 13-call render-only use during the explosion
shows the game itself already runs `6B63` without logic.

## RAM map (per-update deltas at native)

| Address | Meaning | Per update | Evidence |
|---|---|---|---|
| `$C3` | joystick bits: 0 up, 1 down, 2 left, 3 right, 4 fire, 6 smart bomb/inviso | | `80:4DA6`, `80:4EEB`, `80:4F38` |
| `$FC` | ship Y (screen) | ±2 (two `inc`/`dec`), clamp `1D-95` | `80:4DAD-4DC5`; trace `5A,58,56..` |
| `$FB` | ship X (screen) | +1 toward `48` while thrusting right; ±5 during reverse sweep, clamp `28`/`A0` | `80:4DEE`, `80:4E8E`, `80:4ECE`; trace `21,22..` and `28,2D,32..` |
| `$D3` | thrust level 0..`21` | +1 thrusting, -1 or -2 coasting | `80:4DE2`, `80:4E1F` |
| `$D4:$D5` | camera/world X, 16-bit, wraps at `0600` | +1/+2/+4/+8 for `$D3` <10/<20/<30/else; -5 during reverse | `80:504B`, `80:5022`; trace `58,59..61,63..79,7D..` |
| `$FA` | bit0 facing left, bit1 reverse sweep, bit2 death render, bit3/4 bomb/hyperspace | | `80:4E78`, `81:611B` |
| `$EE-$F9` | 4 lasers, `[state, x, y]` | (laser code at `80:7FA1`, not traced) | `80:4EF2` |
| `$021C-$02B7` | 40 enemy records, 4 bytes, byte0 low nibble state / high nibble type, then x, y (layout of bytes 1-3 partly unverified) | each group of 8 moves 5-7 px once per 5 updates | `81:6275` (`$0353` 0..4), handlers `629B/62B5/62BA/62BF/62C6` for groups at `021C/0238/0258/0278/0298`; trace |
| `$02BC-$02E6` | enemy shots, 3-byte | x -3, y ±2 | trace `2BF 9C,99,96..`, `2C3 63,65..` |
| `$02E9-$032A` | humanoids etc., 5-byte | slow (every ~8 updates) | `81:69E8` |
| `$032F-$034A` | Defender II-only table | x += value+2 | `80:4FBA` |
| `$DE`, `$036C` | inviso energy, -1 every 20 updates (Defender II) | | `80:4F82` |
| `$D9`, `$0167`, `$0173`, `$0366` | animation counters (5-phase, 10-count, -2, +`20`) | | trace |
| `$034E` / `$034F` | frame timer id / delay timer id | | `81:6BBE`, `81:7D5F` |
| `$0353` | enemy round-robin phase 0..4 | +1 | `81:6275` |

## Prototype: vblank gate (scratch patch-defs, not committed)

`target/agents/game-analyst/d2/gate.toml` replaces 10 bytes at file `002224`
(`A0 D0 38 88 03 4E 50 FF 01 96`) with

```text
6224: A0 D0     bclr $D0,#0
6226: 80 12 04  bbc IR0,#0,$622D   ; vblank request latched? (LCDC IRQ is never taken)
6229: A0 12     bclr IR0,#0
622B: A8 D0     bset $D0,#0
622D: F8        ret
```

A patched image has a different CRC, so the fixture cannot be loaded with it; boot with
`--tap 1200:30:40:60 --press 2350:a:20 --press 2700:a:20` (reproduces the fixture exactly,
framebuffer `4CCE66A9` 20 frames later) plus `--patch-defs gate.toml --patch scratch/d2-vblank-gate`.

| Gated, from game start (`d2g0.gcs`, 50 vblanks, firing, `--dma-timing`) | Updates | Late |
|---|---:|---:|
| 2x | 32 | 14 |
| 2.5x | 41 | 4 |
| 3x | 43 | 2 |
| 4x | 38 | 2 (one gap 4+ is the death) |

Idle, no DMA timing, 3x: 32 updates all 1 vblank apart. The gated game runs at ~59.7
updates/s, i.e. 2.94x native: the ship died at ~frame 55 instead of ~120, three lives gone
and GAME OVER in ~260 vblanks (`d2/gate3.png`). Busier waves were not measured (unverified
whether 4x always fits).

## Patch candidates (ranked)

1. **High refresh with interpolation (Batman style, recommended).** Keep the timer gate
   (game speed and difficulty unchanged, arcade-like rules unaffected). Run at 3-4x. On spin
   passes (`81:6155` not taken) where a vblank has passed since the last flip, run
   `81:6B63` as an extra render and undo its writes except the page state (`$0094`, `$0206`);
   the generic undo log of `batman.rs` fits. Interpolate between the last two updates:
   camera `$D4:$D5` (mod `0600`, beware hyperspace `80:4F3E` jumps of 256 and the reverse
   sweep), ship `$FB/$FC`, lasers `$EE-$F9`, enemy shots `$02BC-$02E6`. Use the kernel phase
   (`$B4` and the timer count at `$0150+3*$034E`) for the fraction, as Batman does. Snap on
   death (`$FA.2`), smart bomb, hyperspace and wave change (`$D0.4`). Enemies move only every
   5 updates; smoothing them needs a per-group 5-update window (adds up to ~250 ms visual lag
   vs. collisions) - optional second step. Risk: low-medium (mechanism already proven on the
   same kernel gate); cost ~2 vblanks of render per extra frame needs >= 3x (DMA timing).
   Also gate the `$FA.2` explosion path to the 20 Hz cadence so overclock does not shorten it.
2. **Overclock 1.5-2x alone.** Removes the slowdown under load with DMA timing (17 -> 20
   updates/s) and nothing else changes except a shorter death explosion. Risk: very low.
   Does not give 60 fps.
3. **60 Hz logic: vblank gate + rescaled constants (what the user asked for; hard).**
   Gate as in the prototype (bytes at `002224`) with 4x. Then every per-update quantity must
   run at a third, and positions are integer bytes:
   - Enemies: cheap and exact - make the round-robin cycle 15 instead of 5 (`81:627F
     cmp r1,#$05`, and return early for phases 5-14 before `81:628A`), so each group still
     moves once per 15 vblanks with unchanged deltas (still 4 Hz jumps, same speed). Also the
     5-phase sub-counter `$0364` at `81:629E`.
   - Player: `$D3` ramp thresholds x3 (`80:504B` compares `0A/14/1E`, caps `20` at `80:4DE2`
     and `80:4E02`, decay at `80:4DD3`), camera step table `1/2/4/8` needs fractional steps
     (no spare byte; new accumulator RAM and a hook), ship Y 2 px -> alternate 1/1/0, `$FB` 1
     px and 5 px reverse steps, `$0352` sweep length `3C`, lasers, enemy shots (`81:6D2A`,
     -3/±2), Defender II table `80:4FBA`, inviso `$036C` (20 -> 60), `$0366`, `$D9`, `$0167`,
     `$0173`, `69E8`, the explosion path, plus anything in the 5 enemy-type handlers that
     counts updates (not audited).
   - Kernel timers (death delay `7D5F`, `$034F`) are real-time and need no change.
   Risk: high; many sites in two banks, shared with original Defender, likely missed
   counters change difficulty. Best done as a runtime enhancement with per-variable
   fixed-point substeps (Sonic style) rather than ROM bytes. A hybrid (gate + only enemy
   cycle 15 + player/camera substeps in a hook at `80:4D86`, other counters run every 3rd
   vblank) would give smooth 60 Hz ship/scroll with original speeds and is the most
   realistic form of this route.
4. **Not useful:** changing the timer length (`81:6BBE rr0=#$0001` is already the minimum)
   or the kernel `$B4` reload (speeds up every kernel timer, including death delays and other
   games' pacing).

## Unverified / open

- Enemy record byte layout beyond the state/type nibble; meaning of renderer-written
  `0169-0174`, `01A9/01AB`, `025C-0261`.
- Gated cost in heavy waves (many enemies + explosions + Defender II extras).
- Arcade reference speeds (Stargate ship/scroll px per 60 Hz frame) to judge whether the
  Game.com per-update steps are exactly 3x the arcade's.
- Laser travel speed (`80:7FA1`) and the Defender II-specific `032F` table purpose.
