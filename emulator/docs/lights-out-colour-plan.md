# Lights Out colour enhancement plan

## Goal

Add an optional, display-only colour enhancement for the Game.com *Lights Out*
cartridge. Use the supplied photo of the physical game as visual inspiration:
bright red illuminated buttons, muted dark grey unlit buttons, a grey body,
and restrained yellow accents where appropriate. Preserve the Game.com artwork,
layout, controls and gameplay rather than replacing them with a photograph.

The pictured physical game has a 5-by-5 board; the observed Game.com puzzle
has a **6-by-6** board. The photo is a colour reference, not a layout or asset
source. Exact colours below are provisional and should be refined against actual
game screenshots.

**Superseded (2026-12-05).** The hand-coded `lights-out/colour` patch that
implemented this plan has been removed; Lights Out is now coloured by its colour
pack, `colour-packs/lights-out.gcpack` (checked by the `lights-out-colour`
scenario). The pack does not colour the copyright screen. The audit below
remains a useful description of the screens.

## Screen audit

Every reachable screen was captured through the real presentation path from
the scripted run in [`rom_boot.rs`](../crates/gc-core/tests/rom_boot.rs) and
from save states at the copyright, title, setup and gameplay screens, pressing
every title, setup and gameplay button and starting Regular, Lit Only, Toggle
and Random games, both with and without no-flicker.

| Screen | How it is reached | Before milestone 2 | Now |
|---|---|---|---|
| Copyright notice | Shown after the BIOS loads the cartridge (frames 1510-1714) | LCD green | Red heading, charcoal text on off-white |
| Title: 8-by-6 light marquee, dropping logo, START/EXIT | After the copyright notice | LCD green | Red/charcoal buttons, yellow logo and buttons on dark grey |
| Setup (puzzle editor): board, EXIT, SELECT, PUZZLE n, REGULAR, LIT ONLY, TOGGLE, PRECOMP, RANDOM, +/X, START | Title START | LCD green | Board buttons, gold panel buttons, neutral label/number |
| "ENTER PUZZLE NO." keypad | Setup SELECT | LCD green | Gold keypad on off-white; visible board cells stay coloured |
| "Do you want to Exit?" dialog (blinking YES) | EXIT on the title, setup or gameplay screen | LCD green | Neutral dialog; uncovered cells stay coloured |
| Gameplay, all modes, moves, solve sweep, next puzzle | Setup START | Coloured | Unchanged |
| Gameplay with HELP pressed (inverted HELP button) | HELP | Flashed to LCD | Coloured |
| Half-drawn redraw without no-flicker | Any move | Flashed to LCD | Coloured; cleared cells show the grey surround |

Two cases deliberately stay in the LCD palette:

- The BIOS cartridge-loading animation (about frames 1214-1510) is identical
  for every cartridge, so it belongs to the BIOS colour work, not this patch.
- The two blank (all pen 4) frames between the copyright notice and the title
  contain nothing that identifies the cartridge.

Untested: the end-of-all-puzzles screen and any modes not reachable from the
buttons above.

## Implemented scope and evidence

The patch is bound to the known cartridge CRC32 `496EFA62` and size 32,768
bytes, and requires the supported BIOS pair. Detection is stateless and uses
only the presented pen-index frame, in this order:

1. **Board screens (setup and gameplay).** The "PUZZLE" panel label at
   `(160-199, 28-35)` must match five exact 8-by-8 block CRCs, and the panel
   separator (pen 1 at x 156-157, pen 4 at x 158) must be present on rows 4-39
   and 121-156. This anchor was identical on every setup, gameplay, dialog,
   HELP-pressed and half-drawn frame captured, and absent from every other
   screen. Overlays are then detected:
   - **Exit dialog:** at least 95% of its 4-pixel frame at `(8-184, 40-120)`
     is pen 0.
   - **Keypad:** at least 17 of 20 8-by-8 block CRCs from its title bar and
     digit row match within `(61-149, 16-100)`.
2. **Copyright notice:** an exact whole-frame CRC32 (`CE98AC79`); the notice
   is static.
3. **Title:** the 8-by-6 marquee at `(1, 6)` with the same 25-pixel pitch and
   23-by-23 buttons. A title button counts only when its gap pixels and
   chamfer corners show the pen-1 background and its face is at least 90% solid
   (lit pen 4 or unlit pen 0); otherwise the falling logo's outlined letters
   look like lit buttons. At least 12 valid buttons are required.

Each button is classified independently. A cell is `Some(lit)` when its
visible 3-pixel border is dark at the original density (90 of 240 pixels, at
least 30 when partly covered) and its visible 8-by-8 sample is 75% lit or 50%
unlit; pixels under a detected overlay are ignored. Otherwise the cell is
unknown and uses the neutral surround palette, so a cleared or half-redrawn
cell no longer sends the whole screen back to LCD green.

