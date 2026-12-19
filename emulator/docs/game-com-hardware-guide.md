# The Game.com, under the hood

A semi-technical guide to how Tiger's Game.com (1997) works inside. It is
written for people who are comfortable with the idea of "a CPU reading
memory" but have not necessarily programmed a console before. Each new term
is explained the first time it appears, in a short *Term:* note.

Most of what follows comes from Sharp's SM8521 datasheet, MAME's driver,
the MiSTer/Pocket FPGA core, and measurements made while building the
COMplete emulator. Where something is a best guess rather than confirmed,
it says so. For the full detail, see [technical-reference.md](technical-reference.md),
[hardware.md](hardware.md) and [bios-map.md](bios-map.md).

---

## 1. The big picture

| Part | What it is |
|---|---|
| CPU | Sharp SM8521, an 8-bit microcontroller, at 5.5296 MHz |
| Screen | 200 × 160 pixels, 4 shades of grey-green, with a touch screen |
| Graphics | A built-in **blitter** (no sprites, no tile maps) |
| Sound | Two wavetable channels, one noise channel, one 8-bit sample DAC |
| RAM | 1 KiB on-chip, 8 KiB extended RAM, 16 KiB video RAM |
| ROM | 4 KiB inside the CPU, 256 KiB "kernel" BIOS chip, plus cartridges |
| Cartridges | Two slots |
| Link port | A serial port for cables and the Internet modem |

> *Term: microcontroller.* A CPU with memory, timers, sound and other
> hardware built onto the same chip. The SM8521 is one: almost everything in
> this guide (the blitter, the sound, the timers) lives inside it.

> *Term: KiB / MiB.* Kibibyte (1,024 bytes) and mebibyte (1,024 KiB). A
> 2 MiB cartridge holds 2,097,152 bytes.

> *Term: MHz.* Millions of clock ticks per second. At 5.5296 MHz the CPU gets
> about 92,500 ticks per frame of video, and most instructions take several
> ticks, which is not a lot.

---

## 2. The CPU: Sharp SM8521

The SM8521 runs the **SM8500** instruction set. It is an 8-bit CPU: it
works on one byte at a time, though it can pair bytes into 16-bit words.

> *Term: instruction set.* The list of operations a CPU understands
> ("add these two numbers", "jump to this address", "load this byte").
> Programs are long sequences of these, stored as bytes.

### Registers

Instead of a handful of fixed registers, the SM8500 keeps its working
registers **in RAM**. Sixteen byte registers, `r0`–`r15`, sit in a window of
on-chip RAM, and a control register (`PS0`) chooses where that window
starts. Changing `PS0` swaps in a fresh set of registers in one step, which
is handy for interrupt handlers.

> *Term: register.* A tiny, very fast storage slot the CPU works on
> directly. "Add r1 to r2" is much quicker than "add the byte at address
> X to the byte at address Y".

> *Term: register bank.* One set of `r0`–`r15`. Switching banks means the
> code that was interrupted keeps its values untouched in the old bank.

Pairs of registers combine into 16-bit words: `rr0` is `r0` + `r1`,
`rr2` is `r2` + `r3`, and so on.

### Flags and the stack

A status register (`PS1`) holds **flags**, single bits the CPU sets after
each operation: carry, zero, sign, overflow, and the master interrupt enable.

> *Term: flag.* A yes/no bit recording something about the last result,
> such as "the answer was zero". Conditional jumps test flags.

The **stack** is held in RAM; the BIOS keeps it at the top of on-chip RAM.
The stack pointer can be 8 or 16 bits wide, depending on a bit in the `SYS`
register.

> *Term: stack.* A last-in, first-out pile of bytes. Calling a subroutine
> pushes the return address on it; returning pops it off.

### HALT

`HALT` stops the CPU until an interrupt arrives. Games use it to wait for
the next frame or for a blit to finish, and it saves battery.

---

## 3. Memory map

