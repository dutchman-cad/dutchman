#!/usr/bin/env python3
"""Compare stored-frame body centres in mm with an independent reference.

Measurement JSON: {"unit":"mm", "occurrences": {path: {"part": report_name,
"bodies": {stable_body_key: [x,y,z]}}}}. Reference JSON has the same occurrences
and bodies plus "source": a nonempty reference citation and "independent": true.
Body keys and occurrence paths must be mapped explicitly, never by nearest neighbour.
A report pins expected occurrence counts so omitted measurements cannot pass.
"""
import argparse
import json
import math
import sys
from collections import Counter
from pathlib import Path


def point(value):
    if (not isinstance(value, list) or len(value) != 3
            or any(type(v) not in (float, int) or not math.isfinite(v) for v in value)):
        raise ValueError("body centres need three finite coordinates in mm")
    return value


def compare(report, measured, reference):
    for data in (measured, reference):
        if data.get("unit") != "mm":
            raise ValueError("measurements and reference must use mm")
    expected = report["completeness"]["unplaced"]
    if not expected or any(type(n) is not int or n < 1 for n in expected.values()):
        raise ValueError("report needs positive unplaced occurrence counts")
    independent = (reference.get("independent") is True
                   and isinstance(reference.get("source"), str)
                   and bool(reference["source"].strip()))
    refs = reference.get("occurrences", {})
    results, counts = [], Counter()
    for path, occurrence in sorted(measured["occurrences"].items()):
        part = occurrence["part"]
        if part not in expected:
            raise ValueError(f"{path}: part is not unplaced in the report")
        counts[part] += 1
        bodies = occurrence["bodies"]
        target = refs.get(path, {}).get("bodies", {})
        distances = []
        for key, centre in bodies.items():
            centre = point(centre)
            if key in target:
                distances.append(math.dist(centre, point(target[key])))
        complete = bool(bodies) and bodies.keys() == target.keys()
        worst = max(distances, default=None)
        proven = independent and complete and worst is not None and worst <= 0.1
        reason = ("independent reference required" if not independent else
                  "body correspondence incomplete" if not complete else
                  f"maximum body-centre error {worst:.6f} mm")
        results.append({"occurrence": path, "part": part,
                        "status": "proven" if proven else "unproven", "reason": reason})
    for part, count in sorted(expected.items()):
        if counts[part] != count:
            results.append({"part": part, "status": "unproven",
                            "reason": f"report counts {count}; measured {counts[part]}"})
    return results


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("measurements", type=Path)
    parser.add_argument("reference", type=Path)
    args = parser.parse_args(argv)
    try:
        results = compare(*(json.loads(p.read_text()) for p in
                            (args.report, args.measurements, args.reference)))
        print(json.dumps(results, indent=2, allow_nan=False))
        return 0 if results and all(r["status"] == "proven" for r in results) else 1
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as error:
        print(f"Could not compare stored-frame positions: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
