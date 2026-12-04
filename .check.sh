#!/usr/bin/env bash
export PATH=$HOME/.cargo/bin:$PATH
export TMPDIR="$PWD/.lane"
run_step() {
    local label=$1
    shift
    "$@" > ".lane/${label}.log" 2>&1
    local result=$?
    cat ".lane/${label}.log"
    echo "EXIT_${label}=$result"
    rg -n -A 4 'FAILED|panicked at' ".lane/${label}.log" || true
}
run_step FMT cargo fmt --all --check
run_step CLIPPY cargo clippy --locked -j 4 -p dutchman-solidcraft --all-targets -- -D warnings
run_step TEST cargo test --locked -j 4 --no-fail-fast -p dutchman-solidcraft
cli=$(rg --files "$HOME/builds/solidcraft-releases/0.18.2" 2>/dev/null | rg '/solidcraft-cli$' | head -1)
if [[ -n "$cli" && -x "$cli" ]]; then
    export SOLIDCRAFT_CLI="$cli" SOLIDCRAFT_VERSION=0.18.2
    run_step TEST_0182 cargo test --locked -j 4 --no-fail-fast -p dutchman-solidcraft --test history
else
    echo EXIT_TEST_0182=SKIPPED_NO_CLI
fi
