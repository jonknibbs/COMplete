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

This is a plan, not an implemented feature. The initial scope is the active
puzzle board for the known cartridge, not automatic colourisation of all games
or a full recreation of the physical toy.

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
  See [`patches.rs`](../crates/gc-core/src/patches.rs) and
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
assets, or new button shapes in the first version. If a region cannot be
identified confidently, show it in the original LCD palette.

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
- Integrate with **Cartridge > Patches**, existing settings persistence, and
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
  remain readable. Similar shades outside verified cell regions stay unchanged.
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

The first milestone is complete when the known cartridge's tested active
board shows clearly distinguishable red lit and grey unlit cells, the feature
is opt-in and reversible, unsupported scenes safely retain the original
palette, and the verification above passes. Document any untested modes or
visual limitations rather than claiming full game coverage.

After that, consider colouring additional verified title and menu elements.
Only consider more general DMA/provenance tracking or colour packs for other
games after this experiment demonstrates a need and a reliable lifecycle.
