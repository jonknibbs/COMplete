#!/usr/bin/env python3
"""Build Game.com colour packs from gameplay surveys.

Workflow (see README.md in this folder):

1. Record what a game draws:
       gc-cli run --cart GAME.tgc ... --blit-log survey.tsv
2. Group the blits into art objects and render labelled sheets:
       colourize.py objects --rom GAME.tgc --spec game.spec --out DIR survey.tsv...
   Sheets show only objects the spec does not cover yet, rotated to screen
   orientation (ROM artwork is stored column-major, like VRAM).
3. Add `paint` lines for those objects to the spec, then build the pack:
       colourize.py build --rom GAME.tgc --kernel KERNEL.bin game.spec -o game.gcpack
   The pack, not the spec, is the source of truth: the desktop Colourizer edits
   packs directly. Before rebuilding a pack, check that its spec still builds it
   exactly (`generated`, not `edited`):
       colourize.py check --roms ROM_DIR --kernel KERNEL.bin [colour-packs]

Spec format (UTF-8 text, `#` comments):
    cart <CRC32> <size hex>             as in a pack
    name <text>
    ramp <index> <name> <5 x r,g,b>     as in a pack
    paint <ramp> <source> <banks> <x0> <y0> <x1> <y1> [opaque|solid]
        Colours the non-zero pixels (all pixels with `opaque`) of a rectangle
        of 2bpp artwork in each listed 16 KiB bank (comma-separated hex).
        `solid` also colours zero pixels enclosed by the artwork (not linked to
        the rectangle's edge through zero pixels), e.g. a hollow car's body.
        Coordinates are in the bank's 256x256 artwork sheet (64 bytes per row).
        Later lines win where they overlap.
    fill <ramp> <source> <offset hex> <width> <height>
        Colours every pixel of a rectangle starting at a byte offset, with
        64 bytes per row (e.g. a full-screen clear in the kernel).
    writer <source> <offset hex> <ramp>  as in a pack; copied to its end
        Colours pixels the CPU wrote from the routine at that ROM offset
        (screens a kernel routine decompresses, CPU-drawn text).

Requires Pillow.
"""

from __future__ import annotations

import argparse
import collections
import json
import sys
import zlib
from pathlib import Path

from PIL import Image, ImageDraw

BANK = 0x4000
STRIDE = 64
SHADES = {1: (0x8F, 0xCF, 0x8F), 2: (0x6F, 0x8F, 0x4F), 3: (0x0F, 0x4F, 0x2F)}
EMPTY = (45, 45, 70)


class Artwork:
    """2bpp artwork in a ROM file, addressed by bank and sheet coordinates."""

    def __init__(self, data: bytes):
        self.data = data

    def value(self, bank: int, x: int, y: int) -> int:
        if not (0 <= x < 256 and 0 <= y < 256):
            return 0
        index = bank * BANK + y * STRIDE + x // 4
        if index >= len(self.data):
            return 0
        return (self.data[index] >> (6 - 2 * (x % 4))) & 3

    def raw(self, offset: int, pixel: int) -> int:
        if offset >= len(self.data):
            return 0
        return (self.data[offset] >> (6 - 2 * pixel)) & 3


def read_blits(paths: list[Path]):
    """Distinct (source, offset, pixel, width, height, reverse_x, reverse_y)
    with use counts and an example frame."""
    seen: dict[tuple, list] = {}
    for path in paths:
        with open(path, encoding="utf8") as log:
            header = log.readline().rstrip("\n").split("\t")
            col = {name: i for i, name in enumerate(header)}
            for line in log:
                f = line.rstrip("\n").split("\t")
                if f[col["source"]] == "ext":
                    continue
                key = (
                    f[col["source"]],
                    int(f[col["offset"]], 16),
                    int(f[col["pixel"]]),
                    int(f[col["width"]]),
                    int(f[col["height"]]),
                    f[col["reverse_x"]] == "1",
                    f[col["reverse_y"]] == "1",
                )
                entry = seen.setdefault(key, [0, int(f[col["frame"]]), f[col["transparent"]] == "1"])
                entry[0] += 1
    return seen


