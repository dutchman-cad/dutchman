#!/usr/bin/env python3
"""Store an .icns file's 16 and 32 pixel icons in the form macOS reads at those sizes.

macOS shows a PNG under `icp4` or `icp5` as colored noise in Finder's title bar and lists. `ic04`
and `ic05` hold the same pixels as run-length encoded alpha, red, green, and blue planes.

    python3 scripts/icns-small-sizes.py FILE.icns...
"""
from pathlib import Path
import struct
import sys
import zlib

SMALL = {b"icp4": (b"ic04", 16), b"icp5": (b"ic05", 32)}


def rgba(png, size):
    """The pixels of an 8-bit RGBA PNG that is `size` pixels square."""
    if png[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("Expected a PNG")
    at, data = 8, b""
    while at < len(png):
        length, kind = struct.unpack(">I4s", png[at:at + 8])
        body = png[at + 8:at + 8 + length]
        if kind == b"IHDR" and struct.unpack(">IIBBBBB", body) != (size, size, 8, 6, 0, 0, 0):
            raise ValueError(f"Expected a {size} x {size} 8-bit RGBA PNG")
        if kind == b"IDAT":
            data += body
        at += length + 12
    raw, stride = zlib.decompress(data), size * 4
    out, above = bytearray(), bytes(stride)
    for y in range(size):
        start = y * (stride + 1)
        rule, row = raw[start], bytearray(raw[start + 1:start + 1 + stride])
        for x in range(stride):
            left = row[x - 4] if x >= 4 else 0
            up, corner = above[x], above[x - 4] if x >= 4 else 0
            if rule == 1:
                add = left
            elif rule == 2:
                add = up
            elif rule == 3:
                add = (left + up) // 2
            elif rule == 4:
                guess = left + up - corner
                add = min((abs(guess - left), 0, left), (abs(guess - up), 1, up),
                          (abs(guess - corner), 2, corner))[2]
            else:
                add = 0
            row[x] = (row[x] + add) & 255
        out += row
        above = bytes(row)
    return bytes(out)


def packed(plane):
    """Runs of 3 to 130 equal bytes as (125 + length, byte), others as (length - 1, bytes)."""
    out, literal, at = bytearray(), bytearray(), 0

    def flush():
        for start in range(0, len(literal), 128):
            part = literal[start:start + 128]
            out.append(len(part) - 1)
            out.extend(part)
        literal.clear()

    while at < len(plane):
        run = 1
        while run < 130 and at + run < len(plane) and plane[at + run] == plane[at]:
            run += 1
        if run >= 3:
            flush()
            out.extend((125 + run, plane[at]))
        else:
            literal.extend(plane[at:at + run])
        at += run
    flush()
    return bytes(out)


def convert(icns):
    if icns[:4] != b"icns":
        raise ValueError("Expected an .icns file")
    at, body = 8, b""
    while at < len(icns):
        kind, length = struct.unpack(">4sI", icns[at:at + 8])
        data = icns[at + 8:at + length]
        if kind in SMALL:
            kind, size = SMALL[kind]
            pixels = rgba(data, size)
            data = b"ARGB" + b"".join(packed(pixels[channel::4]) for channel in (3, 0, 1, 2))
        body += kind + struct.pack(">I", len(data) + 8) + data
        at += length
    return b"icns" + struct.pack(">I", len(body) + 8) + body


if __name__ == "__main__":
    for name in sys.argv[1:]:
        path = Path(name)
        path.write_bytes(convert(path.read_bytes()))
