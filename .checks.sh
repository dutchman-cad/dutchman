#!/bin/bash
# fmt, clippy, the two touched crates plus the GUI, no fail-fast, and the version-gate audit.
export PATH=$HOME/.cargo/bin:$PATH
cargo fmt --all --check >/dev/null; echo FMT_EXIT=$?
cargo clippy --locked -j 4 --workspace --all-targets -- -D warnings 2>&1 | grep -E "^(error|warning)" | sort | uniq -c | head -20
echo CLIPPY_EXIT=${PIPESTATUS[0]}
cargo test --locked -j 4 --no-fail-fast -p dutchman-solidcraft -p dutchman -p dutchman-gui 2>&1 | grep -E "^test .* FAILED|panicked at|test result: FAILED" | head -40
echo TEST_EXIT=${PIPESTATUS[0]}
git fetch -q origin main 2>/dev/null; python3 scripts/check-version-gates.py --base origin/main 2>&1 | tail -2; echo GATES_EXIT=${PIPESTATUS[0]}