The CPU can see 64 KiB of addresses at once (`0x0000`–`0xFFFF`).

> *Term: address / hexadecimal.* Every byte the CPU can reach has a number,
> its address. These are written in hexadecimal (base 16, digits 0–9 then
> A–F) with a `0x` prefix: `0x2000` is 8,192.

> *Term: memory map.* Which addresses lead to which piece of hardware.
> Reading `0xE000` and reading `0x2000` reach completely different chips.

| Address | Size | What is there |
|---|---:|---|
| `0000–03FF` | 1 KiB | On-chip RAM, including the hardware registers |
| `0400–0FFF` | 3 KiB | Nothing (reads as 0) |
| `1000–1FFF` | 4 KiB | Internal ROM inside the CPU |
| `2000–3FFF` | 8 KiB | Bank window 1 |
| `4000–5FFF` | 8 KiB | Bank window 2 |
| `6000–7FFF` | 8 KiB | Bank window 3 |
| `8000–9FFF` | 8 KiB | Bank window 4 |
| `A000–DFFF` | 16 KiB | Video RAM (write-only: reads return 0) |
| `E000–FFFF` | 8 KiB | Extended RAM |

> *Term: RAM / ROM.* RAM is working memory that can be read and written,
> and is lost when the power goes. ROM is read-only: the BIOS and the game
> code on cartridges.

### Hardware registers

Addresses `0x10`–`0x7F` are not plain memory. Each one controls a piece of
hardware: writing to `LCDC` (`0x30`) changes the screen, writing to `DMC`
(`0x34`) starts a blit, and so on. These are called **I/O registers**.

> *Term: I/O register (memory-mapped I/O).* A hardware control that looks
> like an ordinary memory address. The program "talks" to the sound chip by
> writing bytes to its addresses.

### Banking: fitting 2 MiB through 32 KiB

A cartridge can hold up to 2 MiB, but the CPU only has 32 KiB of address
space set aside for ROM (four 8 KiB windows). The **MMU** registers
(`MMU1`–`MMU4`) choose which 8 KiB slice of ROM appears in each window.

> *Term: bank switching.* Showing a different chunk of a big ROM through a
> small window by writing a bank number to a register. Like turning to a
> different page of a book that is too big to open flat.

> *Term: MMU (memory management unit).* Here, just the four bank registers.

- Bank numbers below `0x20` pick a slice of the 256 KiB kernel BIOS.
- Bank numbers `0x20` and above pick a slice of the selected cartridge.

Which of the two cartridge slots is "selected" is set separately, by bits
6–7 of port `P3`. Choosing a bank does not choose the slot.

---

## 4. The BIOS

The Game.com has two BIOS ROMs:

- **Internal ROM** (4 KiB, inside the CPU). Only about 130 bytes are used:
  the interrupt vectors and a startup stub that checks the kernel chip is
  genuine before jumping into it.
- **Kernel** (256 KiB, a separate chip). The actual operating system: the
  boot animation and speech, the touch-screen menu, the built-in apps
  (Calculator, Phone Book, Calendar, Solitaire, High Score), the clock, and a
  library of services games call.

> *Term: BIOS.* Built-in software that starts the machine and offers common
> routines to programs. On the Game.com it is more like a small operating
> system.

> *Term: interrupt vector.* A fixed address the CPU jumps to when a
> particular interrupt happens. The table of these is the vector table.

### How games use it

A cartridge is launched like one of the built-in apps: the kernel calls into
the cart and passes it a message (start, handle an event, exit). Games then
call back into the BIOS through a **system-call gate**: they put a service
number in a register and jump to one fixed kernel address, which looks the
number up in a table of 133 entries. Services include drawing (blits, page
flips), sound, input, timers, the link port and the high-score store.

> *Term: system call.* Asking the operating system to do something for you
> by number, rather than calling its code directly. It lets the BIOS move its
> code around without breaking games.

