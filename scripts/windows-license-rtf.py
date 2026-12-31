#!/usr/bin/env python3
"""Turn the repository license into the installer's RTF at build time."""
import argparse
from pathlib import Path


def license_rtf(text: str) -> str:
    """Escape RTF syntax and encode Unicode as signed UTF-16 code units."""
    parts = [r"{\rtf1\ansi\ansicpg1252\deff0\uc1{\fonttbl{\f0 Segoe UI;}}\f0\fs18 "]
    for char in text.replace("\r\n", "\n").replace("\r", "\n"):
        if char in "\\{}":
            parts.append("\\" + char)
        elif char == "\n":
            parts.append("\\par\n")
        elif char == "\t":
            parts.append(r"\tab ")
        elif 32 <= ord(char) < 127:
            parts.append(char)
        else:
            units = char.encode("utf-16-le")
            for offset in range(0, len(units), 2):
                unit = int.from_bytes(units[offset:offset + 2], "little")
                parts.append(f"\\u{unit if unit < 32768 else unit - 65536}?")
    parts.append("}\n")
    return "".join(parts)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("license", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.write_text(license_rtf(args.license.read_text(encoding="utf-8")), encoding="ascii")


if __name__ == "__main__":
    main()
