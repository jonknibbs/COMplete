# BIOS colour enhancement plan

## Goal

Provide an optional, display-only colour enhancement for **every** screen
the Game.com BIOS draws: the boot intro, the main menu, each built-in
application and its dialogs, the cartridge-loading animation and the
two-cartridge chooser. The original graphics, animation, timing, controls and
emulator behaviour are preserved, and frames a cartridge draws are never
BIOS-coloured.

The Game.com display is monochrome. These colours are an artistic
reinterpretation, not a reconstruction of original BIOS colours.

## Scope and visual direction

First target the known BIOS pair: internal CRC32 `A0CEC361` and external
CRC32 `E235A589`, identified in
[`bios.rs`](../crates/gc-core/src/bios.rs). Support boot and the six-icon
main menu with or without a cartridge inserted, every application reachable
from the menu, the loading animation and the two-slot chooser. Unknown BIOS
revisions keep the original LCD palette.

| Scene | Proposed treatment | Illustrative colours |
|---|---|---|
| Boot intro (sphere, starburst, flying TIGER, game.com logo) | Deep navy backdrop, light lettering with warm and cool accents | `#101A3A`, `#F2F2ED`, `#9B7130`, `#5EAED2` |
| Main menu | Muted neutral background; distinguish the six icons with complementary accent colours while keeping labels readable | `#D6D9D4`, `#568AC0`, `#D89754`, `#77A77E` |
| Phone book, calendar, calculator, high score, solitaire | The matching menu icon's palette over the whole screen, plus object accents: gold phone-book smileys and high-score stars, a red calendar Sunday column, a green calculator LCD, green solitaire felt with red/white cards | Menu icon palettes; `#D8A020`, `#B03030`, `#6E8470`, `#C82434` |
| Default BIOS theme: loading animation, white flashes, Exit dialog, two-cartridge chooser, part-drawn transitions | The menu's cartridge blue, with a near-white pen 4 so fades stay continuous | `#162839`, `#4D8AC0`, `#AAC6DB`, `#EEF0EA` |
| Cartridge-drawn frames | Never BIOS-coloured; the cartridge's colour pack, if one is installed (e.g. Lights Out), or the LCD palette | Existing LCD palette |

These are starting suggestions, not final artwork. Colours should follow the
existing image's shapes and shades; do not replace the BIOS screens, invent
new graphics, change the layout, or obscure text and selection feedback.
Review screenshots at native resolution as well as scaled up.

This work is not intended to correct known boot or menu animation timing
differences.

## Existing evidence

- The core presents a 200-by-160 pen-index framebuffer converted through
  `PENS`; the bitmap has two VRAM pages and four packed pixel values. See
  [hardware.md](hardware.md) and
  [`system.rs`](../crates/gc-core/src/system.rs).
- The known BIOS reaches the main menu at frame 1200 in the existing
  ROM-backed test, with framebuffer CRC32 `5301BD4E`. The test also restores
  a state saved at frame 600. See
  [`rom_boot.rs`](../crates/gc-core/tests/rom_boot.rs). Frame numbers and
  animation phases are capture checkpoints, **not** reliable runtime scene
  identifiers.
- The boot and menu checkpoints and known differences from hardware are
  covered by the current tests, the `bios-boot` and `bios-colour` scenarios,
  and [mame-compat.md](mame-compat.md).
- [hardware-reference-videos.md](hardware-reference-videos.md) describes the
  local hardware footage and extracted boot, logo and menu frames. These are
  useful for understanding shapes and timing, not as evidence of original
  colours. The footage and extracted images are ignored third-party reference
  material and must not be copied into the repository.
- The graphics viewer can inspect BIOS ROM, VRAM and DMA transfers. Its
  diagnostic trace is not a persistent representation of the displayed
  frame.

## Implemented scope

### Initial milestone (signatures)

- The core's display-only presentation conversion recognises 16×16 image
  signatures from captured startup-logo frames and stable regions of the
  animated menu. Recognition requires both known BIOS CRCs.
- The desktop **Preferences → Video → BIOS colour** preference and CLI `run --bios-colour`
  option are independent of cartridge patches and default off. The desktop
  setting is remembered. The CLI reports unsupported BIOS identities.
- The standard pen-index framebuffer and its CRC remain unchanged. Desktop
  RGBA output and CLI PPM screenshots share the core conversion.

### Full route coverage (ownership)

Signatures alone cannot cover every BIOS screen: the intro animates
continuously, the loading animation and flashes have no stable content, and
the application screens change with user data. Image signatures also cannot
tell a BIOS screen from a cartridge screen that happens to look similar. The
full-route design therefore separates *who owns the screen* from *which
scene it shows*.

**Ownership** ([`system.rs`](../crates/gc-core/src/system.rs)). The BIOS
owns the display from power-on and reset until it launches the cartridge.
The launch is detected from execution: the first non-halted instruction that
moves the program counter from outside a cartridge window into a cartridge
window (a mapped bank whose source is a cartridge) **without changing the
stack pointer**. BIOS probes call into the cartridge and so change the stack
pointer; the launch is a jump. Across all 24 local cartridges the launch is
the kernel's jump at `3F82`, between frames 900 and 910 when Cartridge is
tapped at frame 600. Ownership is sticky: games continue to call kernel
services for hundreds of frames, so "recently executed BIOS code" is not a
usable signal. It returns to the BIOS on power-on, on reset, or when the main
menu signature is presented again. Each presented frame records its owner
after rendering, so a held frame keeps the owner it was drawn under.

