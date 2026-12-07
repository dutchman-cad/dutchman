#!/bin/bash
set -uo pipefail
mkdir -p out
result=0
sha256sum crates/dutchman-core/src/input_edges.rs crates/dutchman-solidcraft/src/history/blend.rs >out/source-sha256.txt
cargo test -j 3 -p dutchman-core --lib design_resolved_native_picks 2>&1 | tee out/core-test.log || exit $?
cargo build --release -j 3 -p dutchman -p dutchman-core --features dutchman-core/freecad --example lane_design --bin dutchman 2>&1 | tee out/build.log || exit $?
for version in 1.0.2 1.1.4; do
 for name in P05b S07a F03a S07b S07c; do
  source_file=$(printf '%s\n' "$HOME/Documents/GitHub/dutchman-fixtures-public/files/freecad/$version/"*"$name"*.FCStd | head -1)
  "${CARGO_TARGET_DIR:-target}/release/dutchman" --verbose --json convert --replace "$source_file" "out/$version-$name.sc" >"out/$version-$name-report.json" 2>"out/$version-$name.log"
  echo "$?" >"out/$version-$name-convert.status"
  "${CARGO_TARGET_DIR:-target}/release/examples/lane_design" "$source_file" >"out/$version-$name-design.json" 2>"out/$version-$name-decode.log"
  echo "$?" >"out/$version-$name-decode.status"
 done
done
cargo test --locked -j 3 -p dutchman-solidcraft --lib 2>&1 | tee out/lib-test.log || result=1
cargo test --locked -j 3 -p dutchman-solidcraft --test history 2>&1 | tee out/history-test.log || result=1
cargo clippy --locked -j 3 --workspace --all-targets -- -D warnings 2>&1 | tee out/clippy.log || result=1
cargo fmt --all --check 2>&1 | tee out/fmt.log || result=1
exit "$result"
