# Disk image background

Original artwork drawn for Dutchman, licensed under the [Apache License, Version
2.0](../../LICENSE). No third-party artwork is used. The drafting grid, transfer arrow
and lantern accent use the ink (`#0E1A24`), teal (`#1F7A6A`) and amber (`#D98E2B`)
from [Dutchman's mark](../logo/dutchman-mark.svg), on a muted light ground that stays
legible alongside either macOS appearance.

`background.svg` is the single source. Its lettering is outlined from the bundled IBM Plex
Sans fonts (OFL; see `crates/dutchman-gui/assets/fonts/IBM-Plex-OFL.txt`), so rendering needs no
font installation. Regenerate the checked-in 640 × 512 @1x and 1280 × 1024 @2x PNGs with
ImageMagick:

```sh
magick -background none background.svg -resize 640x512 background.png
magick -background none -density 192 background.svg -resize 1280x1024 background@2x.png
```

Run these commands from `assets/dmg`. The packaging script combines them into a multi-resolution
TIFF using macOS `sips` and `tiffutil`. Finder uses the representation appropriate for the
display's scale. The ground behind the labels stays light because Finder draws black labels on
a picture background in both appearances.

The 640 × 530-point window has 112-point icons at (180, 190) and (460, 190), with the arrow
between them, and the read-me below at (320, 322). The read-me has a small paper glyph within a
transparent icon canvas, drawn by `scripts/macos-readme-icon.py`. The background includes
outlined drag and first-open instructions. Keep the SVG geometry and positions in
`scripts/macos-dmg-settings.py` together when changing the layout.
About 40 points stay free at the bottom: Finder's path bar covers them when a user shows it.

BSD-licensed dmgbuild writes the view metadata without Finder, using hash-pinned dependencies
from `scripts/macos-dmg-requirements.txt`. The app icon is also the volume icon. Packaging stops
on a layout error and inspects the finished read-only image before verifying it.