**Scenes** ([`gc-enhance/src/bios_colour/`](../crates/gc-enhance/src/bios_colour/mod.rs);
the main-menu signature used for launch tracking stays in
[`gc-core/src/presentation.rs`](../crates/gc-core/src/presentation.rs)). For a
BIOS-owned frame the checks run in order: main-menu signature, startup-logo
signature, application, intro, and finally the default theme. Every
BIOS-owned frame is therefore coloured; recognition only chooses how.

- *Applications* are recognised from 16 fixed 8×8 chrome blocks each (at
  least 10 must match), chosen away from user data and the Exit dialog.
- *Intro* frames are those with at least 70% of pixels in pen 0.
- The shared *Exit dialog* (a 4-pixel pen-0 frame around 8,40–184,120) is
  drawn in the default theme over an application palette.
- Solitaire felt is found by flood fill from the table edges, so cards and
  empty foundation slots are coloured separately even as they move.

**Launch carry-over.** The cartridge's title wipes in column by column over
the loading animation. For up to 60 frames after launch, columns of the
presented frame that are unchanged from the last BIOS frame (and that contain
picture, not a single pen) keep their BIOS colours, so the wipe does not flash
back to green. After that, and for any column the cartridge has redrawn,
the cartridge's own presentation applies.

**State.** Colour preferences are still excluded from save states, but the
launch tracking is machine state: save state version 6 stores the launch
state and the presented frame's owner after the framebuffer. Older states
load with an *unknown* owner, which keeps the initial-milestone behaviour
(menu and logo signatures only) until the next reset or menu visit. The
carry-over is not resumed across a load.

**Two cartridges.** The chooser shown with both slots populated is
BIOS-owned and uses the default theme; launching either slot hands over as
above. The core API (`insert_cart(1, ..)`) and CLI `dump --cart2` can
populate slot 2; CLI `run` currently has no `--cart2` option.

### Remaining limitations

- Transition frames drawn part-way (the calendar frame before its content,
  the solitaire Tiger splash) use the default theme rather than their
  application palette for a few frames.
- Only the known BIOS pair is supported; other revisions stay uncoloured.
- Application accents use fixed screen regions verified against the known
  BIOS; they are not guaranteed for user data that fills unusual layouts.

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

The implemented design follows this: execution decides only *ownership*
(whether the BIOS or the cartridge drew the frame), recorded when the frame
is presented, and the image decides the scene.

### 2. Choose a safe presentation method

Start with the approach the hand-coded Lights Out colouring used (since
replaced by a colour pack, 2026-12-05): apply verified scene-specific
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

- Extract or reuse a shared presentation conversion with the other colouring
  (today, colour packs) rather than duplicating RGB conversion in each frontend.
  Preserve the existing pen-index framebuffer, hardware palette, game logic,
  timing, sound and ROM/BIOS bytes. The only save-state change is the
  version 6 launch tracking described above.
- Add a **system-level BIOS colour** option, off by default, visible without
  any cartridge. Persist the desktop choice separately from cartridge patch
  settings. Give the CLI an explicit equivalent option for `run --screenshot`;
  a cartridge `--patch` cannot currently represent BIOS-only activation.
  Toggle without a power cycle and allow a current frame to be recoloured.
- Match both known BIOS identities; fall back to the original palette for
  unverified revisions. A mismatch or unsupported revision should be clearly
  communicated in the desktop and CLI rather than reporting colour as active
  when it cannot apply. Missing BIOS files continue to use existing errors.
- Keep BIOS colour and colour packs independent: BIOS colour can stay on
  with no pack installed, and a pack can colour a cartridge with BIOS colour
  off. BIOS colour applies only to BIOS-owned frames and packs only to
  cartridge frames. On transitions, select a rule only when its matching
  scene is verified. For ambiguous overlaps, default to the original palette
  instead of applying both rules or guessing.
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
  two cartridges. Check the chooser is coloured and game screens remain
  uncoloured by BIOS colour after launch.
- Visually review a sequence of frames, not just one screenshot, for palette
  popping, false matches, motion, icon readability and selection feedback.
  Record supported scenes and any fallback intervals.

**Implemented checks**

- Unit tests in `gc-enhance/src/bios_colour/` cover application recognition, intro
  detection, accents, the Exit dialog and the carry-over column rule;
  `savestate` tests cover version 6 and rejection of invalid ownership bytes.
- `rom_boot.rs` expects the default theme at frame 450 and the menu at 1200
  (raw CRC unchanged), visits the intro and each application including the
  Exit dialog, and checks the launch: detection between frames 900 and 910,
  carry-over immediately afterwards, plain output 70 frames later, save/load
  during loading and in game, legacy states loading as unknown, and reset
  handing ownership back to the BIOS.
- Contact sheets of the intro, loading, every application and the
  two-cartridge chooser were reviewed frame by frame, and all 24 local
  cartridges were swept to confirm launch detection and that no frame after
  launch is BIOS-coloured.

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
4. Document supported BIOS identity, scenes, settings and limitations.
5. Extend to every BIOS route using execution-based ownership: intro,
   applications and dialogs, loading animation and two-cartridge chooser,
   with a default theme for unrecognised BIOS frames and a clean hand-over at
   cartridge launch. **Done.**

Completion means every BIOS-owned frame of the known BIOS is coloured, no
cartridge-owned frame is BIOS-coloured, the feature works with no cartridge,
original output remains the default, and the verification above passes.
