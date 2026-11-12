#!/usr/bin/env python3
"""Regenerate presets/*.png: plain anchor badges in the driftwm Dracula palette.

Standard library only. Each is a 256x256 RGBA disc with an inner ring, drawn
with a soft anti-aliased edge so it composites cleanly on the canvas.
"""
import struct
import sys
import zlib
from pathlib import Path

SIZE = 256
PRESETS = {
    "anchor-purple": (0xBD, 0x93, 0xF9),
    "anchor-green": (0x50, 0xFA, 0x7B),
    "anchor-orange": (0xFF, 0xB8, 0x6C),
    "anchor-pink": (0xFF, 0x79, 0xC6),
}


def coverage(distance: float, edge: float) -> float:
    """1 inside `edge`, fading to 0 over one pixel."""
    return max(0.0, min(1.0, edge - distance + 0.5))


def render(rgb) -> bytes:
    c = (SIZE - 1) / 2
    rows = []
    for y in range(SIZE):
        row = bytearray([0])
        for x in range(SIZE):
            d = ((x - c) ** 2 + (y - c) ** 2) ** 0.5
            outer = coverage(d, 120)
            ring = coverage(d, 100) - coverage(d, 88)
            core = coverage(d, 56)
            # Dark body, light ring and core; straight (non-premultiplied) alpha.
            shade = 0.18 + 0.82 * max(0.0, min(1.0, ring + core))
            row += bytes(
                [int(v * shade) for v in rgb] + [int(255 * outer)]
            )
        rows.append(bytes(row))
    return b"".join(rows)


def png(raw: bytes) -> bytes:
    def chunk(kind: bytes, data: bytes) -> bytes:
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", SIZE, SIZE, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def main() -> int:
    out = Path(__file__).resolve().parent.parent / "presets"
    out.mkdir(exist_ok=True)
    for name, rgb in PRESETS.items():
        (out / f"{name}.png").write_bytes(png(render(rgb)))
        print(f"wrote presets/{name}.png")
    return 0


if __name__ == "__main__":
    sys.exit(main())
