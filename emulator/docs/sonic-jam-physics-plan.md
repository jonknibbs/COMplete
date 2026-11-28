# Sonic Jam physics patch plan

A plan for an optional patch that makes Sonic's movement in the Game.com
*Sonic Jam* feel closer to the Mega Drive games. It builds on the
[Sonic Jam design notes](sonic-jam-design.md) and the runtime patch system in
[`patches.rs`](../crates/gc-core/src/patches.rs); the hooks live in
[`gc-enhance/src/sonic_jam/`](../crates/gc-enhance/src/sonic_jam/mod.rs). Addresses are hexadecimal;
`29:6871` means bank `29` mapped at CPU `6871` (file offset `(bank << 13) +
(pc & 1FFF)`, so `29:6871` is file offset `052871`).

## Implementation status

The emulator-only prototype is implemented as the experimental
`sonic-jam/physics` runtime patch. It paces the game to at least five vblanks
per loop and substitutes fixed-point ground, jump, air-control, and gravity
updates at bank-scoped hook sites. Its state is included in save-state version
8 and later; versions 10/11 additionally persist high-refresh timing and the
current loop's native-rate logic tick. When
`sonic-jam/high-refresh-movement` is also enabled, the shared movement hooks
use machine-time substeps, Sonic's animation is paced separately, and the
five-vblank page-flip pacing is disabled. High-refresh alone uses those same
physics hooks. The ROM-backed
regressions check patch coexistence in both DMA modes, rightward ground
movement, a jump, horizontal momentum after releasing Right, spring launches,
scene animation cadence, and landing back on the same floor.
See [the high-refresh investigation](sonic-jam-performance-plan.md) for the
test conditions and remaining limitations.

How the hooks behave:
- **Spin dash.** The grounded spin action (`$DF` `0B`) launches once at
  `29:67F4`, after the game sets its facing direction. Launch speed is
  30 px/loop (twice the 15 px/loop running cap), retaining a faster
  existing launch in that direction. Its animation's 3-to-0 speed table is
  bypassed at `29:6816`; rolling uses half the running friction and a quarter
  of running reversal deceleration, without accelerating or reversing in
  response to input. After the spin animation, normal ground momentum takes
  over without clamping the boost to running speed. Both physics-only and
  high-refresh use this model; high-refresh scales friction and displacement
  by elapsed machine time.
- **Ground.** Every grounded call to friction (`6850`) or acceleration
  (`6871`) runs one input-driven update from `$EA`:
  - With no direction held, friction applies.
  - Holding the direction opposite the current motion brakes to a stop.
  - Otherwise Sonic accelerates in the held direction.
  The game chooses which routine to call from the net motion (`$E1` + the slope
  slide in `$E3`). The held direction decides instead, so Sonic can start from
  rest on a slope and keep pushing uphill against the slide.
- **Slopes.** The game's slope slide (`$E5`, added to `$E3` at `29:6968`) is
  dropped whenever it would push against the held direction, or when nothing
  is held. Sonic climbs at his full run speed and doesn't slip when standing on
  a slope. Running downhill still gets the slide as a boost.
- **Tree loops.** Path type 1 (running up the inside of trees) keeps Sonic on
  the path only while `$E1` speed is above `13` of the game's `1F` top speed
  (`23:6986`, checked every loop). The patch applies the same share of its own
  top speed (10 of 15). On the path, a held direction runs the ground model
  once per loop instead of the game's double friction (`29:6740`), so Sonic
  keeps his speed up the tree. Released, he coasts as in the original.
- **Vertical.** The physics owns the vertical speed only for arcs it started.
  When the game writes `$E4` itself (springs, damage knockback), the physics
  lets go and the original code runs. High-refresh executes the original
  airborne forces at native cadence and substeps their displacement, so
  accelerated rendering does not consume a spring launch in a few vblanks.
- **Jump.** Launch speed is 19 px/loop. A full hold peaks at 74 px, a little
  above the original's 72, so Sonic clears 64 px ledges. Releasing early caps
  the rise (a tap gives about 31 px). The game runs the launch (`29:68A0`)
  twice in `$DF` 07; both passes are the patch's, so a quick tap no longer
  falls back to the original jump.
- **Fall speed.** Capped at the game's own `$E4` limit, `64`.
- **`$EE` bit 5 tiles.** The airborne code first runs `29:69DA: dec $E4`
  (gravity 7 instead of 8). The gravity hook covers `69DA` as well as `69DC`
  so that `dec` cannot change `$E4` behind the patch. Otherwise the patch
  reads it as a game-written speed and drops the jump, so a held jump only
  reaches tap height. Gravity there is 7/8 of normal, as in the game.

