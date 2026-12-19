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
- Programmable timer divisors (Sharp SM8521 manual, p. 31) are applied to a
  5 MHz peripheral clock, not the 5.5296 MHz CPU clock: selection 0 is one
  peripheral cycle and selections 1-7 are 1024-65536 peripheral cycles. MAME
  uses `[1, 512, ..., 32768]` CPU cycles, which made Batman and Robin's music
  play about 2.2 times fast; with full divisors in CPU cycles it was still a
  uniform 1.106 times fast against a hardware recording, the ratio of the
  CPU clock to 5 MHz. Older states using CPU-cycle prescalers are migrated on
  load with their phase scaled proportionally. Version-1 states remain
  unsupported because they lack sound state.
- The timer clock changes BIOS animation phases and its software clock
  display. Frame-1200 menu CRC is `5301BD4E` (it was `EB1F2E82` with MAME's
  prescalers). The first boot speech segment takes about 3.09 seconds with
  latched interrupts. These are emulator measurements; the 5 MHz clock is
  fitted to music tempo and pitch in hardware recordings. MAME also notes
  inaccurate TM1-based game countdowns; CPU/interrupt timing and software
  clocks still need independent hardware comparison.
- Interrupt requests latch in `IR0`/`IR1` until accepted, as the SM8521
  manual describes, rather than being dropped when they cannot be taken at
  once as in MAME (`System::set_irq_latch`; CLI `--mame-irq` restores MAME).
  MAME lost about 30% of Timer1 interrupts, which pace PCM sound and some game
  clocks; with latching, the first boot speech segment is shorter (about
  2.8 seconds with MAME's prescalers, 3.09 with the 5 MHz timer clock), and
  Fighters MegaMix's round timer and Batman and Robin come close to hardware
  recordings. See
  [technical reference §6.2.1](technical-reference.md#621-interrupt-requests).

## Deliberate compatibility choices and limitations

- The link-port handshake inputs P3.2 (CTS) and P3.3 (DSR) read the far end's
  lines while P3C makes them inputs, high with no cable, as in the Analogue
  Pocket core (`gamecom_input.v`, `pocket_link.sv`). MAME reads P3 back as the
  latch, so it shows them low after the BIOS writes `73`. The Game.com
  Internet cart needs the real behaviour: it reads P3.2 high as "modem no
  response". Read-modify-write instructions on P3 then copy the high pins into
  the latch, which changes BIOS Solitaire's deal: it seeds the shuffle by
  summing on-chip RAM `00-FF` (kernel `4C59`).
- The link-port UART transmitter has no holding register. A URTT write while
  a byte is still shifting out (URTS bit 1, TX empty, clear) stores the new
  value in URTT but does not queue it or restart the shift; when the first
  byte ends, TX empty goes high and the second byte is never sent (`uart.rs`,
  `Uart::write` and `Uart::tick`). The Analogue Pocket core does the same
  (`sm8521.v` lines 3630-3636: it starts a frame only when no frame is
  active; 6210-6223: the end of a frame sets TX empty and starts nothing). MAME
  has no UART: a URTT write only stores the byte, and URTS keeps its reset
  value `42`. The Sharp manual and hardware were not checked. Software that
  waits for TX empty or the UART interrupt before each write is not affected;
  no cart has yet been checked for back-to-back URTT writes.
- The link-port UART's bit lasts timer 0's compare period times 32
  (`uart.rs`, `BIT_PER_COMPARE`), half the Analogue Pocket core's: `sm8521.v`
  `uart_bit_period` divides by 32 and doubles that for timer 0's output pin
  toggling on each compare. At the core's rate Jeopardy!'s two-player sign-in
  can never finish. Its receive loop gives a four-byte packet 40 polls (about
  18,700 CPU cycles) from the first byte before dropping it. At its rate the
  other three bytes take about 31,000 cycles at x 64 and 15,500 at x 32, so
  the loop allows at most about x 38 (`link-play-research.md` 4.4). Every other
  link game also plays at the doubled rate. MAME has no UART. The Sharp manual
  and hardware were not checked; a logic analyser on a real console's link
  port would settle it.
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
  default: each transfer then charges an estimated 1.0 machine cycle per
  pixel as bus contention that slows main-level code (not interrupt
  handlers), fitted to a hardware
  recording of Batman and Robin. This
  deliberately departs from MAME timing; see
  [technical reference §6.2](technical-reference.md#62-dma).
- Audio deliberately follows Sharp's SM8521 manual (pp. 41-44), rather than
  MAME's known-inaccurate unsigned wavetable DACs. Samples are signed 4-bit,
  low nibble first; attenuation is level/32, and each waveform/noise step
  uses `(n - 1)` 5 MHz peripheral-clock cycles for the 12-bit time constant.
  The manual's printed period formula is dimensionally ambiguous; this
  interpretation matches Batman and Robin's music pitch on hardware to about
  1%. Reserved high bits are ignored
  for synthesis; n=0/1 produces silence (the manual forbids these values).
- SG2 noise uses an experimental 15-bit LFSR with XOR feedback from bits 0/1
  and an all-ones seed. The datasheet specifies pseudo-random rectangular
  output but not its sequence; MAME does not implement this channel.
- Generator phases freeze while disabled and restart on machine reset.
  Enable/reset behavior, noise amplitude, and mixer saturation (currently
  clamped to PCM range) need hardware confirmation. Wave RAM retains the
  existing bus read/write behavior even while enabled.
- By default SGDA is heard only in exclusive direct mode
  (`SGC & 0x8f == 0x88`), so with SGC `0x89` or `0x8b` its writes are silent.
  MAME and the FPGA core agree; the manual is silent on that case. MAME's `gamecom_state::gamecom_internal_w` (`gamecom_m.cpp` 399-403) passes
  an SGDA write to its DAC only under that same mask, so the DAC holds its
  last value. The FPGA core's `sm8521_sound.v` (line 37) sets
  `direct_dac_enabled_w` only when bits 7 and 3 are set and bits 2-0 are clear,
  with the comment "Real hardware direct-DAC mode is exclusive with
  SG0/SG1/SG2 output", which has no source given. Sharp's manual (p. 41) says
  SGDA is the D/A input "when all sound generator 0, 1 and 2 are disable ...
  provided that ... sound output enable register and D/A direct output enable
  registers are set". It describes only the all-disabled case and does not say
  what happens when a generator is enabled. Two readings fit the text: the DAC
  is muted (what we do), or it is summed in the digital mixer alongside the
  generators (p. 44: SGDA "directly transfers digital mixer"). No hardware
  recording decides it: in the Robotron reference video path SGC stays `0x88`
  (ram-trace of frames 0-3200). Williams Arcade Classics (Defender), Fighters
  MegaMix and Batman and Robin write SGDA while SGC is `0x89` or
  `0x8b`; under the current model those writes are silent. Defender streams
  its 8 kHz sound effects this way with SG0 on at volume 0, so the model
  leaves them inaudible, yet a 1999 review (GamesFirst) says its sound matches
  the arcade. Mixing is therefore offered, off by default until a hardware
  recording decides: the desktop's Sample playback > "Mixed with
  music" (on in its Enhanced sound style), `gc-cli run --mix-samples`, and `Enhancement::mixes_dac_with_tones`
  (`music-and-samples`) for patches that need it.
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