def blit_rect(offset, pixel, width, height, reverse_x, reverse_y):
    """Bank and sheet rectangle [x0, y0, x1, y1) covered by a blit's source."""
    bank = offset // BANK
    x = (offset % STRIDE) * 4 + pixel
    y = (offset % BANK) // STRIDE
    x0, x1 = (x - width + 1, x + 1) if reverse_x else (x, x + width)
    y0, y1 = (y - height + 1, y + 1) if reverse_y else (y, y + height)
    return bank, [max(x0, 0), max(y0, 0), min(x1, 256), min(y1, 256)]


def area(r):
    return max(0, r[2] - r[0]) * max(0, r[3] - r[1])


def overlap(a, b):
    return area([max(a[0], b[0]), max(a[1], b[1]), min(a[2], b[2]), min(a[3], b[3])])


def group_objects(blits):
    """Groups blits whose source rectangles mostly overlap (clipped or
    animated variants of one graphic) into art objects, then merges objects
    drawn identically from two adjacent banks (detail planes)."""
    by_bank = collections.defaultdict(list)
    for (source, offset, pixel, w, h, rx, ry), (count, frame, transparent) in blits.items():
        bank, rect = blit_rect(offset, pixel, w, h, rx, ry)
        if area(rect):
            by_bank[(source, bank)].append((rect, count * w * h, frame, transparent))
    groups = []
    for (source, bank), rects in sorted(by_bank.items()):
        mine = []
        for rect, uses, frame, transparent in sorted(rects, key=lambda r: -area(r[0])):
            for g in mine:
                if overlap(rect, g["rect"]) >= 0.6 * area(rect):
                    g["uses"] += uses
                    g["first_frame"] = min(g["first_frame"], frame)
                    break
            else:
                mine.append({
                    "source": source, "banks": [bank], "rect": rect, "uses": uses,
                    "first_frame": frame, "opaque": not transparent,
                })
        groups += mine
    # Merge identical rectangles in adjacent banks.
    index = {(g["source"], g["banks"][0], tuple(g["rect"])): g for g in groups}
    merged = []
    for g in groups:
        bank = g["banks"][0]
        partner = index.get((g["source"], bank - 1, tuple(g["rect"])))
        if bank % 2 and partner is not None:
            partner["banks"].append(bank)
            partner["uses"] += g["uses"]
            continue
        merged.append(g)
    for g in merged:
        g["key"] = "{} {} {} {} {} {}".format(
            g["source"], ",".join(f"{b:02X}" for b in g["banks"]), *g["rect"])
    return merged


def parse_spec(path: Path):
    header, paints, writers = [], [], []
    for number, line in enumerate(open(path, encoding="utf8"), 1):
        text = line.split("#", 1)[0].strip()
        if not text:
            continue
        word = text.split()[0]
        if word in ("cart", "name", "ramp"):
            header.append(text)
        elif word == "paint":
            f = text.split()
            if len(f) not in (8, 9) or len(f) == 9 and f[8] not in ("opaque", "solid"):
                sys.exit(f"{path}:{number}: paint <ramp> <source> <banks> <x0> <y0> <x1> <y1> [opaque|solid]")
            paints.append({
                "kind": "paint", "ramp": f[1], "source": f[2],
                "banks": [int(b, 16) for b in f[3].split(",")],
                "rect": [int(v) for v in f[4:8]], "opaque": len(f) == 9 and f[8] == "opaque",
                "solid": len(f) == 9 and f[8] == "solid",
            })
        elif word == "fill":
            f = text.split()
            if len(f) != 6:
                sys.exit(f"{path}:{number}: fill <ramp> <source> <offset> <width> <height>")
            paints.append({
                "kind": "fill", "ramp": f[1], "source": f[2],
                "offset": int(f[3], 16), "width": int(f[4]), "height": int(f[5]),
            })
        elif word == "writer":
            if len(text.split()) != 4:
                sys.exit(f"{path}:{number}: writer <source> <offset hex> <ramp>")
            writers.append(text)
        else:
            sys.exit(f"{path}:{number}: unknown keyword '{word}'")
    return header, paints, writers


