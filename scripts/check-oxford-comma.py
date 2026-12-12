#!/usr/bin/env python3
"""Check likely English enumerations for the serial comma.

This is a prose heuristic, not a grammar parser: short list items are recognized;
clause introducers and verb phrases are excluded. Review longer lists as prose.
Rust comments are skipped, using the shared string-literal scanner.
"""
import importlib.util
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("american_english", ROOT / "scripts/check-american-english.py")
english = importlib.util.module_from_spec(spec)
spec.loader.exec_module(english)
PATTERN = re.compile(r", (?P<item>(?:(?!(?:and|or)\b)[\w`.*'/-]+ ){0,3}[\w`.*'/-]+) (?P<conj>and|or) (?=[\w`.*])")
CLAUSE_WORDS = set("a an the choose follow lists list install before after Review Add-Ins memory measured interpolated new another unchanged hidden complete total including earlier positive negative originating returned supplied retaining compilation linearly property properties and or including except never otherwise alone directly cut reusing repeated grouped saves across beside leaving showing creating angular literal fixed-plane partial planar explicit keeping released retained stored scaled rotated unresolved unverified rebuilt whether optionally optional reuse paused system re-decodes class f folder zero-based this that these those it its with without when where which who while if so but then as by from for in into on to through via than yet also only has have had is are was were can cannot will would should may might must does do did not no plus each every both either neither any some all one two three four five six seven eight nine ten read reads using used called named reports reported returns return keeps keep remains retained found writes written runs run".split())

def missing_commas(text):
    for hit in PATTERN.finditer(text):
        words = re.findall(r"[A-Za-z]+", hit["item"].lower())
        if any(word in CLAUSE_WORDS for word in words):
            continue
        # Version bounds and paired version numbers are not lists.
        if re.search(r"(?:version|KiCad|SolidCraft|between) [0-9.]+$", hit["item"], re.I):
            continue
        yield hit


def files(root):
    yield root / "README.md"
    yield from sorted((root / "docs").rglob("*.md"))
    yield from sorted((root / "changelog.d").glob("*.md"))
    notes = list((root / "release-notes").glob("*.md"))
    versions = [p for p in notes if re.fullmatch(r"\d+\.\d+\.\d+", p.stem)]
    if versions:
        yield max(versions, key=lambda p: tuple(map(int, p.stem.split("."))))
    yield from sorted((root / "crates/dutchman-gui/locales").glob("en*"))
    yield from sorted((root / "crates/dutchman-plugin/locales").glob("en*"))
    yield root / "crates/dutchman-plugin/plugin.json"
    yield from sorted((root / "crates").glob("*/src/**/*.rs"))


def scan(path):
    exceptions = json.loads((ROOT / "scripts/oxford-comma-allowlist.json").read_text())
    allowed = {entry["text"] for entry in exceptions
               if entry["path"] == path.relative_to(ROOT).as_posix() and entry["reason"].strip()}

    source = path.read_text()
    spans = english.string_literals(source) if path.suffix == ".rs" else [(1, 0, len(source))]
    for _, start, end in spans:
        for hit in missing_commas(source[start:end]):
            if hit.group() in allowed:
                continue
            offset = start + hit.start()
            yield source.count("\n", 0, offset) + 1, offset + len(hit.group()) - len(hit["conj"]) - 2


def main():
    count = 0
    for path in files(ROOT):
        if not path.is_file():
            continue
        for line, _ in scan(path):
            print(f"{path.relative_to(ROOT)}:{line}: add a serial comma before the final and/or")
            count += 1
    print(f"Oxford comma check: {count} missing commas")
    return bool(count)


if __name__ == "__main__":
    sys.exit(main())
