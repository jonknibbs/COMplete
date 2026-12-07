# Sonic Jam colour enhancement plan

## Goal

Give the Game.com *Sonic Jam* an optional, display-only colour treatment that
feels like a classic Sonic game while preserving the original pixels, dithering,
animation, controls, sound and timing. The Game.com screen was monochrome:
these colours are an artistic interpretation, not recovered original colours.
Do not replace sprites, redraw artwork or import assets from another game.

The first playable milestone is the title, selection screens and the opening
Sonic 3 area with Sonic. Then extend the same treatment to the opening Sonic 2
and Sonic & Knuckles areas and to Tails and Knuckles. Later levels, bosses,
transitions and other screens need their own evidence before being coloured.
Anything not confidently identified retains the original LCD palette.

This is a plan, not an implemented feature. In particular, a blue/green tint
over the entire screen is not sufficient: Sonic, the scenery, rings and the HUD
should be independently coloured where they can be identified correctly.

For an original, illustrative preview of the proposed palette, see
[sonic-jam-colour-mockups.png](sonic-jam-colour-mockups.png). The four concept
screens show colour direction only; they are not screenshots, recovered game
art or depictions of the characters.

## Starting point and observed screens

- The supported cartridge candidate is the 2 MiB image with CRC32 `8B4A63F9`.
  The local `Sonic Jam (USA).tgc` and `Sonic Jam (1998) (71-734).tgc` files
  have identical SHA-256 hashes. Initial captures used the known internal and
  external BIOS CRCs `A0CEC361` / `E235A589`. See
  [sonic-jam-design.md](sonic-jam-design.md) for the cartridge and renderer
  investigation.
- The screen is a 200-by-160 bitmap. The final framebuffer contains five
  possible pen indices, not separate background and sprite layers; the four
  packed pixel values are mapped through the current LCD contrast setting.
  Do not assume one pen always means sky, Sonic, a ring or an outline. See
  [`system.rs`](../crates/gc-core/src/system.rs).
- In sampled gameplay the game draws 16-by-16 background tiles and moving
  objects with DMA, flips between two VRAM pages and takes several vblanks to
  draw a game loop. Many images use a colour pass followed by a companion
  mask pass that writes opaque zeroes. The graphics viewer can investigate
  these transfers, but its per-vblank trace is optional and is cleared on
  reset and state load; it is not a persistent colour layer.
- The working tree has a shared presentation conversion for BIOS and Lights
  Out colour in [`presentation.rs`](../crates/gc-core/src/presentation.rs),
  with a `PresentationEffect` on cartridge patches. Desktop display and CLI
  screenshots use that conversion; BIOS colour is a separate, off-by-default
  setting in [`settings.rs`](../crates/gc-desktop/src/settings.rs). This work
  is in progress, so check the final interfaces when implementing Sonic.

### Capture checkpoints

The following were checked with the release CLI at stock CPU speed, instant
DMA and the BIOS pair above. From power-on, tap `(30, 40)` at frame 1200 for
60 frames, then press A at frames 2150, 2450 and 2650 for 10 frames each.
Only inputs before a checkpoint apply to it.

| Frame | Pen-buffer CRC32 | Observed screen |
|---:|---|---|
| 1700 | `E5C9FB2B` | Legal text |
| 2100 | `CCA72294` | Sonic Jam title, Sonic and wings, checkerboard background and `GAMESTART` |
| 2400 | `D3E2CBA0` | Game select, Sonic 3 card |
| 2600 | `8F2952C7` | Character select, Sonic portrait |
| 3100 | `BBBE544C` | Sonic 3 opening gameplay: sky, clouds, grass, terrain, Sonic and HUD |

The first four CRCs agree with the older design notes. The frame-3100 capture
above differs from their `090FAE73`; the cause has not been established. Treat
both as capture checkpoints, not scene identifiers, and re-baseline against the
build and timing mode used for future tests.

Branching from saved states also confirmed the other selections. Input frame
numbers below are **relative to the loaded state**, and captures use instant
DMA:

| Saved at | Inputs after load | Run for | CRC32 | Observed |
|---:|---|---:|---|---|
| 2400 | Right at 10 for 8; A at 180 and 340 for 10 each | 800 frames | `8807F1D5` | Sonic 2 opening gameplay with Sonic |
| 2400 | Left at 10 for 8; A at 180 and 340 for 10 each | 800 frames | `DF86D647` | Sonic & Knuckles opening gameplay with Sonic |
| 2600 | Left at 10 for 8; A at 170 for 10 | 700 frames | `342898F3` | Sonic 3 opening gameplay with Tails |
| 2600 | Right at 10 for 8; A at 170 for 10 | 700 frames | `63448F52` | Sonic 3 opening gameplay with Knuckles |

