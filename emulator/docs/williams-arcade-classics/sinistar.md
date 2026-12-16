# Williams Arcade Classics: Sinistar timing and a path to 60 fps

Game-analyst notes, 2026-12-07. All observations come from this emulator (instant DMA unless stated),
starting from fixture `williams-sinistar-play` (frame 3190, gameplay). Addresses are hex. `84:6DF1`
means cart bank `84` mapped in the window that holds that CPU address. Profile names such as
`cart1:108DF1` are linear cart addresses: bank = addr >> 13, so `108DF1` = `84:6DF1`. Bank `84` sits
in the `6000` window, bank `83` in `8000` and bank `80` in `4000` during gameplay. Anything not
measured or disassembled here is marked **(unverified)**.

Scratch files are in `target/agents/game-analyst/sin/`: profiles, RAM traces `rt*.csv`, bank
disassembly `b80.txt`/`b83.txt`/`b84.txt`, the experimental IPS `vgate.ips`, and the sheets.

## Summary

- **Logic is paced by a 1-unit BIOS software timer (50 ms), the same way as Batman and Robin.**
  Each update starts a new timer through service `31` (`80:4873`) and waits for it to expire
  (service `50`, `80:4911`). The kernel system tick runs at about 200 Hz (measured 199.8 Hz from
  `$0112`) and the timers count down every 10 ticks, so the game is capped at **20 updates/s**.
  Measured: 19.5/s at 1x with instant DMA, 16.7/s at 1x with `--dma-timing` (the update then
  overruns 50 ms), and 20.1/s at any overclock from 2x up.
