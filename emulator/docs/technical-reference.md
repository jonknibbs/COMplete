# COMplete: Technical Reference

This document describes the emulator implementation in this workspace, not a
hardware specification. It is intended as a guide to the current architecture,
observable behavior, interfaces, and known gaps. Where behavior is tentative or
chosen to match MAME, that is called out explicitly.

## 1. Scope and compatibility target

The project is a Rust emulator for the Tiger Game.com and its Sharp SM8521
microcontroller, whose CPU core is referred to in the code as SM8500. The main
accuracy target is instruction- and memory-level comparability with MAME's
`gamecom` driver and `sm8500` CPU implementation. This is not a claim of
cycle-perfect timing or complete hardware emulation.

The workspace has six crates:

| Crate | Role |
|---|---|
| `gc-core` | CPU interpreter, address bus, machine peripherals, video, input, save states, and the enhancement hook points |
| `gc-enhance` | Optional per-game enhancements behind those hooks: BIOS colour, Sonic Jam physics and high refresh, Batman and Robin high refresh |
| `gc-cli` | ROM inspection, disassembly, headless execution, trace capture, scenario checks, and save-state inspection |
| `gc-desktop` | Interactive eframe/egui frontend, controller input, and debugger UI |
| `gc-host` | Link-port peers (Hayes modem, mock online service, Web Link PC, link play over TCP), on-screen typing, cheat definitions, colour packs, patch definition files, IPS/BPS soft patches, audio output, PNG |
| `gc-link` | Link-play event protocol and the logic of a link-port adapter behind a `Board` trait. `no_std`, no dependencies |

The core never names a game: a cartridge patch names an enhancement id, and
`System` builds it through the registry the frontend passed to
`System::with_registry` (`gc_enhance::REGISTRY`). Frontends use `System`'s narrow API (`cpu()`, `bus()`,
`framebuffer()`, `input_mut()`, `poke()`, debugger methods) rather than its
fields. The core has no third-party crate dependencies. The CLI uses `clap`; the
desktop frontend uses `eframe`/egui, `rfd` for native file dialogs, and `ureq`
with `rustls` (ring, built-in Mozilla roots) for the update check.

The project uses Rust edition 2024. The workspace version is `0.2.10`, and
publishing is disabled.

## 2. System configuration

| Property | Current model |
|---|---|
| CPU | Sharp SM8521/SM8500 interpreter |
| CPU clock | 5,529,600 Hz (11.0592 MHz crystal divided by two) |
| LCD | 200 × 160 pixels |
| Refresh | 59.732155 Hz |
| Internal BIOS | 4 KiB, mapped at `0x1000–0x1FFF` |
| External kernel BIOS | 256 KiB, selected through MMU banks |
| Cartridge slots | Two slots, independently addressable via P3 |
| Work RAM | 1 KiB on-chip RAM plus 8 KiB extended RAM |
| Video RAM | 16 KiB, organized as two 8 KiB pages |

Power-on starts the CPU at `0x1020`. The desktop app has the COMplete
open BIOS built in; the console's own BIOS and cartridge ROM images are not included.

## 3. Architecture and execution flow

### 3.1 Core objects

`System` owns a `Cpu`, a `GameComBus`, cycle and frame counters, a pen-index
framebuffer, and debugger break conditions. `GameComBus` owns RAM, VRAM,
extended RAM, BIOS images, cartridge slots, MMU bank selections, device state,
input state, pending peripheral interrupt requests, and write-watch settings.

The CPU accesses memory through the `Bus` interface. CPU accesses to addresses
`0x00–0x0F` are intercepted as the active banked register file; all other
addresses are delegated to the bus. CPU writes in the register-file range also
update the bus mirror.

### 3.2 One machine step

`System::step` performs the following work for one CPU instruction or halted
slice:

1. The CPU processes pending interrupt inputs and executes an instruction, or
   reports a four-cycle halted step.
2. If the CPU is halted, the bus services a pending DMA operation. With DMA
   timing, a running instruction is stretched by any outstanding DMA bus
   time (§6.2).
3. Timers and the clock timer advance by the step's (stretched) CPU cycles.
4. The total machine-cycle count advances and accumulated peripheral
   interrupt requests are passed to the CPU.
5. If the accumulated cycles reach a vblank deadline, the frame counter is
   incremented, VRAM is rendered into the framebuffer, and an LCD interrupt is
   asserted.

An instruction can cross a vblank deadline. In that case the frame boundary is
processed after the instruction; the core does not split an instruction across
the boundary. The deadline for vblank `n` is calculated with integer rational
arithmetic from the CPU frequency and `59,732,155` micro-hertz, avoiding a
floating-point frame clock.

`run_until` steps until its cycle target is met or a breakpoint, write watch,
or configured unknown-opcode stop is encountered. `run_frame` targets the next
vblank. `run_frame` and `run_until` return a `StopReason`; callers should check
it because a debug stop may occur before the requested frame/cycle boundary.

### 3.3 Reset behavior

- **Power-on** clears RAM, VRAM, extended RAM, timer state, pending bus IRQs,
  frame and cycle counters, and the framebuffer, then resets the CPU and MMU.
- **Warm reset** resets the CPU and MMU selection but preserves memory contents.
  The link-port UART is idle afterwards: it sends nothing, and URTS reads 0x42.
- Both reset paths use the CPU's reset vector address `0x1020`.

The BIOS and inserted cartridge images remain installed across resets.

## 4. CPU model

### 4.1 CPU state and register file

The CPU stores the program counter, cached stack pointer, `SYS`, `PS0`, `PS1`,
interrupt flags, halt state, the last executed PC, and a 0x108-byte banked
register backing array. The active byte registers `r0–r15` begin at
`(PS0 & 0xF8)` in that array. Even-numbered registers form big-endian word
pairs (`rr0`, `rr2`, …, `rr14`). The active bank is mirrored to bus addresses
`0x00–0x0F` when it changes.

Stack width follows `SYS` bit 6: the stack pointer is 8-bit when clear and
16-bit when set. CPU status bits exposed through `PS1`, most-significant first,
are:

| Bit | Name |
|---:|---|
| 7 | C (carry) |
| 6 | Z (zero) |
| 5 | S (sign) |
| 4 | V (overflow) |
| 3 | D |
| 2 | H (half carry) |
| 1 | B |
| 0 | I (interrupt enable) |

### 4.2 Interpreter, decode, and disassembly

