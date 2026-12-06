# colourize

Tools for making colour packs (`.gcpack`) for whole games from headless runs.
The desktop Colourizer (**Tools → Colourize...**) is easier for touch-ups.
This tool suits colouring every level and menu of a game systematically. Packs
are described in [docs/colour-pack-plan.md](../../docs/colour-pack-plan.md).
Requires Python 3 and Pillow.

A pack is generated from a **spec**: a text file listing ramps and the ROM
artwork each ramp paints. Specs are kept next to their packs in
[colour-packs/](../../colour-packs/), so a pack can be regenerated and extended.

**The `.gcpack` is the source of truth; the spec is a generator.** The desktop
Colourizer edits packs directly, with per-pixel regions a spec cannot express.
Once a pack has been edited there, rebuilding it from its spec would throw those
edits away. Before rebuilding, check which packs their specs still produce:

```powershell
python tools/colourize/colourize.py check --roms ..\Roms --kernel EXTERNAL_BIOS.bin
```

`generated` packs can be rebuilt freely. For an `edited` pack, either keep
working on the pack in the Colourizer, or first bring the spec up to date with
the pack's changes. When this was added, Jeopardy!, Lights Out and Sonic Jam
were edited and the other packs were generated.

## Workflow

1. **Record what the game draws.** Run it headless with scripted input that
   reaches the screens and levels to colour, and log every ROM blit:

   ```powershell
   gc-cli run --cart "..\Roms\Sonic Jam (1998) (71-734).tgc" --frames 9500 `
     --tap 1200:30:40:60 --press 2150:a:10 ... --blit-log s3.tsv
   ```

2. **Group the blits into art objects.** Show only those the spec does not
   paint yet:

   ```powershell
   python tools/colourize/colourize.py objects --rom GAME.tgc --kernel EXTERNAL_BIOS.bin `
     --spec colour-packs/game.spec --out survey s3.tsv s2.tsv
   ```

   This writes `objects.json` and labelled sheets (`objects_N.png`). The
   sheets are rotated to screen orientation, because ROM artwork is stored
   column-major like VRAM. Clipped and animated variants of one graphic are
   grouped into one object. Objects drawn identically from two adjacent banks,
   such as detail planes, are merged.

3. **Classify.** Add a `paint` line per object to the spec, copying `banks`,
   `rect` and `opaque` from `objects.json`. Later lines win where they
   overlap. The spec format is documented at the top of `colourize.py`.

4. **Build and check:**

   ```powershell
   python tools/colourize/colourize.py build --rom GAME.tgc --kernel EXTERNAL_BIOS.bin `
     colour-packs/game.spec -o colour-packs/game.gcpack
   gc-cli run ... --colour-pack colour-packs/game.gcpack --sheet check.png --tags tags.png
   ```

   `--tags` reports coverage. If a pixel has the wrong colour,
   `--origin-at X,Y` prints its bank and sheet coordinates. Use them to find
   the `paint` line to change.

## Frames no run reaches

Surveys only see what was drawn. Rare animation frames, such as a death or
an idle wait, can be missing. `sprites` instead cuts whole banks into sprites
(connected shapes) and shows those the spec does not paint yet:

```powershell
python tools/colourize/colourize.py sprites --rom GAME.tgc --spec colour-packs/game.spec `
  --pair --out sprites 2E 30 32
```

`--pair` treats each bank and the next as one image. `--ramp 1` lists the
sprites mostly painted with ramp 1 instead, to catch misclassified ones. Some
sprite sheets pack sprites so tightly that a shape covers several sprites.
Paint those from coordinates read off the bank instead.

## Notes

- **Shared artwork:** a game may reuse the same artwork in different places.
  In Sonic Jam, one triangle is both the Character Select arrow and Emerald
  Hill's slope. A spec can give such artwork only one colour.
- **Opaque blits:** these draw zero pixels too. Mark objects drawn that way
  `opaque`, or their background pixels stay in LCD colours.
- **Hollow sprites:** some games draw sprites as outlines whose inside is
  pixel value 0, the same as the ground around them (Frogger's cars). Mark
  those `solid`: the enclosed zeros take the sprite's ramp and the ground
  around it keeps the ramp painted underneath (paint the ground `opaque` first).
- **Kernel artwork:** the kernel (external BIOS) holds shared artwork such as
  Sonic Jam's full-screen clear. Use `fill` for such areas.