- **One page flip per update.** The renderer `84:6DF1` ends with service `57` (`80:4950`). The
  earlier 38 flips/s measured in the design doc was taken under the old timer clock, which ran
  about 2.2x too fast (as Batman's did). The "few framebuffer changes" finding is explained by the
  game's movement being **half-rate**: stars, scrolling and the AI objects move only on every
  second update, gated by the 2-bit phase counter `$035D`. Holding Right for 300 vblanks gave only
  **48 changed frames**, mostly 6 vblanks apart. **Visible motion is therefore about 10 Hz.**
- **Movement is a fixed step per update, in whole pixels, and is not scaled by time.** With an
  experimental vblank gate (an IPS in scratch) and 3x overclock the game ran 59.5 updates/s and
  **3.2x too fast**: stars crossed the same distance in 37 vblanks instead of 117.
- **CPU budget:** at 1x, the render takes about 180k cycles per update (222k with DMA timing), about
  2 vblanks. Logic takes about 17k. The kernel PCM/system-tick Timer 1 interrupt uses 37% of all
  cycles. At 3x, the render takes about 35k real-time cycles per update (46k with DMA timing), about
  0.5 vblank. **3x is the minimum overclock for 60 renders/s; with the gate, 2x gave only
  51.6/s with DMA timing. Use 4x for headroom.**
- **Recommended route:** a Batman-style `high-refresh` enhancement. Keep the stock 20 Hz timer
  gate, draw extra renders on the vblanks in between with interpolated positions, undo the
  renderer's RAM writes, and suppress the collision and sound side effects in extra renders. Run
  it at 4x overclock. True 60 Hz logic, like the arcade, would need every mover rewritten in fixed
  point. That is a large, high-risk job, not a patch. See the candidates below.

## Main loop (bank 84)

```text
6170: bclr $D0,#1
6172: call $6212        ; = call $93BC (83: input via get_event/scan_keys/read_buttons -> $C0-$C2)
                        ;   then 61DC: $DD = direction from table 9234; pause/menu checks (carry -> return)
6178: ... $D1 state checks (game over etc.)
618D: call $7E35        ; UPDATE GATE (below); sets $D0 bit 0 when the timer has expired
6190: bbc $D0,#0,$6170  ; not expired: keep polling input (busy wait, about 27% of the CPU at 1x)
6193: call $7D8F        ; every 200 updates ($036B, cmp #$C8): speech/sample via 4738 (unverified which)
6196: inc $036D         ; update counter (one per update, one per flip)
61A0: call $65C6        ; clear the back page (BIOS blit, 1 blit)
61A3: call $61D9        ; input again ($C0-$C2, $DD)
61A6: call $65E1        ; sample-busy check (service 4F) -> clears $D3 bit 0
61A9: $D2/$D1 branches  ; death (64ED/64FB), level/transition (650B, 6217)
61BB: call $65EC        ; ship steering/thrust: only when $035D >= C0 (every 4th update)
61BE: call $55AE (80)   ; scroll: stars $0345, planetoids $027A, list $0310, 5806, by $DB in dir $D7
61C1: call $6895        ; AI for list $0220 (only when $035D bit 6 set)
61C4: call $6CF2        ; $0365/$0367 wrap (Sinistar position? unverified)
61C7: call $5443 (80) ; call $54FF (80)
61CD: call $6DF1        ; RENDER (gated on $D0 bit 0) + page flip
61D0: jmp $7E63         ; -> jmp $6170 (or the $D2 bit 4 death-delay path, $F3 to 60 updates)
```

Update gate `84:7E35`:

```text
7E35: bclr $D0,#0
7E37: mov r1,$0342 ; cmp r1,#FF ; br z,7E48   ; no timer yet
7E40: call $4911            ; service 50 timer_expired(handle)
7E43: br c,7E46 ; ret       ; not expired
7E46: bset $D0,#0           ; UPDATE
7E48: movw rr0,#1 ; call $4873   ; service 31: start a 1-unit timer
7E4E: cmp r0,#FF ; br z,7E5C ; mov $0342,r0 ; mov r0,#2 ; call $4879 (service 32)
```

The timer slot is `$0150 + 3*$0342` (in the trace `$0342` = 0, slot `0150-0152`). The kernel
Timer 1 handler (`k:357F`) streams 4-bit ADPCM codes (decoded to 8-bit levels) to `SGDA` every 3 interrupts (`$AC`). Every 40 samples
(`$AD` = `28`) it runs the system tick `k:35FD`, which counts the software timers every 10 ticks
(`$B4`). The tick counter `$0112` rose by 286 in 7,915,149 cycles, which is 199.8 Hz, so one timer
unit is 50.0 ms.

Profile, 300 vblanks idle, 1x (`profile --fixture williams-sinistar-play`):

```text
# running 99.9%, halted 0.1%, in interrupts 37.3%
# page flips: 98 (19.5/s); vblanks per update 1:1 2:7 3:75 4+:14 (usual 3, 14 late)
 61.3% incl  cart1:108DF1 (84:6DF1 render)   98 calls
 27.1% incl  cart1:108212 (84:6212 poll)  2779 calls   <- wait loop
 26.6% incl  sys1D:draw_image              4916 calls
 37.3%       irq:1012 (kernel PCM + tick) 73904
```

Update rate against overclock (300 vblanks, Right, then Up, then fire; `profile` page-flip line):

| CPU | instant DMA | DMA timing |
|---|---|---|
| 1x | 97 (19.3/s), 15 late | 84 (16.7/s), 41 late |
| 2x | 101 (20.1/s) | 101 (20.1/s) |
| 4x | 101 (20.1/s) | 101 (20.1/s) |

At 2x and above, the 2- and 4-vblank intervals that remain come from the beat between the 20.0 Hz
timer and the 59.73 Hz vblank. They are not late updates. At 1x with DMA timing, a late update is
not caught up, so the game runs at about 83% speed. Real hardware is probably close to this.
There is no Sinistar reference video to check against **(unverified)**.

## What moves, and how fast (native, about 19.5-20 updates/s)

`$035D` increases by `40` in the renderer (`84:7112`, `add r0,#$40`), so it cycles 00, 40, 80, C0
once per update. The movers are gated on it:

| Thing | RAM | Step | Cadence | Speed at 20 updates/s |
|---|---|---|---|---|
| Ship heading / thrust | `$D7` dir 0-7 (FF none), `$DB` speed 0-5, `$DD` d-pad dir | `$DB` +1 to 5 (`66EE`); heading turns 1 step | when `$035D` >= C0 (every 4th update) | 0 to max in about 1 s |
| Scroll (whole world) | stars `0345-0358` (10 x [X,Y] screen bytes); planetoids, lists | `$DB` px moving left/up, `$DB`+1 px right/down (asymmetric `com` arithmetic, `80:55F4`-`5687`) | `$035D` bit 6 (every 2nd update) | max 50-60 px/s |
| Planetoids | `027A-02F1`: 20 x [type<<4/frame][anim count][X word][Y word] | 1 px per axis (own drift, `84:71C4`) + scroll | drift when `$035D` = 0 (every 4th update) | 5 px/s drift |
| Type-1 objects (workers or warriors, **unverified which**) | `0220-0275`: 10 x 6 bytes, same layout | `$CA&3`+4 = 4-7 px per axis (`84:68E7`) | `$035D` bit 6 (every 2nd) | 40-70 px/s (sample included some scroll) |
| List `0310-033D` (10 x 5 bytes, **unverified** what) | | `$DB` scroll (`80:5778`) | every 2nd | |
| Player shots (B button) | `DF-EA`: 4 x [flags/dir][X][Y] screen bytes | 10 px | every update | about 200 px/s |
| Animation | byte +1 of `027A` records | frame advances when the counter reaches 3 (`84:7148`) | every render | |
| Timers | `$036B` (200 updates: speech/sample), `$F6` (90), `$F3` (60, death delay) | | per update | 10 s, 4.5 s, 3 s |

World coordinates are 16-bit integers with no sub-pixel part. X wraps at 0-0550 and Y at 0-0320.
An object's screen position is (X-0244, Y-0140), visible when X-0244 < C7 and 2B < Y-0140 < 9F.
There is no camera variable: the ship stays at the screen centre and the scroll moves every
object by the ship's step. Evidence (Right held, `rt2.csv`): star `0345` went 7F, 7C, 79, 75, 71, 6C,
67, 61, 5B, 55, 4F, 49 ..., changing on every second update while `$036D` rose by 1 per flip and
`$DB` climbed 0, 2, 3, 4, 5 every 4 updates.

The renderer is **not pure**:

- `84:7112` advances `$035D` and the planetoid animation, and moves the planetoids (`71C4`).
- `84:6E80` (draws list `0220`) runs collision per object: `6F40 call $6F52` leads to `6F63`
  (shot vs object), which scores (`7F9E`) and starts a sample (`4738`, which calls services 33 and
  34 through `472F`). `6E57 call $7063` writes `$DB` (`7033`/`705A`) on ship bumps.
- `84:7F22` formats the HUD (`0217-021C`).

The `routine_profile` example hides writes to `0300-03FF`, which it treats as the stack page. This
game keeps data there (`0310`, `0345`, `035D`, `0365`, `036B`, `036D`), so take its write lists as
incomplete.

## Experiment: vblank gate (60 Hz logic) at overclock

Scratch IPS `sin/vgate.ips`, not a project patch:

| File offset | CPU | Original | Patched |
|---|---|---|---|
| `009E37` | `84:7E37` | `38 88 03 42` | `98 7F B0` (`jmp $7FB0`) + the old 4th byte |
| `009FB0` | `84:7FB0` (FF padding `7FA9-7FFF`, 87 bytes) | `FF` x 8 | `80 12 04 A0 12 A8 D0 F8`: `bbc IR0,#0,$7FB7 / bclr IR0,#0 / bset $D0,#0 / ret` |

The stub stops the game starting timers and sets the update flag once per latched vblank, as in
Frogger. Booted from power-on with the fixture's inputs (the fixture state will not load with the
patched CRC):

