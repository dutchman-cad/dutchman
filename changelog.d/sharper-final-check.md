### History

- Version 0.6.4 and earlier could call a small error verified, such as a hole a few millimeters
  too deep in a large part. Volume, area, and center of mass are now held to much closer limits
  where SolidCraft measures bodies exactly, and their surfaces are compared, including where
  round grooves, V grooves, and countersinks are.
- Where the check cannot confirm a small feature or a surface, name it instead of calling the
  history verified.
- FreeCAD springs whose ends are cut square to the wire keep their sketch as drawn, with its
  dimensions, on SolidCraft 0.52 or newer. Before, the sketch was turned upright and the rebuilt
  ends were up to 0.08 mm off.
