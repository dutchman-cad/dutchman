"""Check that the release's Arch package step copies every local file the PKGBUILD lists."""
import re
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]
RELEASE = ROOT / ".github/workflows/release.yml"
PKGBUILD = ROOT / "packaging/arch/PKGBUILD"


def local_sources():
    """The PKGBUILD's plain `source=(...)` entries: files beside it, not downloads."""
    found = re.search(r"^source=\((.*?)\)", PKGBUILD.read_text(), re.M | re.S)
    names = re.findall(r"'([^']+)'|\"([^\"]+)\"", found.group(1))
    return [a or b for a, b in names if "://" not in (a or b)]


def copied():
    """Files the arch-package job copies from packaging/arch/ into the build directory."""
    job = RELEASE.read_text().split("\n  arch-package:\n", 1)[1]
    line = next(l for l in job.splitlines() if l.strip().startswith("cp packaging/arch/PKGBUILD"))
    return {Path(word).name for word in line.split() if word.startswith("packaging/arch/")}


class FinalReleaseBuild(unittest.TestCase):
    """A release ships its own tag's build, and its programs must print exactly X.Y.Z."""

    def test_release_promotes_candidate_without_compiling(self):
        text = RELEASE.read_text()
        self.assertIn('prefix="v$VERSION-rc."', text)
        self.assertNotIn('cargo build', text)
        self.assertNotIn('cargo install', text)
        self.assertIn('run-id: ${{ needs.find.outputs.run_id }}', text)
        build = (ROOT / ".github/workflows/release-build.yml").read_text()
        self.assertIn('tags: ["v*-rc.*"]', build)
        self.assertNotIn('echo "DUTCHMAN_PRERELEASE=', build)
        self.assertIn('  plugin:', build)

    def test_version_check_is_exact(self):
        text = RELEASE.read_text()
        self.assertIn('"$reported" != "dutchman $VERSION"', text)
        self.assertNotIn('grep -qF -- "$VERSION" <<<"$reported"', text)


class ArchPackage(unittest.TestCase):
    def test_every_local_source_is_copied(self):
        sources = local_sources()
        self.assertIn("dutchman-sync.svg", sources)
        self.assertEqual(sorted(set(sources) - copied()), [])

    def test_every_local_source_exists(self):
        for name in local_sources():
            self.assertTrue((PKGBUILD.parent / name).is_file(), name)


if __name__ == "__main__":
    unittest.main()