| CPU | instant | DMA timing |
|---|---|---|
| 1x | 27.9/s | 14.9/s (odd: usual 4 vblanks, not investigated) |
| 2x | 54.0/s | 51.6/s, 40 late |
| 3x | 59.5/s | 59.5/s |
| 4x | 59.5/s | 59.5/s |

The game then ran 3.2x fast (star `0345` from 7F to 1F in 37 vblanks against 117), and `$036B`
rose once per vblank, so the speech timer fires every 3.3 s instead of every 10 s. Nothing crashed in
120 vblanks. **A vblank gate alone is not usable.** It proves the CPU budget only.

## Patch candidates, ranked

### 1. `williams-sinistar/high-refresh` (recommended): Batman-style interpolation. Risk: medium.

The logic stays as stock (20 Hz timer gate, original speed and sound). Overclock to 4x (3x is the
measured minimum: a render costs about 46k real-time cycles with DMA timing, half a vblank).

- **Hook:** the wait loop. On a pass where `84:6190` sees `$D0` bit 0 clear and a vblank has gone
  by since the last flip, run an extra render. Set `$D0` bit 0, call `84:65C6` (page clear), then
  `84:6DF1`, then clear `$D0` bit 0 again. Record the render's writes and undo them on return,
  apart from the page state (`0094` and the BIOS flip). The undo must cover `0300-03FF` and the
  register-file variables (`$035D`, `D0-D3`, `DB`).
