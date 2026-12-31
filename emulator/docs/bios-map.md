# BIOS map

What the Game.com BIOS does, worked out from the known pair (internal
CRC32 `A0CEC361`, external kernel CRC32 `E235A589`). It is the starting point
for a clean-room replacement: it records **behaviour and interfaces**, not code.

How it was gathered:

- Reading the boot path, interrupt handlers, main loop and the system-call
  table (`gc-cli disasm internal|kernel`).
- `gc-cli coverage` (see [Tooling](#tooling)): boot to menu; each built-in app
  driven by taps; every button; and all 22 carts for 6000 frames (launch,
  then A / Right / B / Up presses). It records which kernel code ran, every
  entry from and exit to cart code, each system call's number, and what each
  call wrote (hardware registers, kernel RAM, VRAM, extended RAM).
- A static scan of every cart for system-call stubs.

Confidence in the tables: **✓** read in code and seen in the footprint;
**~** likely, from footprint plus partial reading; **?** not identified yet.

## 1. Layout at a glance

| Part | Size | What is in it |
|---|---|---|
| Internal ROM `1000-1FFF` | 4 KiB, 131 bytes used | Interrupt vectors, reset stub, kernel signature check |
| Kernel bank 1 (`0x02000`) | 8 KiB | Code: Calculator and Phone Book apps |
| Kernel bank 2 (`0x04000`) | 8 KiB | Code: core. Copyright header, boot, IRQ dispatch, main loop, system-call gate and table, most service wrappers |
| Kernel bank 3 (`0x06000`) | 8 KiB | Code: Calendar and Solitaire apps, plus some screen effects |
| Kernel bank 4 (`0x08000`) | 8 KiB | Code: High Score and one more app module |
| Kernel bank 5 (`0x0A000`) | 8 KiB | Code: service bodies (input, timers, sound, UART, blit variants, page flip, slot switching, high-score store, dialogs) and the menu's lookup tables |
| Kernel banks 0, 6-31 | 216 KiB | **Never executed.** Data: raw image sheets, RLE-compressed screens and ADPCM sound. See [section 8](#8-data-banks) |

All executed kernel code fits in banks 1-5: about 7,150 distinct instructions
across every run. A replacement needs about 40 KiB of code and its own
assets, not 256 KiB of logic.

Boot maps kernel bank 2 at `2000-3FFF` permanently (MMU1). Services that live
in another bank page it into the `4000-5FFF` window (MMU2) and restore MMU2
on return. Bank 2 starts with `Tiger Electronics Sales Limited` and
`Dot Matrix Game`, and has `Tiger DMG` at `0x402F`.

## 2. Boot

1. **Internal ROM** (reset at `1020`): `di`, clear IE0/IE1, `SYS=46`,
   `SP=03C0`, map kernel banks 2/4/3 into MMU1/MMU2/MMU4. It compares
   `Tiger DMG` at `2000+2F` and checks that bytes `$20F0 + $2580 + $4000` sum
   to zero. On success it jumps to `2054`; on failure it locks up
   (`jmp $105E`).
2. **Kernel cold init** (`2054`): sets the clock (CKC) and `stop`s once,
   configures ports P0-P3, and clears on-chip RAM.
3. **Warm-start check**: if `0120-0123` holds the 4-byte signature, the RAM
   above `0198` is cleared but the **real-time clock is kept**. Otherwise the
   default date and time are written to `0124-0129`. `CLKT=80` starts the
   clock timer.
4. `SP=03FF`, then two bank-5 init routines (`4CE8`, `4F17`).
5. **Every built-in app is initialised**: for app id 1-7, `$0168 = id` and the
   app dispatcher is called with message 3.
6. Timer1 is set to the system tick (`TM1D=18`, `TM1C=81`), with dividers
   `$B5=4` and `$B4=10`. IE1 enables Timer1 and the clock timer. Then `ei` and
   the main loop at `2413`.

The intro (sphere, starburst, flying TIGER, game.com logo and the boot
speech) runs from the main loop as ordinary event handling, not as a
separate program.

## 3. Interrupts

The internal ROM vectors point at kernel stubs. Each stub saves MMU2, maps in
the bank stored for that source, calls the handler address from a **RAM
vector table**, then restores MMU2 and does `iret`. Carts, and the BIOS
itself, retarget interrupts by editing that table.

| Source | ROM vector | RAM vector / bank byte | Default handler |
|---|---|---|---|
| DMA | `1000` | none (bare `iret`) | DMA completion just wakes `halt` |
| Timer0 | `1002` | `0106` / `$A9` | `2953` (`iret`). UART baud clock |
| External | `1006` | `010A` / `$AB` | `2953` |
| UART | `1008` | `0100` / `$A5` | `3D0E`: link-port receive/transmit ring buffers |
| LCDC | `100E` | none | `2953` |
| Timer1 | `1012` | `0102` / `$A6`, with PS0 saved in `$A4` | `35FD`: **system tick** |
| Clock timer | `1016` | `0108` / `$AA` | `219D`: **real-time clock** |
| PIO | `101A` | `0104` / `$A7` | `2953` |
| WDT, NMI | `101C`, `101E` | `010E` / `$B2`, `010C` / `$B3` | `2953` |

Carts' own Timer1 handlers end with `jmp $2142`, the kernel's common
"restore MMU2/PS0 and `iret`" tail. Sonic Jam's speech player is an example.

**System tick** (`35FD`, Timer1):

- Every 4 ticks: key auto-repeat and long-press countdown (`$017F`, flags in
  `$BD`).
- Increments the tick counter at `$0112`.
- Every 10 ticks: decrements the **8 software timers** (3 bytes each at
  `0150-0167`). When a timer expires, it posts event `90+n` to the event
  queue. Timer 7 is the system one: it drives the auto-power-off check
  (service `52`).
- If flags in `$0169` are set, it calls a hook through `@$01AC` (a cart
  per-tick callback).

**Real-time clock** (`219D`, clock timer): counts seconds, minutes and hours
in `0129/0128/0127`, then day, month and year in `0126/0125/0124`. It uses a
days-per-month table at `22A8` and a leap-year test (`2219`).

## 4. Shell: an event-driven app host

The main loop (`2413`) waits for events (`275B`) and dispatches them:

- **Events** are bytes in a ring queue at `0130-014F` (pointers `$B8/$BA`).
  Senders are key/touch scans (service `2F`), timers (`90-97`), the UART
  (`A5`) and carts (direct call `22FA`).
- **Touch regions** come from a table in bank 5 (`4000`, pairs of event →
  app id, `FF` = call a handler address). A match sets **`$0168` = active app**
  and starts the launch animation.
- **App dispatcher** `261C` (also service `7E`) calls the active app with a
  message in r2: `3` init, `1` handle event, `2` exit. Ids:

| `$0168` | Entry | What |
|---|---|---|
| 1 | bank 1 `4B45` | Calculator or Phone Book (both in bank 1) |
| 2 | bank 3 `4EAB` | Calendar or Solitaire (both in bank 3) |
| 3 | bank 1 `4001` | The other bank-1 app |
| 4 | `3EAE` (bank 2) | **Cartridge**: slot selection and launch |
| 5 | bank 4 `45A5` | High Score, or the other bank-4 module |
| 6 | bank 3 `400B` | The other bank-3 app |
| 7 | bank 4 `4001` | The other bank-4 module |

Opening each app in turn gave these code locations: Calculator (bank 1,
about 800 instructions), Phone Book (bank 1, about 500), Calendar (bank 3,
about 700), Solitaire (bank 3, about 800), High Score (bank 4, about 130).
Which id is which in banks 1/3/4 still needs one breakpoint per app.

**Cartridge launch** (`3EAE` → `3F04`): reads cartridge slot info
(`017C-017E`), selects the slot (P3 bits 6-7) and banks, then **calls the
cartridge like a built-in app**, through the vector at `@$017A` (cart
`4020`), with the same r2 message protocol. When the cart returns, control
comes back to the shell (`25F7`/`2601`). Service `6E` does not do that: it
powers the console off.

**Direct launch** (emulator only, `gc_enhance::direct_launch`): entering the
main loop at `2416` instead of `2413` leaves out the intro, and continuing at
`256B` with `$0168 = 4` the first time the loop reaches `241E` starts
Cartridge as a touch on its icon does (the icon's animation, then `25ED`).
The Cartridge application then starts at frame 67 instead of 1265 for a
touch at frame 1200, and all 24 dumps show the same frames from there on.
Going from `2413` straight to `25ED` does not work: `25ED` calls `23D5` with
`r0 = 0`, which rewrites the Timer1 vector (`0102`) from registers that are
still zero before the menu has been set up, and the next tick jumps to `0000`.

**Power**: auto-power-off uses the countdown at `0165-0167` (default `0A00`,
set by services `5D`/`5E`, reset by `52`) and a counter at `$012F` (`5A` or
`96`, service `7F`). Expiry reaches the power-off routine (`26C5`, which loops
on `stop`), as does service `6E`. The Power button wakes it. Homebrew with its own idle timer jumps to
`26C5` after checking its first bytes (`00 00 39 80`); the emulator's
auto-power-off option makes that check fail (`system/auto_power_off.rs`).

Built-in sound effects (key click and others, service `4E`) and the system
dialogs (exit confirmation, likely services `79`/`81`) are also kernel code.

## 5. The cart interface

Carts reach the BIOS in five ways only. Across all 22 carts the coverage run
found **no other kernel entry points**.

1. **System-call gate**: `pushw rr6; mov r7,#N; jmp $20F1`. `20F1` jumps to
   `3D90`, which indexes the 133-entry pointer table at `3DA4` (kernel
   `0x5DA4`), restores rr6 and jumps. Every cart links the same stub library.
   The gate is **not re-entrant**: `3D9A movw $012A, rr6` stores the target
   in RAM and `3DA0 jmp @$012A` jumps through it two instructions later, with
   interrupts enabled. An interrupt in between that calls a service itself
   (the system tick calls `52` when the auto-power-off timer expires)
   overwrites `$012A`, and the interrupted code runs that service instead of
   its own. Wheel of Fortune's title shows it (see its design document).
2. **App entry**: the BIOS calls the cart at `4020` with a message in r2, and
   the cart `ret`urns.
3. **IRQ tail**: `jmp $2142` to return from a cart interrupt handler.
4. **Post event**: `call $22FA` with the event in r0.
5. **RAM conventions**: the vector table `0100-010F` and bank bytes
   `$A5-$B3`, the event queue, the timers and the clock bytes. Some carts read
   or write these directly.

Most calls copy rr8-rr14 into rr0-rr6 on entry: arguments go in r8-r15,
results come back in r0-r3 and carry. They also set `$9D` bit 6 ("in
graphics call") and restore it on return.

Usage: **125 of the 133** numbers appear in at least one cart's stubs. Only
`39-3B` (no-ops in this BIOS) and `60-64` are never referenced. **67** were
actually called during the coverage runs. Deeper play will raise that
number.

### 5.1 System-call table

"Carts" is how many of the 22 carts made the call in the coverage runs.

**Graphics: screen, pages and DMA blits.** Kernel graphics state lives at
`$80-$9F`: cursor `$80/$81`, font/window `$82-$84`, character metrics
`$87-$8A`, blit bank/mode `$89/$93`, page `$94`, colours `$9A/$9B`, flags
`$9C/$9D`, text mode `$9E`, string length `$9F`. Display state is at
`0200-0207`.

| # | Carts | Meaning |
|---|---|---|
| 00 | 22 | ✓ Graphics init: LCD timing (`LCH=07`, `LCV=27`), default palette `DMPL=E4`, clear the pages, reset draw state. Called once at start |
| 01, 02, 2B | 0-2 | ? Drawing primitives (set `$96`/`$97`) |
| 03, 04 | 4 | ~ Rectangle fill/outline in colours r0/r1 (`$9A/$9B`). Uses DMA |
| 05, 07 | 1-3 | ~ Draw string from rr4 (terminated) |
| 06, 08 | 1 | ~ Draw string from rr4, length r6 |
| 09-0C | 1-5 | ~ Draw string or number in colours r0/r1 |
| 0D, 0E | 1-2 | ~ Text cursor on/off (`$9D` bits 5/6, through 67/68) |
| 0F | - | ✓ Set flag `$9D` bit 7 |
| 10 | 2 | ✓ Set text cursor position (`$80/$81`) |
| 11 | 2 | ✓ Set text window/font parameters (`$82-$84`) |
| 12-16 | 0-1 | ~ Character-cell output (put char, new line, clear) |
| 17 | 5 | ~ Draw on the current page (checks `$94`) |
| 18 | 11 | ✓ Set font/text mode (`$9E`, metrics `$87-$8A`, `$0200`) |
| 19 | 9 | ✓ Set text attributes (`$9C` high bits) |
| 1A | 5 | ? Writes an 8-entry table at `01E8-01FF` |
| 1B | 6 | ✓ Fill/clear screen rows (width 200, colour r0) by DMA |
| 1C, 26, 27 | 2-5 | ~ Image blit variants (bank 5) |
| **1D** | 22 | ✓ **Draw image**: the main DMA blit, and the hottest call |
| 1E, 1F | - | ~ Fill with a timed wipe (fill, then delay `0500` through `5E`) |
| 20, 22 | 0-1 | ✓ Blit to page 0 / page 1 explicitly (`DMVP`) |
| 21, 24, 25 | - | ✓ Fill a region with solid colour r3 (0/`55`/`AA`/`FF`). 24/25 are the bank-3 copy |
| 23, 2E | 1-6 | ✓ Blit with a palette override (`DMPL`) |
| 28, 29 | 7-8 | ✓ Blit, mode r7 = 0 / 2 |
| 2A | 1 | ? Text-mode dependent (`$9E`) |
| 2C | 11 | ✓ Set blit transparency (`$93` bit 0) |
| 2D | 1 | ✓ Set ink/draw colour (`$9C` bits 0-1) |
| 53 | - | ✓ Reset palette (`DMPL=E4`) |
| 54, 55 | 3-5 | ✓ Show page 1 / page 0 (`LCDC=F0`/`B0`, `$94`) |
| 56 | 6 | ✓ Large DMA copy that uses extended RAM (screen save/restore or scroll) |
| **57** | 18 | ✓ **Flip display page** (`LCDC` bit 6, `$94`, `$0206`) |
| 58 | 8 | ~ Blit variant (`$93`) |
| 59 | - | ✓ Helper: text cell → pixel coordinates |
| 5A | - | ✓ Toggle cursor blink (`$9D` bit 6) |
| 5B | - | ✓ Select the drawing page from the shown page |
| 5C | - | ✓ Raw DMA rectangle (X1, Y1, DX, DY from registers) |
| 5F | - | ~ Character translation helper |
| 60, 61 | - | ✓ Raw blit with the current DMA state (`34AE`). Masks every interrupt except DMA, then `halt` |
| 62, 63, 69, 6A | - | ? Bank-5 graphics routines |
| 64, 65, 66 | - | ✓ Internal helpers exposed by mistake: draw setup, register-restore epilogue, `$9D` prologue |
| 67, 68 | - | ~ Cursor draw/erase |
| 6B | - | ✓ Draw the standard BIOS background (00, then a fixed copy) |
| 6C, 6D | 4 | ✓ Set `$0206` (page bookkeeping) to 0 / 1 |
| 70-75 | - | ✓ **Draw from the other cartridge slot**: 72 swaps P3 bits 6/7, 73 enables cross-slot mode (`$0207`), 74/75 switch in/out around a blit, 70/71 = 56/1D through the other slot |

**Input and events.**

| # | Carts | Meaning |
|---|---|---|
| **2F** | 23 | ✓ **Get event**: scans keys and touch (P1-P3), then takes from the queue at `0130-014F`. Waits with `halt` when the queue is empty |
| 30 | 19 | ✓ Set which input events are reported (r0 bits → `$BD`) |
| 4F | 6 | ✓ Test the "busy" flag (`$A8` bit 0) |
| 78 | 3 | ✓ Translate a system key code (`88`/`89`/`8A`/`A8`...) |
| 7A | 6 | ✓ Scan the key matrix (raw), and set P3 bit 4 |
| 7B | 6 | ✓ Read raw buttons (P0/P1, inverted) |
| `22FA` | direct | ✓ Post event r0 (carry set if the queue is full) |

**Timers, clock, power.**

| # | Carts | Meaning |
|---|---|---|
| 31 | 11 | ✓ Start a software timer for r0/r1 units (8 slots at `0150`). Returns a handle |
| 32 | 5 | ✓ Stop/query a timer |
| 50 | 7 | ✓ Has timer r0 expired? (consumes its event) |
| 51 | 16 | ✓ Delay: start a timer, then wait for it to expire |
| 35, 36 | 2 | ✓ Get time (h/m/s) / date (y/m/d) |
| 37, 38 | - | ✓ Set time / date (validated, carry on error) |
| 39-3B | - | ✓ No-ops (reserved) |
| 52 | 20 | ✓ Reset the auto-power-off countdown |
| 5D, 5E | - | ✓ Set the auto-power-off timeout (default `0A00` / given) |
| 7C, 7D, 7F | 1-3 | ✓ Auto-power-off enable (`$A8` bit 5) and counter reset (`$012F`) |
| 82, 83 | 4-15 | ✓ Set/clear `$A8` bit 3 (a system enable flag; meaning not confirmed) |
| 84 | - | ~ Run the kernel tick from a cart's Timer1 handler (chains `@$0102`) |

**Sound.**

| # | Carts | Meaning |
|---|---|---|
| 33 | 19 | ✓ Play a sample or speech: installs a Timer1 handler that streams 4-bit ADPCM codes, decoded to 8-bit levels, to the DAC (`SGDA`), paging data in through MMU3 |
| 34 | 7 | ✓ Sound control (r0: stop/pause/resume) |
| 49 | 2 | ~ Multi-function (r1 selects). Touches tone channel 1 and the `$0169` flags |
| 4E | 5 | ✓ Play the built-in click sample, then wait |

**Link port (UART).**

| # | Carts | Meaning |
|---|---|---|
| 3C | 6 | ✓ UART init: baud rate from a table via Timer0, `URTC` |
| 3D | 6 | ✓ Open: ring buffers at `0180+`, pointers `$A0-$A3`/`$AE`, UART interrupt on |
| 3E | 6 | ✓ Reset the transmit buffer |
| 3F | 1 | ✓ Send a byte |
| 40 | 2 | ✓ Receive a byte (carry if none) |
| 41, 42 | - | ✓ Write P3 bits 0-1 / read P3 bits 2-3 (link control/status lines) |

**System, banks, storage.**

| # | Carts | Meaning |
|---|---|---|
| 43, 46 | 1 | ✓ Read a byte from a far address (bank r10, address rr8) through MMU3 |
| 47 | - | ✓ Far-memory copy |
| 44 | - | ✓ Far call (bank r10, address rr8) |
| 45 | 6 | ✓ Map bank r2 into MMU window r0 |
| 48, 4A, 4B | - | ✓ Query system/slot flags (`$0169`) |
| 4C | 20 | ✓ **High score**: find or create this game's record (id rr0) in battery RAM `FC60-FEDF` (10 × 64 bytes) |
| 4D | - | ✓ High score: find a free record |
| 6E | - | ✓ **Power off** (`26B7`): send the active app message 2 (exit), clear `$0169`, silence sound, then the power-off routine: LCD off and `stop` until Power is pressed. It does not return to the menu |
| 6F | - | ✓ Install an interrupt handler: slot r0 (< 6), address rr2 → `0100+2*r0` |
| 76, 77 | - | ~ Battery RAM block at `FC00` (settings / save data) |
| 79, 81 | 1 | ~ System dialogs (exit confirmation and the like). Full-screen, with their own event loop |
| 7E | - | ✓ Call the active BIOS app with message r2 |
| 80 | 1 | ~ Look up a record in battery RAM at `F800` (Phone Book store?) |

## 6. Kernel RAM

| Address | Use |
|---|---|
| `0080-009F` | Graphics/text state (see 5.1) |
| `00A0-00A3`, `00AE-00AF`, `011E-011F` | UART ring-buffer pointers |
| `00A4` | Saved PS0 in the Timer1 stub |
| `00A5-00AB`, `00B2-00B3` | Bank to map for each RAM interrupt vector |
| `00A8` | System flags (sound busy, auto-off enable, ...) |
| `00B4`, `00B5` | Tick dividers (10, 4) |
| `00B6-00BB` | Event-queue and timer bookkeeping |
| `00BC`, `00BD` | Input/sound flags, enabled event mask |
| `0100-010F` | RAM interrupt vectors |
| `0112` | Tick counter |
| `0120-0123` | Warm-start signature (keeps the clock across reset) |
| `0124-0129` | Real-time clock: y m d h m s |
| `012A-012B` | System-call dispatch target |
| `012F` | Power-off counter |
| `0130-014F` | Event queue |
| `0150-0167` | 8 software timers (state, 16-bit count); `0165-0167` is the auto-off timer |
| `0168` | Active app id |
| `0169` | System/slot flags |
| `0179` | Menu animation state |
| `017A-017B` | Cartridge entry vector |
| `017C-017E` | Cartridge slot info |
| `017F` | Key-repeat countdown |
| `0180-019F` | UART buffers |
| `01AC-01AD` | Cart tick-hook vector |
| `01E8-01FF` | Table set by service `1A` |
| `0200-0207` | Display/page state, cross-slot flag |
| `03C0-03FF` | Stack |
| Ext `F800-`, `FC00-`, `FC60-FEDF` | Battery RAM: Phone Book (?), settings (?), high scores |

## 7. What a replacement has to provide

1. A **131-byte internal ROM** equivalent: the vectors and the signature
   check. The signature is the kernel's own, so a replacement kernel can carry
   its own string.
2. The **system-call gate at `20F1`** and the RAM conventions above,
   including the `2142` IRQ tail and the `22FA` event post at the same
   addresses. Carts jump to those addresses directly.
3. The **133 services**. About 25 of them do most of the work (1D, 2F, 30,
   57, 31/50/51, 33, 52, 4C, 18/19, 28/29). Many others are thin wrappers.
4. The **event queue, software timers, real-time clock and system tick**,
   with matching timing. Batman's pacing depends on the BIOS timer, and the
   blit masks interrupts.
5. A **shell** that launches carts through `@$017A` with the r2 message
   protocol. The menu and the five apps are optional for running games.
6. **Assets**: see section 8. Carts depend on only a few of them: the
   **fonts** (sheet 6, through the text services), the **click** sample
   (service 4E) and the samples played when a cart starts. Every other asset
   belongs to the BIOS's own screens.

Open questions:

- the `?` rows above;
- the exact r2 message values carts expect.

## 8. Data banks

The BIOS stores assets in three forms. They were found from DMA source
blits, a log of CPU reads from kernel ROM (instruction bytes excluded),
the registers on entry to the decompressor and the sound player, and the
lookup tables in bank 5. Each RLE image and sample was then decoded or
walked offline to find its exact end.

| Form | Total | How it is used |
|---|---|---|
| **Raw 2-bit sheets** | 4 × 16 KiB | Drawn directly by DMA: `DMBR` selects a 16 KiB sheet of 256 × 256 pixels, 64 bytes per row, most-significant pixel first. Screen columns are sheet rows, so images are stored rotated |
| **RLE images** | about 83 KiB, 37 images | Decoded by service 56 (`05:5B34` → `5B8F`) one screen column at a time into extended RAM at `FC00`, then DMA'd to VRAM |
| **ADPCM samples** | about 56 KiB, 14 samples | Played by service 33 (`233F`) and streamed by the Timer1 handler `357F` |

**RLE format.** Byte < `C0`: one literal byte (4 pixels). `C1`-`FF`: repeat
the next byte (b & 3F) times. `C0 lo hi v`: repeat v (hi:lo) times. Runs may
cross column boundaries. Callers pass height (r8), columns (r9), flags (r10:
bit 0 = draw to page 1, bits 1-2 = transparency, bit 3 = stored raw,
bits 4-7 = palette shift), and the source as an 8 KiB bank (r11) with a CPU
address (rr12) in the `6000-9FFF` window. Bank r11 is mapped at MMU3 and
r11+1 at MMU4, so an image can cross banks. Full screens are 160 × 200.

**Sample format.** A 3-byte big-endian length, which includes the header,
then 4-bit ADPCM: a sign bit and a 3-bit magnitude, looked up through
eight 8-entry step tables (`02:36D4`, 128 bytes, plus 18 bytes at `37C2`).
Two samples per byte. Output goes to `SGDA`, and the player pages the data
through MMU3. The caller passes a 24-bit kernel address in r1:rr2 and the
playback pitch in r0 (the click is played at a different pitch per key).
When playback ends, event `A0` is posted. Samples are packed back to back.

### Bank by bank

| Bank | Offsets | Contents |
|---|---|---|
| 00 | `00000-00FE3` | Sample: boot, about frame 262 |
| | `00FE4-01FFF` | Empty (`00`, then `FF`) |
| 01-05 | `02000-0BFFF` | Code (section 1). Data inside: header `0402F`; system-call table `05DA4`; ADPCM tables `056D4`, `057C2`; shell tables in bank 5: touch event → app id `0A000`, title sizes/positions `0A121`, app order `0A139`, menu screens `0A210`, title images `0A274`; UART baud table `0A7BE` |
| 06-07 | `0C000-0E5D5` | RLE: intro frames 8-14 (the TIGER logo settling) |
| | `0E5D6-0E5FF` | Zero padding (aligns the next image to `0E600`) |
| | `0E600-0FF2D` | RLE: sphere "sunrise" scene, the **cartridge-start** screen. Code at `05:4A77-4C43` draws it repeatedly with a shifting palette to fade it. Every cart run decodes it about 300 times |
| | `0FF2E-0FFFF` | Zero padding |
| 08-09 | sheet 4 | Raw: calculator screen (160 × 200), game.com logo, sphere, cartridge and phone icons, Exit button, small symbols |
| 0A-0B | sheet 5 | Raw: Solitaire cards, suits and buttons, "TRY AGAIN", year/credit text, menu frame pieces |
| 0C-0D | sheet 6 | Raw: **the two system fonts** (large and small) and symbols. Text services draw from here |
| 0E | `1C000`, `1D235` | Samples: the **cartridge-start** jingle, played in two parts (about frames 1343 and 1437 of a launch) |
| 0F | `1E000`, `1EBD4`, `1F589` | Samples: boot, frames 363, 408 and 334 |
| 10-11 | sheet 8 | Raw: Phone Book keyboard and buttons, Calendar digits and day names, dialog frames |
| 12-13 | `24000-27032` | Sample: the first boot sound (frame 16), 12 KiB, the longest |
| | `27033-271B3` | *Dead*: headerless ADPCM fading to silence. The cut-off tail of the boot sample, never played |
| | `271B4-27ADE` | RLE: the six app-title banners (Phone Book, Calendar, Calculator, Cartridge, Solitaire, High Score) |
| | `27ADF-27C17` | *Dead*: valid RLE image data (a dark, grain-like texture) that nothing references or reads. Its size is unknown |
| | `27C18-27C57` | Raw 16 × 16: High Score star |
| | `27C58-27F77` | Raw 16 × 200: High Score column strip |
| | `27F78-27FF7` | Raw 16 × 16 × 2: High Score scroll icons, drawn only when the list has more than 7 entries (`04:4178`, `4194`) |
| 14 | `28000`, `2943F`, `29EA2` | Samples: Solitaire |
| 15-16 | `2A000`, `2D023`, `2D6D4` | Samples: **never played in the runs** (19 KiB), probably Calendar alarm or Solitaire win. The last one runs to `2E373` |
| 17 | `2E374` | RLE: Solitaire table (146 × 111) |
| | `2EFDD`, `2F52D` | RLE: Solitaire card-column strips (26 × 190) |
| 18-1C | `30000-3AEB2` | RLE: seven menu screens, `0A210` table order. The menu's idle animation and the cartridge-launch flashes cycle through them |
| 1C-1D | `3AEB3-3BD13` | *Dead*, build leftovers. `3AEB3-3B35E` is a byte-for-byte copy of the last 1,196 bytes of menu image 7. `3B35F-3BA82` decodes as fragments of an older menu screen. `3BA83-3BD13` is the first ~40 columns of an older intro frame 0, cut off where frame 1 now starts |
| 1D-1F | `3BD14-3FDC5` | RLE: intro frames 1-7 (starburst to TIGER) |
| 1F | `3FDC6-3FF04` | Sample: **key click** |
| | `3FF05-3FF47` | *Dead*: 67 bytes of a regular stripe pattern, unreferenced |
| | `3FF48-3FFFF` | Zero padding |

The intro walker (`05:4861`) draws full screens from a table at `0A1D6`
(bank, address; `FF` ends the list), indexed by `$0179`, which starts at 1.
Entry 0 (`1D:7A83`) still points at the truncated old frame 0, so the
leftover was never cleaned up.

Every byte of the 256 KiB is now accounted for:

- about 40 KiB of code and tables;
- 64 KiB of raw sheets;
- about 83 KiB of RLE images;
- about 56 KiB of samples;
- about 4.4 KiB of dead build leftovers;
- the rest is padding.

There is no hidden content. The dead regions hold no assets that the
current BIOS uses or could display.

Carts can also have the BIOS draw **their own** images. The two-cartridge
chooser draws each cart's 64 × 64 icon, using a pointer at `600F` in the
cart's header bank (`05:4FD7`, `5047`). That pointer is part of the cart
interface.

For a replacement, the data split is simple:

- **Carts need** the font sheet layout (or text services that draw their own
  font) and the samples behind services 4E/33 that carts trigger.
- **Everything else** is the BIOS's own look and sound, and can be redrawn
  freely. The intro, menu and apps total about 180 KiB of the 216.

## Tooling

`gc-cli coverage [--cart X] --frames N [--press ..] [--tap ..] [--map FILE] [-o FILE]`
prints:

- where time was spent (RAM, internal, kernel, cart) and kernel instructions
  executed per bank;
- interrupts taken;
- `[syscalls]`: number, count, first frame, callers;
- `[footprint]`: average steps per call, `halt`s, and the hardware registers
  and kernel RAM written;
- `[entries]` / `[exits]`: every jump between kernel and cart code.

It also prints:

- `[blits]`: kernel ROM rectangles drawn by DMA (sheet, x, y, w, h), with
  context;
- `[data-banks]`: kernel banks mapped while other code ran;
- `[watch]`: register sets at each `--watch <kernel offset>`. Use `BB34`
  for the image decompressor and `433F` for the sound player.

`--map` OR-merges a 256 KiB executed-instruction map, and `--data-map` a
256 KiB map of kernel bytes read as data (bit 0 BIOS, bit 1 interrupt,
bit 2 system call, bit 3 cart), so runs can be combined.

The data map relies on `GameComBus::kernel_reads`, an opt-in log of CPU
reads from kernel ROM. It is off by default and costs one branch per read.
