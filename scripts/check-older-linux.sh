#!/usr/bin/env bash
# Checks that a packaged Linux release starts on the oldest systems we support:
#
#   scripts/check-older-linux.sh <unpacked archive folder> [image...]
#
# Runs in Debian 12 and Ubuntu 22.04 containers unless other images are named. In each one the
# system's own loader reads every program and reports the ones that need a newer glibc. The
# command line programs are then started; the desktop app needs a screen, so it's only read.
# Set DOCKER=podman to use podman.
set -euo pipefail

if [[ $# -lt 1 ]]; then
  sed -n '2,10p' "$0" >&2
  exit 2
fi
folder=$(cd "$1" && pwd)
shift
images=("$@")
[[ ${#images[@]} -gt 0 ]] || images=(debian:12 ubuntu:22.04)

for image in "${images[@]}"; do
  echo "== $image"
  "${DOCKER:-docker}" run --rm -i --security-opt label=disable -v "$folder:/release:ro" "$image" bash -s <<'IN_CONTAINER'
set -euo pipefail
failed=0
for name in dutchman dutchman-mcp dutchman-gui dutchman-sync dutchman-web dutchman-electronics; do
  program=/release/$name
  if [[ ! -x $program ]]; then
    echo "$name is missing or can't be run" >&2
    failed=1
    continue
  fi
  # A library that isn't installed here, such as one for the desktop, is fine. A version of an
  # installed library that is too old is not, and neither is a program the loader can't read at
  # all, such as one for another processor.
  readable=1
  needs=$(ldd "$program" 2>&1) || readable=0
  if grep -F "version \`" <<<"$needs" >&2; then
    echo "$name doesn't start here: it needs a newer system" >&2
    failed=1
  elif [[ $readable == 0 ]]; then
    echo "$name can't be read here: $needs" >&2
    failed=1
  fi
done
[[ $failed == 0 ]] || exit 1
/release/dutchman --version
/release/dutchman-sync --version
/release/dutchman-web --version
answer=$(echo '{"jsonrpc":"2.0","id":1,"method":"ping"}' | /release/dutchman-mcp) || exit 1
if [[ $answer != *'"result"'* ]]; then
  echo "dutchman-mcp doesn't answer here: $answer" >&2
  exit 1
fi
echo "all programs start"
IN_CONTAINER
done