The interpreter decodes and executes SM8500 instructions, including operand
addressing, flags, stack operations, interrupts, halt behavior, and instruction
cycle counts. The implementation uses MAME's observed behavior as a comparison
target; it is a separate Rust implementation.

Instruction decoding is shared with the disassembler and debugger. Decoded
instructions include address, length, up to four bytes, and a control-flow
classification. The disassembler uses project-specific syntax documented in
the source (for example `rN`, `rrN`, immediate `#`, and indirect operands).

The following opcodes are currently reported as having unknown semantics:
`0x2D`, `0x3D`, `0x59`, and `0xF2–0xF7`. The decoder assigns the lengths needed
for current MAME-compatible execution; specifically `0x2D` and `0x3D` are
treated as one-byte instructions. The core exposes `break_on_unknown` as an
opt-in switch; it is disabled by default.

### 4.3 Interrupts

The CPU models 11 interrupt input lines in priority/processing order:

| Line | Source | Vector | Current peripheral source |
|---:|---|---:|---|
| 0 | Illegal instruction | `0x101E` | Not generated by a modeled peripheral |
| 1 | DMA | `0x1000` | DMA completion |
| 2 | Timer 0 | `0x1002` | Timer 0 |
| 3 | External | `0x1006` | Not currently generated by a modeled peripheral |
| 4 | UART | `0x1008` | A finished link-port transmit or receive (`uart.rs`) |
| 5 | LCD controller | `0x100E` | Vblank |
| 6 | Timer 1 | `0x1012` | Timer 1 |
| 7 | Clock timer | `0x1016` | Clock timer |
| 8 | PIO | `0x101A` | Not currently generated by a modeled peripheral |
| 9 | Watchdog | `0x101C` | Not currently modeled |
| 10 | NMI | `0x101E` | Not currently generated by a modeled peripheral |

For maskable lines, the CPU checks the interrupt-enable registers and the
current priority level in `PS0`, as well as the global interrupt enable in
`PS1`. Interrupt entry pushes the current PC and status, clears the global
interrupt-enable bit, then reads the vector address. Requests from modeled
peripherals are collected by the bus and delivered to the CPU after each
machine step.

## 5. Memory map and cartridge banking

### 5.1 CPU address map

| Address range | Size | Read behavior | Write behavior |
|---|---:|---|---|
| `0x0000–0x03FF` | 1 KiB | On-chip RAM/register mirror | On-chip RAM and I/O side effects |
| `0x0400–0x0FFF` | 3 KiB | Returns zero | Ignored |
| `0x1000–0x1FFF` | 4 KiB | Internal BIOS | Ignored |
| `0x2000–0x3FFF` | 8 KiB | MMU bank 1 | Ignored |
| `0x4000–0x5FFF` | 8 KiB | MMU bank 2 | Ignored |
| `0x6000–0x7FFF` | 8 KiB | MMU bank 3 | Ignored |
| `0x8000–0x9FFF` | 8 KiB | MMU bank 4 | Ignored |
| `0xA000–0xDFFF` | 16 KiB | Returns zero (write-only VRAM) | VRAM |
| `0xE000–0xFFFF` | 8 KiB | Extended RAM | Extended RAM |

The on-chip register definitions are centralized in `gc_core::regs`. They
include interrupt control (`IE0/IE1`, `IR0/IR1`), ports (`P0–P3`), system and
CPU controls, MMU (`MMU1–MMU4`), LCD and DMA, sound/serial register locations,
timers, the clock timer, and watchdog registers.

### 5.2 MMU and slots

Each of the four 8 KiB windows is backed by an independent `Bank` selection.
Writing `MMU1–MMU4` maps values below `0x20` to external-kernel banks; values
`0x20` and above map the corresponding cartridge bank if a cartridge is
currently selected and present. The bank offset is the written value shifted
left by 13 bits.

P3 bits 7–6 select slot 0 (`01`) or slot 1 (`10`). Other values deselect the
cartridge. Bank selection does not itself select a slot. If an MMU write asks
for a cartridge bank while none is selected, the previous mapping is preserved.

P3 bits 0–3 are the link port's handshake lines: the console drives DTR on
P3.0 and RTS on P3.1, and reads the far end's DTR on P3.2 (CTS) and its RTS on
P3.3 (DSR). While P3C makes P3.2/P3.3 inputs they read those lines, high with
no cable; the other bits read back the latch (`uart.rs`, `Handshake`).

### 5.3 BIOS image handling

The BIOS loader requires exactly 4 KiB for the internal image and 256 KiB for
the external kernel image. `Bios::find_in_dir` scans files by size, excludes
`.tgc` files, and prefers images with the known-good CRC-32 values when more
than one candidate of a size exists. A non-reference image of the right size
can still be loaded; the CRC is reported as unknown rather than being treated
as a load error.

### 5.4 Cartridge image handling

Accepted cartridge file sizes are 32 KiB, 256 KiB, 512 KiB, 1 MiB, 1.75 MiB,
and 2 MiB. A cartridge is normalized to a 2 MiB ROM buffer before mapping.
Smaller images are mirrored upward to fill the normalized space; a 1.75 MiB
image is loaded at offset `0x40000`, matching the layout used by MAME.

The loader computes the CRC-32 of the original file and searches for the
`TigerDMGC` header at normalized offsets `0` and `0x40000`. The title and
big-endian game ID are parsed; other header interpretations (size code, entry
bank/address, icon fields, and security byte) remain tentative. Header fields
are informational and do not drive cartridge boot execution.

## 6. Peripherals and input

### 6.1 Timers and clock timer

