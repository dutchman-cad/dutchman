"""Offline checks for the headless macOS installer layout and finished-image audit."""
import importlib.util
from pathlib import Path
import runpy
import tempfile
import unittest
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("check_macos_dmg", ROOT / "scripts/check-macos-dmg.py")
audit = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(audit)


class MacosDmgTests(unittest.TestCase):
    def settings(self):
        return runpy.run_path(str(ROOT / "scripts/macos-dmg-settings.py"), init_globals={
            "defines": {"stage": "/stage", "volume_icon": "/Dutchman.icns", "background": "/background.tiff", "size": "100K"}
        })

    def test_layout_has_two_aligned_drag_targets_and_readme_below(self):
        settings = self.settings()
        positions = settings["icon_locations"]
        self.assertEqual(set(positions), {"Dutchman Convert.app", "Applications", "Read me first.txt"})
        app, applications, readme = (positions[n] for n in ("Dutchman Convert.app", "Applications", "Read me first.txt"))
        self.assertEqual(app[1], applications[1])
        self.assertLess(app[0], 264)  # Arrow starts here in the SVG.
        self.assertGreater(applications[0], 372)
        self.assertGreater(readme[1], app[1] + settings["icon_size"])
        width, height = settings["window_rect"][1]
        half = settings["icon_size"] / 2
        boxes = []
        for x, y in positions.values():
            box = (x - half, y - half, x + half, y + half + 26)
            self.assertGreaterEqual(box[0], 0)
            self.assertGreaterEqual(box[1], 0)
            self.assertLess(box[2], width)
            self.assertLess(box[3], height - 22)  # Allow for the title bar.
            for other in boxes:
                self.assertTrue(box[2] < other[0] or other[2] < box[0] or box[3] < other[1] or other[3] < box[1])
            boxes.append(box)
        # The lowest line of the picture ends at 455 of its 480 points. It must stay above the
        # window's edge under a title bar of up to 32 points, and the picture must fill the rest.
        self.assertGreaterEqual(height - 32, 460)
        self.assertLessEqual(height - 22, 480)
        self.assertEqual(settings["icon_size"], 112)
        self.assertEqual(settings["text_size"], 13)
        self.assertEqual(settings["size"], "100K")
        self.assertEqual(settings["format"], "ULMO")
        self.assertEqual(settings["filesystem"], "HFS+")
        self.assertEqual(settings["default_view"], "icon-view")
        for key in ("show_toolbar", "show_sidebar", "show_status_bar", "show_tab_view", "show_pathbar"):
            self.assertIs(settings[key], False)
        self.assertEqual(settings["symlinks"], {"Applications": "/Applications"})
        self.assertEqual(len(settings["files"]), 2)
        self.assertEqual(settings["icon"], "/Dutchman.icns")

    def test_script_requires_layout_and_does_not_automate_finder(self):
        script = (ROOT / "scripts/macos-dmg.sh").read_text()
        self.assertNotIn("osascript", script)
        self.assertNotIn("APPLESCRIPT", script)
        self.assertNotIn("fallback", script.lower())
        self.assertNotIn("hdiutil create", script)
        self.assertIn("--require-hashes", script)
        pins = [line for line in (ROOT / "scripts/macos-dmg-requirements.txt").read_text().splitlines()
                if line and not line.startswith("#")]
        self.assertEqual(len(pins), 3)
        for pin in pins:
            self.assertRegex(pin, r"^[a-z-]+==[0-9.]+ --hash=sha256:[0-9a-f]{64}$")
        self.assertIn('"$root/scripts/build-macos-dmg.py"', script)
        self.assertIn("-readonly", script)
        self.assertIn('check-macos-dmg.py" "$mount"', script)
        self.assertIn("--verify --deep --strict", script)
        self.assertIn('--strict --verbose=2 "$mount/Dutchman Convert.app"', script)
        self.assertIn('-D size="${size}K"', script)
        self.assertIn("--print-converter", script)
        self.assertLess(script.index('"$sync_app"\ncodesign --force'), script.index('"$app"\ncodesign --verify'))

    def image_tree(self, folder):
        app = folder / "Dutchman Convert.app"
        helper = app / "Contents/Library/LoginItems/Dutchman Sync.app/Contents/MacOS/DutchmanSync"
        helper.parent.mkdir(parents=True)
        helper.write_bytes(b"synthetic sync")
        for name in ("dutchman", "dutchman-electronics"):
            path = app / "Contents/Helpers" / name
            path.parent.mkdir(exist_ok=True)
            with path.open("wb") as stream:
                stream.truncate(1_000_001)
        for name in ("Read me first.txt", ".DS_Store", ".VolumeIcon.icns", ".background.tiff"):
            (folder / name).write_bytes(b"synthetic metadata backgroundImageAlias")
        (folder / "Applications").symlink_to("/Applications")
        return app

    def test_finished_image_requires_metadata_nested_sync_and_no_duplicate_programs(self):
        with tempfile.TemporaryDirectory() as tmp:
            mount = Path(tmp)
            app = self.image_tree(mount)
            audit.check(mount)
            for name in (".DS_Store", ".VolumeIcon.icns", ".background.tiff"):
                path = mount / name
                data = path.read_bytes()
                path.unlink()
                with self.assertRaises(ValueError):
                    audit.check(mount)
                path.write_bytes(data)
            layout = mount / ".DS_Store"
            for bad in (b"synthetic", b"backgroundImageAlias pBBk"):
                layout.write_bytes(bad)
                with self.assertRaises(ValueError):
                    audit.check(mount)
            layout.write_bytes(b"backgroundImageAlias")
            for path in (mount / "Dutchman Sync.app", app / "Contents/MacOS/dutchman", app / "Contents/MacOS/dutchman-electronics"):
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"extra")
                with self.assertRaises(ValueError):
                    audit.check(mount)
                path.unlink()
            helper = app / "Contents/Library/LoginItems/Dutchman Sync.app/Contents/MacOS/DutchmanSync"
            helper.unlink()
            with self.assertRaises(ValueError):
                audit.check(mount)

    def test_artwork_is_outlined_and_pngs_have_both_sizes(self):
        svg = ET.parse(ROOT / "assets/dmg/background.svg")
        self.assertFalse(svg.findall(".//{http://www.w3.org/2000/svg}text"))
        import struct
        for name, size in (("background.png", (640, 512)), ("background@2x.png", (1280, 1024))):
            header = (ROOT / "assets/dmg" / name).read_bytes()[:24]
            self.assertEqual(header[:8], b"\x89PNG\r\n\x1a\n")
            self.assertEqual(struct.unpack(">II", header[16:24]), size)


if __name__ == "__main__":
    unittest.main()
