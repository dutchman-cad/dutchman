### Formats

- OpenSCAD scripts (`.scad`) convert: variables become design parameters and the solids become
  editable features with true circles, and anything SolidCraft has no feature for is named in
  the report. See [OpenSCAD](docs/openscad.md).
- A dimension, a translate, a polygon point or a loop count in an OpenSCAD script that depends
  on a variable is written as an expression over the design's parameters, so editing the
  parameter in SolidCraft rebuilds the feature. What SolidCraft cannot take as an expression keeps
  its value and is named in the report.
