# Hardware model

The machine model follows the Tiger Game.com configuration in MAME. It uses
the Sharp SM8521/SM8500 CPU at 5.5296 MHz. The internal BIOS starts at CPU
address `0x1020`; the external kernel ROM is banked into four 8 KiB windows.

## CPU address map

| Address | Size | Description |
|---|---:|---|
| `0000–03FF` | 1 KiB | On-chip RAM, including CPU register mirrors and I/O registers |
| `0400–0FFF` | 3 KiB | Unmapped; reads return zero |
| `1000–1FFF` | 4 KiB | Internal BIOS |
| `2000–3FFF` | 8 KiB | MMU bank 1 |
| `4000–5FFF` | 8 KiB | MMU bank 2 |
| `6000–7FFF` | 8 KiB | MMU bank 3 |
| `8000–9FFF` | 8 KiB | MMU bank 4 |
| `A000–DFFF` | 16 KiB | Write-only video RAM; CPU reads return zero |
| `E000–FFFF` | 8 KiB | Extended RAM |

MMU values below `0x20` select an external-BIOS bank. Values `0x20` and above
select a bank from the currently selected cartridge. P3 selects the cartridge
slot; bank selection does not implicitly select a cartridge.

## Video

The framebuffer is 200 pixels wide by 160 pixels high. VRAM has two 8 KiB
pages. Each of the 200 screen columns occupies 40 bytes; each byte holds four
vertical two-bit pixels, most-significant pixel first. LCD control selects the
display page and one of the four observed palette mappings. The framebuffer
stores pen indices, with pens mapped to the five green/yellow RGB levels
defined in `gc-core::system::PENS`.

## Input

Controller buttons are active-low and selected through the P1/P2 input mux.
The button bits exposed by `gc-core` are Up, Down, Left, Right, Menu, Pause,
Sound, A, B, C, Power, and D. The stylus selects a cell in a 13-column by
10-row grid; a selected row is reported through P0/P1. Pixel coordinates are
converted to grid cells by proportional scaling over the 200×160 screen.
This touch-grid mapping is still considered tentative.

## Peripherals

The core models two programmable timers, the clock timer, interrupt requests,
and halted-CPU DMA. Timer and clock-timer work advances from CPU-cycle counts.
The programmable timers and sound generators run from a 5 MHz peripheral
clock (fitted to hardware music recordings; the CPU runs at 5.5296 MHz):
selection 0 counts every peripheral cycle and selections 1-7 every 1024-65536
peripheral cycles. Both timers use this conversion.
Audio advances from the same machine-cycle source, converted to the
peripheral clock. SG0 and SG1 each read 32 signed 4-bit waveform steps (low nibble
first), with 12-bit timing constants and 5-bit attenuation. SGDA is an 8-bit
direct DAC path. Sharp's manual says it drives the output directly when all
three generators are disabled; by default the core (like MAME) also mutes it
whenever one is enabled, which the manual does not state. An option mixes it
with the generators instead (see [technical-reference.md](technical-reference.md)).
SG2 produces experimental pseudo-random rectangular noise: its clock and
attenuation are documented, but the 15-bit LFSR sequence is not hardware
verified. The core produces 48 kHz mono PCM; desktop playback and CLI WAV
recording consume it without changing machine timing.

See Sharp's [SM8521 manual, pp. 41-44](https://datasheet.datasheetarchive.com/originals/library/Datasheet-021/DSA00369121.pdf).
The manual does not specify SG2's feedback taps, initial seed, or exact
enable/disable phase behavior. Serial communication and other unimplemented
hardware behavior should not be assumed to produce complete output.