Timer 0 and Timer 1 each have an enable bit, prescaler, and 8-bit upcounter
limit. On overflow, the counter resets and the timer interrupt is requested
when its enable and priority conditions permit. Sharp's manual specifies the
input prescalers as `fCK/2`, `/1024`, `/2048`, `/4096`, `/8192`, `/16384`,
`/32768`, and `/65536`
([SM8521 manual, p. 31](https://datasheet.datasheetarchive.com/originals/library/Datasheet-021/DSA00369121.pdf)).

The emulator clocks both timers and the sound generators (§6.5) from a 5 MHz
peripheral clock, separate from the 5.5296 MHz CPU clock. Selection 0 counts
every peripheral cycle and selections 1-7 every 1024-65536 peripheral cycles
(`TIMER_LIMIT`). Prescale progress is kept in exact integer units: a CPU
cycle adds 3125 and a peripheral cycle is 3456 units.

This clock is fitted to hardware recordings rather than taken from the
manual. Batman and Robin's music (Timer1 selection 1) and its sound-generator
pitches both ran about 2.2 times fast when the selection 1-7 periods and the
SG step were taken as half the divisor in CPU cycles. With the full divisor
they still ran a uniform 1.106 times fast, matching
5.5296 MHz / 5 MHz = 1.106 (a 10 MHz clock divided by two). With the 5 MHz
clock the music's note tick is 0.123 s, as in the recording, and the boot
chord and melody partials are within about 1% of the recording's pitch. The
BIOS speech DAC and Lights Out's title timer use selection 0, so they are
only slowed by the 1.106 factor (boot speech now finishes at about 3.09 s).

The clock timer is still driven by CPU cycles and supports one-second or
sixty-second periods based on its control bits. At each expiration it updates
its counter and requests the clock interrupt.

### 6.2 DMA

DMA is serviced while the CPU is halted. It supports transfers involving VRAM,
extended RAM, the external kernel ROM, or the selected cartridge ROM, with
source/destination page selection, direction/stride, width/height, palette
mapping, and overwrite/transparency control represented by the DMA registers.
On completion, the active bit is cleared and a DMA interrupt is requested.
This models the transfer behavior needed by current compatibility work; it does
not imply every hardware DMA edge case is verified.

By default the whole transfer happens instantly, as in MAME. On real hardware
it takes time, and graphics-heavy games run slower than the instant model.
A hardware recording of Batman and Robin shows about 20 game updates per
second (one every third vblank) and Batman walking about 36 pixels per
second. With the timers too fast (before the peripheral-clock fix) the
emulator ran about 39 updates per second with instant DMA and walked twice as
fast. Batman's game loop is in fact paced by a BIOS software timer counted
down by its Timer1 handler, so with the corrected timer clock it is capped at
about 21 updates per second whatever the DMA model.

`System::set_dma_timing(true)` (CLI `--dma-timing`; desktop **Emulation → Speed** →
**Real-hardware DMA timing**, on by default) models this as bus contention.
The pixels are still copied and the completion interrupt raised at once, but
each transfer adds `DMA_CYCLES_PER_KILOPIXEL` (1000, i.e. 1.0 machine cycle
per pixel) times the block size to an outstanding DMA time. While that time is
outstanding, every instruction executed at main level takes up to twice its
cycles, the extra half paying the time off; halted time pays it off without a
stall. Interrupt handlers (from an accepted interrupt to its `iret`) are not
stalled and pay nothing: charging them let Batman and Robin's PCM handler
starve its game tick, which then re-entered on the same register bank and
corrupted the kernel key queue (see the Batman and Robin design document,
"Hero-select power-off").
Timers, sound
and vblank see the stretched cycles. A CPU overclock divides the transfer time
by the same factor. The outstanding time is capped at one second of machine
cycles. Disabling the setting drops it.

An earlier version delayed the completion interrupt by the transfer time
instead. The BIOS blit routine (kernel `34AE`) masks every interrupt except
DMA and halts until that interrupt, so with latched interrupts a full-screen
blit (about 48,000 cycles, four Timer1 periods in Batman and Robin) held back
Timer1 requests long enough for the next one to arrive while the first was
still being handled. Batman's Timer1 handler (`20:57D0`) re-enables
interrupts and is not re-entrant: the nested copy corrupted its software
timer loop, an expired timer wrapped from 0 to `FFFF`, and gameplay froze
for about 24 minutes. Bus contention keeps the per-blit cost but leaves the
masked window as short as instant DMA.

That short window loses fewer requests than hardware: a masked line latches
one request, so a 24 kHz Timer1 (Fighters MegaMix's sample streamer) loses all
but one during a long blit, and FMM's round timer runs about 13% fast without
it. `System::set_blit_irq_loss(true)` (CLI `--blit-irq-loss`, scenario key
`blit_irq_loss`; experimental and off by default) models the loss without the
delay. An enhancement can also ask for it (`Enhancement::blit_irq_loss`): the
`blit-irq-loss` enhancement does, and FMM's default-on
`fighters-megamix/hardware-round-timer` patch names it, so the model runs for
that cart only (unless the host setting turns it on for all). A blit started with lines masked opens a window of
`BLIT_MASK_CYCLES_PER_KILOPIXEL` (300) machine cycles per 1,000 pixels, in
which each masked timer line (Timer0, Timer1, clock timer) passes its first
request and drops the rest; one-off events such as the UART's are kept
(`bus/blit_mask.rs`). The measurements are in
[hardware-reference-videos.md](hardware-reference-videos.md#follow-up-why-the-fmm-round-timer-runs-fast-2026-12-19).

The cost is an estimate. It was fitted with latched interrupts (§6.2.1), bus
contention and the then too-fast timers to Batman and Robin's gameplay. The
recording shows a scrolling scene with enemies at 2.82-2.94 vblanks per
update; at 1000 the emulator's scenes with two or three enemies ran 2.83-3.16
vblanks per update and the lighter first scene 2.52. An earlier fit of 1500
used only the first scene. (With MAME's dropped interrupts and a delayed
interrupt the first scene needed 1650-2400.) With the corrected timer clock
Batman is Timer1-capped: the first scene gives 54 updates per 150 frames and
a three-enemy scene 104 per 300 with instant DMA, and 54 and 101 with DMA
timing. Batman therefore no longer constrains the cost, and it is now only
weakly constrained. The ROM-backed test `batman_matches_hardware_update_rate`
checks both scenes in both modes. Real DMA may well be faster and the
slowdown come from elsewhere (for example wait states); the model only
redistributes a fitted cost. There is no per-transfer overhead or dependence
on source, palette or transparency. Fighters MegaMix's round timer is now
about 47 frames per tick with DMA timing and 49 with instant DMA, against
about 55 on hardware (it was about 38 before the timer-clock fix); the
blit interrupt-loss model above (on by default for FMM through its patch)
leaves quiet ticks at 47 and stretches busy ones to 55-70, against 46-62 and
about 57 over the first ticks on hardware. Lost
World's text typing now matches hardware (8.83 frames per character against
8-10, with or without that model). The boot sequence was measured before
that fix and has not been re-measured. See
`docs/hardware-reference-videos.md` and `docs/batman-and-robin-design.md`.

#### 6.2.1 Interrupt requests

The SM8521 latches peripheral interrupt requests in `IR0`/`IR1` (manual,
interrupt section): a request stays pending until the CPU accepts it, and
acceptance clears its bit; the BIOS Timer1 handler never clears `IR1` itself.
MAME instead drops a request that cannot be taken at once (interrupts
disabled, priority level too high, or the source masked), and its timer
only raises one when it would be taken immediately. Games mask interrupts
during every DMA blit and inside interrupt handlers, so MAME lost about 30%
of Timer1 interrupts, which pace PCM sound and some game clocks (Fighters
MegaMix's round timer, for example).

By default the emulator latches as the hardware does
(`System::set_irq_latch`): an enabled request in `IR0`/`IR1` wakes HALT; it
is taken, clearing its bit, once the `I` flag and the `PS0` priority level
allow, one vector per instruction, in vector priority order. Watchdog and
non-maskable lines are unchanged. CLI `--mame-irq` restores MAME's behavior.

### 6.3 Controller and stylus

Controller inputs are provided to the core as a 12-bit pressed-button mask.
The host-facing flags are Up, Down, Left, Right, Menu, Pause, Sound, A, B, C,
Power, and D. The Game.com controller lines are active-low and are exposed
through the P1/P2 input mux and P0/P1 reads. Writing P1/P2 latches the
selected lines into P0/P1, and a P0/P1 read re-latches them if host input has
changed since then. This lets Power wake the BIOS auto-off loop, which selects
the Power line once and then only polls P0.

Stylus input is represented as a cell in a 13-column by 10-row grid. Frontends
convert screen coordinates proportionally across the 200 × 160 display. The
selected cell is reflected when software scans the touch grid through the P1
and P2 mux. The physical touch-grid mapping is still tentative. A sustained
touch can be necessary because BIOS code may poll the grid infrequently. The
desktop can display this grid as a frontend-only overlay (Video → Show touch
grid, or F3); it does not affect the emulated framebuffer.

### 6.4 LCD and framebuffer

The framebuffer stores one pen index (`0–4`) per pixel, in row-major screen
order. Rendering reads VRAM in column-major screen order: each of the 200 screen
columns occupies 40 bytes, and each byte contains four vertical 2-bit pixels,
most-significant pixel first.

`LCDC` selects whether the LCD is enabled, which of the two 8 KiB VRAM pages is
displayed, and one of the observed palette mappings. If the LCD is disabled,
the rendered frame is black. The five RGB pen values are:

| Pen | RGB |
|---:|---|
| 0 | `00 00 00` |
| 1 | `0F 4F 2F` |
| 2 | `6F 8F 4F` |
| 3 | `8F CF 8F` |
| 4 | `DF FF 8F` |

The core offers an RGBA8 conversion of the current framebuffer. The CLI
screenshot path writes the same frame as a binary PPM (P6) image.

### 6.5 Sound

SG0/SG1 each play 32 signed 4-bit samples from their 16-byte waveform tables,
low nibble first. Their 12-bit time constants use `(n - 1)` peripheral-clock
cycles (5 MHz, §6.1) per step; n=0/1 is forbidden by the manual and produces
silence here.
The bottom five bits of SG0L/SG1L/SG2L specify attenuation in steps of 1/32.
SGC bit 7 gates output; bits 0-2 enable the generators. SGDA supplies unsigned
8-bit DAC data (128 is the PCM midpoint). By default it is heard only in
exclusive direct-output mode (`SGC & 0x8f == 0x88`), as in MAME and the FPGA
core. Sharp's manual only says the DAC drives the output directly when every
generator is off; whether hardware mutes or mixes it otherwise is unverified
(see [mame-compat.md](mame-compat.md)). With `Audio::set_mix_dac_with_tones`
(the desktop's Sample playback option, on in its Enhanced sound style; `gc-cli run --mix-samples`), or
when an enhancement asks (`Enhancement::mixes_dac_with_tones`, used by
`gc-enhance`'s `music-and-samples` for patches that keep a game's music on
under samples), the DAC is heard whenever bits 7 and 3 are set, mixed with the
enabled generators. Williams Arcade Classics' Defender is the main game it
changes: it streams its sound effects with SG0 on at volume 0.

Overlapping samples (`Audio::set_overlap_samples`, the desktop's Let cut-off
samples finish option; `gc-cli run --overlap-samples`; or an enhancement's
`overlaps_samples`, used by `gc-enhance`'s `music-and-samples` and
`sample-overlap`) are host-only.
After each CPU step, `system/sample_overlap.rs` watches the BIOS sample
player. When BIOS service 33 (play sample, `k05:435B`) reaches its stop of a
busy sample (`k05:4362`), the streamer's state (register bank `0x38`: the
ADPCM context `r1`, pointer `rr2` in the `$6000` window, bank `r4`, end
`rr6`/`r8`; the next level `$B0` and nibble phase `$A8` bit 2) is copied with
the rest of the sample and the BIOS step table (`k02:36D4`). Service 34
(`k02:23D5`) with stop or pause ends the copies. Each check first matches the
BIOS code bytes at those addresses, so other BIOS images and carts with their
own players are left alone. `audio/overlap.rs` decodes each cut sample as
the BIOS decoder does (`k02:358E`, low nibble then high, saturating at 0 and
255), one output every three Timer 1 interrupts at the period in force at the
cut, starting from the DAC value last heard so the hand-over is seamless. At
most three play at once, each for up to about 8 s (32 KiB of sample). A
request for the sample that is playing, within 20 ms of its start (a game
asking for one sound twice at once), is a restart and leaves no ghost, so
the sound is not doubled. They are added to the
speaker signal only (the renderer treats them as a fifth source), with their
starts and ends absorbed like a direct-DAC mode switch. They are not saved in
states and are dropped on reset or state load. A test checks the decoded
output against the BIOS player's own SGDA writes after the boot speech.

SG2 is an experimental 15-bit noise LFSR, seeded with `0x7fff`, shifting right
with XOR feedback from bits 0 and 1. Timing/attenuation are documented but the
noise sequence and reset/enable phase behavior are not. Waveform and noise
phases freeze when disabled. The mixer integrates signal levels over each
48 kHz sample interval and clamps to signed 16-bit PCM; the analog speaker
response is modelled only by the host's Speaker output profile (below).
Register writes are applied at instruction granularity: an instruction's
cycles are mixed with the registers as the instruction left them (the mixing
itself is deferred until a sound register changes, a frame ends or the host
looks, which gives the same samples; see `audio/deferred.rs`), so a write takes effect at the start of its instruction rather than
at its write cycle, at most one instruction (about 2-4 µs, a fifth of an
output sample) early. A stream's writes all come from one instruction in one
routine, so the error is a constant offset, not jitter, and it changes neither
pitch nor sample spacing. Moving writes to their exact cycle would change no
measurable output.
See Sharp's [SM8521 manual, pp. 41-44](https://datasheet.datasheetarchive.com/originals/library/Datasheet-021/DSA00369121.pdf)
and [compatibility limitations](mame-compat.md).

`GameComBus::audio` always advances with machine cycles, even with capture
disabled. Consumers opt into `set_capture(true)` and drain mono PCM samples
with `drain_samples()`. The bounded 100 ms queue counts discarded samples via
`take_dropped_samples()`; frontends report overruns. Desktop playback uses CPAL
(on Linux through ALSA: its `pipewire` device if there is one, else the default)
and CLI `run --audio FILE` streams a WAV without storing the whole recording.
The raw capture retains the centered DAC mapping. For desktop playback,
`drain_speaker_frames()` (or `drain_speaker_samples()`, mono) returns the raw
mix plus a host-only offset. When
direct DAC mode starts or stops, the offset absorbs the level change so the
signal stays continuous. It also absorbs SGDA changes of exactly one code that
arrive less than 256 CPU cycles after the previous change. These are the BIOS
and cartridge anti-pop ramps (`0->128` after entering direct mode, then from
the final sample value down to `0` before leaving), which step every 24-255
cycles; measured sample streams write no faster than every ~626 cycles. The
offset decays toward zero by a factor of e every 4096 output samples (~85 ms),
then the desktop applies an approximate 80 Hz high-pass filter. Without this,
each ramp moved the signal by half of full scale within ~0.5 ms, an audible pop
at the start and end of every sample. The speaker signal may exceed 16-bit
range before filtering. This is not a calibrated analog model. The offset is
not saved in states: on load it restarts at zero, with the DAC mode taken
from the restored control register.
With `Audio::set_smooth_note_edges(true)` (the desktop's Smooth note edges
option, on in its Enhanced sound style; `gc-cli run --audio-speaker
--smooth-note-edges`; off in `Audio`'s default),
the offset also absorbs the step a change of a tone channel's volume or
enable bit makes, at the waveform values current when the change lands. Some
music drivers cut each note to volume 0 and restart the next at full volume
in single writes; Duke Nukem 3D's does so between every note (one 5 ms
sequencer tick at volume 0), and the jump with the waveform away from zero is
a faint pop that hardware produces too. In a 10 s walk in Duke the click
peaks fell about fivefold. Wave RAM writes are not absorbed (Batman and Robin
streams sound through wave RAM), and raw PCM is unchanged.
`Audio::set_render_options` (the desktop's Enhanced and Custom sound styles) replaces
this speaker signal with one from `audio::render`, which keeps the four sources
(SG0, SG1, SG2, DAC) apart: it can integrate over quarter samples and decimate
through a 97-tap Blackman-windowed sinc (band-limited), draw DAC streams as a
Catmull-Rom curve that reaches each value two writes later, glide SG0/SG1 between wave
steps, and pan SG0 left and SG1 right. It takes the speaker model's decisions
(mode switches, ramp steps, sample starts, note edges) and applies them per
source, so it absorbs the same clicks. Splitting spans at sub-sample edges
leaves the integral unchanged, so the raw mix and machine state are identical
with any option.
Future overclocking must advance audio on the peripheral clock, not the boosted
CPU clock.

### 6.6 Incomplete peripherals

Serial communication, watchdog behavior, and several
less-used PIO/peripheral details are not fully implemented. Do not treat
writes to these registers as proof that the corresponding device behavior is
emulated.

## 7. Save-state format

Save states use the `.gcs` extension and version 16 format. They represent the
machine at an instruction boundary and are independent of host frontend state.

The file envelope is little-endian:

| Offset | Size | Contents |
|---:|---:|---|
| 0 | 8 | Magic `GCSTATE\x1A` |
| 8 | 4 | Format version (`16`; `2` to `15` are still read) |
| 12 | 4 | Payload length |
| 16 | variable | Machine identity and serialized snapshot |
| End - 4 | 4 | CRC-32 of the entire preceding file |

The payload records BIOS CRCs, each slot's cartridge file size and CRC, CPU
registers and interrupt state, RAM, VRAM, extended RAM, MMU and selected-slot
state, timers, clock timer, current controller/stylus input, audio generator
phases/positions, LFSR state and partial PCM sample accumulator, the
outstanding timed-DMA bus time, the interrupt nesting depth, cycle/frame
counters, the last completed framebuffer, and (from version 6) two bytes of
launch tracking: whether the BIOS has launched the cartridge and which of
them owns the presented frame. From version 13 these are followed by the
overclock percentage and its sub-cycle remainder (each a `u16`). From version
14 these are followed by the undo log of a draw-only render in progress (a
flag, a `u16` count, then per general-RAM address in ascending order the
address and its oldest recorded value) and a pending blit shift (a flag and
two `i16` pixel offsets, at most 256 each way). The log and shift are restored
only when an enhancement resumes a draw-only render from its section, and
dropped otherwise. From version 15 these are followed by the key-matrix select
lines (the `u16` last written through P1/P2) and the input last latched into
P0/P1 (same encoding as the current input); older states rebuild the select
lines from P1/P2 in RAM and take the current input as latched. From version
16 these are followed by the open blit interrupt-loss window: its remaining
cycles (`u32`, at most the DMA busy limit), then the gated lines and the lines
already passed (`u16` request bits each, timer lines only, passed a subset of
gated); older states load with no window open. From version
12 the machine fields are followed by enhancement sections: a `u8` count, then
per section a `u8`-length tag, a `u32` length and the bytes (Sonic Jam's
physics state, and from version 14 its dispatcher run, enemy motion history
and death arc, is the `sonic-jam` section, and Batman and Robin's high-refresh
run history is the `batman-and-robin` section, layout version 2; each Williams high-refresh game has its own `williams-*` section; Robotron's is `williams-robotron`, or `williams-robotron-hud` for the HUD skip alone). While a patch holds the display, the core adds a `core/display-hold` section: the held routine's `u16` SP and the `u64` frame the hold began, little-endian, 10 bytes, the frame no later than the state's; it is restored only when an inserted cart's patch holds the display. Unknown tags are ignored; the Sonic fields that
versions 7-11 stored after the machine fields are handed to the enhancement
as a `legacy` section. ROM bytes are not embedded. A
load requires the same BIOS CRCs and the same cartridge identity in each slot.
The state reader validates version, length, checksum, machine-state ranges, and
frame/cycle consistency before modifying the running system.

Breakpoints, write-watch ranges, the break-on-unknown setting, and pending
write-watch hits are debugger state, not serialized. On load, debugger
configuration is retained and a pending write-watch hit is cleared. Frontend
pause/run state and key bindings are also outside the core save state.
Audio capture enablement, mute/volume, and host queues are not serialized.
Loading clears queued samples. The DMA timing setting is a host setting, not
serialized, and is kept by a load; a state with outstanding DMA time loaded
with DMA timing off drops that time. The CPU overclock percentage is recorded
(version 13) but a load keeps the running machine's overclock. The sub-cycle
remainder is restored only when the percentages match, and is zero otherwise.
A load also clears a receive-busy flag left by a byte that was arriving on
the link port. Version 2 states (without the
DMA field) load with none. In version 3 the field delayed the DMA interrupt; a
version 3 state with time left loads with the DMA interrupt requested and the
time kept as bus contention. States before version 5 have no interrupt
nesting depth and load at main level. States before version 6 load with an
unknown display owner, so BIOS colour falls back to its menu and logo
signatures until the next reset or main-menu visit. Version 1 states are rejected, since their
missing audio phases would prevent deterministic playback restoration.
Timer prescale state is stored in the units of §6.1. States saved with
earlier CPU-cycle prescaler periods (both the original twice-too-large ones
and the later halved ones) are recognised by their period, and their phase is
scaled proportionally to the new period. This preserves approximate timer
progress, but continued execution uses the corrected timer clock.

The current maximum accepted state file size is 256 KiB; version 6 states are
approximately 58 KiB. Because the format has a version field, future
incompatible changes should use a new version and preserve validation behavior.

## 8. Frontends

### 8.1 Command-line tools

Run commands from the `emulator` workspace directory. Supply the ROM directory
using `GC_ROM_DIR` or the global `--roms <directory>` option. The CLI offers:

| Command | Purpose |
|---|---|
| `bios` | Load and report the internal and external BIOS CRCs |
| `info <cart>` | Report a cartridge's size, CRC, and recognized header |
| `scan [dir]` | List recognized `.tgc`/`.bin` cartridge files in a directory |
| `disasm <source>` | Linear disassembly of `internal`, `kernel`, or a cartridge image |
| `run` | Headless execution for a frame count, with optional input, breakpoints, screenshot, and state files |
| `trace` | Instruction-level trace, optional write watches, input scripts, and state files |
| `state <file>` | Validate and summarize a state without loading it into a running system |

Examples:

```powershell
$env:GC_ROM_DIR = (Resolve-Path ..\Roms).Path
cargo run -p gc-cli -- bios
cargo run -p gc-cli -- info "..\Roms\Lights Out (1997) (71-735).tgc"
cargo run -p gc-cli -- run --cart "..\Roms\Lights Out (1997) (71-735).tgc" --frames 1200
cargo run -p gc-cli -- run --cart "..\Roms\Lights Out (1997) (71-735).tgc" --frames 1800 --tap 1200:30:40:60 --screenshot lights-out.ppm
cargo run -p gc-cli -- trace --steps 100000 --from-frame 100 --out trace.txt
```

`run` and `trace` accept scripted button events in
`FRAME:BUTTON[:FRAMES]` form and stylus events in
`FRAME:X:Y[:FRAMES]` form, where coordinates are pixels within the 200 × 160
display. Frame indices are relative to the starting state; `run --frames N`
counts vblank boundaries after that state, so the first frame can be partial.
When scripted input is applied, it replaces restored input. Full option details
are available via `gc-cli --help` and `gc-cli <command> --help`.

### 8.2 Desktop application

The desktop application starts with the open BIOS if the user chose it, else
the images in `GC_ROM_DIR` (or the repository's `Roms` folder), else the files
last used, else the open BIOS, which is built in. Chosen files that no longer
load are reported, not replaced. It can load/eject a
cartridge, display a scaled 200 × 160 framebuffer, accept keyboard, stylus and
gamepad input (through `gilrs`), and expose CPU registers,
disassembly, step/run/pause/reset controls, and breakpoints. By default the window shows only the menu bar, the screen and
the status bar; the debugger, cartridge slots, run controls and inspection
tools appear under Tools > Developer mode (`developer_mode=`).

The screen's look is saved in `desktop.txt` and written only when it differs from
the default: `screen_filter=pixels|sharp-bilinear|soft|smooth-edges`,
`brightness=` (-50 to 50), `contrast=` (50 to 150), `gamma=` (50 to 200),
`lcd_grid=true`, `lcd_ghosting=subtle|hardware`, `device_frame=true` and
`transitions=false`. These affect only the on-screen texture and frame, never
the framebuffer, screenshots or save-state previews.

Default Game.com-to-key mappings are:

| Game.com control | Default desktop input |
|---|---|
| Direction pad | Arrow keys |
| A / B / C / D | Z / X / A / S |
| Menu / Pause / Sound / Power | Enter / Space / M / P |
| Stylus | Hold left mouse button over the screen |
| Run/pause | F5 |
| Single-step (Developer mode) | F10 |
| Reset | F2 |
| Save/load selected state slot | F6 / F9 |
| Open the Colourizer | F7 |
| Fullscreen (Esc leaves) | F11 or Alt+Enter |
| Fast-forward (while held; keyboard typing off) | ` (backtick) |
| Slow motion on/off | F1 |
| Pause and advance one frame | F12 |

Gamepads use a positional default layout (D-pad or left stick for directions,
the face buttons for A-D, Start for Pause, Select for Menu, LB for Sound, and
Power unbound). The right stick moves a stylus cursor, and RB/R1/R or the
right-stick press taps it unless bound to a console control. The right trigger
fast-forwards while held and the left trigger toggles slow motion. Pad input is
read only while the window is focused and the game is shown.

Bindings can be changed through the controls UI, where each control has a
key and a controller column. Controller bindings are saved in `gamepad.txt`.
A game can have its own bindings in `profiles/<CRC32>/`, keyed by the CRC-32 of
its unpatched cartridge file. Tab is reserved for interface
navigation, F2/F3/F5/F10 for debugger and display actions, F6/F9 for save states, F7 for the
Colourizer, F11 for fullscreen, and the backtick key, F1 and F12 for game speed. Help > Keyboard shortcuts lists the
shortcuts and can save a printable HTML page. Key handling, menu shortcut text,
that window and the tooltips all read one table in `hotkeys.rs`. The app has nine
per-game state slots, a File > Save states window with thumbnails, and file-based save/load. Slot files are grouped by cartridge title and CRC under a
`states` directory adjacent to the keyboard-settings location.

The **Emulation > Launch cartridge** action (and the **Launch cart** run
control in Developer mode) holds the stylus over the BIOS Cartridge icon for
one emulated second. This should be used after the BIOS main menu appears;
launch attempts before the menu is ready or short taps can be missed.

Keyboard settings are saved immediately in the platform's application
configuration directory. On Windows this is
`%APPDATA%\COMplete\controls.txt`; on macOS it is
`~/Library/Application Support/COMplete/controls.txt`; on Linux it is
`$XDG_CONFIG_HOME/complete-gamecom/controls.txt`, or
`~/.config/complete-gamecom/controls.txt` when the variable is unset or not
absolute. Controller bindings are in `gamepad.txt` in the same folder, and
per-game profiles in `profiles/<CRC32>/`. Keyboard, gamepad and stylus game
input is disabled while controls are being edited or a UI widget has keyboard
focus.

The game library keeps its play log (favourites, last played, play frames per
cartridge CRC-32) in `library.txt` beside `desktop.txt`, and its pictures in
`library/thumbnails/<CRC>.png` and `library/covers/<CRC>.png`, with
`library/thumbnails/<CRC>.failed.txt` marking carts whose thumbnail failed. The
library folder is the `library_folder=` line in `desktop.txt`. The thumbnail
worker runs on its own thread and boots each cartridge on a separate machine, so
it does not touch the running session.

## 9. Debugging and observability

The core supports PC breakpoints, an optional stop on unknown opcodes, and
inclusive address-range write watches. A write watch records the first matching
address/value and causes `run_until` to stop. The CLI trace can print execution
state, omit or include halted slices, begin printing at a PC/frame/step offset,
filter output to watched writes, or stop on a watched range.

The trace line includes cycle position, decoded instruction or halted status,
`PS0`, flags, stack pointer, and the 16 active byte registers. Interrupt
vectors are printed as separate trace events. This is intended to facilitate
comparison with MAME and investigation of divergence; it is not a bus-cycle
trace.

## 10. Current compatibility status and limitations

- The known BIOS reaches the Tiger logo and main menu. The ROM-backed test
  checks the main-menu pen-index framebuffer CRC at frame 1200.
- Cartridge entry has been observed with all locally available cartridge
  images when the Cartridge icon is held from the BIOS menu. Regression
  coverage also checks selected cartridge-entry/game states; it does not
  establish complete gameplay compatibility.
- Instruction behavior and cycle counts are aimed at the MAME SM8500 core, not
  independently verified physical silicon behavior.
- Unknown opcodes are surfaced rather than silently treated as fully
  understood.
- Vblank is instruction-boundary scheduled and not sub-instruction accurate.
- Touch-grid mapping is proportional and still tentative.
- Sound output, serial communication, watchdog behavior, and some peripheral
  edge cases are incomplete.
- Header fields besides title and game ID are tentative and should not be used
  as authoritative cartridge metadata.

When investigating a mismatch, preserve a small reproducible trace and record
the specific observation in `docs/mame-compat.md` before changing compatibility
behavior. Avoid treating a successful BIOS boot or cartridge launch as proof
that a whole game is playable.

## 11. Build, run, and test

From the `emulator` directory:

```powershell
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo run -p gc-cli -- --help
cargo run -p gc-desktop
```

ROM-backed integration coverage requires the BIOS and cartridge images. The
test locates images through `GC_ROM_DIR` or the workspace's sibling `Roms`
directory; it skips when the required BIOS files are absent. When available,
the regression verifies the known BIOS identity, reaches frame 1200, checks a
framebuffer CRC, and confirms that restoring a mid-boot state produces the
same resulting state.

The source layout is:

```text
crates/
  gc-core/
    src/
      audio/          Wavetable, experimental noise, DAC and PCM generation
                      (mod.rs); speaker.rs: host-only de-popping speaker
                      model; render.rs: optional enhanced rendering;
                      overlap.rs: host-only finishing of cut-off samples
      bios.rs         BIOS loading and identity, default ROM directory
      bus/            Address map, MMU, ports (mod.rs); DMA, timers, input;
                      blit_mask.rs: blit interrupt loss (opt-in);
                      probes.rs: host-only watches, logs, traces, undo
      cart.rs         Cartridge validation, normalization, header parsing
      crc32.rs        CRC-32 helper
      file.rs         Size-capped reads of files the user opens
      cpu/            SM8500 decode, execution, disassembly, tests
      enhance.rs      Enhancement trait, hook context, registry, state sections
      graphics_trace.rs Per-frame DMA and CPU VRAM write trace (debug viewer)
      lcd.rs          LCD pens and VRAM scan-out to the framebuffer
      patches.rs      Patch type (ROM edits, display holds, enhancement id) and applying it
      presentation.rs Frame ownership, BIOS menu signature, LCD palette
      regs.rs         On-chip register addresses and names
      savestate.rs    Versioned state serialization
      savestate/      parse.rs (reading and validating a state)
      system.rs       System (host layer) over Machine; stepping, timing, rendering
      system/         access.rs (accessors, debugging hooks), diagnostics.rs (tracing, profiler),
                      enhancements.rs (building enhancements, what they ask of the machine),
                      sample_overlap.rs (watching the BIOS sample player for cuts),
                      boot_shortcut.rs (redirects through the BIOS boot a frontend arms),
                      timing.rs (the timing models a host can switch: DMA time, blit
                      interrupt loss, interrupt latching)
  gc-enhance/
    src/
      bios_colour/    BIOS colour scenes, palettes, Solitaire table
      sonic_jam/      Sonic Jam physics, high refresh, ROM hooks (hooks.rs), state section
      detect.rs       Shared frame-recognition helpers
      direct_launch.rs  A launch without intro and menu: the original BIOS's redirects,
                      the open BIOS's settings
      batman.rs       Batman & Robin high refresh
      high_refresh.rs Shared high-refresh technique (draw-only renders, tick clock, GateTimer)
      williams.rs     Williams Arcade Classics high refresh (Defender, Joust, Sinistar)
      williams/       games.rs (per-game specs), state.rs (save-state section)
      robotron.rs     Robotron 60 fps presentation (sprite glide, extra playfield render) and the HUD-skip patch
      robotron/       state.rs (save-state section)
      music_and_samples.rs `music-and-samples`: samples mixed under the music, and cut-off ones finish, for patches that keep music on
      sample_overlap.rs `sample-overlap`: let cut-off samples finish, for patches that rely on it
      patches.rs      Built-in per-cartridge patches (ROM edits, display holds, enhancement ids)
      patches/        sound.rs (the sound patches: Duke's voice and music fixes, overlapping sounds)
      compat.rs       Per-cartridge compatibility database
  gc-host/
    src/
      link/           LinkPeer, LinkPort; modem, mock online service, Web Link PC, cable.rs (two consoles), net.rs (link play over TCP)
      typing.rs       On-screen keyboard typing; typing/profiles.rs (one profile per keyboard)
      softpatch.rs    IPS/BPS soft patches
      audio_output.rs Host audio output stages
      png.rs          PNG encoder
      cheats.rs       Cheat definitions, file format and built-in list
      colour_pack.rs  Colour packs (a Colouriser applied through provenance tags)
      colour_pack/    text.rs (the pack text format: read, parse, write), tests.rs
      sprite_frames.rs Sprite-frame sheets for colour pack editing
  gc-link/
    src/
      protocol.rs     Link-play event protocol (version 3) and its byte-at-a-time decoder
      adapter.rs      Hardware adapter logic (Adapter) behind the Board trait
  gc-cli/
    src/
      main.rs         Command list and dispatch
      args.rs         Shared argument types and parsers
      harness.rs      System setup and scripted input
      fixture.rs      Cached boot fixtures for scenarios
      roms.rs         ROM-folder cart list by CRC32
      cmd/            One module per subcommand (run, trace, check, smoke, ...)
  gc-desktop/
    src/
      main.rs         DesktopApp, construction, entry point
      app_state.rs    DesktopApp sub-states (Session, Input, Display, ...), ConfigFile
      preferences.rs  File > Preferences window: seven pages, search, Restore defaults
      setting_widgets.rs One widget per setting, shared by the menus and Preferences
      sibling_patch.rs   Patch files beside a cartridge: apply, ask or ignore
      app_log.rs      Release builds: stderr goes to logs/gc-desktop.log
      crash.rs        Panic reports in crashes/, and the offer to open that folder
      instance.rs     One window: a second launch hands its cartridge over
      ui.rs, menus.rs Frame loop, menu bar and menus, debugger panel (Developer mode)
      fullscreen.rs   Borderless fullscreen, bar overlay, cursor hiding
      presentation.rs Output stage: filters, picture, LCD grid and ghosting, fades
      screen_frame.rs Device frame around the screen, eased screen moves
      player_status.rs Status bar cart name and state icons, paused overlay, pause in background
      bios_source.rs  The built-in open BIOS, startup lookup, BIOS file dialogs
      session.rs      BIOS install, cartridge slots, auto-launch; session/states.rs: state slots
      toast.rs        Toast notifications (bottom-right, click-through, fading by kind)
      explain.rs      Plain-language BIOS, cartridge and save-state errors with a next step
      welcome.rs      First-run welcome guide (BIOS, games folder, controls)
      state_picker.rs File > Save states window: slot cards with thumbnails and times
      library/        Game library (File > Game library, Ctrl+L): mod.rs (cart list, play
                      log, search and sort), view.rs (home screen, launch, pausing,
                      play time), thumbs.rs (thumbnail worker, box art PNGs)
      cart_panel.rs   Cartridge slot panel (Developer mode), patches, cheats
      cart_start.rs   The startup choice: BIOS menu, auto-launch or boot straight into the game
      input.rs, controls.rs  Input bindings, controls window, stylus
      gamepad.rs      Game controllers (gilrs): pad bindings (gamepad.txt), default layout, stylus cursor
      input_profile.rs Per-game key and controller bindings (profiles/<CRC32>/)
      hotkeys.rs      The Hotkey table (keys, menu text, tooltips); Help > Keyboard shortcuts window and printable HTML page
      theme.rs        Handheld LCD theme (dark/light), fonts, icons
      about.rs        Help > About dialog
      whats_new.rs    Help > What's new (the repository's CHANGELOG.md, built in)
      version.rs      Release version numbers and their order
      update_check.rs Checking GitHub for a newer release (daily if agreed, and Help > Check for updates)
      input_indicator.rs  Status bar input indicator
      memory_viewer/  Memory viewer window and heat map
      tests/          App tests per feature
fuzz/                 Parser fuzzing (own workspace; see "Fuzzing" below)
docs/
  hardware.md         Concise hardware/map summary
  mame-compat.md      Compatibility choices and known divergences
  technical-reference.md
```

### Fuzzing

`fuzz/` fuzzes the parsers of files a user opens: save states
(`savestate::inspect` and `System::load_state`), IPS and BPS patches
(`softpatch::apply`), colour packs (`ColourPack::parse`), cheats
(`cheats::parse`) and patch definition files (`patch_defs::parse`). The `link`
target feeds arbitrary bytes to a joining link-port adapter (`gc_link::adapter`).
It is
its own workspace, so normal builds never compile it; fullcheck builds and
lints it so it keeps compiling.

CI runs every target for 30 seconds on each push. Run every target for 5 minutes
before each release (and after changing a parser), from `emulator/`:

```sh
cargo build --release --manifest-path fuzz/Cargo.toml
for t in savestate softpatch colour_pack cheats patch_defs link; do
  fuzz/target/release/gc-fuzz run $t --seconds 300 &
done; wait
```

`gc-fuzz` is a mutation fuzzer in stable Rust, so it runs on windows-gnu. It
starts from seeds built in `fuzz/src/lib.rs` plus any files in
`fuzz/corpus/<target>/`, and keeps inputs that reach a new outcome. The
targets also try each input with its CRC32 made right, so mutations get past
the checksums of save states and BPS patches. Its release profile keeps
overflow checks and debug assertions, so an overflow counts as a crash. A
crash writes the input to `fuzz/artifacts/<target>/crash-<crc>.bin`;
`gc-fuzz repro <target> <file>` runs it again. Turn every crash into a unit
test beside the parser before fixing it.

Where nightly Rust and libFuzzer work (Linux or macOS), the same targets run
under cargo-fuzz with coverage guidance:
`cargo +nightly fuzz run <target> --fuzz-dir fuzz --features libfuzzer`.

See also [hardware.md](hardware.md) for a concise map, and
[mame-compat.md](mame-compat.md) for compatibility-specific notes.
