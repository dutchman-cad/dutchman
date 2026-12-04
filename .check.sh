#!/usr/bin/env bash
export PATH=$HOME/.cargo/bin:$PATH
cd "$(dirname "$0")" || exit 1

mkdir -p .lane
cargo fmt --all --check
EXIT_FMT=$?
echo "EXIT_FMT=$EXIT_FMT"

cargo clippy --locked -j 4 -p dutchman-solidcraft --all-targets -- -D warnings
EXIT_CLIPPY=$?
echo "EXIT_CLIPPY=$EXIT_CLIPPY"

cargo test --locked -j 4 --no-fail-fast -p dutchman-solidcraft > .lane/test-output.log 2>&1
EXIT_TEST=$?
echo "EXIT_TEST=$EXIT_TEST"

echo "--- failing tests ---"
grep -E "^test .* FAILED$" .lane/test-output.log
echo "--- panic lines ---"
grep -E "panicked at|left:|right:" .lane/test-output.log | head -200
echo "--- test summary ---"
grep -E "^test result:" .lane/test-output.log
cat .lane/test-output.log
exit 0
