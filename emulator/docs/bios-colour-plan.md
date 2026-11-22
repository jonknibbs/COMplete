# BIOS colour enhancement plan

## Goal

Create an optional, display-only colour enhancement for the Game.com BIOS
boot sequence and main menu. The startup animation and menu should showcase
the same colour-presentation capability planned for
[Lights Out](lights-out-colour-plan.md), while preserving the original
graphics, animation, timing, controls and emulator behaviour.

The Game.com display is monochrome. These colours would be an artistic
reinterpretation, not a reconstruction of original BIOS colours. This document
is a plan; no colour feature or BIOS modification is implemented here.

## Scope and visual direction

First target the known BIOS pair: internal CRC32 `A0CEC361` and external
CRC32 `E235A589`, identified in
[`bios.rs`](../crates/gc-core/src/bios.rs). Support boot and the six-icon
main menu with or without a cartridge inserted. If reliable identification is
not possible for a phase, keep that phase in the original LCD palette.

| Scene | Proposed treatment | Illustrative colours |
|---|---|---|
| Space, planets and stars | Deep navy backdrop, light stars and differently coloured planets | `#101A3A`, `#E9F1FF`, `#4D9BD8`, `#D89549` |
| Tiger / game.com logos | High-contrast light lettering with restrained warm or cool accents | `#F2F2ED`, `#E5B440`, `#5EAED2` |
| Main menu | Muted neutral background; distinguish the six icons with complementary accent colours while keeping labels readable | `#D6D9D4`, `#568AC0`, `#D89754`, `#77A77E` |
| Transitions and unidentified screens | Preserve the original LCD appearance unless explicitly recognised | Existing LCD palette |

These are starting suggestions, not final artwork. Colours should follow the
existing image's shapes and shades; do not replace the BIOS screens, invent
new graphics, change the layout, or obscure text and selection feedback.
Review screenshots at native resolution as well as scaled up.

The optional two-cartridge selector and other BIOS applications are **not**
required for the initial milestone. They should remain unmodified unless
positively identified and deliberately added later. Likewise, this work is
not intended to correct known boot or menu animation timing differences.

## Existing evidence

- The core presents a 200-by-160 pen-index framebuffer converted through
  `PENS`; the bitmap has two VRAM pages and four packed pixel values. See
  [hardware.md](hardware.md) and
  [`system.rs`](../crates/gc-core/src/system.rs).
- The known BIOS reaches the main menu at frame 1200 in the existing
  ROM-backed test, with framebuffer CRC32 `EB1F2E82`. The test also restores
  a state saved at frame 600. See
  [`rom_boot.rs`](../crates/gc-core/tests/rom_boot.rs). Frame numbers and
  animation phases are capture checkpoints, **not** reliable runtime scene
  identifiers.
- [HANDOFF.md](../HANDOFF.md) identifies boot and menu checkpoints and notes
  known differences from hardware. Its older menu CRC is superseded by the
  current test and [mame-compat.md](mame-compat.md).
- [hardware-reference-videos.md](hardware-reference-videos.md) describes the
  local hardware footage and extracted boot, logo and menu frames. These are
  useful for understanding shapes and timing, not as evidence of original
  colours. The footage and extracted images are ignored third-party reference
  material and must not be copied into the repository.
- The graphics viewer can inspect BIOS ROM, VRAM and DMA transfers. Its
  diagnostic trace is not a persistent representation of the displayed
  frame.

## Investigation and design

### 1. Capture the full sequence

With the known BIOS, record representative frames across cold boot: blank
and transition frames, moving planets and stars, logo phases, and the complete
menu including icon animation and selection feedback. Exercise the menu with
no cartridge, one cartridge, and two cartridges; capture the transition into
and out of a game as well as the two-cartridge selector. Revisit the menu
after a game, reset and save-state load.

Use the existing CLI screenshot and scripted input facilities plus the
graphics viewer. Compare locally available boot reference images for scene
structure. Record the observed ranges, variable areas, scene signatures,
palette changes, and how the menu is drawn. Investigate drawing sources and
DMA operations if image content alone cannot distinguish elements.

Do not assume the executing PC, current MMU mapping, selected cartridge slot,
frame count, or a call to a BIOS routine uniquely identifies the image being
shown. Cartridges use BIOS services to draw; a frame can also persist after
the program has moved to another scene. Unknown BIOS revisions and scenes
must not be guessed from similar-looking graphics.

### 2. Choose a safe presentation method

Start with the approach proposed for Lights Out: apply verified scene-specific
colour rules to the **presented pen-index frame**, without modifying machine
state. Identify scenes from conservative visual signatures and apply colour
only to verified regions, preserving outlines and per-shade detail. Design
signatures to tolerate observed animation, changing text and selection
states, without matching unrelated cartridge screens. Unrecognised or
ambiguous frames fall back to the original LCD palette.

