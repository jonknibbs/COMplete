# Indy 500 ROM design, pacing, and higher-frame-rate notes

These notes describe the supplied Game.com *Indy 500* cartridge as observed in
this emulator, with a focus on how the race is paced and what a higher frame
rate would take. They are a reverse-engineered working model, not recovered
source code or a verified hardware specification (2026-12-18). Addresses, banks and bytes
are hexadecimal. No patch is implemented yet; [Patch candidates](#patch-candidates)
ranks the options.

## Summary

- **The survey's "paced" verdict is only half true.** The race *render*
  (draw, HUD, page flip) is gated by a 2-unit BIOS software timer, so the
  screen changes about 10 times a second at any CPU speed. But the **car
  physics run once per main-loop pass**, and the loop spins as fast as the CPU
  allows: distance, acceleration, steering input and the nearest opponent all
  advance per pass. Overclocking makes the car much faster, and DMA timing
  makes it slower:

  | CPU | Loop passes / 600 vblanks | Distance at 221 mph | Lap at 221 mph |
  |---|---:|---:|---:|
  | 1x, DMA timing | 3,143 | 41.9 units/vblank | 26.2 s |
  | 1x | 4,970 | 63.1 | 17.4 s |
  | 1.5x | 10,840 | 110.9 | 9.9 s |
  | 2x | 16,156 | 149.8 | 7.3 s |
  | 4x | 37,898 | 318.7 | 3.4 s |

  The race clock (8:00 countdown) is a real-time BIOS timer, so an overclocked
  race is also far easier. The compat entry (`gc-enhance/src/compat.rs`,
  "Races run 10 updates/s ... at 1x to 4x", `Pacing::Paced`, and the test
  `overclock_warnings_follow_pacing` that asserts no warning at 4x) is wrong
  and should warn about overclocking.
- The "every sixth vblank" is not a vblank count. The gate is BIOS timer
  slot 2 (`$0156`, handle in `$D6`), re-armed with **2 units** at
  `80:4E1F movw rr0,#$0002`. A unit is 10 kernel ticks; the tick runs at about
  203 Hz (`$0112`), so a unit is about 49 ms and the render period is 2 units
  plus the tail of the update after the re-arm: about 6 vblanks.
- One render costs **118k cycles (1.3 vblanks) on an empty grid, about 190k
  (2.1 vblanks) on average at speed, and about 310k (3.4 vblanks) with DMA
  timing** (where 29 of 88 renders were late). A pass without a render costs
  about 6.7k cycles including interrupts.
- **Recommended route:** first an emulator-side *pass governor* that runs the
  loop passes at a fixed real-time rate (so physics stop depending on CPU speed
  and render cost), then a faster render gate (vblank-based, every 2 vblanks
  for 30 fps), with the few per-render deltas compensated (crash countdown,
  lateral steering steps). Batman/Williams-style interpolation is not needed:
  the continuous state is already current at every render. See
  [Patch candidates](#patch-candidates).

## Identity and evidence

`Indy 500 (1997) (71-525).tgc` (not included; use your own dump).

| Property | Value |
|---|---|
| Size | 1,048,576 bytes (1 MiB) |
| Cartridge CRC32 | `845ED281` |
| Fixtures | `indy-500-{menu,race,rain,go,lap16}` |

**Addressing.** The 1 MiB image is mirrored into the 2 MiB cartridge space.
During the race `MMU2=80` (`4000-5FFF`, main code), `MMU3=81` (`6000-7FFF`,
race code; the sound interrupt maps `83` briefly) and `MMU4=82` (`8000-9FFF`,
tables such as `90D8`). The profiler prints these as `cart1:10xxxx`
(`cart1:10144E` = `80:544E`, `cart1:10344B` = `81:744B`). File offset =
`(bank & 7F) * 2000 + (addr & 1FFF)`; e.g. `80:4E20` is file offset `0E20`,
`81:745B` is `345B`. Kernel addresses use the profiler's `k:` form.

Measurements below are from the `indy-500-go` fixture (grid, GO about to
show) with A (throttle) held; "steering pulses" means
`--press 0:left:8:24:200`. The profiles are 600 or 1800 vblanks.

## Main loop

`80:40DB` is the main loop for every state. Each pass:

1. Reads input: `r0=7`, service 30 (`80:5F02`), service 2F (`80:5EFC`), then
   the debounced port read `80:4947` (three reads with `nop`/`dbnz` settle
   delays of 10 and 3 iterations, writes `$DC-$DF`, current/previous buttons).
2. Dispatches on the state `$D5` through the table at `80:412D`. The race is
   `$D5=5` -> `80:41F6`; `$D5=4` -> `80:4168` is the same shape (pace laps and
   other race phases).

Race pass (`80:41F6`):

| Address | What |
|---|---|
| `41F6-420B` | Menu/pause edge checks (`4A1A`, `4A32`, `4A22`, `4A10`) |
| `4221 call 81:7407` | Engine sound pitch from speed `$CE` and gear `$CB` (per pass) |
| `4224 call 80:4AD5` | **Render gate**: service 50 (`timer_expired`) on handle `$D6`. Carry clear -> skip to `4272` |
| `4246-426F` | **The update** (below), only when the gate is open |
| `4277 call 80:4D0E` | Race clock expired? (`$D7`, service 50) |
| `42C7 call 80:5AFD` -> `81:6BBC` | Nearest opponent record `$025C-$0260`, `$0270-$0279` (per pass) |
| `42CA call 80:4885` | Player input physics: gear (`4ED0`), throttle/acceleration (`81:786C`), speed cap (`4F12`), steering accumulators (`81:7938`, `81:795B`), tilt `$D9` (`48E6`), coasting decel (`81:78B8`) |
| `42CD call 81:744B` | Distance step (`81:751A`) and the lateral-step path (`81:745B`, below) |
| `42D8-42EC` | Pit/crash checks (`81:75F1`, `797E/7988/7992` on `$0224-$022F`) |
| `42EF jmp 40DB` | Next pass. No `halt`, no vblank wait |

The update (`80:4246-426F`), with average inclusive cost at 1x from the
1800-vblank profile with steering pulses (no DMA timing):

| Call | Routine | Cost | What |
|---|---|---:|---|
| `4246` | `80:5098` | ~34k | Backdrop and scenery (18 blits/update) |
| `4249` | `80:5B06` -> `81:60C9` | ~4k | Project opponents to sprite records `$0224-$0231`, `$0255-$025C` |
| `424C` | `80:544E` | 67k-150k | Road, cars and crash animation; also counts down the crash timer `$CD` (`5480`) |
| `4263` | `80:4E1C` | 0.1k | **Re-arms the gate: slot `$0156`, 2 units** |
| `4269` | `80:4C79` | ~33k | HUD (clock digits `$0234-$0239`, speed, position) |
| `426F` | `80:5B62` | ~2k | Page flip (service 57 via `5F9B`) |

Trace of one light update (grid) in CPU cycles including interrupts:
`5098` 22.4k, `5B06` 6.5k, `544E` 67.5k, `4C79` 20.5k, `5B62` 1.1k; total
about 118k. Profile at speed: the four routines take 34.3% of 55.5M cycles
over 99 updates, about 192k each. With `--dma-timing` they take 50.3% over 90
updates, about 310k each.

## Timers and clocks

The cartridge installs its own Timer 1 handler (`80:5DBB` writes the vector
`$0102` = `80:5C7E`): an 8 kHz 4-bit ADPCM streamer that falls through to the
kernel interrupt tail (`jmp $2142`). It is 19-28% of all cycles in a race. The
BIOS software timers tick at about 203 Hz (`$0112`), divide by 10 (`$B4`) and
count down the slots at `$0150 + 3*handle` (state byte, big-endian count). In
the race the slot decrements were written by kernel `k:05662`/`k:0569A`.

| Handle (RAM) | Slot | Armed at | Count | Use |
|---|---|---|---|---|
| `$D6` = 2 | `$0156` | `80:4E1C` (every update) | 2 | Render gate; also read at `81:745B` |
| `$D7` = 1 | `$0153` | `80:4D4C` (race start, `$D2` = `2593`) | 9,619 | Race clock (8:00), read back by `80:4D89` into `$D2:$D3` |
| `$D8` = 0 | `$0150` | `80:4ABB` (1 unit), `80:4AB6` (16 units) | 1 / 16 | Event countdown `$CD` (crash `80:489A`, lap end `80:4E4B`, race end `80:4A49`): `544E` decrements `$CD` once per render when the slot has expired (`80:547B-5482`) and re-arms it with 1 unit |

Per-vblank RAM trace of the gate (frame, `$B4`, slot `$0156-$0158`):

```text
8902,02,01,00,01    count 1
8903,09,00,00,00    expired (state 0)
8904,05,01,00,02    re-armed by 80:4E1C during the update
8909,08,00,00,00    expired again, 6 vblanks later
```

## Per-pass and per-update state

The split matters for any frame-rate change: per-pass state follows loop
speed, per-update state follows the render rate, real-time state follows
neither.

**Per pass (CPU-speed dependent):**

- Distance `81:751A`: `$C9 += $CE >> 4` (`>> 5` unless `$E7 = 8`), minimum 1
  while moving; a carry increments the lap position `$C8` (256 steps a lap);
  a wrap of `$C8` increments the lap `$CA` and runs the lap-end code
  (`81:7553`, `80:4E36`, which extends the race clock via `80:4D34`).
- Acceleration `81:7839`: `$E1 += table[$F6]` (`82:8B0A/8B0F/8B14`); on carry
  `$CE += $F6 + 1` up to the gear limit `82:8B19`. Coasting `81:78C5`:
  `$E2 += 4`, carry -> `$CE -= 4` or `10`.
- Steering input `81:7902/791D` and decay `81:7944/7967`: accumulators
  `$E3/$E4` (`82:8B1E`, `82:8B23`) into `$EB/$EC`, which `80:48E6` turns into
  the car tilt `$D9`. `81:7405` (always carry set) stands in for a tick check
  that is not there.
- Nearest opponent `81:6BBC`: `$025C-$0260`.
- Gear `$CB` from speed (`80:4ED0`, automatic: `$C6` bit 5).

**Per update (render-rate dependent):**

- Lateral position `$CF` (wall clamps `7F`/`80`): moved only by `81:7B28`
  (`inc`) and `81:7B3C` (`dec`), called `r3` times in a row where `r3 = $CE >> 3`
  (27 at 221 mph; `81:74D2`, `81:7505`), from the path at `81:7460`. That path
  dispatches on the track segment type (`80:53A3`, table `81:7467`) and the
  held left/right bits of `$DE`. It runs only when `81:745B` (inside the
  per-pass `744B`) finds the gate timer **already expired**, which happens only
  if the 20 Hz tick lands between the gate check at `80:4224` and `745B` in the
  same pass, about 2-2.5k of the 6.7k cycles of a pass. It is a timing race:
  measured 5 of 8 updates on the grid, and 1,018 / 720 / 1,137 `$CF` steps in
  1800 vblanks at 1x / 1x DMA / 2x (about 3-4 steps per update). So the car's
  sideways movement is about 27-unit jumps at most once per render.
- Crash spin animation (`$E8/$E9`, `$0257/$0258`, about +-27 per render) and
  the projection of opponents (`5B06`), HUD and backdrop.
- Event countdown `$CD` (`17` after a crash at `80:489A`, 10 or 13 at a lap end, 10 at the race end): decremented
  in the render, but only when the 1-unit `$D8` timer has expired, so at most
  about 20 times a second.

**Real time:** the race clock (`$D7` slot, displayed 1 s per 60 vblanks at
every speed) and ADPCM sound.

## Busy-wait delays

- `80:4947` input read: two settle loops (`c1 0A` / `c1 03` with three `nop`s
  and `dbnz`) per port read. Overclocking shortens them; the emulator's ports
  have no settle time, so this is harmless here.
- `80:5F42`: `movw rr0,#$F000; decw; br nz` (about 6 vblanks at 1x), reached
  from the sample-start helper `80:5F1B` when `$BC` bit 5 is set. Not executed
  in the race profiles; overclocking would shorten it if a menu uses it.

There is no cycle-counted frame delay; the only pacing is the BIOS timer.

## CPU budget for higher render rates

At 1x the CPU has 5.53M cycles a second. The ADPCM interrupt costs about
1.3-1.5M of them at any overclock (it runs at a fixed real-time rate).
Holding the stock pass rate (about 500 passes a second at 1x, 4.2k cycles each
excluding interrupts) costs about 2.1M a second.

| Renders/s | Render cycles/s (instant DMA) | Total | Min. CPU | With DMA timing (310k/render) | Min. CPU |
|---:|---:|---:|---:|---:|---:|
| 10 (stock) | 1.9M | 5.5M | 1x | 3.1M -> 6.5M | 1.2x |
| 20 | 3.8M | 7.4M | 1.35x | 6.2M -> 9.6M | 1.75x |
| 30 | 5.8M | 9.4M | 1.7x | 9.3M -> 12.7M | 2.3x |
| 60 | 11.5M | 15.1M | 2.7x | 18.6M -> 22M | 4x |

Renders vary from 118k to over 200k (crash smoke, opponents close), so allow
about 1.5x headroom: **2x for 20 fps, 3x for 30 fps, 4-5x for 60 fps** with DMA
timing. Without a pass governor every one of these overclocks also makes the
car several times faster (table in the Summary).

## Patch candidates

Ranked by value for risk. None is implemented. All hooks below are
emulator-side (`gc-enhance`) unless marked ROM.

### 1. Pass governor ("steady speed"). Prerequisite. Medium risk

Run the race loop at a fixed real-time pass rate so physics no longer depend on
CPU speed or render cost. Hook `80:40DB` while `$D5` is 4 or 5: keep a pass
credit that accrues at `R` passes a second of emulated real time (vblank
cycles, not CPU cycles), capped at a few vblanks' worth; when it is below 1,
idle the CPU (as a halt) until it is not. Credits that pile up during a render
are spent in a burst afterwards, as the stock game does.

- `R` sets the game speed. Stock is about 500 passes a second at 1x (lap
  17.4 s at 221 mph) and about 315 with DMA timing (26.2 s). DMA timing is
  meant to match hardware, so 315 is the likelier hardware speed, but no
  hardware recording of Indy 500 has been checked. Record one with
  `tools/refvideo` and fit `R` to its lap time before choosing.
- **Pitfall: steering.** The lateral step at `81:745B` depends on the 20 Hz
  tick landing inside the `4224..745B` part of a pass. Idling at the loop top
  would make the tick land in the idle time nearly always, so steering would
  almost stop. Either idle somewhere that keeps the stock fraction, or (better)
  take the decision over: at `81:745B`, return carry from the enhancement on a
  lateral tick it schedules at a fixed rate calibrated to stock (count `$CF`
  steps per update over a long `lap16`-style run at the chosen `R`), and
  return no carry otherwise.
- On its own this patch also fixes overclocking and the DMA-timing slowdown
  of the car, so it is worth shipping before any frame-rate change.
- Verify with `spd` measurements as in the Summary (units per vblank at
  221 mph equal at 1x, 2x and 4x) and the race-clock checkpoints (`$D2:$D3`).

### 2. 30 fps render gate. Medium risk, needs 1 and about 3x CPU

Replace the gate's decision: at `80:4224` (`call 4AD5`), set carry when at
least 2 vblanks have passed since the last update started, instead of the
timer. Keep `80:4E1C` (it re-arms `$D6`, which the lateral-step hook from
candidate 1 no longer reads). Compensations, since the update runs 3 times as
often:

- Lateral steps: with the hook from candidate 1 the rate is already fixed in
  real time. For smoother motion, also scale `r3` (the `inc/dec $CF` count,
  `$CE >> 3` at `81:74D2-74D8` and `81:7505-750B`, `$CE >> 4 + 5` at
  `81:74B0-74BA`) by 10/30 with a remainder carried between updates, and run
  the lateral path every update.
- Crash countdown `$CD`: already capped at the 1-unit timer (20 Hz), which a
  30 fps render would reach, halving crash recovery. ROM: change the 1-unit
  arm at `80:4ABB movw rr0,#$0001` (file `0ABC-0ABD`, `00 01`) to `00 02`,
  which restores 10 Hz while renders run at 10 Hz or more. Every `$CD` sequence
  re-arms through `4ABB` (from `544E`), so crash, lap-end and race-end
  sequences all keep their stock length. (The crash starts with a 16-unit arm
  at `80:4AB6`, which is real time and stays.)
- Crash spin animation (`$E8/$E9`, `$0257/$0258`) plays 3 times faster.
  Cosmetic; gate it to every third update if it looks wrong.
- Opponent projection, HUD and backdrop are display only.

### 3. 20 fps with one ROM byte. Low effort, needs 1 and about 2x CPU

ROM: `80:4E1F movw rr0,#$0002` -> `#$0001` (file `0E21`, `02` -> `01`). The
gate then opens 0-1 unit after the re-arm, so the period jitters between about
2 and 5 vblanks (the timer phase is not aligned to vblank). The lateral path at
`745B` doubles with it unless candidate 1's hook is used; apply the `$CD`
change from candidate 2. Simplest to try, but the uneven cadence makes it look
worse than a vblank gate.

### 4. 60 fps. High risk, needs 1 and 4-5x CPU

Candidate 2 with a 1-vblank gate. Heavy renders (crash smoke, several
opponents) approach a full vblank even at 4x with DMA timing, so the rate
would dip. Only worth trying after 2 is solid.

### Not recommended: interpolated renders

The Batman and Williams enhancements interpolate because their positions only
change once per update. Here distance, speed and the nearest opponent change
every pass, so any extra render already shows current state; an extra render
is simply another update (candidate 2). The only per-update quantity is the
lateral position `$CF`, which is better handled by scaling its step.

## What breaks if a patch is wrong

- **Race clock** is real time: unaffected by the render rate, but a faster pass
  rate (any overclock without candidate 1) shortens laps against it.
- **Lap times** follow the pass rate (table in the Summary).
- **Opponent speed**: the nearest car (`81:6BBC`) moves per pass like the
  player; the race position counter (`$0275`, written per pass at `81:6E7D`)
  was not analysed further.
- **Steering** follows the `745B` timing race; the most likely regression
  from a governor or a new gate.
- **Crash length** follows `$CD` (see candidate 2).

## Reproduce

```text
tools/agent-cli.sh profile --fixture indy-500-go --frames 600 --press 0:a:600 \
    --press 0:left:8:24:25 --overclock 1 [--dma-timing]
tools/agent-cli.sh ram-trace --fixture indy-500-go --press 0:a:3600 \
    --press 0:left:8:24:200 --frames 1800 --vblank --addresses C8-CA,CE \
    --overclock X -o spd.csv
tools/agent-cli.sh ram-trace --fixture indy-500-go --press 0:a:600 --frames 60 \
    --vblank --addresses AC-AD,B4-B5,D6,0112,0150-0158 -o timer.csv
tools/agent-cli.sh trace --fixture indy-500-go --press 0:a:600 --steps 400000 \
    --until-write C8-C9 --log-writes -o wC8.txt      # 81:7547, every pass
```

Lap speed: average the per-vblank increase of the word `$C8:$C9` over rows
where `$CE = DD` (221 mph) and the lap `$CA` is unchanged; a lap is 65,536
units.
