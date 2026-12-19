# FPGA alignment plan

## Goal

Bring the emulator's timing closer to the Game.com FPGA core where that core
has better evidence than MAME, without giving up the hardware fits already
made in [hardware-reference-videos.md](hardware-reference-videos.md).

The FPGA core is MiSTer-devel/GameCom_MiSTer, ported to the Analogue Pocket as
jakesjews/Analogue_Pocket_GameCom. It is an independent Verilog model of the
SM8521, not a MAME wrapper; MAME appears only as a behavioural reference in
its comments. It is GPL: read it for behaviour, do not translate code.

The FPGA is a second reference, not ground truth. Several of its timings are
marked GUESS or are derived from the datasheet without a measurement. Each
step below therefore lands behind a switch, is compared against hardware
recordings where possible, and becomes the default only after that.

## Comparison summary (2026-11-27)

These match already and need no work: timer prescalers (1/1024…65536 counts
of 5 MHz), interrupt priorities, PS0 levels, vectors and latching, write-only
VRAM, DMVP/DMPL bit meanings (confirmed by the FPGA's hardware captures), LCD
gradation palettes, signed 4-bit wave samples, the SG2 LFSR, and direct-DAC
exclusivity.

| Area | Emulator | FPGA | FPGA evidence |
|---|---|---|---|
| Sound step period | `n - 1` ticks | `n + 1` ticks | SG2 noise capture; tones assumed equal |
| Frame rate | fixed 59.732 Hz (MAME) | from LCC/LCH/LCV: 75.48 Hz with BIOS values | datasheet formula, no measurement |
| CPU clock | 5.5296 MHz, MAME cycle table | 5 MHz (fCK/2), per-state beats | partly GUESS instruction timing |
| DMA cost | flat 1.0 cycle/pixel, ISRs exempt | per byte packet; CPU and IRQs wait | per-beat bus model |
| IR0/IR1 on accept | bit cleared | bit stays set (status) | MAME `m_IFLAGS` model |
| LCC bit 0 | ignored | inverts the display | datasheet |

The frame rate comes from LCC=B0/F0, LCH=07, LCV=27 (dumped after BIOS boot
and in Sonic Jam): 40 shift clocks × 8 phases × (200 + 7) lines = 66,240
ticks of 5 MHz.

## Conventions for every step

- Add a `System` setter and a CLI flag, as with `--dma-timing` and
  `--mame-irq`, plus an umbrella `--fpga-timing` that turns on every finished
  step. Desktop exposes the umbrella in settings.
- Save states record which model they were made with; loading a state made
  with a different model is allowed and logged rather than rejected.
- After each step run `gc-cli check` and `gc-cli smoke` with the switch off
  (must be unchanged) and on (inspect with `smoke --sheet`). Bless only when a
  default changes.
- Hardware comparisons go in hardware-reference-videos.md under a new
  "Follow-up" section, in seconds rather than vblanks so they survive a
  frame-rate change.

## Steps

### 1. Sound step period `n + 1` (small, do first)

- `audio/mod.rs`: make the step length `n + 1` peripheral ticks under the switch.
  Keep the existing rule that n = 0/1 is silent (the FPGA also treats
  n ≤ 1 as invalid).
- Check: regenerate the Batman and Robin title and gameplay WAVs and repeat
  the pitch comparison. The current model is 0.4–1.1% sharp; at a typical
  355-tick step, `n + 1` lowers pitch by about 0.56%.
- Make it the default if the residual error shrinks for both the music and the
  BIOS boot chord. Video hashes should not move.

### 2. Small register behaviours

- IR0/IR1: in latched mode, keep a private pending set and leave the visible IR
  bit set on acceptance; software writing 0 to an IR bit still cancels the
  request. Check with a scenario that the BIOS boot and the Fighters MegaMix
  round timer are unchanged.
- LCC bit 0: invert the four shades in `render` (pen `4 - p`). No known game
  sets it, so add a unit test rather than a scenario.

### 3. Differential reference (enabler for steps 4–6)

The timing questions cannot be settled by reading Verilog. Build the MiSTer
core's `rtl/` under Verilator in WSL with a small harness that loads the BIOS
and a cartridge, and logs per native frame the PC, the cycle count, and IR0/IR1
writes. That gives:

- the FPGA model's frames per second and CPU beats per frame for real boot
  code;
- per-instruction beat counts for the hottest opcodes, to diff against the
  MAME table in `cpu/exec.rs`;
- DMA durations for the blits Batman and Sonic actually issue.

Keep the harness outside this repository (scratch or a separate repo) so no
GPL code enters it; only measurements are copied into docs.

### 4. Register-driven LCD timing

- Compute the frame period from LCC[3:1] (tick period 1–8), LCH[5]
  (40/50 shift clocks), LCH[4:0] (phases − 1) and LCV (active lines 100/160/200
  plus LCV[3:0] blank lines), in 5 MHz peripheral ticks. Replace the fixed
  `vblank_cycle` with a scheduler that recomputes on writes to these
  registers.
- Raise LCDCINT on the vblank edge only when LCV[3:0] ≠ 0, and freeze the LCD
  counters while LCC bit 7 is clear, as the FPGA does.
- Knock-on work: the desktop must present ~75 Hz frames on a 60 Hz host (show
  the newest complete frame, as the Pocket port's triple buffer does);
  scenario frame numbers change meaning (consider a `seconds` form in the
  scenario format); the Sonic high-refresh patch and `sonic_physics.rs` assume
  59.73 Hz.
- Evidence gate: in an existing hardware video, measure something that
  advances exactly once per vblank (a BIOS animation, or Sonic's walk speed in
  px/s) and compare with the emulator. A ratio near 1.26 supports the FPGA; a
  ratio near 1.0 supports MAME. Record the result either way.

### 5. CPU clock and instruction timing

- Depends on step 4 and on the step 3 beat counts. Add a 5 MHz CPU option and,
  if the diff shows systematic differences, an alternative cycle table for the
  affected opcode classes.
- Evidence gate: CPU-bound pacing in a hardware recording, e.g. Batman and
  Robin's update rate (about 20 updates/s, 38.4 px/s scroll) once DMA cost
  (step 6) is in place. Steps 5 and 6 must be fitted together, because both
  change the same measurement.

### 6. DMA cost per byte packet

- Replace the flat per-pixel cost with a per-packet cost: about 4 bus beats
  for a fully covered, aligned destination byte (source read + write), and
  about 6 for a partial or unaligned byte (source read + destination read +
  write), plus row setup, scaled by the LCC[3:1] pace. Take the exact numbers
  from the step 3 measurements.
- Model the CPU as stopped for the whole blit and hold interrupts (latched, not
  dropped) until it ends, instead of charging contention only to main-level
  code.
- Refit against both Batman measurements: the standing first scene
  (~20 updates/s) and the scroll (38.4 px/s). The flat model over-charges the
  scroll by about 20%; a per-packet model should fit both with one set of
  constants. If it does not, record that as evidence against the FPGA model.

## Order and risk

| Step | Effort | Changes hashes | Default flip needs |
|---|---|---|---|
| 1 | small | audio only | Batman pitch comparison |
| 2 | small | no | unit/scenario tests |
| 3 | medium | no | — |
| 4 | large | all | hardware vblank-rate measurement |
| 5 | medium | all | fitted together with 6 |
| 6 | medium | DMA-heavy carts | Batman refit (both scenes) |

Steps 4–6 change every scenario hash and the smoke baseline, so their defaults
should flip together in one commit, after all three gates pass.

## Open questions

- Is 75 Hz real? Neither MAME's 59.73 Hz nor the FPGA's register formula has
  been measured on hardware.
- The datasheet's 5.5296 MHz CPU clock and the FPGA's single 10 MHz fCK
  conflict. The peripheral fits already point to 10 MHz ÷ 2.
- Do tone channels share SG2's `n + 1` divider? The FPGA marks this as a
  GUESS; step 1's pitch check partly answers it.
