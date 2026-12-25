#!/usr/bin/env bash
# Keep a job's build on a self-hosted runner, in a folder named after the runner's Rust version.
# Files built by two Rust versions in one folder can break the build after an update.
# Usage: ci-keep-target.sh <folder name>
# Sets CARGO_TARGET_DIR for the steps that follow, and removes this job's folders of other versions.
set -euo pipefail
name="${1:?name the folder}"
root="$RUNNER_WORKSPACE/.."
version="$(rustc -V | cut -d' ' -f2)"
[ -n "$version" ] || { echo "rustc states no version" >&2; exit 1; }
keep="$root/$name-rust$version"
for old in "$root/$name"-rust*; do
  if [ -d "$old" ] && [ "$old" != "$keep" ]; then rm -rf -- "$old"; fi
done
echo "CARGO_TARGET_DIR=$keep" >> "$GITHUB_ENV"
