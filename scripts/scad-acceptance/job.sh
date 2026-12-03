#!/usr/bin/env bash
set -uo pipefail
out=${SCAD_ACCEPTANCE_OUTPUT:-out/scad-acceptance}
mkdir -p "$out"
export QT_QPA_PLATFORM=offscreen
if [ -z "${SOLIDCRAFT_CLI:-}" ]; then
  export SOLIDCRAFT_CLI=/home/ray/builds/solidcraft-releases/0.52.0/solidcraft-0.52.0-linux-x86_64/bin/solidcraft-cli
fi
"$SOLIDCRAFT_CLI" --version > "$out/cli-version.txt" 2>&1
"$SOLIDCRAFT_CLI" --help > "$out/cli-help.txt" 2>&1
for subcommand in eval run exec commands; do
  "$SOLIDCRAFT_CLI" "$subcommand" --help > "$out/cli-$subcommand-help.txt" 2>&1
done
"$SOLIDCRAFT_CLI" commands parameters --schemas > "$out/cli-parameters.json" 2>&1
"$SOLIDCRAFT_CLI" exec --save "$out/parameter-probe.sc" parameters.add '{"name":"height","expression":10}' > "$out/parameter-add.json" 2>&1
"$SOLIDCRAFT_CLI" exec --in "$out/parameter-probe.sc" parameters.list '{}' > "$out/parameter-list.json" 2>&1
"$SOLIDCRAFT_CLI" eval "$out/parameter-probe.sc" --param height=12 > "$out/parameter-eval.json" 2>&1
python3 -I scripts/scad-acceptance/test_harness.py || exit $?
python3 -I scripts/scad-acceptance/run.py "${1:-scripts/scad-acceptance/samples}" --output "$out"