The selection screens also showed Sonic 2 and Sonic & Knuckles cards and
Tails and Knuckles portraits. The opening areas have visibly different
scenery: Sonic 2 has tall grass and patterned columns, Sonic 3 has grass and
textured terrain, and Sonic & Knuckles has large mushrooms. These observations
do not establish the colours or identities of every later level or object.

The desktop enables estimated hardware DMA timing by default. With
`--dma-timing`, the original power-on sequence reached Sonic 3 gameplay at
frame 3300, CRC32 `610B02B8`. Capture both timing modes rather than assuming
the same frame numbers produce the same image. Never use an elapsed frame
number as the runtime scene detector.

For a reproducible baseline, run from the `emulator` directory after building
the release CLI:

```powershell
$env:GC_ROM_DIR = (Resolve-Path '..\Roms').Path
$cart = Join-Path $env:GC_ROM_DIR 'Sonic Jam (1998) (71-734).tgc'
.\target\release\gc-cli.exe run --cart $cart --frames 3100 `
    --tap '1200:30:40:60' --press '2150:a:10' `
    --press '2450:a:10' --press '2650:a:10' `
    --screenshot (Join-Path $env:TEMP 'sonic-jam-colour-baseline.ppm')
```

For the branch captures, save at frame 2400 or 2600 with the applicable
power-on inputs, then use `--load-state`, `--frames` and the relative presses
in the table. Use `--dump-frames` or the graphics viewer to study motion and
draw order. Keep ROMs, BIOS files, generated states, screenshots and
ROM-derived artwork out of the repository.

## Visual direction

Aim for bright, readable colour with dark outlines, restrained highlights and
the original pixel-art texture intact. The values below are starting swatches,
not a direct mapping from pen number to RGB. Assign each shade only after its
semantic region and original shading have been verified.

| Element | Suggested colours | Treatment |
|---|---|---|
| Shared ink and highlights | `#172033`, `#3B4658`, `#F7F9F4` | Keep outlines and small text crisp; use near-white rather than a glow. |
| Sonic | `#123A8B`, `#1967D2`, `#70B6FF`; muzzle `#F2BC89`; shoes `#D92D3B` | Blue quills, peach muzzle/belly, red shoes and light gloves where those details are identifiable. |
| Tails | `#995B12`, `#EAA323`, `#FFD35A`; cream `#FFF0D0` | Golden-orange fur, light muzzle/tail tips and gloves; distinguish from rings. |
| Knuckles | `#8D1E2C`, `#D8313C`, `#FA7065`; muzzle `#EFB38E` | Red body, light gloves; reserve shoe accents for verified pixels. |
| Rings and ring accents | `#99620D`, `#F2BA24`, `#FFF09A` | Gold with a bright highlight and dark edge; do not colour every similarly shaded pixel gold. |
| Sky and clouds | `#5FB8E8`, `#A9DFF5`, `#F4FAFC` | Airy blue sky and light clouds, retaining the original dither pattern. |
| Grass and foliage | `#185C32`, `#398F38`, `#86CD4B` | Layer greens so the playable ground stays distinct from the sky and player. |
| Earth and stone | `#593A28`, `#A86B3D`, `#DEAC6A` | Warm browns and tan, with the original texture and deep edges preserved. |
| Mushrooms | `#713D78`, `#AF69A4`, `#E4ACCC`; stems `#D7B083` | A muted purple/rose accent for verified mushroom shapes, not a global level tint. |
| UI and menu accents | `#172A50`, `#3679B7`, `#F6CB42`, `#F8F5DF` | Dark blue checkerboard, warm logo accents and high-contrast labels/selection feedback. |

Proposed scene treatments:

- **Title:** blue Sonic, warm gold/cream wings and logo accents, and a
  blue/navy checkerboard. Keep `GAMESTART` readable and preserve all existing
  silhouette, text and animation. Use fine masks where the logo, character
  and background overlap rather than broad rectangular colour bands.
- **Game select:** a consistent dark-blue checkerboard and legible cream
  headings, with gold accents on the existing Sonic 2, Sonic 3 and Sonic &
  Knuckles cards. Avoid guessing the colours of tiny dithered cover details.
- **Character select:** the same background and UI, with each verified
  portrait using its own Sonic, Tails or Knuckles palette. Preserve arrows and
  selection feedback.
