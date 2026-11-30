#!/usr/bin/env python3
"""Read release metadata and checksums; network fetching stays in solidcraft-window.sh."""
import json
import re
import sys
from pathlib import Path


def _version(tag):
    """The (major, minor, patch) of a tag that is exactly vX.Y.Z, else None."""
    match = re.fullmatch(r"v([0-9]+)\.([0-9]+)\.([0-9]+)", tag)
    return tuple(int(part) for part in match.groups()) if match else None


def newest(minor, releases):
    """The newest patch of `minor`: its newest full release. SolidCraft ships each X.Y.0 as a
    GitHub pre-release and marks a later patch as the full release, so for the newest minor only,
    while no full release of it exists yet, an announced pre-release tagged exactly vX.Y.Z is
    taken instead. Nightlies (any tag with a suffix) and drafts are never taken."""
    if not re.fullmatch(r"[0-9]+\.[0-9]+", minor):
        raise ValueError("Use a newest minor in x.y form")
    wanted = tuple(int(part) for part in minor.split("."))
    stable, announced, newest_minor = [], [], (0, 0)
    for release in releases:
        version = _version(release.get("tag_name", ""))
        if release.get("draft") or version is None:
            continue
        newest_minor = max(newest_minor, version[:2])
        if version[:2] != wanted:
            continue
        (announced if release.get("prerelease") else stable).append(version[2])
    if stable:
        return f"{minor}.{max(stable)}"
    if announced and wanted >= newest_minor:
        patch = max(announced)
        print(
            f"using announced pre-release v{minor}.{patch}; no stable {minor} patch yet",
            file=sys.stderr,
        )
        return f"{minor}.{patch}"
    raise ValueError(f"No published stable SolidCraft {minor} patch found")


def checksum(archive, contents):
    matches = []
    for line in contents.splitlines():
        fields = line.split()
        if len(fields) == 2 and fields[1].removeprefix("*") == archive:
            if not re.fullmatch(r"[0-9a-fA-F]{64}", fields[0]):
                raise ValueError(f"Malformed SHA-256 for {archive}")
            matches.append(fields[0].lower())
    if len(matches) != 1:
        raise ValueError(f"No unique SHA-256 for {archive}")
    return matches[0]


def main():
    mode, value, *files = sys.argv[1:]
    if mode == "resolve":
        releases = []
        for filename in files:
            page = json.loads(Path(filename).read_text())
            if not isinstance(page, list):
                raise ValueError("GitHub releases response must be a list")
            releases.extend(page)
        print(newest(value, releases))
    elif mode == "checksum":
        print(checksum(value, Path(files[0]).read_text()))
    else:
        raise ValueError("Expected resolve or checksum")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, IndexError) as error:
        sys.exit(str(error))
