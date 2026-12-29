#!/usr/bin/env python3
"""Check a mounted release image without Finder or executing its contents."""
from pathlib import Path
import sys


def check(mount):
    visible = {p.name for p in mount.iterdir() if not p.name.startswith(".")}
    expected = {"Dutchman Convert.app", "Applications", "Read me first.txt"}
    if visible != expected:
        raise ValueError(f"Expected just the app, Applications, and read-me; found {sorted(visible)}")
    for name in (".DS_Store", ".VolumeIcon.icns"):
        if not (mount / name).is_file() or (mount / name).stat().st_size == 0:
            raise ValueError(f"Disk image is missing {name}")
    backgrounds = [p for p in mount.glob(".background*") if p.is_file()]
    backgrounds += [p for p in (mount / ".background").glob("*") if p.is_file()]
    if not any(p.stat().st_size > 0 for p in backgrounds):
        raise ValueError("Disk image is missing its background")
    layout = (mount / ".DS_Store").read_bytes()
    if b"backgroundImageAlias" not in layout:
        raise ValueError("The window layout does not name the background")
    if b"pBBk" in layout:
        raise ValueError("The window layout has a bookmark that hides the background in Finder")
    app = mount / "Dutchman Convert.app"
    sync = app / "Contents/Library/LoginItems/Dutchman Sync.app/Contents/MacOS/DutchmanSync"
    if not sync.is_file():
        raise ValueError("Dutchman Sync is missing from the app's LoginItems folder")
    for name in ("dutchman", "dutchman-electronics"):
        copies = [p for p in app.rglob("*") if p.name == name and p.is_file() and not p.is_symlink()]
        wanted = app / "Contents/Helpers" / name
        if copies != [wanted] or wanted.stat().st_size <= 1_000_000:
            raise ValueError(f"Expected one real {name} file over 1 MB, in Contents/Helpers; found {copies}")
    applications = mount / "Applications"
    if not applications.is_symlink() or applications.readlink() != Path("/Applications"):
        raise ValueError("Applications must link to /Applications")


if __name__ == "__main__":
    try:
        check(Path(sys.argv[1]))
    except (OSError, ValueError) as error:
        sys.exit(f"Disk image check failed: {error}")
