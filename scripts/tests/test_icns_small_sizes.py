import importlib.util
from pathlib import Path
import struct
import unittest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("icns_small_sizes", ROOT / "scripts/icns-small-sizes.py")
icns = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(icns)


def entries(data):
    at, found = 8, {}
    while at < len(data):
        kind, length = struct.unpack(">4sI", data[at:at + 8])
        found[kind] = data[at + 8:at + length]
        at += length
    return found


def unpacked(data):
    at, out = 0, bytearray()
    while at < len(data):
        lead = data[at]
        if lead < 128:
            out += data[at + 1:at + 2 + lead]
            at += lead + 2
        else:
            out += data[at + 1:at + 2] * (lead - 125)
            at += 2
    return bytes(out)


class IcnsSmallSizes(unittest.TestCase):
    def test_app_icons_hold_the_small_sizes_macos_reads(self):
        assets = ROOT / "crates/dutchman-gui/assets"
        for name in ("Dutchman.icns", "DutchmanSync.icns"):
            data = (assets / name).read_bytes()
            self.assertEqual(struct.unpack(">I", data[4:8])[0], len(data))
            found = entries(data)
            self.assertNotIn(b"icp4", found)
            self.assertNotIn(b"icp5", found)
            for kind, size in ((b"ic04", 16), (b"ic05", 32)):
                self.assertEqual(found[kind][:4], b"ARGB")
                self.assertEqual(len(unpacked(found[kind][4:])), size * size * 4)
            # The Retina entry of 16 points is the same 32 pixel drawing, still a PNG.
            pixels = icns.rgba(found[b"ic11"], 32)
            planes = b"".join(pixels[channel::4] for channel in (3, 0, 1, 2))
            self.assertEqual(unpacked(found[b"ic05"][4:]), planes)
            self.assertEqual(icns.convert(data), data)

    def test_runs_and_literals_survive_packing(self):
        for plane in (b"", b"a", b"aab", b"aaa", b"a" * 131, bytes(range(256)) * 2, b"ab" * 90 + b"c" * 400):
            self.assertEqual(unpacked(icns.packed(plane)), plane)


if __name__ == "__main__":
    unittest.main()
