#!/usr/bin/env bash
set -euo pipefail
export QT_QPA_PLATFORM=offscreen
python3 -I scripts/scad-acceptance/test_harness.py
python3 -I scripts/scad-acceptance/run.py scripts/scad-acceptance/samples --reference-only --output out/samples-reference
python3 -I scripts/scad-acceptance/run.py /home/ray/builds/convert-lead/openscad-fixtures --reference-only --output out/fixtures-reference
