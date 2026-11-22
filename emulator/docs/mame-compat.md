# MAME compatibility notes

The reference behavior is MAME's `gamecom` driver and `sm8500` CPU. The
implementation aims to make instruction and memory traces comparable; it is
not a claim of cycle-perfect hardware emulation.

## Implemented behavior

- CPU decode, execution, interrupt entry, and disassembly follow the observed
  SM8500 core behavior.
- BIOS and cartridge normalization follows the Game.com banking layout used
  by MAME. Cartridge banks are selected through the P3 slot selection and MMU
  registers.
- The LCD framebuffer uses the observed column-major VRAM layout and palette.
- DMA is handled when the CPU is halted; timer and clock-timer state advances
  from instruction cycle counts.
- Programmable timer divisors are crystal-clock units (Sharp SM8521 manual,
  p. 31). The CPU runs at crystal/2, so the stored CPU-cycle prescalers are
  `[1, 512, 1024, 2048, 4096, 8192, 16384, 32768]`, as in MAME.
  Previously treating the crystal divisors as CPU cycles slowed the timers and
  boot speech. Earlier version-2 states using those full-size prescalers are
  migrated on load: both period and phase are divided by two (phase rounds
  down). Version-1 states remain unsupported because they lack sound state.
- The correction changes BIOS animation phases and its software clock display.
  Frame-1200 menu CRC is now `EB1F2E82` (previously `5301BD4E`).
  The first boot speech segment takes approximately 3.65 seconds instead of
  5.15 seconds; common DAC intervals decrease from about 1247 to 831 CPU cycles.
  These are emulator measurements, not hardware calibration. MAME also notes
  inaccurate TM1-based game countdowns; CPU/interrupt timing and software
  clocks still need independent hardware comparison.
- Interrupt requests latch in `IR0`/`IR1` until accepted, as the SM8521
  manual describes, rather than being dropped when they cannot be taken at
  once as in MAME (`System::set_irq_latch`; CLI `--mame-irq` restores MAME).
  MAME lost about 30% of Timer1 interrupts, which pace PCM sound and some game
  clocks; with latching, the first boot speech segment takes about 2.8
  seconds rather than 3.65, and Fighters MegaMix's round timer and Batman and
  Robin come close to hardware recordings. See
  [technical reference §6.2.1](technical-reference.md#621-interrupt-requests).

## Deliberate compatibility choices and limitations

- Unknown opcodes are reported by the CPU and can be used as debugger stop
  points. Some unknown opcode values have only the behavior necessary to match
  MAME's current implementation.
- Frame scheduling uses the rational refresh rate of 59.732155 Hz. A CPU
  instruction can cross a frame boundary, so the boundary is processed after
  that instruction.
- The input touch-grid conversion is proportional over the visible screen and
  remains tentative.
- DMA completes instantly, as in MAME, unless DMA timing is enabled
  (`System::set_dma_timing`, CLI `--dma-timing`). The desktop enables it by
  default: each transfer then charges an   estimated 1.0 machine cycle per
  pixel as bus contention that slows the running CPU, fitted to a hardware
  recording of Batman and Robin. This
  deliberately departs from MAME timing; see
  [technical reference §6.2](technical-reference.md#62-dma).
- Audio deliberately follows Sharp's SM8521 manual (pp. 41-44), rather than
  MAME's known-inaccurate unsigned wavetable DACs. Samples are signed 4-bit,
  low nibble first; attenuation is level/32, and each waveform/noise step
  uses `(n - 1)` crystal ticks for the 12-bit time constant. The manual's
  printed period formula is dimensionally ambiguous; this interpretation
  still needs hardware pitch measurements. Reserved high bits are ignored
  for synthesis; n=0/1 produces silence (the manual forbids these values).
- SG2 noise uses an experimental 15-bit LFSR with XOR feedback from bits 0/1
  and an all-ones seed. The datasheet specifies pseudo-random rectangular
  output but not its sequence; MAME does not implement this channel.
- Generator phases freeze while disabled and restart on machine reset.
  Enable/reset behavior, noise amplitude, and mixer saturation (currently
  clamped to PCM range) need hardware confirmation. Wave RAM retains the
  existing bus read/write behavior even while enabled.
- Register changes are resolved at instruction granularity, not individual
  bus-cycle timestamps. PCM samples integrate output over each 48 kHz sample
  interval, without emulating the physical speaker or analog filtering.
- Several less-used peripheral details remain incomplete. Audio output is
  useful for comparisons, not proof that timer/CPU timing is hardware-exact.
- The known BIOS entered cartridge code for all 24 locally available `.tgc`
  files when the Cartridge icon was held from frame 1200 for 60 frames.
  Automated regressions cover Lights Out, Sonic Jam, and Resident Evil 2. This
  is a boot-path check, not a claim that all games are fully playable. Brief
  taps can be missed while the BIOS is busy drawing its menu.

When a behavior differs from MAME, preserve a small trace and document the
specific observation here before changing the emulation model. Do not copy
reference implementation code into this project.
