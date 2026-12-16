#!/bin/sh
OUT=${ILMARINEN_OUT:-/tmp/out}; mkdir -p "$OUT"
rm -f target/release/dutchman
cargo build --release --locked -p dutchman --bin dutchman > "$OUT/build.log" 2>&1 || { echo BUILD FAILED; tail -20 "$OUT/build.log"; exit 1; }
for f in corpus/files/*; do b=$(basename $f .f3d | cut -c1-10)
  target/release/dutchman contents "$f" --json > "$OUT/$b.contents.json" 2>"$OUT/$b.contents.err"
  target/release/dutchman inspect "$f" --json > "$OUT/$b.inspect.json" 2>"$OUT/$b.inspect.err"
  echo "DONE $b $?"
done