def covered(obj, paints):
    for p in paints:
        if p["kind"] != "paint" or p["source"] != obj["source"]:
            continue
        if not set(obj["banks"]) <= set(p["banks"]):
            continue
        a, r = obj["rect"], p["rect"]
        if r[0] <= a[0] and r[1] <= a[1] and a[2] <= r[2] and a[3] <= r[3]:
            return True
    return False


def render(obj, art: Artwork):
    """The object in screen orientation (sheet x is screen y), later banks
    drawn over earlier ones."""
    x0, y0, x1, y1 = obj["rect"]
    image = Image.new("RGB", (y1 - y0, x1 - x0), EMPTY)
    px = image.load()
    for y in range(y0, y1):
        for x in range(x0, x1):
            value = 0
            for bank in obj["banks"]:
                value = art.value(bank, x, y) or value
            if value:
                px[y - y0, x - x0] = SHADES[value]
    return image


def cmd_objects(args):
    art = {"cart": Artwork(Path(args.rom).read_bytes())}
    if args.kernel:
        art["kernel"] = Artwork(Path(args.kernel).read_bytes())
    objects = group_objects(read_blits(args.logs))
    paints = parse_spec(args.spec)[1] if args.spec else []
    todo = [o for o in objects if not covered(o, paints) and o["source"] in art]
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    for i, o in enumerate(todo):
        o["id"] = i
    json.dump(todo, open(out / "objects.json", "w"), indent=1)
    cell, cols, per_sheet = 120, 10, 60
    sheets = 0
    for start in range(0, len(todo), per_sheet):
        chunk = todo[start:start + per_sheet]
        rows = (len(chunk) + cols - 1) // cols
        sheet = Image.new("RGB", (cols * cell, rows * cell), (255, 0, 255))
        draw = ImageDraw.Draw(sheet)
        for k, o in enumerate(chunk):
            x, y = (k % cols) * cell, (k // cols) * cell
            image = render(o, art[o["source"]])
            image = image.resize((image.width * 2, image.height * 2), Image.NEAREST)
            image.thumbnail((cell - 4, cell - 16), Image.NEAREST)
            draw.text((x + 2, y), f"{o['id']} {o['banks'][0]:02X}", fill=(255, 255, 255))
            sheet.paste(image, (x + 2, y + 14))
        sheet.save(out / f"objects_{sheets}.png")
        sheets += 1
    print(f"{len(objects)} objects, {len(todo)} not covered by the spec; "
          f"wrote {out / 'objects.json'} and {sheets} sheet(s)")


def painted_map(paints, source, bank):
    """Sheet pixel -> ramp for one bank, applying paint lines in order."""
    owner = {}
    for p in paints:
        if p["kind"] != "paint" or p["source"] != source or bank not in p["banks"]:
            continue
        x0, y0, x1, y1 = p["rect"]
        for y in range(y0, y1):
            for x in range(x0, x1):
                owner[(x, y)] = p["ramp"]
    return owner


def segment(art: Artwork, banks, min_pixels=12):
    """Connected shapes (8-neighbour) of non-zero pixels across `banks`, as
    (rect, pixels)."""
    on = {(x, y) for y in range(256) for x in range(256)
          if any(art.value(b, x, y) for b in banks)}
    seen, shapes = set(), []
    for start in sorted(on):
        if start in seen:
            continue
        stack, pixels = [start], []
        seen.add(start)
        while stack:
            x, y = stack.pop()
            pixels.append((x, y))
            for dx in (-1, 0, 1):
                for dy in (-1, 0, 1):
                    n = (x + dx, y + dy)
                    if n in on and n not in seen:
                        seen.add(n)
                        stack.append(n)
        if len(pixels) >= min_pixels:
            xs = [p[0] for p in pixels]
            ys = [p[1] for p in pixels]
            shapes.append(([min(xs), min(ys), max(xs) + 1, max(ys) + 1], pixels))
    return shapes


def cmd_sprites(args):
    """Cuts whole banks into sprites, so artwork no survey reached (e.g. rare
    animation frames) can be classified too."""
    art = Artwork(Path(args.rom).read_bytes())
    paints = parse_spec(args.spec)[1] if args.spec else []
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    found = []
    for first in args.banks:
        banks = [first, first + 1] if args.pair else [first]
        owners = [painted_map(paints, "cart", b) for b in banks]
        for rect, pixels in segment(art, banks):
            ramps = collections.Counter(
                next((o[p] for o in owners if p in o), None) for p in pixels)
            ramp, count = ramps.most_common(1)[0]
            painted = 1 - ramps[None] / len(pixels)
            if args.ramp is not None:
                if ramp != args.ramp:
                    continue
            elif painted >= 0.9:
                continue
            found.append({"source": "cart", "banks": banks, "rect": rect,
                          "painted": round(painted, 2), "ramp": ramp, "opaque": False})
    for i, o in enumerate(found):
        o["id"] = i
    json.dump(found, open(out / "sprites.json", "w"), indent=1)
    cell, cols, per_sheet = 90, 12, 96
    for sheet_no, start in enumerate(range(0, len(found), per_sheet)):
        chunk = found[start:start + per_sheet]
        rows = (len(chunk) + cols - 1) // cols
        sheet = Image.new("RGB", (cols * cell, rows * cell), (255, 0, 255))
        draw = ImageDraw.Draw(sheet)
        for k, o in enumerate(chunk):
            x, y = (k % cols) * cell, (k // cols) * cell
            image = render(o, art)
            image = image.resize((image.width * 2, image.height * 2), Image.NEAREST)
            image.thumbnail((cell - 4, cell - 16), Image.NEAREST)
            draw.text((x + 2, y), f"{o['id']} {o['banks'][0]:02X}", fill=(255, 255, 255))
            sheet.paste(image, (x + 2, y + 14))
        sheet.save(out / f"sprites_{sheet_no}.png")
    print(f"{len(found)} sprites; wrote {out / 'sprites.json'}")


def ramp_char_ok(c):
    return len(c) == 1 and (c.isdigit() and c != "0" or c.isalpha())


def outside(art: Artwork, bank: int, rect) -> set:
    """Zero pixels of a rectangle linked to its edge through zero pixels."""
    x0, y0, x1, y1 = rect
    todo = [(x, y) for x in range(x0, x1) for y in (y0, y1 - 1)]
    todo += [(x, y) for y in range(y0, y1) for x in (x0, x1 - 1)]
    seen = set()
    while todo:
        x, y = todo.pop()
        if (x, y) in seen or not (x0 <= x < x1 and y0 <= y < y1) or art.value(bank, x, y):
            continue
        seen.add((x, y))
        todo += [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)]
    return seen


def cmd_build(args):
    text, paints = build_pack(args.spec, Path(args.rom), args.kernel and Path(args.kernel))
    Path(args.output).write_text(text, encoding="utf8")
    print(f"wrote {args.output} ({paints} paint lines)")


def build_pack(spec: Path, rom: Path, kernel):
    """The pack text `spec` builds, and its number of paint lines."""
    art = {"cart": Artwork(rom.read_bytes())}
    if kernel:
        art["kernel"] = Artwork(kernel.read_bytes())
    header, paints, writers = parse_spec(spec)
    out = ["gc-colour-pack 1"] + header
    for p in paints:
        if not ramp_char_ok(p["ramp"]):
            sys.exit(f"bad ramp index {p['ramp']!r}")
        a = art.get(p["source"])
        if a is None:
            sys.exit(f"--{p['source']} is needed for {p['source']} lines")
        if p["kind"] == "fill":
            out.append(f"region {p['source']} {p['offset']:06X} {STRIDE} {p['width']} {p['height']}")
            out += [p["ramp"] * p["width"]] * p["height"]
            continue
        x0, y0, x1, y1 = p["rect"]
        for bank in p["banks"]:
            rows = []
            empty = outside(a, bank, p["rect"]) if p.get("solid") else None
            for y in range(y0, y1):
                row = "".join(
                    p["ramp"] if p["opaque"] or a.value(bank, x, y)
                    or empty is not None and (x, y) not in empty else "."
                    for x in range(x0, x1))
                rows.append(row.rstrip("."))
            if not any(rows):
                continue
            start = bank * BANK + y0 * STRIDE + x0 // 4
            pixel = f".{x0 % 4}" if x0 % 4 else ""
            out.append(f"region {p['source']} {start:06X}{pixel} {STRIDE} {x1 - x0} {y1 - y0}")
            out += rows
    out += writers
    return "\n".join(out) + "\n", len(paints)


def cmd_check(args):
    """Reports, for each pack with a spec, whether the spec still builds it.

    The committed `.gcpack` is the source of truth: the desktop Colourizer
    edits packs directly, in ways a spec cannot express. A `generated` pack
    can be rebuilt from its spec; an `edited` one must not be, or the edits
    are lost (change the pack, or bring the spec up to date first).
    """
    roms = {}
    for path in sorted(Path(args.roms).glob("*.tgc")):
        data = path.read_bytes()
        roms.setdefault((zlib.crc32(data), len(data)), path)
    kernel = Path(args.kernel) if args.kernel else None
    for spec in sorted(Path(args.packs).glob("*.spec")):
        pack = spec.with_suffix(".gcpack")
        cart = next((l.split() for l in open(spec, encoding="utf8") if l.startswith("cart ")), None)
        rom = cart and roms.get((int(cart[1], 16), int(cart[2], 16)))
        if not pack.exists():
            print(f"no-pack    {spec.stem}")
        elif rom is None:
            print(f"no-rom     {spec.stem}")
        else:
            built = build_pack(spec, rom, kernel)[0].splitlines()
            committed = pack.read_text(encoding="utf8").splitlines()
            changed = sum(a != b for a, b in zip(built, committed)) + abs(len(built) - len(committed))
            print(f"generated  {spec.stem}" if changed == 0
                  else f"edited     {spec.stem}  ({changed} lines differ from the spec's build)")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = parser.add_subparsers(dest="cmd", required=True)
    o = sub.add_parser("objects", help="group blit logs into art objects and render sheets")
    o.add_argument("--rom", required=True)
    o.add_argument("--kernel", help="external BIOS image, to show kernel artwork")
    o.add_argument("--spec", type=Path, help="hide objects this spec already paints")
    o.add_argument("--out", required=True)
    o.add_argument("logs", nargs="+", type=Path)
    o.set_defaults(func=cmd_objects)
    s = sub.add_parser("sprites", help="cut whole banks into sprites and show unpainted ones")
    s.add_argument("--rom", required=True)
    s.add_argument("--spec", type=Path)
    s.add_argument("--out", required=True)
    s.add_argument("--pair", action="store_true",
                   help="treat each bank and the next as one image (detail planes)")
    s.add_argument("--ramp", help="instead list sprites mostly painted with this ramp")
    s.add_argument("banks", nargs="+", type=lambda t: int(t, 16), help="hex bank numbers")
    s.set_defaults(func=cmd_sprites)
    b = sub.add_parser("build", help="build a colour pack from a spec")
    b.add_argument("--rom", required=True)
    b.add_argument("--kernel")
    b.add_argument("spec", type=Path)
    b.add_argument("-o", "--output", required=True)
    b.set_defaults(func=cmd_build)
    c = sub.add_parser("check", help="report which packs their specs still build exactly")
    c.add_argument("--roms", required=True, help="folder with the cartridge images")
    c.add_argument("--kernel", help="external BIOS image, for specs with kernel lines")
    c.add_argument("packs", nargs="?", default="colour-packs", help="folder of .spec/.gcpack pairs")
    c.set_defaults(func=cmd_check)
    args = parser.parse_args()
    args.func(args)


if __name__ == "__main__":
    main()
