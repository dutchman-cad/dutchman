#!/usr/bin/env bash
set -uo pipefail
cli=/home/ray/builds/solidcraft-releases/0.52.0/solidcraft-0.52.0-linux-x86_64/bin/solidcraft-cli
mkdir -p out/cli-probe
"$cli" run --help > out/cli-probe/run-help.txt 2>&1
"$cli" exec --help > out/cli-probe/exec-help.txt 2>&1
"$cli" commands parameters --schemas > out/cli-probe/parameters.json
