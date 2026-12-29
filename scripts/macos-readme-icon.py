#!/usr/bin/env python3
"""Draw a small paper icon within the shared Finder icon size, without a font or renderer."""
from pathlib import Path
import struct
import sys
import zlib


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def write_iconset(folder):
    folder.mkdir()
    for points in (16, 32, 128, 256, 512):
        for scale in (1, 2):
            size = points * scale
            pixels = bytearray()
            for y in range(size):
                pixels.append(0)  # PNG scanline filter
                for x in range(size):
                    px, py = x / size, y / size
                    color = (0, 0, 0, 0)
                    if .34 <= px < .66 and .29 <= py < .71:
                        color = (244, 246, 243, 255)
                        if px < .355 or px > .645 or py < .305 or py > .695:
                            color = (31, 122, 106, 255)
                        if px > .56 and py < .39:
                            color = (217, 142, 43, 255)
                        if .40 < px < .59 and any(abs(py - line) < .008 for line in (.46, .52, .58)):
                            color = (31, 122, 106, 255)
                    pixels.extend(color)
            header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
            png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(pixels)) + chunk(b"IEND", b"")
            suffix = "@2x" if scale == 2 else ""
            (folder / f"icon_{points}x{points}{suffix}.png").write_bytes(png)


if __name__ == "__main__":
    write_iconset(Path(sys.argv[1]))
