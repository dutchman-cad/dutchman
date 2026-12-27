### Formats

- Read Onshape Part Studio history through cadmpeg's shared design layer, and fall back to
  Dutchman's earlier reader with a named reason when cadmpeg refuses a bundle. See docs/onshape.md.
- Sheet metal, sweeps, added planes, steps on picked faces, patterns, mirrors, splits, and lofts
  from Onshape stay editable where the file states them completely. Otherwise the report names
  the step and the original shape is kept. Thin walls are not supported yet.
