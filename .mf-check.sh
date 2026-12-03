#!/usr/bin/env bash
export PATH=$HOME/.cargo/bin:$PATH
export TMPDIR="$PWD/.lane"
cargo fmt --all
cargo clippy --locked --workspace --all-targets -- -D warnings
echo CLIPPY_EXIT=$?
cargo test --locked -p dutchman-solidcraft
echo TEST_EXIT=$?