- **Side effects to suppress in extra renders:** collisions (`84:6F40 call $6F52`, and
  `84:6E57 call $7063`), sample starts (`80:4738`/`472F`, services 33/34), and `7F9E` scoring.
  Undoing RAM cannot undo an SGDA/timer start in the kernel, and interpolated positions could
  register hits the native game never makes. Skip those calls in extra renders only.
- **Interpolated lists, by slot:** stars `0345` (10 x byte pairs; snap on edge wrap); `027A`
  planetoids (20 x 6 bytes); `0220` objects (10 x 6); shots `DF-EA` (4 x 3); `0310` list (10 x 5,
  layout **unverified**). Snap when the type nibble changes, when a step exceeds about 16 px, or on
  a world wrap (0550/0320).
- **Half-rate cadence:** most movement happens on every second update (`$035D` bit 6), so lerping
  update-to-update would give 3 vblanks still, then 3 moving. Interpolate over the motion period
  instead (two updates, about 6 vblanks), or extrapolate the scroll. The next scroll step is known
  from `$DB`/`$D7` (steering only changes every 4th update). Lag-only interpolation costs about
  100 ms of display lag. Scroll extrapolation with lag-interpolation for the AI is better.
- **Slide timing:** as in Batman's "Timing slides from the update gate": the time left = slot
  `$0150+3*$0342` count and `$B4`, at a system tick of about 5 ms.
- Effort: it reuses `gc-enhance/src/batman.rs` machinery (undo log, flip tracking, slide timing,
  save-state section). Mapping the `0310` list and the HUD scanner (`797E`, a minimap, needs no
  smoothing) is still to do.

### 2. Even-cadence gate + interpolation. Risk: low, small add-on to 1.

Replace the timer test with "every 3rd vblank" (the same stub, counting vblanks in a free RAM byte)
so that every update is exactly 3 vblanks apart, at 19.91/s. That is 0.45% slower than stock,
against the stock 2/3/4 jitter. It makes interpolation exact, but changes game speed slightly. It
is optional.

### 3. True 60 Hz logic: vblank gate + rescaled movement. Risk: high, effort large.

What 60 Hz logic would need, measured against the stock 20 Hz:

- the gate stub above (trivial);
- the `$035D` phase slowed 3x (`84:7116` `add #$40` has no exact /3; it would need its own counter);
- scroll, AI, drift and shots rewritten in fixed point: max scroll 1 px per vblank, but speeds
  1-4 and AI steps of 4-7 px per 2 updates become fractional;
- shot step 10/3 (mover not located, **unverified**);
- every per-update timer x3 (`$036B` C8 at `7DA3`, `$F6` 5A at `6219`, `$F3` 3C at `7E6B`, the
  animation counter at `714E`, and others not yet found: spawns, Sinistar build, mining);
- sound triggers (`4738` callers) checked for repeat rates.

Integer steps do not divide, and many timers are scattered through code not yet mapped, so this is a
port rewrite, not a patch. An emulator-side substep hook on the central movers (`80:55D1`,
`80:56F6`, `80:5778`, `84:6895`, `84:71C4`), in the style of Sonic high-refresh, would be the
"least bad" form. Even then the AI, spawn and Sinistar timers would still need finding. It is not
recommended unless "arcade logic" is a hard requirement. Note also that this port is not a
transcription of the arcade code. It is a re-implementation with 8-direction steps and a 10 Hz
motion cadence, so 60 Hz logic would still not play like the arcade without re-tuned speeds. The
arcade 60 Hz figure is from the task brief **(unverified here)**.

### Not useful: overclock alone

From 2x up the rate stays at 20.1/s: the timer gate caps it. Overclock does fix the DMA-timing
slowdown (16.7/s, 83% speed, at 1x), so a 2x default is a cheap fidelity fix on its own if the
desktop uses DMA timing. Sound is unaffected because Timer 1 and PCM stay on real time.

## Open items

- Identify the `0220` type-1 objects (workers or warriors), the `0310` list, and the shot mover.
- Sinistar's own position and the build or attack logic (`$0365/$0367`, `6CF2`, `7B70`), and their
  speeds in later phases (only the opening was sampled; the rate under heavy load is not measured
  beyond 300 vblanks).
- Lives icon flicker (2 or 3 ships on alternate frames in sheets): intentional blink or an artefact,
  **unverified**.
- Why the gated build at 1x with DMA timing settles on 4 vblanks per update.
