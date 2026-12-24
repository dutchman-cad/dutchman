### Formats

- OpenSCAD scripts: a `difference` whose first part is a module, a loop, or `children()` with
  several solids kept only the first one and cut the others away, and the report called the
  design verified. It now takes from all of them, and `intersection` and `children` count parts
  as OpenSCAD does. Convert scripts like that again.
- OpenSCAD scripts: `PI` is its number, and variables from an `include`d file count. A name
  without a value now stops with its line instead of building a shape of 1 mm.
- OpenSCAD scripts: `linear_extrude` without a height is 100 mm high, as in OpenSCAD, and
  `translate(-v)` moves by a list `v`.
