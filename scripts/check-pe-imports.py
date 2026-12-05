#!/usr/bin/env python3
"""Fail if a Windows program imports the Visual C++ runtime DLLs.

The release builds link the C runtime statically (`.cargo/config.toml`), so a clean Windows
needs no Visual C++ redistributable. A program that imports VCRUNTIME140.dll, MSVCP140.dll or
the like would not start there. Reads the import tables of each PE file given (plain and
delay-load imports) and exits 1 on a forbidden DLL, 2 if a file cannot be read.

  python scripts/check-pe-imports.py dutchman.exe dutchman-gui.exe
  python scripts/check-pe-imports.py --self-test
"""
import re
import struct
import sys

FORBIDDEN = re.compile(r"^(vcruntime\d+(_\d+)?|msvcp\d+(_\w+)?|concrt\d+|vcomp\d+|msvcr\d+)\.dll$|^api-ms-win-crt-.*\.dll$|^ucrtbase\.dll$", re.I)


def imports(data):
    """The DLL names a PE image imports (import and delay-import directories)."""
    if data[:2] != b"MZ" or len(data) < 0x40:
        raise ValueError("not a PE file")
    (pe,) = struct.unpack_from("<I", data, 0x3C)
    if data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("no PE signature")
    nsec, = struct.unpack_from("<H", data, pe + 6)
    optsize, = struct.unpack_from("<H", data, pe + 20)
    opt = pe + 24
    magic, = struct.unpack_from("<H", data, opt)
    if magic == 0x20B:
        dirs = opt + 112
    elif magic == 0x10B:
        dirs = opt + 96
    else:
        raise ValueError("unknown optional header")
    count, = struct.unpack_from("<I", data, dirs - 4)
    sections = []
    for i in range(nsec):
        off = opt + optsize + 40 * i
        vsize, va, rawsize, raw = struct.unpack_from("<IIII", data, off + 8)
        sections.append((va, max(vsize, rawsize), raw))

    def offset(rva):
        for va, size, raw in sections:
            if va <= rva < va + size:
                return raw + rva - va
        raise ValueError("bad RVA")

    def cstr(rva):
        start = offset(rva)
        end = data.index(b"\0", start)
        return data[start:end].decode("ascii", "replace")

    names = []
    for index, size, name_at in ((1, 20, 12), (13, 32, 4)):  # import, delay import
        if index >= count:
            continue
        rva, _ = struct.unpack_from("<II", data, dirs + 8 * index)
        if not rva:
            continue
        pos = offset(rva)
        while pos + size <= len(data):
            entry = data[pos:pos + size]
            if not any(entry):
                break
            (name_rva,) = struct.unpack_from("<I", entry, name_at)
            if not name_rva:
                break
            names.append(cstr(name_rva))
            pos += size
    return names


def self_test():
    """A tiny synthetic PE32+ importing KERNEL32.dll and VCRUNTIME140.dll."""
    raw = bytearray(0x400)
    raw[0:2] = b"MZ"
    struct.pack_into("<I", raw, 0x3C, 0x40)
    raw[0x40:0x44] = b"PE\0\0"
    struct.pack_into("<HH", raw, 0x44, 0x8664, 1)
    struct.pack_into("<H", raw, 0x54, 240)
    opt = 0x58
    struct.pack_into("<H", raw, opt, 0x20B)
    struct.pack_into("<I", raw, opt + 108, 16)
    struct.pack_into("<II", raw, opt + 112 + 8, 0x1000, 0x100)
    sec = opt + 240
    struct.pack_into("<IIII", raw, sec + 8, 0x200, 0x1000, 0x200, 0x200)
    base = 0x200
    struct.pack_into("<I", raw, base + 12, 0x1080)
    struct.pack_into("<I", raw, base + 20 + 12, 0x1090)
    raw[base + 0x80:base + 0x80 + 13] = b"KERNEL32.dll\0"
    raw[base + 0x90:base + 0x90 + 16] = b"VCRUNTIME140.dll"
    names = imports(bytes(raw))
    assert names == ["KERNEL32.dll", "VCRUNTIME140.dll"], names
    assert not FORBIDDEN.match("KERNEL32.dll") and FORBIDDEN.match("vcruntime140_1.dll")
    print("self-test ok")


def main(paths):
    if paths == ["--self-test"]:
        self_test()
        return 0
    if not paths:
        print(__doc__)
        return 2
    status = 0
    for path in paths:
        try:
            with open(path, "rb") as handle:
                names = imports(handle.read())
        except (OSError, ValueError, struct.error) as err:
            print(f"{path}: cannot read imports: {err}")
            return 2
        bad = sorted({n for n in names if FORBIDDEN.match(n)}, key=str.lower)
        if bad:
            print(f"{path}: imports the C runtime DLL(s) {', '.join(bad)}; link it statically (+crt-static)")
            status = 1
        else:
            print(f"{path}: no Visual C++ runtime imports ({len(names)} DLLs)")
    return status


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
