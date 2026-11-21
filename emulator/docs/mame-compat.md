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
- Programmable timer prescalers use the full table period. MAME halves these
  periods; its Game.com driver notes that TM1-based seconds counting runs twice
  as fast as real hardware. Existing version-1 save states are migrated from
  the old half-period values when loaded.

## Deliberate compatibility choices and limitations

- Unknown opcodes are reported by the CPU and can be used as debugger stop
  points. Some unknown opcode values have only the behavior necessary to match
  MAME's current implementation.
- Frame scheduling uses the rational refresh rate of 59.732155 Hz. A CPU
  instruction can cross a frame boundary, so the boundary is processed after
  that instruction.
- The input touch-grid conversion is proportional over the visible screen and
  remains tentative.
- Sound generation and several less-used peripheral details are not complete.
- The known BIOS entered cartridge code for all 24 locally available `.tgc`
  files when the Cartridge icon was held from frame 1200 for 60 frames.
  Automated regressions cover Lights Out, Sonic Jam, and Resident Evil 2. This
  is a boot-path check, not a claim that all games are fully playable. Brief
  taps can be missed while the BIOS is busy drawing its menu.

When a behavior differs from MAME, preserve a small trace and document the
specific observation here before changing the emulation model. Do not copy
reference implementation code into this project.
