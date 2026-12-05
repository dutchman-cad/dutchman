#!/usr/bin/env python3
"""Report the shipping component's size, including a rejected package's component."""
import os
from pathlib import Path
import sys

WARNING_BYTES = 60_817_408  # 58 MiB
HOST_MAX_BYTES = 67_108_864


def report(size, package_limit):
    text = (
        "### Shipping plugin size\n\n"
        f"Component: {size:,} bytes ({size / 1_048_576:.2f} MiB)\n\n"
        "| Limit | Bytes | Headroom (bytes) |\n"
        "| --- | ---: | ---: |\n"
        f"| Warning (58 MiB) | {WARNING_BYTES:,} | {WARNING_BYTES - size:,} |\n"
        f"| Package budget | {package_limit:,} | {package_limit - size:,} |\n"
        f"| SolidCraft component cap | {HOST_MAX_BYTES:,} | {HOST_MAX_BYTES - size:,} |\n"
    )
    annotations = []
    if size >= WARNING_BYTES:
        annotations.append(
            f"::warning title=Shipping plugin size::Component is {size} bytes; "
            f"the warning threshold is {WARNING_BYTES} bytes. Review growth before release."
        )
    failed = size > package_limit
    if failed:
        annotations.append(
            f"::error title=Shipping plugin size::Component is {size} bytes, above "
            f"the {package_limit} byte package budget. Reduce its size before release."
        )
    return text, annotations, failed


def main():
    try:
        size = Path(sys.argv[1]).stat().st_size
        package_limit = int(os.environ.get("PLUGIN_WASM_MAX_BYTES", "67000000"))
        if package_limit <= 0:
            raise ValueError("PLUGIN_WASM_MAX_BYTES must be positive")
    except (OSError, ValueError, IndexError) as error:
        print(f"::error title=Shipping plugin size::Cannot report component size: {error}")
        return 1
    summary, annotations, failed = report(size, package_limit)
    print(summary)
    for annotation in annotations:
        print(annotation)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as output:
            output.write(summary)
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
