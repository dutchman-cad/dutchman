#!/usr/bin/env bash
export PATH=$HOME/.cargo/bin:$PATH
export TMPDIR="$PWD/.lane"
status=0
cargo fmt --all || status=1
cargo clippy --locked --workspace --all-targets -- -D warnings || status=1
cargo test --locked -p dutchman-solidcraft --test history design || status=1
cargo test --locked -p dutchman-core design_history || status=1
exit "$status"