| Region | Palette (pen 0 to pen 4) |
|---|---|
| Lit button | `190C11 6A1620 D80026 FF1744 FF8A96` |
| Unlit button | `22222C 343442 70707E 9999A5 D0D0D4` |
| Board surround | `131418 3F4144 75777A B5B7B5 A4A6A6` |
| Pen 4 outside the board frame's four rounded corners | `131418` (frame outline) |
| Pen 4 at x 158-159, between the separator and the panel (y 1-157) | `2C303A` (panel background) |
| Panel buttons (x 160-198 except y 28-49) | `0C0D10 55320A FFE08A F9D981 2C303A`; pen 4 enclosed by a button outline (faces, pressed-button lettering) is `F5B42A` |
| Panel "PUZZLE n" label (x 160-198, y 28-49) | `F9D981 55320A C58F28 F9D981 2C303A` |
| Title background, logo and buttons | `131418 2A2C34 75777A B5B7B5 F2C230` |
| Exit dialog | `131418 3F4144 75777A B5B7B5 EEEEEA` |
| Keypad | `131418 423218 C58F28 F9D981 EEEEEA` |
| Copyright heading (y < 64) | `D80026 6A1620 A06068 C8B0B0 EEEEEA` |
| Copyright text | `24262C 4A4C52 808286 B8BABC EEEEEA` |

The feature is presentation-only: it does not read puzzle RAM or change the
pen-index framebuffer, ROM, timing, input, sound or save-state format. It
shares the desktop and CLI RGBA conversion, composes with the no-flicker patch,
and is independent of the BIOS-colour setting, which takes precedence on BIOS
screens. The patch can be toggled immediately and is persisted through the
existing per-patch settings.

ROM-backed regression coverage checks the copyright, title, setup, initial
board, post-move, half-drawn redraw and next-puzzle checkpoints. It confirms
that every one is coloured, that classified cells agree with the frame, and
that machine state is unchanged. Unit tests cover the anchor, overlays,
partial and unknown cells, the title logo case and the copyright match with
synthetic frames. The palette is an artistic approximation of the
photographed toy.

## Starting point

- The Game.com display is a 200-by-160, two-bit bitmap with two VRAM pages.
  The core renders a pen-index framebuffer and converts it to RGB using a
  fixed LCD palette; see [hardware.md](hardware.md) and
  [`system.rs`](../crates/gc-core/src/system.rs).
- The cartridge's known board state is six row bytes at `C7-CC`; low bits set
  represent lit cells in the observed normal puzzle. Its board redraw uses DMA
  and updates the visible page in place. These observations and their limits
  are documented in [lights-out-design.md](lights-out-design.md).
- The optional `lights-out/no-flicker` display patch holds the completed
  framebuffer during a redraw. Patch selection is already per cartridge and
  persists in desktop settings; patches do not modify the ROM file on disk.
  See [`patches.rs`](../crates/gc-enhance/src/patches.rs) and
  [README.md](../README.md).
- The graphics viewer can inspect VRAM, DMA sources and blits. Its trace is
  diagnostic, optional and cleared on reset and state load, so it is useful for
  investigation but is not itself a persistent colour buffer.

## Visual direction

| Element | Intended appearance | Starting RGB examples |
|---|---|---|
| Lit button | Bright red, with a lighter red/pink highlight if the original shading supports it | `#D80026`, `#FF1744`, `#FF8A96` |
| Unlit button | Muted charcoal/blue-grey, still distinct from its outline | `#343442`, `#70707E`, `#9999A5` |
| Board surround | Neutral dark and mid-grey | `#292929`, `#777777` |
| Text and other details | High-contrast neutral shades; yellow only for verified accent areas | `#E5E5E5`, `#E6B900` |

These are artistic choices, not original Game.com colours. Preserve outlines,
legibility and the existing shading; do not introduce a glow, extra image
assets, or new button shapes in the first version. If a screen cannot be
identified confidently, show it in the original LCD palette; within an
identified screen, an ambiguous button uses the neutral surround palette.

## Design and implementation

### 1. Establish what can be identified reliably

Using the known ROM and BIOS, capture title, selection, gameplay, a move,
solve/transition and any pause/help screens. Inspect the active board with the
graphics viewer, comparing multiple puzzles and moves. Record:

- Exact cell bounds, spacing, bit-to-screen orientation and shade patterns,
  including how lit and unlit cells are visually distinguished.
- How board drawing is identified, whether the same graphics or shades are
  reused for text, UI or unrelated screens, and whether board regions move
  between modes or puzzle variants.
- What the framebuffer contains during in-place redraws, LCD-off frames and
  page changes; compare runs with and without the no-flicker patch.

Treat the state addresses and sample coordinates in
[lights-out-design.md](lights-out-design.md) as hypotheses to verify for each
relevant scene, not a universal scene detector. Record evidence and the
supported scope before implementing rules. Do not copy the photo into the
repository or distribute ROM or BIOS data.

### 2. First implementation: classify the presented image

