#!/usr/bin/env bash
# Packages one universal Dutchman Convert.app, with Dutchman Sync enclosed, a link to
# Applications, and a first-open note in a laid-out, read-only disk image.
#
#   scripts/macos-dmg.sh <version> <label> <aarch64-dir> <x86_64-dir> <out.dmg>
#
# <version> is the bundle's version (numbers only, 0.1.3); <label> names the image's volume
# (0.1.3, or nightly). Each dir holds one target's dutchman, dutchman-mcp, dutchman-gui and
# dutchman-sync.
#
# The app is signed ad hoc (`codesign -s -`), not with a Developer ID, and not notarized:
# macOS asks once before opening it (docs/install.md, "Opening the app the first time").
set -euo pipefail

if [[ $# -ne 5 ]]; then
  sed -n '2,9p' "$0" >&2
  exit 2
fi
version=$1 label=$2 arm=$3 intel=$4 out=$5
root=$(cd "$(dirname "$0")/.." && pwd)
# The real path, as the programs report their own (macOS links /var to /private/var).
work=$(cd "$(mktemp -d)" && pwd -P)
mount="" device=""
detach_volume() {
  local attempt
  sync
  for attempt in 1 2 3 4 5; do
    if hdiutil detach "$1"; then
      return 0
    fi
    echo "Disk image still busy; trying again (try $attempt of 5)." >&2
    if [[ $attempt -lt 5 ]]; then
      sleep 3
    fi
  done
  hdiutil detach -force "$1"
}

cleanup() {
  if [[ -n $device ]]; then
    detach_volume "$device" || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT

stage="$work/Dutchman Convert"
app="$stage/Dutchman Convert.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers" "$app/Contents/Resources/licences"

# One binary for both processors. The app alone is in MacOS; the commands are helpers, as
# macOS's file system ignores case and `dutchman` there would be the app's executable,
# `Dutchman`.
lipo -create -output "$app/Contents/MacOS/Dutchman" "$arm/dutchman-gui" "$intel/dutchman-gui"
for program in dutchman dutchman-mcp; do
  lipo -create -output "$app/Contents/Helpers/$program" "$arm/$program" "$intel/$program"
done
lipo -info "$app/Contents/MacOS/Dutchman"

# Sync retains its identity but shares the enclosing app's converter.
sync_app="$app/Contents/Library/LoginItems/Dutchman Sync.app"
mkdir -p "$sync_app/Contents/MacOS" "$sync_app/Contents/Resources/licences"
lipo -create -output "$sync_app/Contents/MacOS/DutchmanSync" "$arm/dutchman-sync" "$intel/dutchman-sync"
lipo -info "$sync_app/Contents/MacOS/DutchmanSync"
cp "$root/crates/dutchman-gui/assets/DutchmanSync.icns" "$sync_app/Contents/Resources/Dutchman.icns"
cp "$root/LICENSE" "$root/NOTICE" "$sync_app/Contents/Resources/"
cp "$root"/crates/dutchman-gui/assets/fonts/*.txt "$root"/licences/*.txt "$sync_app/Contents/Resources/licences/"
cat > "$sync_app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Dutchman Sync</string>
  <key>CFBundleDisplayName</key><string>Dutchman Sync</string>
  <key>CFBundleIdentifier</key><string>io.github.dutchman-cad.dutchman-sync</string>
  <key>CFBundleExecutable</key><string>DutchmanSync</string>
  <key>CFBundleIconFile</key><string>Dutchman</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${version}</string>
  <key>CFBundleVersion</key><string>${version}</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>Apache License 2.0</string>
</dict>
</plist>
PLIST
plutil -lint "$sync_app/Contents/Info.plist"

cp "$root/crates/dutchman-gui/assets/Dutchman.icns" "$app/Contents/Resources/Dutchman.icns"
cp "$root/LICENSE" "$root/NOTICE" "$app/Contents/Resources/"
# Keep non-code guidance in Resources so strict code signing can seal the bundle.
python3 "$root/scripts/package-docs.py" "$app/Contents/Resources"
cp "$root"/crates/dutchman-gui/assets/fonts/*.txt "$root"/licences/*.txt "$app/Contents/Resources/licences/"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Dutchman Convert</string>
  <key>CFBundleDisplayName</key><string>Dutchman Convert</string>
  <key>LSHasLocalizedDisplayName</key><true/>
  <key>CFBundleIdentifier</key><string>io.github.dutchman-cad.dutchman</string>
  <key>CFBundleExecutable</key><string>Dutchman</string>
  <key>CFBundleIconFile</key><string>Dutchman</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${version}</string>
  <key>CFBundleVersion</key><string>${version}</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.graphics-design</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>Apache License 2.0</string>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
# Launchpad and the Dock cut names past about 15 characters, so the app is shown as Dutchman.
# macOS shows a localized name only while the bundle's file name matches CFBundleName, so the
# file stays Dutchman Convert.app and the short name is its English localization (the one
# every language falls back to). Finder shows it too.
mkdir -p "$app/Contents/Resources/en.lproj"
cat > "$app/Contents/Resources/en.lproj/InfoPlist.strings" <<'STRINGS'
CFBundleName = "Dutchman";
CFBundleDisplayName = "Dutchman";
STRINGS
plutil -lint "$app/Contents/Resources/en.lproj/InfoPlist.strings"

# A supplied module folder is already fetched; packaging must not download it again.
if [[ ${DUTCHMAN_ELECTRONICS_DIR+x} ]]; then
  cp "$DUTCHMAN_ELECTRONICS_DIR/dutchman-electronics" "$app/Contents/Helpers/"
  cp -R "$DUTCHMAN_ELECTRONICS_DIR/THIRD-PARTY" "$app/Contents/Resources/"
else
  "$root/scripts/fetch-electronics.sh" macos-universal "$app/Contents/Helpers"
  mv "$app/Contents/Helpers/THIRD-PARTY" "$app/Contents/Resources/"
fi
# Sign inside out. Do not ask signing to repair an incorrectly ordered bundle.
for program in dutchman dutchman-mcp dutchman-electronics; do
  codesign --force --sign - --timestamp=none "$app/Contents/Helpers/$program"
done
codesign --force --sign - --timestamp=none "$sync_app/Contents/MacOS/DutchmanSync"
codesign --force --sign - --timestamp=none "$sync_app"
codesign --force --sign - --timestamp=none "$app/Contents/MacOS/Dutchman"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict --verbose=2 "$sync_app"
codesign --verify --deep --strict --verbose=2 "$app"
"$app/Contents/Helpers/dutchman" --version
"$sync_app/Contents/MacOS/DutchmanSync" --version
converter=$("$sync_app/Contents/MacOS/DutchmanSync" --print-converter)
if [[ $converter != "$app/Contents/Helpers/dutchman" ]]; then
  echo "Enclosed Dutchman Sync could not find the app's converter: $converter" >&2
  exit 1
fi
bash "$root/scripts/smoke-electronics.sh" "$app/Contents/Helpers/dutchman"

ln -s /Applications "$stage/Applications"
cat > "$stage/Read me first.txt" <<'NOTE'
Dutchman Convert, part of Dutchman CAD, converts native CAD designs into SolidCraft designs.

Install: drag Dutchman Convert.app onto Applications. Launchpad, the Dock, and Finder show it as
Dutchman.

Dutchman Sync is inside Dutchman Convert.app, in Contents/Library/LoginItems/Dutchman Sync.app.
Turn it on with "Keep this folder up to date" in Dutchman. It lives in the menu bar and keeps
converted designs up to date with their source files. Homebrew installs it with the app too.

An old Dutchman Sync.app in Applications can be deleted. If it is still running, quit it from
its menu bar icon before using the enclosed copy. Dutchman updates an existing Start at login
entry when you open the installed app; it does not turn Start at login on for you.

Opening it the first time
-------------------------
Dutchman Convert is not signed with an Apple Developer ID, so the first time you open it macOS
shows "Dutchman" Not Opened ("Apple could not verify ... is free of malware"). Click Done, then:

1. Open System Settings > Privacy & Security.
2. Scroll down to Security, where it says "Dutchman" was blocked to protect your Mac.
3. Click Open Anyway, enter your password, and click Open Anyway once more.

macOS remembers this; Dutchman Convert opens normally from then on.

Or, in Terminal, once:

    xattr -dr com.apple.quarantine "/Applications/Dutchman Convert.app" 2>/dev/null || true

Command line
------------
The dutchman and dutchman-mcp commands are inside the app, in Contents/Helpers. To use them
from Terminal:

    sudo ln -sf "/Applications/Dutchman Convert.app/Contents/Helpers/dutchman" /usr/local/bin/dutchman
    sudo ln -sf "/Applications/Dutchman Convert.app/Contents/Helpers/dutchman-mcp" /usr/local/bin/dutchman-mcp
NOTE
ref=main
[[ $label != nightly ]] && ref="v$label"
printf '\nFirst opening: https://github.com/dutchman-cad/dutchman/blob/%s/docs/install.md#opening-the-app-the-first-time\nCommand line: https://github.com/dutchman-cad/dutchman/blob/%s/docs/command-line.md\n' "$ref" "$ref" \
  >> "$stage/Read me first.txt"

# Finder has one icon-size setting for the whole window. Give the read-me a small paper
# glyph on a transparent canvas so it stays secondary to the two drag targets.
python3 "$root/scripts/macos-readme-icon.py" "$work/readme.iconset"
iconutil -c icns "$work/readme.iconset" -o "$work/readme.icns"
# A relative name: Rez cannot open the file by a long path.
echo "read 'icns' (-16455) \"readme.icns\";" > "$work/readme.r"
(cd "$work" && xcrun Rez -append readme.r -o "$stage/Read me first.txt")
xcrun SetFile -a C "$stage/Read me first.txt"

# Layout metadata is written without a desktop session. A failed layout is a failed package.
python3 -m venv "$work/venv"
"$work/venv/bin/python" -m pip install --disable-pip-version-check --no-cache-dir \
  --only-binary=:all: --require-hashes -r "$root/scripts/macos-dmg-requirements.txt"
sips -s format tiff -s dpiWidth 72 -s dpiHeight 72 \
  "$root/assets/dmg/background.png" --out "$work/background.tiff"
sips -s format tiff -s dpiWidth 144 -s dpiHeight 144 \
  "$root/assets/dmg/background@2x.png" --out "$work/background@2x.tiff"
tiffutil -cathidpicheck "$work/background.tiff" "$work/background@2x.tiff" \
  -out "$work/background-multi.tiff"
# Room for the files, a fifth more, and 256 MB. The checks below find a file that is missing.
size=$(( $(du -sk "$stage" | cut -f1) * 6 / 5 + 262144 ))
df -h "$work"
"$work/venv/bin/python" "$root/scripts/build-macos-dmg.py" -s "$root/scripts/macos-dmg-settings.py" \
  -D stage="$stage" -D size="${size}K" -D background="$work/background-multi.tiff" \
  -D volume_icon="$root/crates/dutchman-gui/assets/Dutchman.icns" \
  "Dutchman Convert $label" "$out"

# Inspect the finished image, not the staging folder or an intermediate writable image.
mount="$work/verify"
mkdir -p "$mount"
hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$mount" "$out"
device="$mount"
python3 "$root/scripts/check-macos-dmg.py" "$mount"
# The seal covers every file of the app, so one that was not copied is found here.
codesign --verify --deep --strict --verbose=2 "$mount/Dutchman Convert.app"
detach_volume "$device"
device=""
hdiutil verify "$out"
