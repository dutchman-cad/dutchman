#!/usr/bin/env bash
# Render every representation from vector; ImageMagick only packs ICO frames.
set -euo pipefail
cd "$(dirname "$0")/.."
base=crates/dutchman-gui/assets
if command -v rsvg-convert >/dev/null; then
    renderer=rsvg-convert
elif command -v inkscape >/dev/null; then
    renderer=inkscape
elif command -v resvg >/dev/null; then
    renderer=resvg
else
    echo 'Install rsvg-convert, Inkscape, or resvg to render the Sync icons.' >&2
    exit 1
fi
if command -v magick >/dev/null; then
    packer=magick
else
    packer=convert
fi
mkdir -p "$base/sync-icons"
for size in 16 24 32 48 64 128 256 512 1024; do
    source="$base/dutchman-sync.svg"
    if (( size <= 32 )); then
        source="$base/dutchman-sync-small.svg"
    fi
    output="$base/sync-icons/$size.png"
    case "$renderer" in
        rsvg-convert) rsvg-convert -w "$size" -h "$size" -o "$output" "$source" ;;
        inkscape) inkscape "$source" --export-width="$size" --export-height="$size" --export-filename="$output" ;;
        resvg) resvg --width "$size" --height "$size" "$source" "$output" ;;
    esac
done
cp "$base/sync-icons/256.png" "$base/DutchmanSync.png"
"$packer" "$base"/sync-icons/{16,24,32,48,64,256}.png "$base/DutchmanSync.ico"
# ICNS PNG chunks: native sizes plus Retina aliases, each rendered above.
python3 - <<'PY'
import struct
from pathlib import Path
base = Path('crates/dutchman-gui/assets')
chunks = []
for kind, size in [('icp4', 16), ('icp5', 32), ('icp6', 64),
                   ('ic07', 128), ('ic08', 256), ('ic09', 512),
                   ('ic10', 1024), ('ic11', 32), ('ic12', 64),
                   ('ic13', 256), ('ic14', 512)]:
    png = (base / 'sync-icons' / f'{size}.png').read_bytes()
    chunks.append(kind.encode('ascii') + struct.pack('>I', len(png) + 8) + png)
body = b''.join(chunks)
(base / 'DutchmanSync.icns').write_bytes(b'icns' + struct.pack('>I', len(body) + 8) + body)
PY
python3 scripts/icns-small-sizes.py "$base/DutchmanSync.icns"