Prefer a small per-game presentation rule over a general-purpose shadow VRAM
system. At presentation time, use the **same pen-index frame that would
otherwise be displayed** to identify verified board regions and map their
shades to the lit/unlit palettes. Recognise the active board using verified
visual signatures, layout and cell patterns; constrain classification to
regions where the evidence supports it. Keep all unrecognised pixels in the
original LCD palette.

Critically, do not infer a held frame's colours from the *current* board RAM:
RAM can already describe a new move while no-flicker still displays the old
frame. Likewise, do not colour a half-drawn frame using a future board state.
Use information associated with the actual presented frame. Start with a
stateless image-based classifier so toggling the feature and loading a state
can colour an already-rendered frame immediately.

**Decision gate:** Verify that the displayed pixels and surrounding context
actually distinguish lit and unlit cells reliably across supported screens.
If they do not, do not guess or silently colour unrelated screens. Reassess
whether a frame-associated snapshot or a colour/provenance plane is necessary,
and specify how it handles writes, copies, page selection, held frames and
save-state restoration before implementing it. A generic per-game graphics
framework is outside this first milestone.

### 3. Integrate as an optional presentation patch

- Add a clearly named patch such as `lights-out/colour`, off by default and
  bound to the known cartridge's original CRC32 `496EFA62` and size 32,768
  bytes, using the existing patch identity conventions. Support the selected
  cartridge in either slot and never activate just because a matching cartridge
  is inserted while the BIOS or another cartridge is being displayed.
- Keep emulated VRAM, LCD registers, pen-index framebuffer, timing, input and
  sound unchanged. Do not alter ROM bytes or cartridge CRC. The original display
  remains the fallback for unsupported scenes and unmatched cartridges.
- Route desktop display and CLI PPM screenshots through a shared presentation
  conversion so `--patch lights-out/colour` has the same effect on both.
  Disabled output must remain byte-for-byte identical to today's output.
  Graphics diagnostics remain LCD-coloured unless explicitly changed later.
- Integrate with **Emulation > Patches**, existing settings persistence, and
  `--patch` / `--no-patch`. Enabling or disabling should take effect without
  a power cycle. Confirm the behaviour when the matching cartridge is ejected,
  the active slot changes, or a ROM-edit patch is also enabled.
- Treat colour selection as presentation configuration, not machine state.
  Loading an existing save state should retain the user's current colour
  setting and reconstruct the displayed result without replaying prior frames.
  Preserve existing state format and compatibility.

Scene/slot identification must itself be verified: the selected slot alone may
not prove that cartridge artwork is on screen. Prefer a conservative visual
match and fall back to the original palette whenever confidence is insufficient.

### 4. Verification

Add ROM-independent unit tests for the conversion and classifier using
synthetic, explicitly constructed frames:

- Disabled mode produces the existing RGB bytes; output dimensions and format
  remain 200 by 160 and RGBA/PPM as appropriate.
- Recognised lit and unlit cells use their respective palettes while outlines
  remain readable. The rest of a verified gameplay screen uses neutral and
  control-accent palettes; unsupported screens stay unchanged.
- Incomplete or ambiguous boards, non-game screens, LCD-off output, and a
  wrong cartridge fall back to the original palette; no out-of-bounds access.
- Both slots, enable/disable, reset, eject, active-slot changes and state load
  select the expected output without changing emulated state.
- A held old frame retains its old colours even if board RAM changes, and
  colourisation composes correctly with no-flicker enabled or disabled.

Add optional ROM-backed regression tests using the existing scripted sequence
in [`rom_boot.rs`](../crates/gc-core/tests/rom_boot.rs). Exercise the title,
selection, initial puzzle, first move and solve/next-puzzle checkpoints
documented in [lights-out-design.md](lights-out-design.md), plus a transient
redraw and a save/load during gameplay. With known ROMs present, assert:

1. Framebuffer CRCs and final machine save-state bytes match the equivalent
   run with colour disabled, for the same settings and input.
2. The colour output actually changes verified lit and unlit board pixels to
   their intended palettes, while unsupported scenes retain the LCD palette.
3. Desktop presentation and CLI PPM produce identical RGB pixels for the same
   presented frame and patch configuration.
4. No-flicker holds the same completed image **and its colours** during redraw;
   disabling it does not fabricate a completed board from changing RAM.

Inspect representative screenshots visually against the reference, especially
text, contrast, redraws and transitions. Clearly report skipped ROM-backed tests
when BIOS or cartridge images are unavailable. Run focused tests first, then
the relevant workspace tests and clippy before shipping.

## Completion criteria and follow-up

The first milestone (complete gameplay boards) and the second (every
cartridge-drawn screen found by the audit) are complete. Every frame in the
captured flows, other than the BIOS-owned loading animation and the two blank
transition frames, now resolves to a coloured scene.

Possible follow-ups: colour the BIOS cartridge-loading animation as part of the
BIOS colour plan, and audit the end-of-all-puzzles screen. Only consider more
general DMA/provenance tracking or colour packs for other games after this
experiment demonstrates a need and a reliable lifecycle.
