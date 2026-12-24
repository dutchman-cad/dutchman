### Formats

- Read Onshape Part Studio history through cadmpeg's shared design layer, and fall back to
  Dutchman's earlier reader with a named reason when cadmpeg refuses a bundle or reads its
  rollback states only in part. See docs/onshape.md.
- Sheet metal, sweeps, added planes, steps on picked faces, thin walls, patterns, mirrors,
  splits, lofts, and custom features are not supported yet from Onshape: the report names
  the step and the original shape is kept.