- **Sonic 3 opening:** light blue sky, near-white clouds, green vegetation
  and warm brown terrain. **Sonic 2 opening:** a similar sky with a distinct
  green-and-ochre treatment for its grass and columns. **Sonic & Knuckles
  opening:** green ground with muted rose/purple mushroom caps and tan stems.
  These are visual starting points, not assertions about original hardware.
- **Gameplay objects and HUD:** gold rings, character-coloured life portraits
  where identified, and neutral high-contrast score/time/ring text. Give
  enemies, hazards and items their own verified palettes later; do not colour
  an unidentified object as a ring or a character just because it has the
  same shade.

Review at native 200-by-160 and at integer scale. A colour choice must not
erase outlines, merge adjacent dithered shades, obscure the HUD or make
characters and hazards hard to distinguish from the background.

## Design and implementation

### 1. Map scenes and assets before choosing a classifier

Capture sequences, not only stills: title animation, each game card, all three
portraits, gameplay standing and moving in both directions, jumping/rolling,
camera scrolling, rings, collisions, partial clipping, overlays and
transitions. Include each opening area, death/restart and the return to menus.
Record exact asset sources and which artwork is reused across scenes. Compare
both VRAM pages and use the graphics viewer to examine draw order, DMA source
addresses, palette, transparency, the companion mask pass, flips and clipping.

Determine whether stable image signatures and final pixels can distinguish
each scene and each visible object without false positives. A HUD signature
alone is insufficient because multiple games share it. A selected cartridge,
current PC, current RAM position, elapsed frame or current game/character
selection alone is not proof of what is actually on the display: a previous
frame can remain visible while the machine advances.

### 2. Prefer image-based rules where they are reliable

For static title and menu artwork, start with conservative, scene-specific
signatures and fine per-pixel masks applied to the **presented** pen-index
frame. Account for observed animation, changing selection and partial draws.
Do not match a whole-frame CRC as a runtime rule. Colour only verified shapes;
leave ambiguous pixels and unidentified scenes in the LCD palette.

For moving gameplay, prototype whether verified sprite/tile templates plus
the presented image can reliably identify visible pixels and occlusion. Fixed
screen rectangles around Sonic, or a sky/ground split by screen Y, will fail
as objects and the camera move. In particular, the same pen can belong to
Sonic, a ring, the HUD and scenery in the same frame.

**Decision gate:** require the coverage and false-colour checks below for the
opening Sonic 3 area. If image matching cannot distinguish a sprite from its
background or correctly handle animation and occlusion, do not fake a
successful gameplay treatment. Use the provenance approach below, or leave
that part uncoloured and document the limitation.

### 3. If necessary, track colour provenance alongside VRAM

An optional host-only sidecar can record a semantic colour role per physical
VRAM pixel as verified assets are written. It is not a hardware sprite table
and must not affect emulated bytes or cycles. Design and test it explicitly:

- Track both VRAM pages at the same physical-pixel granularity and address
  wrapping as the DMA and CPU write paths in
  [`bus/`](../crates/gc-core/src/bus/). Associate roles with
  verified source artwork and per-asset detail masks, including source
  offsets, directions, clipping and palette mapping.
- Update roles in draw order, including writes that leave the pen value
  unchanged. Transparent source pixels leave the underlying role alone;
  opaque zeroes overwrite it. Verify the paired colour/mask passes together
  before assigning a role to mask pixels. Unknown writes must invalidate the
  affected roles, not inherit an earlier object's colour.
- Propagate roles for verified VRAM copies and any intermediate RAM copies
  actually used by the game. If a copy or CPU write cannot be classified,
  mark its destination unknown and retain the LCD colour there. Never infer
  an entire page is valid merely because a clear was observed.
- Snapshot roles together with the pen framebuffer at the same presentation
  boundary and selected page. A held frame must retain its own roles while
  VRAM, RAM and the other page continue to change. Apply the colour to the
  captured pens, not to the current LCD register or a later character state.
- Allocate and update this tracking only when needed. It must not depend on
  the graphics window being open or its diagnostic trace surviving a frame.
  Investigate host cost as well as correctness.

Existing save states contain the pen framebuffer and VRAM, not draw history.
For a provenance-based implementation, clear the sidecar on successful load,
reset, cartridge replacement/ejection and relevant configuration changes.
Keep the user's colour preference, but show LCD colours for unknown gameplay
pixels until a verified redraw rebuilds the roles; a paused loaded frame may
therefore stay monochrome. Report the temporary rebuild state in the desktop
and when relevant to a CLI screenshot. Static image-matched scenes may colour
immediately. Do not serialize speculative provenance or silently claim instant
restoration. If immediate gameplay recolouring after load is required, first
design and approve a compatible reconstruction or persistence scheme.

### 4. Activation and integration

