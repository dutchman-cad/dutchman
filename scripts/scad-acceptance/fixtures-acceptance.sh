#!/usr/bin/env bash
# The full acceptance table (import, OpenSCAD reference, parameter edit) over a fixture folder:
# builds the release dutchman, then runs the harness. Through buildq:
#   cl-buildq run dutchman <worktree> --release --work \
#     --needs /home/ray/builds/convert-lead/openscad-fixtures \
#     --needs /home/ray/builds/solidcraft-releases/0.52.0 --output out \
#     -- bash scripts/scad-acceptance/fixtures-acceptance.sh [fixture-folder]
set -uo pipefail
export QT_QPA_PLATFORM=offscreen
cargo build --release --locked -j 3 -p dutchman || exit $?
target=$(cargo metadata --format-version 1 --no-deps --locked | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])') || exit $?
export DUTCHMAN="$target/release/dutchman"
if [ -z "${SOLIDCRAFT_CLI:-}" ]; then
  export SOLIDCRAFT_CLI=/home/ray/builds/solidcraft-releases/0.52.0/solidcraft-0.52.0-linux-x86_64/bin/solidcraft-cli
fi
out=out/fixtures-acceptance
mkdir -p "$out"
"$SOLIDCRAFT_CLI" --version > "$out/cli-version.txt" 2>&1
python3 -I scripts/scad-acceptance/test_harness.py || exit $?
python3 -I scripts/scad-acceptance/run.py "${1:-/home/ray/builds/convert-lead/openscad-fixtures}" --output "$out"
