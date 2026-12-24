#!/usr/bin/env bash
# Use the self-hosted runner's shared compiler cache only when it answers. A cache server that
# hangs leaves every rustc waiting at no CPU until the job's time limit, with nothing in the log.
# So one tiny file goes through it first. It is new in every run: a stored answer proves nothing.
# Without an answer in time, or with a wrong one, this job compiles without the cache.
set -u
command -v sccache >/dev/null || exit 0
limit="${CI_SCCACHE_LIMIT:-20}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
echo "pub const RUN: &str = \"${GITHUB_RUN_ID:-0}-${GITHUB_RUN_ATTEMPT:-0}-$$-$RANDOM\";" > "$work/probe.rs"
# To a file and not a pipe: a server started here would keep a pipe open.
if timeout -k 5 "$limit" sccache rustc --crate-name probe --crate-type rlib --emit link \
  --out-dir "$work" "$work/probe.rs" > "$work/log" 2>&1 < /dev/null && [ -s "$work/libprobe.rlib" ]; then
  echo "RUSTC_WRAPPER=sccache" >> "$GITHUB_ENV"
  # A server that crashes later compiles locally instead of failing the job.
  echo "SCCACHE_IGNORE_SERVER_IO_ERROR=1" >> "$GITHUB_ENV"
else
  echo "RUSTC_WRAPPER=" >> "$GITHUB_ENV"
  echo "::warning title=Compiler cache::the compiler cache on ${RUNNER_NAME:-this runner} did not compile a small file within $limit seconds, so this job builds without it. Restart its server."
  tail -n 5 "$work/log"
fi
