# Colour pack plan

## Goal

Let a person colour any cartridge by hand, without writing Rust, and save the
result as a shareable file. The workflow: inspect the graphics a game draws,
paint colours onto its source artwork in a viewer, see the result live, save a
**colour pack** for that cartridge, and have the desktop and CLI apply it at
presentation time.

The emulator's own packs are in a separate repository, **Game.com colour
packs**: one per cartridge, with the specs and the `colourize` tool that build
them. This plan covers the format, the loader and the Colourizer, which stay here.

This is presentation-only. It must not change emulated bytes, cycles, save
states or input behaviour, and it stays off unless a pack is enabled.

**Status (2026-11-26):** the first slice and a first Colourizer window are
implemented:

- **Core:** [`provenance.rs`](../crates/gc-core/src/provenance.rs) holds the
  tags; [`colour_pack.rs`](../crates/gc-host/src/colour_pack.rs) handles the
  format, lookup and coverage.
- **CLI:** `run --colour-pack` and `run --tags`.
- **Desktop:** **Tools → Colourize...** in
  [`colourizer.rs`](../crates/gc-desktop/src/colourizer.rs); **Video → Colour
  packs**; per-cartridge settings.

Measured tracking cost is about 4% on Sonic Jam gameplay, and output is
byte-identical with tracking on or off. Where the build differs from the design
below, see [As built](#as-built). Not built yet:

- the graphics-survey report;
- the **Colourize this...** button in the graphics viewer;
- the "rebuilding" status message.

## Why a different approach

The existing colour work ([BIOS](bios-colour-plan.md),
Lights Out, in the pack repository's `docs/lights-out-colour-plan.md`) classifies the **presented** pen
frame: CRC signatures identify a scene, then fixed screen rectangles and
palettes in [`presentation.rs`](../crates/gc-core/src/presentation.rs) choose
colours. That works for static screens, but every rule is hand-written code
and it cannot follow moving objects. The Sonic Jam plan (the pack repository's `docs/sonic-jam-colour-plan.md`)
already identifies the fix for gameplay: track colour **provenance** alongside
VRAM. This plan builds that mechanism once, generically, and drives it from
data a user paints instead of per-game code.

The approach mirrors NES "HD packs": colours attach to **source artwork**, not
to screen positions, so they follow sprites wherever and however they are
drawn.

## Starting point

- DMA is the main way games draw. Every DMA pixel passes through one loop in
  `GameComBus::copy_dma` ([`bus/dma.rs`](../crates/gc-core/src/bus/dma.rs)),
  which knows the source surface (cartridge ROM bank, kernel ROM, extended RAM
  or VRAM), the source and destination pixel addresses, the blit palette,
  transparency and direction.
- CPU writes to VRAM go through `Bus::write` (`0xA000..=0xDFFF`) in the same
  file.
- `System::render` ([`lcd.rs`](../crates/gc-core/src/lcd.rs)) converts the
  selected VRAM page to the pen framebuffer once per presented frame; display
  holds skip it, so a held frame keeps its pens.
- The graphics viewer
  ([`graphics_viewer.rs`](../crates/gc-desktop/src/graphics_viewer.rs)) already
  browses VRAM pages, ROM/kernel/RAM as images with configurable width, stride
  and packing, lists each frame's blits with source address and destination
  bounds, distinguishes CPU and DMA writes, and exports PNGs. It is read-only.
- Presentation patches exist (`PresentationEffect` in
  [`patches.rs`](../crates/gc-enhance/src/patches.rs)), but patches are static
  Rust data; a colour pack is user data loaded at runtime.
- `gc-core` has no dependencies and the desktop settings file is a hand-parsed
  text format. The pack format follows that convention.

## Design

### 0. Viability survey (do first)

Before building anything, measure per game how much of each presented frame
comes from DMA versus CPU writes, using the existing trace write flags
(`CPU_WRITE` / `DMA_WRITE`). Add a CLI report (e.g. `--graphics-survey`) that
plays or replays a capture and prints, per sampled frame, the share of visible
pixels last written by DMA from ROM, DMA from RAM/VRAM, CPU, or never written.
Record results for the cartridges in [cartridge-survey.md](cartridge-survey.md).

Games that draw mostly by DMA from ROM are good candidates. Games that build
artwork with CPU code need either the CPU-copy extension (section 6) or stay on
image-based rules.

### 1. Provenance sidecar (core)

An optional host-only array holding one **tag** per physical pixel:

| Surface | Pixels | Tag storage at `u32` |
|---|---|---|
| VRAM (both pages) | 16 KiB × 4 = 65,536 | 256 KiB |
| Extended RAM | 8 KiB × 4 = 32,768 | 128 KiB |

A tag identifies the **source pixel in read-only artwork** that produced the
pixel. It packs the source kind (cartridge slot, kernel ROM), the absolute
byte offset in that ROM and the pixel within the byte. `0` means
unknown. Tags never store colours, so changing the pack does not need a redraw.

Rules, implemented inside the existing DMA and CPU write paths and active only
when a pack is enabled (same monomorphised pattern as `TRACE`):

- **DMA from ROM/kernel:** each written destination pixel gets the tag of the
  source pixel actually read, after bank masking and X/Y reversal. Clipping,
  flips and sub-rectangles of a sprite sheet are handled automatically because
  the tag is the real source address.
- **DMA from extended RAM or VRAM:** copy the source pixel's tag. Graphics
  staged in RAM or copied between pages keep their identity.
- **Transparency:** a transparent source pixel leaves the destination tag
  alone; an opaque zero (overwrite mode) replaces it.
- **CPU writes to VRAM or extended RAM:** tag the four pixels of the written
  byte with a **writer tag**: the absolute ROM offset of the writing
  instruction, resolved through the MMU bank mapped at that PC, with the
  same convention as `audio-profile`. Do this even if the value is unchanged.
  Each draw routine (font renderer, HUD digits, line or fill code) has its own
  writer address, so a pack can colour CPU-drawn text and HUD elements by
  routine without the CPU-copy extension. A write from internal RAM code, or
  one whose PC cannot be resolved, uses unknown.
- **Tag encoding:** the top bits hold the kind (unknown, cartridge source pixel,
  kernel source pixel, cartridge writer, kernel writer) and the rest hold the
  offset. Source tags also store the pixel within the byte; writer tags do not.
- **Blit palette:** not part of the tag. Shade comes from the final pen (see
  section 2), so palette remaps, flashes and fades still show.
- **Presentation snapshot:** `render` copies the selected page's tags into a
  per-screen-pixel tag frame alongside the pen framebuffer. A held frame keeps
  both.
- **Lifecycle:** clear on reset, cartridge insert/eject, save-state load and
  when a pack is enabled. Tags are not serialised. After a load, pixels show
  LCD colours until redrawn, which most games do within a frame or two. Report
  "rebuilding" in the status bar while a significant part of the screen is
  unknown.
- The tracker must not depend on the graphics viewer being open and must not
  allocate when no pack is active. Benchmark host cost with the existing frame
  timing; target under 5% extra.

### 2. Colour model

A pack defines up to 61 **ramps**. Each ramp has five RGB colours, one per LCD
pen, matching the existing `[[u8; 3]; 5]` palettes. A coloured source pixel
stores a ramp index. At presentation, each screen pixel's colour is
`ramp[pen]`, where `pen` is the pixel's final pen value.

Using the pen keeps the game's own shading, blinking, fades and LCD contrast
effects. A sprite painted with a "Sonic blue" ramp still darkens and lightens as
the game intended. Pixels whose tag is unknown, or whose source pixel has no
ramp, use the standard LCD `PENS`.

Optional later extension: per-ramp "fixed" colours that ignore the pen, for
artwork whose pen value does not reflect its intended brightness.

### 3. Pack file format

A UTF-8, line-based, diff-friendly text file, parsed and written by `gc-core`
with no new dependencies:

```text
gc-colour-pack 1
cart 8B4A63F9 200000
name Sonic Jam
ramp 1 sonic-blue  10,20,60  30,60,160  60,110,220  120,170,255  220,235,255
ramp 2 skin        60,30,10  140,80,40  210,140,90  240,190,150  255,235,215
# region <source> <byte offset> <stride bytes> <width px> <height px>
region cart 01C340 20 32 40
................11111111........
.............1111111111111......
...
```

- One `region` per painted rectangle of source artwork, followed by `height`
  rows of `width` characters. `.` means not coloured; `1`–`9`, `A`–`Z` and
  `a`–`z` are ramp indices. Rows use the same 2bpp packing and stride as the
  graphics viewer's browser, so regions line up with what the user painted.
- `source` is `cart` (absolute offset in the cartridge image, independent of
  slot) or `kernel`.
- `writer <source> <byte offset> <ramp>` colours every pixel whose writer tag
  is that instruction. Example: `writer cart 004321 3` colours everything the
  routine at cart offset `0x4321` draws with ramp 3.
- `group <name> <shades>` starts a sprite group: the frames of one object,
  such as a character's animation. It is followed by one
  `cel <source> <offset[.pixel]> <width> <height>` line per frame, a rectangle
  in the 64-byte-per-row sheet layout. `shades` has 4 characters, one per
  source value 0-3: a ramp index or `.`. The editor uses them to colour every
  frame by shade. Groups are editing data: what is drawn still comes from the
  regions, so a pack without groups looks the same. Example:
  `group sonic .17.` then `cel cart 0C3231.1 40 39`.
- On load, regions are compiled into a sparse lookup from source pixel to ramp,
  for example a sorted list of byte ranges with dense per-pixel arrays.
  Overlapping regions: later lines win, and the loader warns.
- The pack stores only ramp indices and ROM addresses, never ROM pixels, so it
  can be shared without distributing copyrighted artwork.
- Validation: reject on unknown version, a CRC or size mismatch, malformed
  lines or regions outside the ROM. Report the line number, following the
  `settings.rs` parser style.
- If an enabled ROM-edit patch modifies bytes covered by a region, warn that the
  colours may be wrong, but still apply the pack.

**Location:** `colour-packs/<CRC>.gcpack` next to the desktop settings file,
found automatically by cartridge CRC, plus explicit **Open…/Save As…**. The CLI
accepts `--colour-pack <file>` and `--no-colour-pack`.

**Saved settings and reuse.** The pack file holds the colours. The desktop
settings file remembers how packs are used, through new lines handled by the
existing parser in
[`settings.rs`](../crates/gc-desktop/src/settings.rs):

```text
colour_packs=true
colour_pack 8B4A63F9 off
colour_pack 1C2D3E4F D:\packs\williams-alt.gcpack
```

- `colour_packs` is the global switch (**Video → Colour Packs**), default on.
- `colour_pack <CRC> off|<path>` is written only when a cartridge differs from
  the default: a pack turned off for that cartridge, or a pack loaded from
  somewhere other than `colour-packs/<CRC>.gcpack`. This follows the existing
  `patch <id> true|false` lines, which store only deviations from defaults.
  Unknown CRCs are kept, so moving between builds loses nothing.
- When a cartridge is inserted, at startup, from the recent list or by
  hot-swap, the app looks up its CRC, loads the remembered or default pack,
  and applies it with no further action. A pack that fails to load shows a
  status-bar message, and the cartridge runs in LCD colours. The setting is
  kept, so fixing the file fixes the next launch.

### 4. Presentation integration

- Extend the shared conversion in `presentation.rs` with an optional pack and
  tag frame, rather than adding desktop-only colouring, so CLI screenshots
  match the desktop.
- **Precedence:**
  1. BIOS colour applies to BIOS-owned frames.
  2. Otherwise the pack applies. (The hand-coded Lights Out effect that used
     to sit here was removed on 2026-12-05; Lights Out uses its pack.)
  3. Anything left uses the LCD palette.
- The pack applies to whichever slot owns the presented frame, and only when
  that cartridge's CRC and size match the pack.
- Toggling or editing a pack takes effect on the next presented frame without
  power-cycling. A paused frame re-presents immediately, because tags are
  already captured.

### 5. Colourizer window (desktop)

Colouring happens in its own window, **Tools → Colourize...**. It is a
separate OS window opened with `show_viewport_immediate`, like
**Tools → Developer mode → Memory...** and **Graphics...** in
[`main.rs`](../crates/gc-desktop/src/main.rs), so it can sit on a second
monitor next to the running game. It is enabled whenever a cartridge is
inserted, and its open/closed state and size are remembered.

Layout:

```text
+-------------------------------------------------------------------+
| Sonic Jam (8B4A63F9)   Pack: colour-packs/8B4A63F9.gcpack  [*]    |
| [x] Colourize this cartridge   [Save] [Revert] [Open...] [Save As]|
+----------------------+--------------------------------------------+
| Ramps                |  Source artwork (ROM browser)              |
|  1 sonic-blue  ##### |  offset 01C340  width 32  stride 20        |
|  2 skin        ##### |  +--------------------------------------+  |
|  3 hud-gold    ##### |  |  painted 2bpp artwork, zoomable       |  |
|  [+ New] [Edit]      |  +--------------------------------------+  |
+----------------------+  Tools: Pick  Pencil  Rect  Fill  Erase    |
| Writer rules         |  Fill by value: 0 1 2 3                     |
|  cart 004321 -> 3    +--------------------------------------------+
|                      |  Coverage: 72% coloured, 9% missed, 19% ?  |
+----------------------+--------------------------------------------+
```

- **Colourize this cartridge** turns the pack on or off for this CRC and
  writes the `colour_pack` setting immediately. The game keeps running while
  the window is open; pausing is optional.
- The ROM browser, zoom and packing controls are shared with the graphics
  viewer ([`graphics_viewer.rs`](../crates/gc-desktop/src/graphics_viewer.rs)).
  Factor them into a reusable widget rather than copying them. The graphics
  viewer stays read-only and gains a **Colourize this...** button on a
  selected blit, which opens this window at that source.
- If no pack exists, the first edit creates one in memory. **Save** writes it
  to `colour-packs/<CRC>.gcpack`, so it is picked up automatically next time.

The window provides:

- **Pick from screen:** click a pixel on the main display, a VRAM page or a
  blit. The viewer reads its tag, jumps the browser to that ROM address and
  proposes a region from the blit that drew it (source address, stride, width,
  height). For a CPU-written pixel, it shows the writer address and offers
  "colour everything this routine draws" as a `writer` rule. Unknown pixels
  report why: never written, unresolved writer, or rebuilding.
- **Paint:** pencil, rectangle and contiguous flood fill on the browser image,
  plus "fill by source value", which assigns a ramp to every pixel of a given
  2bpp value in the selection. That makes it quick to say "the outline is dark
  blue, the body is light blue". Use an eraser to set `.` and keep undo/redo.
- **Ramps:** create, rename and edit the five-colour ramps with a colour picker
  and a strip previewing each pen.
- **Live preview:** the main window uses the in-memory pack, so painting is
  visible immediately. Pause plus frame step gives a stable target.
- **Coverage overlay:** tint presented pixels as coloured, tagged but
  uncoloured (missed artwork), or unknown (CPU-drawn or rebuilding). This
  shows what is still left to colour.
- **Save, Save As, Revert**, with a dirty marker (`[*]`) and a prompt on close,
  cartridge change or app exit. Write atomically with the existing
  `write_atomic`. Unsaved edits are also written every 30 seconds to a
  `colour-packs/<CRC>.gcpack.draft` recovery file, which is offered on next
  open and deleted on save or revert.
- Export the presented colour frame and the painted source region as PNG for
  review.

### 6. Later extensions (out of first scope)

- **CPU-copied artwork:** some games copy graphics with CPU loops. A pack could
  declare `cpu-copy <pc>` rules, meaning that writes made by the instruction at
  this PC take the tag of the byte the same routine most recently read. This
  needs a per-game check that the read/write pairing is real. Without it, those
  pixels stay LCD.
- **Screen rules in packs:** express simple signature + rectangle rules, like
  the current BIOS menu ones, as data for CPU-drawn static screens.
- **Persistence across loads:** saving tags with a save state needs a
  compatible format version and is not planned.

## Verification

- **Unit tests in `gc-core`:**
  - Tag propagation for ROM, kernel, extended RAM and VRAM sources.
  - Reversed X/Y, bank wrap, transparent versus opaque zero, and partial
    clipping.
  - CPU writer tags (resolved and unresolved PCs), both VRAM pages and page
    flips.
  - Held frames keep their tags.
  - Clearing on reset, load and eject.
  - Emulated state, cycle counts and save-state bytes are identical with and
    without a pack, compared against the existing graphics-trace tests.
- **Format tests:**
  - Round trip (parse, serialise, parse).
  - Error line numbers.
  - CRC and size mismatch rejection.
  - Overlap warnings.
  - Ramp index limits.
- **Desktop settings tests:**
  - `colour_packs` and `colour_pack` lines round-trip.
  - Defaults are not written.
  - Unknown CRCs are kept.
  - Malformed lines report their line number.
  - A UI test, in the style of the existing `click_menu_item` tests, opens
    **Tools → Colourize...**, toggles the cartridge, saves, reinserts the
    cartridge and checks that the pack is applied again.
- **Presentation tests:**
  - With no pack, output is byte-identical to today's.
  - BIOS and Lights Out precedence still holds.
  - A synthetic pack colours a known blit, colours CPU pixels that match a
    `writer` rule, and leaves other CPU-written pixels in LCD colours.
- **Pilot:** make a pack for one DMA-heavy game chosen from the survey; Sonic
  Jam is the obvious one. Using the coverage overlay, record the coloured,
  uncoloured-tagged and unknown share for the captures listed in its colour
  plan. Confirm there are no false colours on moving sprites, scrolling or
  occlusion. Document remaining gaps in that game's plan.
- **Performance:** measure frame time with the pack on and off in a release
  build on the heaviest blitting game.

## As built

These points differ from the design above.

- **Editor:** the Colourizer paints on an enlarged copy of the presented screen
  rather than in a ROM browser. Each painted screen pixel assigns the ramp to
  the source pixel its tag names, or, with **Paint CPU-drawn pixels**, to its
  writer routine. The colour then follows that artwork everywhere it is drawn.
- **Sprite sheets:** **Paint on: Sprite sheet** shows the cartridge or kernel
  one 16 KiB bank at a time as a 256x256 sheet (64 bytes per row), turned to
  screen orientation by default. The same tools, shade filter and undo paint
  source pixels directly, so artwork the game has not drawn yet can be
  coloured. **Pick** on the screen opens the sheet at that pixel and outlines
  it. **Dim what's off screen** highlights the artwork the current frame
  shows. This replaces the separate ROM-browser editor in section 5.
- **Editor tools:**
  - Brush (sizes 1-9), flood Fill, Erase and Pick.
  - Shade filters choose which LCD pens a stroke may touch. By default the
    lightest pen is excluded, so filling a sprite leaves the sky alone.
  - Undo and redo work per stroke.
  - **Show uncoloured** overlays known-but-uncoloured pixels (magenta) and
    unknown pixels (grey).
- **Sprite frames:** while the Colourizer is open, every ROM blit is logged
  (`System::set_source_blit_log`). [`sprite_frames.rs`](../crates/gc-host/src/sprite_frames.rs)
  turns each blit into a *cel*, the source rectangle it read. Cels are then
  linked into animations:
  - **twins:** consecutive blits that draw two different cels to the same
    place at the same size. Sonic Jam draws each pose from two banks
    0x4000 apart.
  - **animation:** a new cel drawn where the same routine last drew a
    similar-sized cel, overlapping it by at least half.
  - **clipped draws:** a draw clipped by the screen edge is folded into its
    whole frame.

  Brush size **Sprite** makes Brush and Erase work on the whole frame under
  the cursor, twins included, on the screen or the sheet. The **Sprite
  frames** panel shows every linked frame. From there you can:
  - paint or erase all of them;
  - save them as a `group`;
  - add frames seen later;
  - colour by shade: a ramp per source value, applied to every frame.

  **Outline sprite frames** boxes the seen cels on the sheet.
  `gc-cli run --sprite-frames X,Y` prints the linked frames for a screen
  pixel. In Sonic Jam it finds Sonic's 26 frames (standing, running, turning
  and the spin ball) after a short run.
- **Offsets:** pack offsets are positions in the cartridge *file*, with mirrors
  folded (`Cart::file_offset`), so a pack does not depend on how the image is
  mirrored in the 2 MiB cartridge space. Packs match the cartridge's original
  (unpatched) CRC, so ROM patches do not invalidate them.
- **Regions:** a region start may name a pixel within the byte:
  `region cart 003000.2 64 1 1`. Saved packs use stride 64, the DMA source
  width of ROM artwork, and trim each run of rows to its painted columns.
  Hand-written packs may use any stride.
- **Writers:** writer tags are recorded for every CPU write to VRAM or extended
  RAM, resolved through the bank mapped at the writing PC. Internal BIOS ROM
  writers are tagged `internal`.
- **Lifecycle:** a warm reset keeps tags, because VRAM survives it. Tags are
  cleared on power-on, on inserting a different image, on eject and on state
  load.
- **Desktop tracking:** tracking runs while a pack is applied or the Colourizer
  is open, and is off otherwise.
- **New packs:** a new pack starts with eight starter ramps.
- **Settings:** `colour_pack=<CRC> off <path>` keeps a custom location while a
  cartridge's pack is turned off.

## First slice

This is the smallest end-to-end path that proves the idea on Sonic Jam before
any editor work. Each step builds and passes tests on its own.

1. **Survey.** Add the DMA/CPU share report from section 0 to `gc-cli`, built on
   the existing `GraphicsFrame::vram_write_flags`
   ([`graphics_trace.rs`](../crates/gc-core/src/graphics_trace.rs)). Run it on Sonic Jam
   gameplay and on two other cartridges.
2. **Sidecar type.** Add a new `gc-core` module, e.g. `provenance.rs`, that
   owns the VRAM and extended RAM tag arrays, the tag encoding and the
   per-screen tag frame. `GameComBus` holds it as an `Option<Box<_>>`, so
   nothing is allocated while it is off.
3. **DMA propagation.** Add a const generic `TAGS` to `handle_dma_impl`
   ([`bus/dma.rs`](../crates/gc-core/src/bus/dma.rs)), next to `TRACE`. In the
   pixel loop, compute the source tag from `src` and `src_addr`/`src_adj` (or
   read it from the source sidecar for `Mem::Vram`/`Mem::Ext`), and store it
   wherever the pen byte is written. `handle_dma` picks one of the four
   variants.
4. **CPU writes.** In `Bus::write`'s `0xA000..=0xDFFF` arm and the extended
   RAM write path, store the writer tag. This needs the current instruction's
   PC and bank, which `System::step_inner` sets on the bus, the same way it
   sets `in_cpu_step`.
5. **Snapshot.** In `System::render` ([`system.rs`](../crates/gc-core/src/system.rs)),
   copy the displayed page's tags into the screen tag frame. Clear the sidecar
   on reset, insert, eject and state load.
6. **Debug view.** Add `gc-cli screenshot --tags`, which writes a false-colour
   PNG (hash of tag to hue, unknown in grey) using the new `png.rs`, plus a text
   dump of the most common tags with their pixel counts. This checks that
   moving sprites keep stable tags.
7. **Minimal pack.** Add a parser for `ramp`, `region` and `writer` lines, and
   hook it into `presentation.rs` following the section 4 precedence. Add the
   `--colour-pack` CLI flag. Hand-write a small Sonic Jam pack that colours
   Sonic and the HUD digits, and compare screenshots against
   `sonic-jam-colour-mockups.png` (in the pack repository's `docs/`).

The Colourizer window (milestones 4 and 5) only starts once step 7 looks right
in motion.

## Milestones

1. Viability survey report and results for all cartridges.
2. Provenance sidecar in `gc-core` with tests, off by default, plus a debug
   overlay to show tags.
3. Pack format, loader and saver, presentation integration, and CLI flags for
   screenshots.
4. Desktop: the `colour_packs` and `colour_pack` settings, auto-load on
   cartridge insert, and **Video → Colour Packs**. Then the **Tools →
   Colourize...** window, with a shared ROM-browser widget, painting, ramps,
   save, draft recovery and live preview.
5. Pick from screen, coverage overlay, fill by source value, and undo.
6. Pilot pack and a write-up, then decide whether the CPU-copy extension is
   needed.

## Open questions

- ~~Should the first packs live in the repository?~~ Answered 2026-12-08: they
  live in their own repository, COMplete-colour-packs, and since 2026-12-09 so
  do their per-game scenarios.
- Should a pack also be allowed to colour BIOS kernel artwork, and replace the
  hand-coded BIOS colour, or should packs stay cartridge-only?
- Is a 61-ramp limit with single-character indices enough, or should the format
  allow two-character indices from the start?
