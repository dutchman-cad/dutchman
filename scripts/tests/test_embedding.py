"""dutchman-core links only the readers a build names, and docs/embedding.md stays true."""

from pathlib import Path
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[2]


class EmbeddingTest(unittest.TestCase):
    def test_every_codec_of_the_core_is_optional(self):
        manifest = tomllib.loads((ROOT / "crates/dutchman-core/Cargo.toml").read_text("utf-8"))
        always = [
            name
            for name, spec in manifest["dependencies"].items()
            if name.startswith("cadmpeg-codec-")
            and not (isinstance(spec, dict) and spec.get("optional"))
        ]
        self.assertEqual(always, [], "a build that names no such format would still link these")

    def test_a_linked_codec_is_one_the_core_reads(self):
        core = tomllib.loads((ROOT / "crates/dutchman-core/Cargo.toml").read_text("utf-8"))
        feature_of = {
            enabled.removeprefix("cadmpeg-registry/"): feature
            for feature, enables in core["features"].items()
            for enabled in enables
            if enabled.startswith("cadmpeg-registry/")
        }
        members = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]["members"]
        for member in members:
            dependencies = tomllib.loads((ROOT / member / "Cargo.toml").read_text("utf-8")).get(
                "dependencies", {}
            )
            registry = dependencies.get("cadmpeg-registry", {})
            asked = dependencies.get("dutchman-core", {}).get("features", [])
            for codec in registry.get("features", []):
                self.assertIn(
                    feature_of[codec],
                    asked,
                    f"{member} links the {codec} codec, so dutchman-core must read with it",
                )

    def test_the_page_names_the_cadmpeg_revision_in_use(self):
        workspace = tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["workspace"]
        page = (ROOT / "docs/embedding.md").read_text("utf-8")
        self.assertIn(f'rev = "{workspace["dependencies"]["cadmpeg-ir"]["rev"]}"', page)

    def test_the_page_shows_the_program_that_is_built(self):
        page = (ROOT / "docs/embedding.md").read_text("utf-8")
        program = (ROOT / "examples/embed-read/src/main.rs").read_text("utf-8")
        self.assertIn(f"```rust\n{program}```\n", page)


if __name__ == "__main__":
    unittest.main()
