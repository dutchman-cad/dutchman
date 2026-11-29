#!/usr/bin/env bash
# ImageMagick renders the repository's badged Sync vector into packaging assets.
set -euo pipefail
cd "$(dirname "$0")/.."
base=crates/dutchman-gui/assets
convert -background none "$base/dutchman-sync.svg" -resize 256x256 "$base/DutchmanSync.png"
convert "$base/DutchmanSync.png" -define icon:auto-resize=256,128,64,48,32,16 "$base/DutchmanSync.ico"
convert -background none "$base/dutchman-sync.svg" -resize 1024x1024 /tmp/dutchman-sync-1024.png
python3 - <<'PY'
import struct
from pathlib import Path
png = Path('/tmp/dutchman-sync-1024.png').read_bytes()
chunk = b'ic10' + struct.pack('>I', len(png) + 8) + png
Path('crates/dutchman-gui/assets/DutchmanSync.icns').write_bytes(b'icns' + struct.pack('>I', len(chunk) + 8) + chunk)
PY
