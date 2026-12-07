"""Draws the desktop app icon (original pixel art) and writes it as PNG and ICO.

Usage: python tools/make_app_icon.py   (from emulator/)

Writes crates/gc-desktop/assets/icon/icon-{16,32,64,128,256}.png and icon.ico.
The design is a generic portrait handheld in the "Handheld LCD" colours of
docs/ux-design.md: charcoal body, grey-green LCD showing a hill and sun, and an
amber power LED. It is drawn on a 32x32 grid and scaled with nearest neighbour
(16x16 is drawn separately so it stays readable). No Tiger artwork or marks.
"""

import os
import struct
import zlib

OUT = os.path.join(os.path.dirname(__file__), "..", "crates", "gc-desktop", "assets", "icon")

CLEAR = (0, 0, 0, 0)
RIM = (0x14, 0x15, 0x13, 255)
BODY = (0x3A, 0x3D, 0x36, 255)
BODY_HI = (0x52, 0x56, 0x4C, 255)
BEZEL = (0x1E, 0x1F, 0x1C, 255)
LCD = (0x9B, 0xAA, 0x86, 255)
LCD_MID = (0x6E, 0x7D, 0x5C, 255)
LCD_DARK = (0x3F, 0x4A, 0x33, 255)
AMBER = (0xE8, 0xA3, 0x3D, 255)
BUTTON = (0x1E, 0x1F, 0x1C, 255)


def canvas(n):
    return [[CLEAR] * n for _ in range(n)]


def rect(img, x0, y0, x1, y1, colour):
    for y in range(y0, y1 + 1):
        for x in range(x0, x1 + 1):
            img[y][x] = colour


def rounded(img, x0, y0, x1, y1, colour, corner):
    rect(img, x0, y0, x1, y1, colour)
    for i in range(corner):
        for j in range(corner - i):
            for x, y in ((x0 + j, y0 + i), (x1 - j, y0 + i), (x0 + j, y1 - i), (x1 - j, y1 - i)):
                img[y][x] = CLEAR


def draw32():
    img = canvas(32)
    rounded(img, 4, 1, 27, 30, RIM, 3)
    rounded(img, 5, 2, 26, 29, BODY, 2)
    rect(img, 6, 2, 25, 2, BODY_HI)
    rect(img, 5, 3, 5, 27, BODY_HI)
    # LCD bezel and screen.
    rect(img, 7, 4, 24, 17, BEZEL)
    rect(img, 9, 6, 22, 15, LCD)
    # Screen picture: sun and a hill.
    rect(img, 18, 7, 20, 9, LCD_DARK)
    for x, y in ((18, 7), (20, 7), (18, 9), (20, 9)):
        img[y][x] = LCD_MID
    for i, (a, b) in enumerate([(14, 15), (12, 17), (11, 19), (10, 21)]):
        rect(img, a, 12 + i, b, 12 + i, LCD_DARK)
    rect(img, 9, 15, 22, 15, LCD_DARK)
    # Power LED.
    rect(img, 8, 19, 9, 19, AMBER)
    # D-pad.
    rect(img, 9, 21, 11, 27, BUTTON)
    rect(img, 7, 23, 13, 25, BUTTON)
    # A and B buttons.
    rect(img, 20, 21, 22, 23, BUTTON)
    rect(img, 23, 24, 25, 26, BUTTON)
    return img


def draw16():
    img = canvas(16)
    rounded(img, 2, 0, 13, 15, RIM, 2)
    rounded(img, 3, 1, 12, 14, BODY, 1)
    rect(img, 3, 2, 12, 8, BEZEL)
    rect(img, 4, 3, 11, 7, LCD)
    rect(img, 9, 3, 10, 4, LCD_DARK)
    rect(img, 6, 6, 8, 6, LCD_DARK)
    rect(img, 4, 7, 11, 7, LCD_DARK)
    rect(img, 4, 9, 4, 9, AMBER)
    rect(img, 5, 10, 5, 13, BUTTON)
    rect(img, 4, 11, 6, 12, BUTTON)
    rect(img, 10, 10, 10, 10, BUTTON)
    rect(img, 11, 12, 11, 12, BUTTON)
    return img


def scale(img, factor):
    return [[px for px in row for _ in range(factor)] for row in img for _ in range(factor)]


def png(img):
    height, width = len(img), len(img[0])
    raw = b"".join(b"\x00" + bytes(c for px in row for c in px) for row in img)

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def ico(images):
    """An ICO whose entries are PNGs (supported since Windows Vista)."""
    out = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    blobs = []
    for size, data in images:
        dim = 0 if size >= 256 else size
        out += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
        blobs.append(data)
    return out + b"".join(blobs)


def main():
    os.makedirs(OUT, exist_ok=True)
    base = draw32()
    sizes = {16: draw16(), 32: base, 64: scale(base, 2), 128: scale(base, 4), 256: scale(base, 8)}
    entries = []
    for size, img in sizes.items():
        data = png(img)
        with open(os.path.join(OUT, f"icon-{size}.png"), "wb") as f:
            f.write(data)
        entries.append((size, data))
    with open(os.path.join(OUT, "icon.ico"), "wb") as f:
        f.write(ico(entries))
    print(f"wrote {len(entries)} PNGs and icon.ico to {os.path.normpath(OUT)}")


if __name__ == "__main__":
    main()
