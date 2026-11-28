#!/usr/bin/env bash
set -u
result=0
run_check() {
  "$@"
  code=$?
  printf '\nCHECK RESULT (%s): %s\n' "$code" "$*"
  if [ "$code" -ne 0 ]; then result=1; fi
}
run_check cargo clippy --workspace --all-targets --locked -- -D warnings
run_check cargo test -p dutchman --test sync --test link_record
run_check cargo test -p dutchman-gui --lib --features test-support
run_check cargo test -p dutchman-gui --test ui --features test-support
exit "$result"