Simple fixed regions may work for stable menu icons, but moving planets and
partially drawn transitions require evidence rather than assumptions. If the
same shade represents unrelated objects in one region, or moving imagery
cannot be distinguished reliably, do not claim those scenes are supported.
Evaluate frame-associated metadata or a colour/provenance plane as a separate
design decision, including writes, transparency, copies, page flips, held
frames, reset and state restoration. Do not rely on the current diagnostic
trace surviving a save-state load.

The displayed frame, not current CPU or RAM state alone, governs its colours.
In particular, any display hold must keep the colours associated with the
held image, even while the machine advances.

### 3. Shared feature and activation

- Extract or reuse a shared presentation conversion with the Lights Out
  enhancement rather than duplicating RGB conversion in each frontend.
  Preserve the existing pen-index framebuffer, hardware palette, game logic,
  timing, sound, ROM/BIOS bytes and save-state format.
- Add a **system-level BIOS colour** option, off by default, visible without
  any cartridge. Persist the desktop choice separately from cartridge patch
  settings. Give the CLI an explicit equivalent option for `run --screenshot`;
  a cartridge `--patch` cannot currently represent BIOS-only activation.
  Toggle without a power cycle and allow a current frame to be recoloured.
- Match both known BIOS identities; fall back to the original palette for
  unverified revisions. A mismatch or unsupported revision should be clearly
  communicated in the desktop and CLI rather than reporting colour as active
  when it cannot apply. Missing BIOS files continue to use existing errors.
- Keep BIOS and Lights Out settings independent: BIOS colour can remain on
  while the game option is off, and vice versa. On transitions, select a rule
  only when its matching scene is verified. For ambiguous overlaps, default to
  the original palette instead of applying both rules or guessing.
- Desktop output and CLI PPM screenshots must use the same presentation
  result for the same frame and settings. Existing graphics diagnostics retain
  their LCD palette unless a future change explicitly adds colour support.
  Disabled output must remain byte-for-byte unchanged.
- Colour settings are presentation preferences, not emulated machine state.
  Loading an existing state keeps the current preference and recolours its
  presented frame without requiring a replay from boot. Test reset, BIOS
  replacement, cartridge insertion/ejection, and both cartridge slots.

## Verification

**ROM-independent tests**

- Exercise colour conversion and scene matching with synthetic frames for
  recognised scenes, changing pixels inside allowed animated regions, and
  near-matches. Check selected palette values, unchanged outlines and
  unchanged non-target regions.
- Verify blank, LCD-off, incomplete, ambiguous and unrelated game frames
  fall back to the original LCD output; never colour an unrelated frame just
  because a cartridge calls BIOS code.
- Check unknown internal or external BIOS CRCs, both options independently
  enabled, overlapping signatures, and both cartridge slots.
- Verify enabled/disabled transitions, reset, BIOS replacement and state load,
  including a held image if display holds are active. Desktop and CLI RGB
  values must agree, and disabled RGBA/PPM output must match the existing path.

**Optional ROM-backed tests**

- Use the known BIOS pair and existing frame-1200 menu test as a baseline.
  Add captured, evidence-backed checkpoints for the supported boot phases,
  animated menu and transitions. Verify actual RGB pixels in identified
  regions, not merely that the output differs.
- Run identical scripted inputs with colour on and off and compare underlying
  framebuffer CRCs and save-state bytes at matching checkpoints; also retain
  the existing frame-1200 CRC and frame-600 save/load regression. Exercise
  colour toggling, load during boot and at the menu, and returning from a game.
- Test boot and menu without a cartridge, with each slot populated, and with
  two cartridges. Check the unsupported selector and game screens remain
  uncoloured unless their own independently enabled rule matches.
- Visually review a sequence of frames, not just one screenshot, for palette
  popping, false matches, motion, icon readability and selection feedback.
  Record supported scenes and any fallback intervals.

Report skipped ROM-backed checks when the BIOS is unavailable. Run focused
tests first, followed by relevant workspace tests and clippy for the final
implementation. Do not commit BIOS dumps, cartridge ROMs, reference footage
or extracted third-party images.

## Milestones

1. Capture and document scene evidence and matching constraints.
2. Implement shared, opt-in presentation conversion and a conservative main
   menu colour treatment; prove disabled output and machine state unchanged.
3. Add boot phases that can be recognised reliably, and validate transitions,
   save/load, cartridge interactions and desktop/CLI parity.
4. Document supported BIOS identity, scenes, settings and limitations. Revisit
   other BIOS screens or more sophisticated tracking only after the showcase
   is reliable.

Completion means the known BIOS menu and at least one positively identified
boot phase are visibly coloured, the feature works with no cartridge, original
output remains the default, unrecognised content falls back safely, and the
verification above passes. If the evidence does not support one of those
scenes, document the gap rather than presenting a speculative rule as complete.