The kernel also keeps the real-time clock, runs eight software timers off a
hardware timer, and powers the console off after a period of inactivity.

---

## 5. Video

### The screen

The LCD is 200 pixels wide and 160 high. Each pixel is one of 4 shades,
so it needs 2 bits.

> *Term: bpp (bits per pixel).* How many bits describe one pixel. 2 bpp
> gives 4 possible values (00, 01, 10, 11). The Game.com is a 2 bpp machine.

> *Term: LCD.* Liquid crystal display: the screen. It has no backlight, so
> it relies on ambient light.

The screen redraws about **59.73 times a second**. Each redraw is a
**frame**, and at the end of each one the LCD raises an interrupt
(**vblank**).

> *Term: vblank (vertical blank).* The moment between one frame being shown
> and the next. Games use it as a heartbeat: "wait for vblank, then update".

### Video RAM

Video RAM (**VRAM**) is 16 KiB, split into two 8 KiB **pages**. Either page
can be the one on screen (chosen by a bit in `LCDC`), so a game can draw the
next frame in the hidden page and then swap.

> *Term: VRAM.* Memory that holds the picture. Whatever is in the displayed
> page is what the LCD shows.

> *Term: double buffering / page flip.* Drawing into a hidden page, then
> switching which page is displayed. The player never sees a half-drawn
> frame.

The CPU can **write** VRAM but not **read** it: reads return 0. To copy
pixels already on screen, a game has to use the blitter.

### The odd layout: columns, not rows

Most consoles store the picture row by row, left to right. The Game.com
stores it **column by column**. Each 40-byte line of VRAM is one screen
column (40 bytes × 4 pixels = 160 pixels tall), and 200 of them make up the
screen. Inside each byte, the four pixels run top to bottom, highest bits
first.

This matters when reading game code or the blitter's registers: what the
hardware calls "X" runs *down* the screen, and "Y" runs across it.

### Shades and palettes

Each 2-bit pixel is a **pen** number from 0 to 3. Bits 4–5 of `LCDC` choose
one of a few mappings from pens to the shades the LCD can show (the LCD has
five levels, from black to the palest green, and each mapping uses four of
them). In every mapping pen 0 is the palest shade and pen 3 is black, so a
blank screen is all pen 0.

> *Term: palette.* A lookup table from pixel values to actual colours or
> shades. Changing the palette changes how existing pixels look without
> redrawing them.

No hardware sprites, no tile maps and no scrolling registers. Everything on
screen is put there by the blitter (or by the CPU writing VRAM directly).

> *Term: sprite / tile map.* Features of consoles like the Game Boy or NES:
> the hardware draws small moving images (sprites) and a grid of reusable
> 8×8 pictures (tiles) by itself every frame. The Game.com has neither, so
> games redraw what changed themselves.

---

## 6. The blitter (DMA)

The SM8521's **DMA** unit is a 2 bpp **blitter**. It is the Game.com's
whole graphics engine.

> *Term: DMA (direct memory access).* Hardware that copies memory without
> the CPU moving each byte itself.

> *Term: blitter / blit.* A DMA unit that copies **rectangles of pixels**
> rather than plain runs of bytes, often with extras like transparency. One
> such copy is a blit ("block image transfer").

### What it can copy

| From | To |
|---|---|
| VRAM | VRAM |
| Cartridge or kernel ROM | VRAM |
| Extended RAM | VRAM |
| VRAM | Extended RAM |

Copying from ROM is how most graphics get on screen: the art is stored on
the cartridge in the same 2 bpp format and blitted straight to VRAM.

### Doing a blit

1. **Set up the registers:**

   | Register | Meaning |
   |---|---|
   | `DMX1`, `DMY1` | Source position |
   | `DMX2`, `DMY2` | Destination position |
   | `DMDX`, `DMDY` | Width and height, minus one |
   | `DMPL` | Palette: what each source pen becomes |
   | `DMVP` | Which VRAM page is source and which is destination |
   | `DMBR` | Which ROM bank to read, for ROM copies |

