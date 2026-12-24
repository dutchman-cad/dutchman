#!/usr/bin/env python3
"""Check every modules/<name>.json and build index.json from them.

    python3 build-index.py          # write index.json
    python3 build-index.py --check  # fail if a file breaks a rule or index.json is out of date

The rules are the ones `dutchman module list` applies when it reads the list; a file that
breaks one fails here first. Uses only Python's standard library, and never the network.
"""
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
PLATFORMS = {
    "x86_64-pc-windows-msvc",
    "macos-universal",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
}
# As in module_host.rs: Dutchman's own programs and commands.
RESERVED = {
    "electronics", "print", "printers", "pilot", "fixtures", "mcp", "web", "serve", "sync",
    "gui", "launcher", "multicall", "telemetry", "plugin", "dxf", "freecad", "solidworks",
    "solidcraft", "onshape", "version", "from-solidcraft", "batch-report", "preflight",
    "report", "doctor", "investigate", "repro", "diagnose", "watch", "addin", "module",
    "convert", "convert-all", "formats", "layers", "contents", "inspect", "help",
}
SEMVER = re.compile(
    r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
    r"(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$"
)
NAME = re.compile(r"[a-z]([a-z0-9-]{0,38}[a-z0-9])?")
EXTENSION = re.compile(r"^(?=.{1,16}$)[a-z0-9]+(\.[a-z0-9]+)*$")
WORD = re.compile(r"^[A-Za-z0-9._+-]+$")
LIMITS = {"display_name": 80, "description": 500, "author": 100}
MAX_SIZE = 256 << 20


def plain(text):
    bad = set("‎‏﻿") | {chr(c) for c in range(0x202A, 0x202F)}
    bad |= {chr(c) for c in range(0x2066, 0x206A)}
    return not any(ord(c) < 32 or 0x7F <= ord(c) <= 0x9F or c in bad for c in text)


def text(entry, key, limit, problems):
    value = entry.get(key)
    if not isinstance(value, str) or not value.strip():
        problems.append(f'"{key}" is missing or is not text')
    elif len(value.encode()) > limit:
        problems.append(f'"{key}" is longer than {limit} bytes')
    elif not plain(value):
        problems.append(f'"{key}" holds control characters')


def check(entry, stem):
    problems = []
    if not isinstance(entry, dict):
        return ["it is not an object"]
    name = entry.get("name")
    if name != stem:
        problems.append(f'"name" must be "{stem}", the file name without .json')
    if not isinstance(name, str) or not NAME.fullmatch(name):
        problems.append('"name" is not allowed: start with a letter, then use lowercase letters, digits, and hyphens, at most 40 in all')
    elif name in RESERVED:
        problems.append('"name" is one Dutchman keeps for itself')
    for key, limit in LIMITS.items():
        text(entry, key, limit, problems)
    if not isinstance(entry.get("license"), str) or not re.fullmatch(r"^[A-Za-z0-9.+() -]{1,64}$", entry["license"]):
        problems.append('"license" must be an SPDX license id')
    repo = entry.get("repository")
    match = re.fullmatch(r"^https://github\.com/([A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?)/([A-Za-z0-9._-]{1,100})$", repo or "")
    if not match or match.group(2) in (".", ".."):
        problems.append('"repository" must be https://github.com/owner/repo')
    if entry.get("standing") not in ("official", "community", "unverified"):
        problems.append('"standing" must be official, community, or unverified')
    for key in ("reads", "writes"):
        items = entry.get(key)
        if not isinstance(items, list) or len(items) > 64 or not all(
            isinstance(i, str) and EXTENSION.fullmatch(i) for i in items
        ):
            problems.append(f'"{key}" must be a list of extensions without the dot')
    if not isinstance(entry.get("interface"), int) or isinstance(entry.get("interface"), bool):
        problems.append('"interface" must be a number')
    version = entry.get("version")
    if not isinstance(version, str) or len(version) > 64 or not SEMVER.fullmatch(version):
        problems.append('"version" must be a SemVer version')
    files = entry.get("files")
    if not isinstance(files, dict) or not 1 <= len(files) <= 16:
        problems.append('"files" must name between 1 and 16 platforms')
    else:
        for platform, file in files.items():
            if platform not in PLATFORMS:
                continue
            if not isinstance(file, dict):
                problems.append(f"the file for {platform} is not an object")
                continue
            url = file.get("url")
            if not isinstance(url, str) or len(url) > 512:
                problems.append(f"{platform}: \"url\" is missing")
            elif match:
                parts = url.split("/")
                prefix = ["https:", "", "github.com", match.group(1), match.group(2), "releases", "download"]
                same = [p.lower() for p in parts[:5]] == [p.lower() for p in prefix[:5]]
                if not (same and parts[5:7] == prefix[5:7] and len(parts) == 9
                        and WORD.fullmatch(parts[7]) and WORD.fullmatch(parts[8])
                        and parts[7] not in (".", "..") and parts[8] not in (".", "..")):
                    problems.append(f"{platform}: the url must be a release file of {repo}")
            sha = file.get("sha256")
            if not isinstance(sha, str) or not re.fullmatch(r"^[0-9A-Fa-f]{64}$", sha):
                problems.append(f'{platform}: "sha256" must be 64 hex digits')
            size = file.get("size")
            if not isinstance(size, int) or isinstance(size, bool) or not 1 <= size <= MAX_SIZE:
                problems.append(f'{platform}: "size" must be between 1 and {MAX_SIZE}')
    withdrawn = entry.get("withdrawn")
    if withdrawn is not None:
        if not isinstance(withdrawn, dict):
            problems.append('"withdrawn" must be an object')
        else:
            text(withdrawn, "reason", 500, problems)
    return problems


def main():
    failed = False
    entries = []
    for path in sorted((ROOT / "modules").glob("*.json")):
        try:
            entry = json.loads(path.read_text(encoding="utf-8"))
        except ValueError as error:
            print(f"{path.name}: not JSON ({error})")
            failed = True
            continue
        for problem in check(entry, path.stem):
            print(f"{path.name}: {problem}")
            failed = True
        entries.append(entry)
    if failed:
        return 1
    index = json.dumps({"schema": "dutchman.module-list/1", "modules": entries}, indent=2) + "\n"
    target = ROOT / "index.json"
    if "--check" in sys.argv:
        if not target.exists() or target.read_text(encoding="utf-8") != index:
            print("index.json is out of date: run python3 build-index.py")
            return 1
        return 0
    target.write_text(index, encoding="utf-8")
    print(f"Wrote index.json with {len(entries)} modules.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
