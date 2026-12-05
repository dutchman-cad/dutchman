# Sync icon assets

Run `bash scripts/make-sync-icons.sh` from any directory with Python 3,
ImageMagick, and one of rsvg-convert (librsvg), Inkscape, or resvg installed.
Every PNG is rendered directly at its target dimensions from SVG. ImageMagick
only packs the six native-size ICO frames; Python packs PNG chunks into ICNS.

`dutchman-sync.svg` is the badge design. Its `-small.svg` companion has
wider, simplified arrows for 16, 24, and 32 px. The dark hull and mast have
pale gray outlines for dark backgrounds. Keep the boat geometry consistent
when editing these vector sources.

`sync-icons/` contains the nine native-size PNGs, 16 through
1024 px. `DutchmanSync.png` is the default 256 px render. The ICO includes
16/24/32/48/64/256; ICNS includes 16/32/64/128/256/512/1024 and Retina slots.
