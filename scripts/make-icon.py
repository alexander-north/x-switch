"""Write assets/x-switch.ico: the tray monitor glyph as a multi-size PNG-in-ICO.

Standard library only. The output is deterministic: running it twice gives the
same bytes. Run from anywhere: python scripts/make-icon.py
"""

import struct
import zlib
from fractions import Fraction
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "assets" / "x-switch.ico"
SIZES = (16, 24, 32, 48, 64, 256)

BLUE = (0x3B, 0x82, 0xF6)
DARK = tuple(channel // 3 for channel in BLUE)

# Geometry on the 32-unit grid used by `fn icon` in src/main.rs: (x0, y0, x1, y1).
BEZEL = (2, 4, 30, 23)
SCREEN = (4, 6, 28, 21)
STAND = (14, 23, 18, 26)
BASE = (9, 26, 23, 28)

# At 16 px the halved geometry falls on half pixels and blurs, so it uses a
# pixel-aligned variant that keeps a one-pixel bezel around the screen.
GRID16 = {
    "bezel": (1, 2, 15, 12),
    "screen": (2, 3, 14, 11),
    "stand": (7, 12, 9, 13),
    "base": (4, 13, 12, 14),
}


def overlap(rect, x, y):
    """Area of pixel (x, y) (a unit square) covered by rect, as a Fraction."""
    x0, y0, x1, y1 = rect
    w = min(x1, x + 1) - max(x0, x)
    h = min(y1, y + 1) - max(y0, y)
    return w * h if w > 0 and h > 0 else Fraction(0)


def render(size):
    """RGBA rows for one size, with exact area coverage for anti-aliased edges."""
    if size == 16:
        bezel, screen, stand, base = (GRID16[k] for k in ("bezel", "screen", "stand", "base"))
    else:
        scale = Fraction(size, 32)
        bezel, screen, stand, base = (
            tuple(v * scale for v in rect) for rect in (BEZEL, SCREEN, STAND, BASE)
        )
    rows = []
    for y in range(size):
        row = bytearray()
        for x in range(size):
            blue = overlap(screen, x, y)
            # The screen lies inside the bezel; stand and base do not overlap it.
            dark = overlap(bezel, x, y) - blue + overlap(stand, x, y) + overlap(base, x, y)
            alpha = blue + dark
            if alpha == 0:
                row += b"\0\0\0\0"
                continue
            for b, d in zip(BLUE, DARK):
                row.append(round((blue * b + dark * d) / alpha))
            row.append(round(alpha * 255))
        rows.append(bytes(row))
    return rows


def chunk(kind, data):
    return (
        struct.pack(">I", len(data))
        + kind
        + data
        + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    )


def png(size):
    raw = b"".join(b"\0" + row for row in render(size))  # filter type 0 per row
    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)  # 8-bit RGBA
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def ico():
    images = [png(size) for size in SIZES]
    out = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    for size, image in zip(SIZES, images):
        dim = size if size < 256 else 0  # 0 means 256 in ICONDIRENTRY
        out += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(image), offset)
        offset += len(image)
    return out + b"".join(images)


def main():
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_bytes(ico())
    print(f"wrote {OUT}")


if __name__ == "__main__":
    main()