Version 7 states predate that ownership, so they load with the vertical state
cleared.

This is not a portable ROM patch: the cartridge bytes are unchanged, and the
prototype works only in this emulator. The 0.5 spatial scale and physics
constants remain provisional. Movement through every card, level, slope,
spring, damage state, water state, and special action has not been validated.
Phases 1 and 5–6 therefore remain open, and the ROM assembler, trampolines, and
portable ROM edits described below have not been implemented.

Everything under [Findings so far](#findings-so-far) came from one probe
session: RAM snapshots at every page flip from the frame-3100 gameplay state,
`trace --log-writes` on the speed bytes, and disassembly. These are working
interpretations, not verified definitions.

## Findings so far

### Why it feels wrong

1. **Physics is per game loop, and the loop rate varies.** Every update is a
   fixed step per loop, and a loop takes 4–8 vblanks depending on how much is
   drawn. Sonic speeds up and slows down in real time with scene complexity.
   At ~10.5 loops/s, each step is also very coarse.
2. **No sub-pixel precision.** Ground speed is a whole number of pixels per
   loop in the low 5 bits of `$E1`. Acceleration and friction are both exactly
   ±1 px/loop per loop, so speed changes in visible jumps of ~10 px/s.
3. **Gravity is strong and coarse.** The jump goes up with Y deltas of −24,
   −24, −16, −8, 0, +8, +16, +24, +24 px per loop. That is 8 px/loop² gravity,
   about a 72 px peak, and around 9 loops of airtime: a jagged, triangular arc.
4. **Air momentum is lost.** After jumping from 10 px/loop with no input,
   horizontal speed fell 7 → 5 → 3 → 1 → 0 in the air. On the Mega Drive,
   horizontal speed is kept in the air apart from mild drag near the apex.
5. **No real braking or skidding.** Reversing direction goes through the same
   1 px/loop friction (`67FC` → `6850`), not the Mega Drive's 0.5 px/f
   deceleration, which is 10× friction. `6860` (decelerate to 4) is called
   only on the airborne path (`678A`–`67A3`), after `6850`.
6. **Top speed is capped inconsistently.** Acceleration stops at `1D` only when
   `$EE` bit 5 is set. Otherwise speed may climb to the 5-bit limit `1F`.

### RAM map (inferred)

| Address | Role |
|---|---|
| `$E1` | Ground motion: bit 7 = facing left, bit 6 = grounded/moving flag, bits 0–4 = speed in px/loop. |
| `$E2` | Vertical motion/state byte loaded from the motion tables. |
| `$E3` | Per-loop X adjustment. Cleared at `6845`, then `68DF` adds the slope slide, `sign_extend($E5) >> 2`; air steering also adds to it. |
| `$E4` | Vertical speed biased by `1E`: Y moves by `$E4 − 1E` px per loop. Gravity adds 8 per loop before the move; `$E4 ≥ 5C` (signed) snaps to `64`. Springs write it directly (`C6`, `E2`, `9C`, or `E8`); damage knockback writes `00`. |
| `$E5` | Slope slide accumulator. On slope types 5–7 it rises by 4 to `7C`; on types 1–3 it falls to `80`; on flat ground it decays by 2. Updates happen every N loops, with N from the table at `6978`. |
| `$E7` | Index into the current motion table. |
| `$EA` | Held input: bit 2 = Left, bit 3 = Right, bit 7 = jump. |
| `$EB` | Not the held input: it stays `48` in play whatever is pressed. |
| `$EC` | Player state flags: bit 0 = path mode (tree loops when `$023C` = 1, see `6737`); bit 2 = facing left; bit 3 = airborne; bit 4 = moving left, from the sign of `$E1` speed + `$E3` (copied from bit 2 when that sum is 0). |
| `$EE` | Bits 0–2 = slope type under Sonic (0 = flat); bit 5 caps speed and lowers gravity (water). |
| `$EF` | Air steering: signed high nibble is air X velocity; low nibble is a counter. |
| `$DF` | Player action/animation ID: `01`/`1A` = run, `0B` = roll/spin?, `24`, `28`, `29` = special states. |
| `$02B6` | Bit 6 doubles acceleration (speed shoes?). |
| `$FC–FD` / `$FE–FF` | Sonic world X / Y (big-endian). |
| `$F8–F9`, `$D0–D1` / `$FA–FB` | Camera X / Y. |
| `$E8` / `$E9` | Sonic screen X / Y. |

### Code map (banks `29` and `23`)

| Routine | Behaviour |
|---|---|
| `29:6724` | Per-loop player update: calls `676A` (ground), `68DF` (animation), `6980` (air), and `68C2`. |
| `29:6737` | Path mode with `$023C` = 1 (tree loops): a held direction calls friction twice (`6746`, `67FC`) and skips the table store; nothing held skips friction. |
| `29:676A`–`6847` | Ground logic. It reads `(r2, r3)` from the motion table at `[$0229] + $E7*2`. With no direction held it calls friction (`67BA` → `6850`). Holding against the motion flag (`$EC` bit 4) also calls friction (`67FC`). Holding with the motion flag calls acceleration (`6807` → `6871`), but only in `$DF` `01`/`1A`. At `6816`–`6836` it stores `r2`→`$E1` when `r2` bit 5 is set or the table speed is at least the current speed, flipping bit 7 if `$EC` bit 4 is set. It then stores `r3`→`$E2`. `FE`/`FF` entries are special. On slopes, that table store is Sonic's only thrust. |
| `29:6850` | Friction: `speed -= 1` while above 0. |
| `29:6860` | Deceleration that stops at 4; airborne path only. |
| `29:6871` | Acceleration, gated on `($EE & 7) == 0`: `speed += 1`, or +2 if `$02B6` bit 6 is set; capped at `1D` only if `$EE` bit 5 is set. |
| `29:68DF` | Slope slide: updates `$E5` per slope type and adds it to `$E3`. |
| `29:6897` | Jump/launch: sets `$E4 = FE` and loads `$E1` from a per-mode table at `68B2`. |
| `29:6980`–`69FD` | Airborne: air steering through `$EF`/`$E3`; gravity `add $E4, #8` (−1 if `$EE` bit 5), clamped at `64`. Some `$DF` states use a gentler +2 gravity capped at `0C`. |
| `29:73FB`, `7440`, `746C`, `7803` | Springs: set `$DF = 12`, `$EC` bit 3, `$E2 = 9F`, a launch `$E4`, and sometimes `$E1 = 1F`. |
| `23:6A0A`, `6949`–`69DF` | Level path entries. Crossing one stores its type `$F7` in `$023C` and dispatches through the table at `696C` (`0`/`2` → `69B6`, `1` → `6976`, `3` → `6994`). Type 1 sets `$EC` bit 0 while `$E1 & 1F > 13`, otherwise clears it at `6990`. Type 3 sets `$DF` `03`/`04` and needs speed above `3`. |

### Free space

- **ROM:** about 30 fully zero 8 KiB banks (for example `8D–8F`, `A0–BF`,
  `E4–FF`), plus partial banks `30`, `84`, and `8C`. Bank `29` itself has no
  spare space, so new code has to live in another bank.
- **RAM:** `$02D3` upward stayed zero throughout the sample. The stack grows
  down from `$03F4`, so only a few bytes at the bottom are safe. External RAM
  at `E000–FFFF` should also be checked for a spare block.

## Reference model: the Mega Drive games

Use the Sonic Retro disassemblies ([s1disasm], [s2disasm], [skdisasm]) and the
[Sonic Physics Guide][spg] as the target. Read and cite these for constants and
behaviour only; do not copy their code into the repository. The relevant
Sonic 1 values, per 60 Hz frame, in pixels (8.8 fixed point in the source):

| Constant | Mega Drive | Source name (s1disasm) |
|---|---:|---|
| Ground acceleration | 0.046875 (`$0C`) | `v_sonspeedacc` |
| Deceleration (reversing) | 0.5 (`$80`) | `v_sonspeeddec` |
| Friction | 0.046875 | same as acceleration |
| Top running speed | 6 (`$600`) | `v_sonspeedmax` |
| Air acceleration | 0.09375 | 2 × acceleration |
| Air drag | `xsp -= xsp/32` while `-4 < ysp < 0` | `Sonic_JumpHeight`/`Sonic_ChgJumpDir` |
| Jump velocity | 6.5 (`$680`) | `Sonic_Jump` |
| Jump release cap | −4 (`$400`) | `Sonic_JumpHeight` |
| Gravity | 0.21875 (`$38`) | `ObjectFall` |
| Roll friction / deceleration | 0.0234375 / 0.125 | `Sonic_RollSpeed` |
| Slope factor | 0.125 (running) | `Sonic_SlopeResist` |

Converting to Game.com units for a loop of `N` vblanks with spatial scale `s`
(Game.com px per Mega Drive px, to be measured from sprite and tile sizes):
velocity per loop = `v × s × N`, acceleration per loop = `a × s × N²`. As a
first estimate with `s ≈ 0.6` and `N = 5`:

| Quantity | Target (px/loop) | Game now |
|---|---:|---:|
| Ground acceleration | 0.70 /loop² | 1 (2 with `$02B6`.6) |
| Reversing deceleration | 7.5 /loop² | ≈1 (to confirm) |
| Top speed | 18 | 29–31 |
| Jump velocity | 19.5 | ≈24 |
| Gravity | 3.3 /loop² | 8 |
| Jump height (derived) | ≈58 px over ≈12 loops | ≈72 px over ≈9 loops |

Several targets are fractional, which confirms that sub-pixel state is needed.

[s1disasm]: https://github.com/sonicretro/s1disasm
[s2disasm]: https://github.com/sonicretro/s2disasm
[skdisasm]: https://github.com/sonicretro/skdisasm
[spg]: https://info.sonicretro.org/Sonic_Physics_Guide

## Design

### Principle: keep the game's interface, change what feeds it

Collision, camera, and animation code consume `$E1` (integer speed + flags),
`$E3`, and `$E4` once per loop. The patch keeps those formats. It adds hidden
8.8 fixed-point velocities and sub-pixel accumulators in spare RAM. Each loop
the new code:

1. updates the fixed-point X/Y velocities with Mega Drive rules (acceleration,
   deceleration, friction, top speed, air acceleration and drag, gravity,
   variable jump height), scaled to the loop length;
2. adds them to the sub-pixel accumulators; and
3. writes the integer part into `$E1`/`$E3`/`$E4` in the game's existing
   encoding, so the rest of the game sees ordinary per-loop deltas.

This avoids rewriting collision or rendering. It also keeps the patch
removable: when disabled, nothing changes.

### Fixed loop pacing is a prerequisite

Constants only mean something in real time if loops have a fixed length.
Physics changes should therefore ship together with (or after) loop pacing:
hold the CPU at the service `57` flip (`20:55BD`) until `N` vblanks have
passed since the previous flip, with enough overclock that no loop exceeds
`N`. This matches step 2 in the design notes' 60 Hz paths. `N = 5` (11.9 Hz)
is achievable at 1× without DMA timing; `N = 3` (19.9 Hz) needs about 2×; and
`N = 2` (29.9 Hz) needs about 3×. Smaller `N` gives smoother physics. Constants
are computed per `N` at build time, so one patch variant can exist per
supported rate.

### Delivery

- **Hooks:** replace the `call`s to `6871`/`6850`/`6860` in `29:676A`–`6847`,
  the jump entry at `6897`, and the gravity block at `69CF`–`69E3`, with calls
  to small trampolines. Each trampoline saves `MMU4`, maps a free bank at
  `8000`, calls the new routine, and restores `MMU4`. `29:67D6` already uses
  `MMU4` the same way. Check that nothing else relies on `MMU4` during the
  player update.
- **New code:** SM8521 assembly in a free bank. The repository has a
  disassembler but no assembler. Either add a minimal assembler (a Python or
  Rust tool emitting a byte blob plus a listing), or hand-assemble and verify
  each instruction with `gc-cli disasm`. An assembler is the better investment
  if the patch will be tuned.
- **Patch entries:** `RomEdit`s in `patches.rs` with `original` bytes for every
  hook site, and the new code written over known-zero bytes. A
  `sonic-jam/physics` id (experimental), with per-pacing variants or a pacing
  dependency. The cartridge CRC is `8B4A63F9`, size `200000`.
- **Prototyping option:** before writing assembly, an emulator-only hook
  (Rust run at a given `bank:pc`, editing RAM) would allow fast iteration on
  the model. That needs a new patch kind beside `RomEdit`/`DisplayHold`. Use
  it only as a test bench; the shipped patch should be ROM edits so it also
  works in other emulators and on flash carts.

## Phases

### Phase 0 — Tooling and baseline

- `gc-cli ram-trace` records selected on-chip RAM at every display-page flip
  under scripted input and writes CSV. Use `--load-state` to start from a
  gameplay save state; `--addresses` accepts comma-separated hexadecimal
  addresses or inclusive ranges (default: `E1-EF,FC-FF`). For example:

  ```text
  gc-cli ram-trace --cart "Sonic Jam (1998) (71-734).tgc" \
    --load-state gameplay.gcs --frames 3600 \
    --press 0:right:300 --press 300:a:1 --out sonic-run.csv
  ```

- Record baseline traces from the frame-3100 state: standing start, running
  to top speed, release, reverse, tap jump, held jump, running jump, roll, and
  spin dash (if present). Use them as regression fixtures and for before and
  after plots.
- Measure the spatial scale `s` (Sonic sprite height and tile size against
  the Mega Drive's 39 px Sonic and 16 px tiles).

### Phase 1 — Finish the reverse-engineering

- Decode the motion tables at `[$0229]` (per `$EE & 7` set) and the `68B2`
  launch table: which `$DF` actions they encode, and what `FE`/`FF` mean.
- Confirm the `$E4` bias and its encoding, how `$E2` is used, and how `$E3`
  and `$E4` reach `$FC–FF`. Find the routine that applies deltas and resolves
  collision.
- Identify reversing/skid, rolling, spin dash, springs, slopes (if any),
  damage knockback, and underwater (`$EE` bit 5?) paths.
- Find where the jump button is read and whether releasing it shortens the
  jump (variable jump height).
- Check every game in the menu (the Sonic 1/2/3 cards). Find whether they share
  this code or use per-game copies, and whether Tails or Knuckles have their
  own constants.
- Record the results in [sonic-jam-design.md](sonic-jam-design.md).

### Phase 2 — Loop pacing

- Implement fixed `N`-vblank pacing at the flip service. As a ROM patch, wait
  on the latched LCDC request bit in the way `batman-and-robin/vblank-gate`
  does. Alternatively, add an emulator pacing hook first.
- Verify with `--overclock` and `--dma-timing`: loop lengths should be
  constant across busy and quiet scenes.

### Phase 3 — Ground physics

- Replace acceleration, friction, and deceleration with 8.8 ground speed:
  Mega Drive acceleration, 10× deceleration when reversing, friction only
  without input, and a top speed that input cannot exceed. Keep momentum
  above top speed that came from elsewhere, such as springs.
- Emit integer speed into `$E1` bits 0–4 with sub-pixel carry. Preserve bits
  6/7 and the `1F` field limit; clamp if the scaled top speed is too high.
- Keep the speed-shoes and underwater variants as scaled versions.

### Phase 4 — Air physics

- Replace `add $E4, #8` with fixed-point gravity, and use the scaled Mega Drive
  jump velocity at `6897`.
- Add variable jump height: clamp upward speed to the scaled −4 px/f
  equivalent when the jump button is released.
- Replace `$EF` air steering with air acceleration (2× ground) and Mega Drive
  air drag. Keep horizontal momentum from the ground.
- Leave the gentle-gravity `$DF` states (`21`–`27`) alone unless Phase 1 shows
  them to be ordinary falls.

### Phase 5 — Rolling, spin dash, slopes (optional)

Only if Phase 1 finds these mechanics. Apply Mega Drive roll friction and
deceleration, spin dash charge release, and slope factors, if the level data
has slope angles. If it has no angles, slopes are out of scope.

### Phase 6 — Validation and tuning

- Compare per-loop traces before and after the patch against the Mega Drive
  model curves (speed against time, jump arcs), all in real-time units.
- Play through every level of every game card. Look for clipping through
  floors at higher fall speeds, missed spring or enemy collisions, softlocks,
  or unreachable platforms. The levels were designed around the original
  physics, so jump height and run speed must still clear every gap. Allow a
  "tuned" constants set beside the "accurate" one.
- Add a `rom_boot`-style test that loads the state, applies the patch, runs a
  scripted input, and checks per-loop positions.
- Document the patch, its variants, and limitations in
  [sonic-jam-design.md](sonic-jam-design.md) and [PLAN.md](../PLAN.md)
  item 17.

## Risks and open questions

- **Collision tunnelling.** Collision may assume small per-loop deltas. Faster
  falls or speeds could pass through thin floors. Mitigation: keep top and
  terminal speeds at or below the current maxima, or sub-step.
- **Level design.** Gaps tuned to a 72 px jump may become impossible at about
  58 px. The tuned profile and playtesting address this.
- **Shared code.** If other objects (Tails, enemies, bosses) call `6850`/`6871`
  directly, hooks must check that the caller is the player.
- **RAM safety.** Confirm that spare bytes are unused in every level, menu,
  and bonus stage, not just the sampled one.
- **Hardware accuracy.** Loop timing on real hardware (DMA cost) is unknown,
  so `N` must leave headroom, or the pacing must be measured on a console.
- **Scope.** "Closer to the Mega Drive" will never be identical: the screen,
  sprites, and levels differ. The goal is consistent, smooth, momentum-based
  movement with recognisable Sonic constants.
