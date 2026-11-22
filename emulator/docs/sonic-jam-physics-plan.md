# Sonic Jam physics patch plan

A plan for an optional patch that makes Sonic's movement in the Game.com
*Sonic Jam* feel closer to the Mega Drive games. It builds on the
[Sonic Jam design notes](sonic-jam-design.md) and the runtime patch system in
[`patches.rs`](../crates/gc-core/src/patches.rs). Addresses are hexadecimal;
`29:6871` means bank `29` mapped at CPU `6871` (file offset `(bank << 13) +
(pc & 1FFF)`, so `29:6871` is file offset `052871`).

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
5. **No real braking or skidding.** Reversing direction appears to use the
   same 1 px/loop friction (still to confirm), not the Mega Drive's 0.5 px/f
   deceleration, which is 10× friction.
6. **Top speed is capped inconsistently.** Acceleration stops at `1D` only when
   `$EE` bit 5 is set. Otherwise speed may climb to the 5-bit limit `1F`.

### RAM map (inferred)

| Address | Role |
|---|---|
| `$E1` | Ground motion: bit 7 = facing left, bit 6 = grounded/moving flag, bits 0–4 = speed in px/loop. |
| `$E2` | Vertical motion/state byte loaded from the motion tables. |
| `$E3` | Per-loop X adjustment; air steering adds to it. |
| `$E4` | Vertical velocity with a bias, about `1E` = 0. Rises by 8 per loop while airborne; capped near `64`. |
| `$E5` | Animation step counter. |
| `$E7` | Index into the current motion table. |
| `$EA`/`$EB` | Input-derived bits; `$EB` & `0C` looks like left/right held. |
| `$EC` | Player state flags: bit 3 = airborne. |
| `$EE` | Mode bits: bits 0–2 select a motion set; bit 5 caps speed and lowers gravity (water or shoes?). |
| `$EF` | Air steering: signed high nibble is air X velocity; low nibble is a counter. |
| `$DF` | Player action/animation ID: `01`/`1A` = run, `0B` = roll/spin?, `24`, `28`, `29` = special states. |
| `$02B6` | Bit 6 doubles acceleration (speed shoes?). |
| `$FC–FD` / `$FE–FF` | Sonic world X / Y (big-endian). |
| `$F8–F9`, `$D0–D1` / `$FA–FB` | Camera X / Y. |
| `$E8` / `$E9` | Sonic screen X / Y. |

### Code map (bank `29`)

| Routine | Behaviour |
|---|---|
| `29:6724` | Per-loop player update: calls `676A` (ground), `68DF` (animation), `6980` (air), and `68C2`. |
| `29:676A`–`6847` | Ground logic. It reads `(r2, r3)` from the motion table at `[$0229] + $E7*2`. It decides accelerate (`6871`), friction (`6850`), or decelerate to 4 (`6860`), then stores `r2`→`$E1` and `r3`→`$E2`. `FE`/`FF` entries are special. |
| `29:6850` | Friction: `speed -= 1` while above 0. |
| `29:6860` | Deceleration that stops at 4. |
| `29:6871` | Acceleration, gated on `($EE & 7) == 0`: `speed += 1`, or +2 if `$02B6` bit 6 is set; capped at `1D` only if `$EE` bit 5 is set. |
| `29:6897` | Jump/launch: sets `$E4 = FE` and loads `$E1` from a per-mode table at `68B2`. |
| `29:6980`–`69FD` | Airborne: air steering through `$EF`/`$E3`; gravity `add $E4, #8` (−1 if `$EE` bit 5), clamped at `64`. Some `$DF` states use a gentler +2 gravity capped at `0C`. |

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

- Turn the temporary RAM-snapshot probe into a maintained example or CLI
  subcommand. It should record selected RAM per loop under scripted input and
  write CSV.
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