2. **Write `DMC`** (the control register) to start:
   - bit 7: go
   - bits 1–2: which of the four copy types above
   - bit 0: overwrite. When it is off, pen 0 is **transparent**.
   - bit 3: read each source line backwards (mirror)
   - bit 4: walk the source lines in reverse (flip the other way)

   > *Term: transparency.* Skipping pixels of one value so the background
   > shows through. With overwrite off, a character's pen-0 pixels are not
   > drawn, so it does not carry a box around it.

3. **`HALT`.** The CPU stops while the copy runs.
4. When it finishes, `DMC` bit 7 clears and a **DMA interrupt** wakes the CPU.

### The palette trick

`DMPL` remaps pens during the copy: each 2-bit source pen goes through a
4-entry lookup before it is written. The same ROM graphic can be drawn
lighter, darker, inverted or as a solid silhouette at no extra cost.

### Cost

Blits are not free. While one runs the CPU is stalled, and big blits (a
full-screen redraw is 32,000 pixels) take a noticeable slice of the frame.
That is why many Game.com games update at 15–30 frames a second rather than
60. Exact blitter timing has not been measured on hardware; COMplete uses a
fitted estimate of about one CPU cycle per pixel.

---

## 7. Interrupts

> *Term: interrupt.* A signal that makes the CPU pause what it is doing,
> run a short handler routine, and then carry on. It is how hardware says
> "something happened" without the program constantly checking.

> *Term: IRQ.* Interrupt request: one such signal.

The SM8521 has eleven interrupt sources. The ones that matter:

| Source | When it fires | Used for |
|---|---|---|
| DMA | A blit finishes | Waking the CPU after a blit |
| Timer 0 | Timer 0 counts up to its limit | The link port's baud clock |
| Timer 1 | Timer 1 counts up to its limit | The BIOS's system tick, sample playback |
| LCD | Each vblank | Frame timing |
| Clock timer | Every second (or minute) | The real-time clock |
| UART | A link-port byte is sent or received | Serial communication |

Each source can be enabled or masked (`IE0`/`IE1`), and pending requests
are recorded in `IR0`/`IR1`.

> *Term: masking.* Temporarily ignoring an interrupt. Its request is kept
> (latched) and handled once it is unmasked.

The internal ROM's vectors all point into the kernel, and the kernel jumps
on through a small table in RAM. Games take over an interrupt by editing
that RAM table rather than touching ROM.

---

## 8. Timers

Two general-purpose **timers** (Timer 0 and Timer 1) count up and raise an
interrupt when they reach a programmed limit, then start again.

> *Term: timer.* Hardware that counts clock ticks and signals at a set
> interval, like a kitchen timer that resets itself.

> *Term: prescaler.* A divider in front of a timer. It lets the timer count
> every tick, or only every 1,024th, 2,048th ... 65,536th tick, so it can
> measure both short and long intervals.

The **clock timer** is a third, slow timer that ticks once a second (or a
minute) and drives the real-time clock the BIOS shows in its menu. A
**watchdog** timer also exists; it would reset a crashed program, but games
don't seem to rely on it.

> *Term: watchdog.* A timer that resets the machine unless the program
> regularly "pets" it, as a safety net against hangs.

The timers and sound run from a **5 MHz** clock, slightly slower than the
CPU's 5.5296 MHz. The datasheet does not say so; it was found by matching
music recorded from a real console.

---

## 9. Sound

Four sound sources are built into the SM8521:

- **SG0 and SG1: wavetable channels.** Each plays a 32-step waveform the
  game stores in 16 bytes (4 bits per step). Changing the waveform changes
  the timbre; a 12-bit rate setting changes the pitch, and a 5-bit setting
  the volume.
- **SG2: noise.** A pseudo-random generator for percussion and explosions.
  Its exact sequence on hardware is not yet confirmed.
