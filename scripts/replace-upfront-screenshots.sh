#!/usr/bin/env bash
# Render synthetic collision choices and a completed numbered output.
set -uo pipefail
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export HOME="$PWD/.lane/demo"
export TMPDIR="$PWD/.lane/tmp"
mkdir -p "$TMPDIR"
export XDG_CONFIG_HOME=/tmp/demo/config
export XDG_CACHE_HOME=/tmp/demo/cache
export XDG_DATA_HOME=/tmp/demo/data
export XDG_STATE_HOME=/tmp/demo/state
mkdir -p "$HOME"
status=0
check() {
    "$@"
    local code=$?
    echo "EXIT $code: $*"
    if (( code != 0 )); then status=1; fi
}
check cargo fmt --all
check cargo clippy -p dutchman -p dutchman-gui --all-targets -- -D warnings
check cargo test -p dutchman --lib
check cargo test -p dutchman-gui --features dutchman-gui/test-support
export DUTCHMAN_GUI_SCREENSHOTS="$PWD/.lane/shots/replace-upfront"
mkdir -p "$DUTCHMAN_GUI_SCREENSHOTS"
check cargo test -p dutchman-gui --features dutchman-gui/test-support --lib replace_upfront_screenshots -- --ignored
for name in upfront result many; do
    file="$DUTCHMAN_GUI_SCREENSHOTS/$name.png"
    if [[ -f "$file" ]]; then
        wc -c "$file"
    else
        echo "Missing PNG: $file"
        status=1
    fi
done
echo "EXIT=$status"
exit "$status"
