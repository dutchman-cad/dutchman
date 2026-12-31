#!/usr/bin/env bash
# Shrink the plugin's core module with binaryen's wasm-opt:
#   scripts/shrink-plugin.sh <in.wasm> <out.wasm>
# SolidCraft loads no component over 64 MiB, and rustc's own size settings leave Dutchman above
# that. WASM_OPT names another wasm-opt; without it, the pinned release below is downloaded once,
# checked against its SHA-256 and kept in the user's cache folder.
set -euo pipefail
if [ $# -ne 2 ]; then
    echo "usage: $0 <in.wasm> <out.wasm>" >&2
    exit 2
fi
version=version_133
sha256=2dc9c7813f5375db93d96ead4b78222fcc3e2677bbb832297af4797782a37489
tool=${WASM_OPT:-}
if [ -z "$tool" ]; then
    if [ "$(uname -s)-$(uname -m)" != Linux-x86_64 ]; then
        echo "Install binaryen $version and name its wasm-opt in WASM_OPT; only the Linux x86_64 build is downloaded here" >&2
        exit 2
    fi
    cache=${XDG_CACHE_HOME:-$HOME/.cache}/dutchman-binaryen
    tool=$cache/$version/wasm-opt
    if [ ! -x "$tool" ]; then
        mkdir -p "$cache"
        fresh=$(mktemp -d "$cache/.download.XXXXXX")
        trap 'rm -rf "$fresh"' EXIT
        curl --fail --silent --show-error --location --retry 5 --retry-all-errors \
            --output "$fresh/binaryen.tar.gz" \
            "https://github.com/WebAssembly/binaryen/releases/download/$version/binaryen-$version-x86_64-linux.tar.gz"
        echo "$sha256  $fresh/binaryen.tar.gz" | sha256sum --check --strict --quiet
        tar -xzf "$fresh/binaryen.tar.gz" -C "$fresh" "binaryen-$version/bin/wasm-opt"
        mkdir -p "$cache/$version"
        # Two jobs of one runner may get here together; a rename is whole either way.
        mv -f "$fresh/binaryen-$version/bin/wasm-opt" "$tool"
    fi
fi
# Only the features rustc emits for this target: -all would add ones a host may refuse.
"$tool" -Oz \
    --enable-bulk-memory \
    --enable-multivalue \
    --enable-mutable-globals \
    --enable-nontrapping-float-to-int \
    --enable-reference-types \
    --enable-sign-ext \
    "$1" -o "$2"
echo "wasm-opt: $(wc -c <"$1") -> $(wc -c <"$2") bytes"