- **SGDA: the DAC.** An 8-bit value written straight to the speaker. By
  writing new values thousands of times a second (usually from a Timer 1
  interrupt), games play recorded speech and sampled sound. It works only
  when the three generators are switched off.

> *Term: waveform / wavetable.* A waveform is the shape of one cycle of a
> sound wave. A wavetable channel loops a short stored waveform; how fast it
> loops sets the pitch.

> *Term: DAC (digital-to-analogue converter).* Turns a number into a
> voltage for the speaker. Feeding it a stream of numbers plays back a
> recording, which is called PCM.

> *Term: PCM (pulse-code modulation).* Sound stored as a series of samples,
> as in a WAV file. The boot "game.com" voice is PCM through the DAC.

`SGC` is the master sound control: an output enable and an enable bit per
generator.

---

## 10. Input

### Buttons

The pad has Up, Down, Left, Right, A, B, C, D, Menu, Pause, Sound and
Power. They are read through the CPU's **I/O ports** (`P0`–`P3`): the game
writes a selection to one port, then reads which buttons in that group are
down. Buttons are **active-low**.

> *Term: I/O port.* A register whose bits connect to physical pins on the
> chip, used for buttons, the cartridge slot select and link-cable signals.

> *Term: active-low.* A pressed button reads as 0 and a released one as 1,
> the opposite of what you might expect.

> *Term: multiplexing (mux).* Sharing a few wires among many inputs by
> selecting one group at a time, then reading that group.

### Touch screen

The touch screen is read the same way, through the ports, as a grid of
13 columns by 10 rows, rather than exact pixel positions. Games and the BIOS
menu work in grid cells. The exact grid mapping is still being confirmed.

---

## 11. Cartridges

Cartridges plug into either of the two slots and are 32 KiB to 2 MiB. Each
has a header with the text `TigerDMGC`, the game's title and an ID number.
The game's code and graphics both live in ROM, reached through the bank
windows and, for graphics, read directly by the blitter.

Some cartridges have no game in them: the **Internet** cartridge is a modem
terminal, and the **Web Link** cartridge talks to a PC over the link cable.

---

## 12. The link port

The link port is a serial connection driven by the SM8521's **UART**,
with a few extra handshake wires on port `P3`. It carries two-player cable
games, the Internet modem and the PC link.

> *Term: serial / UART.* Serial means sending data one bit at a time over a
> wire. A UART (universal asynchronous receiver-transmitter) is the hardware
> that turns bytes into that bit stream and back.

> *Term: baud rate.* Bits per second on a serial line. The Game.com uses
> Timer 0 to set it.

> *Term: handshake lines.* Extra wires that say "I'm ready" or "wait",
> so one side does not send faster than the other can take.

---

## 13. One frame, start to finish

A typical game frame, putting it all together:

1. The vblank interrupt (or a Timer 1 tick) says it is time for a new frame.
2. The game reads the buttons through the ports and moves things around.
3. It blits the background into the hidden VRAM page (often a copy from
   ROM, or VRAM to VRAM).
4. It blits each character on top, with pen 0 transparent and maybe a
   `DMPL` palette change, `HALT`ing during each blit.
5. It flips `LCDC` so the hidden page is displayed.
6. Meanwhile the Timer 1 interrupt keeps feeding the sound DAC or updating
   the music, and the clock timer keeps the time.

If steps 3–4 take longer than a frame, the game simply misses a vblank or
two, which is why the frame rate drops in busy scenes.

---

## Where to go next

- [technical-reference.md](technical-reference.md): how COMplete models each
  part, with the measurements behind the timing choices.
- [bios-map.md](bios-map.md): the kernel's boot, interrupts, shell and
  system-call table.
- [mame-compat.md](mame-compat.md): where COMplete and MAME differ, and why.
- Sharp's [SM8521 datasheet](https://datasheet.datasheetarchive.com/originals/library/Datasheet-021/DSA00369121.pdf):
  the chip's own documentation (timers, sound, registers).
