"""Shipping size boundaries use the component bytes, not the compressed archive."""
import importlib.util
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("plugin_size", ROOT / "scripts/check-plugin-size.py")
SIZE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SIZE)


class PluginSize(unittest.TestCase):
    def test_boundaries(self):
        for size, warning, failed in (
            (60_817_407, False, False),
            (60_817_408, True, False),
            (67_000_000, True, False),
            (67_000_001, True, True),
        ):
            with self.subTest(size=size):
                summary, annotations, rejected = SIZE.report(size, 67_000_000)
                self.assertEqual(rejected, failed)
                self.assertEqual(any(a.startswith("::warning") for a in annotations), warning)
                self.assertEqual(any(a.startswith("::error") for a in annotations), failed)
                self.assertIn(f"{67_000_000 - size:,}", summary)
                self.assertIn(f"{67_108_864 - size:,}", summary)

    def test_package_limit_override(self):
        _, _, failed = SIZE.report(100, 99)
        self.assertTrue(failed)
        _, _, failed = SIZE.report(100, 100)
        self.assertFalse(failed)

    def test_workflows_share_shipping_commands(self):
        for workflow in ("ci.yml", "release-build.yml"):
            self.assertIn("bash scripts/build-shipping-plugin.sh",
                          (ROOT / ".github/workflows" / workflow).read_text())
        script = (ROOT / "scripts/build-shipping-plugin.sh").read_text()
        self.assertIn("cargo build --release --locked --target wasm32-unknown-unknown -p dutchman-plugin", script)
        package = (ROOT / "scripts/package-plugin.sh").read_text()
        self.assertIn("PLUGIN_WASM_MAX_BYTES:-67000000", package)