- Add an off-by-default, presentation-only cartridge patch such as
  `sonic-jam/colour`, using the existing **Emulation > Patches**, persisted
  patch preferences and CLI `--patch` / `--no-patch` conventions. Match
  `original_crc` `8B4A63F9` and size `0x200000`; neither filename is special.
  Start with the captured BIOS pair and clearly report unsupported identities.
- The working-tree [`Patch`](../crates/gc-core/src/patches.rs) already has a
  `presentation_effect` for Lights Out. Extend that mechanism and wire the
  Sonic effect through the shared conversion; registering a patch with no
  effect alone would not colour anything. Reuse the patch map in `settings.rs`
  rather than adding an unrelated global Sonic setting. Toggling must not
  power-cycle the machine.
- Check the actual displayed scene in addition to cartridge identity and slot;
  a Sonic cartridge can be inserted while the BIOS or another game is on
  screen. Support either slot in core/desktop, and do not assume the selected
  slot or executing code identifies a held image. Initial asset rules are for
  the unmodified ROM; an in-memory ROM-edit patch can retain `original_crc`
  while changing graphics. Reject or fall back for unverified combinations
  and report why until their assets have been checked.
- Extend the shared presentation conversion rather than implementing separate
  desktop and CLI palettes. BIOS colour, the Lights Out pack and Sonic colours
  remain independent. Preserve existing BIOS colour and Lights Out pack
  behaviour when Sonic is off;
  if a Sonic rule and another enabled rule both match ambiguously, use the LCD
  palette rather than guessing or stacking treatments. Other verified games
  may still use their own enabled effects. `gc-cli run` currently accepts
  `--cart` for slot 1; exercise slot 2 through core/desktop tests rather than
  assuming it has a `run --cart2` option.
- Preserve the unmodified pen framebuffer, `PENS`, emulated VRAM, input,
  audio, frame timing, ROM/BIOS bytes and save-state format. With all colour
  effects off, output must match the LCD conversion byte for byte; turning
  Sonic off must not disable another enabled effect. Graphics diagnostics
  remain LCD-coloured unless separately changed later.

## Verification and completion

Add ROM-independent tests with synthetic frames and, if used, synthetic
write/copy sequences:

1. Check all pen values and LCD contrast mappings, RGBA dimensions and alpha,
   unchanged disabled output, exact candidate colours in verified regions,
   and unchanged pixels outside those regions.
2. Test similar-but-wrong images, legal/blank/LCD-off frames, partial draws,
   other games, wrong cartridge or BIOS, both slots, and conflicting BIOS/game
   signatures. Unknown and ambiguous pixels must remain LCD-coloured.
3. Exercise moving, flipped, clipped and overlapping objects, palette and
   transparency modes, opaque-zero mask writes, CPU writes, page flips,
   copies and held frames. A later write must never leave a stale role behind.
4. Test enable/disable, insertion/ejection, reset and save/load, including
   the explicit provenance-rebuild fallback if that design is chosen. Test
   BIOS, Lights Out and Sonic options independently and together.

Add optional ROM-backed checks for the verified cartridge and BIOS. Exercise
the baseline and branch sequences above in instant and timed DMA modes, and
capture at least 120 consecutive vblanks each for idle, movement in both
directions, and jump/roll in the supported Sonic 3 opening area. Review at
least five distinct visible Sonic poses, including an overlap or clipped pose:
for each clear, supported pose, at least 95% of manually identified visible
body pixels should receive Sonic's intended palette, with **zero** coloured
pixels outside the intended annotated regions. Ambiguous or occluded pixels
may fall back to LCD; they must not paint the background or another object.
Check actual ring, terrain, HUD and title/menu pixels as well, not merely that
the output differs. Expand this coverage requirement to each additional
character and opening area before declaring it supported.

For identical input and timing, compare raw framebuffer CRCs and save-state
bytes with colour enabled and disabled; they must match. Compare desktop RGBA
and CLI PPM RGB for the same presented frame and settings. Visually inspect
sequences for palette popping and false matches, including transitions and a
load during gameplay. With the feature off, benchmark at least three
equivalent release runs with the graphics viewer closed and target no more
than 5% median host-time overhead versus the existing path.

The first milestone is complete only when title/menu treatment and the tested
Sonic 3 opening gameplay are visibly and stably coloured, the patch is opt-in
and reversible, the tests above pass, and unsupported content falls back
safely. Document any untested scenes and skipped ROM-backed checks. Follow
with Sonic 2, Sonic & Knuckles, Tails and Knuckles, then map later levels and
objects individually rather than claiming whole-game coverage prematurely.
