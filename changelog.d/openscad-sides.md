### Formats

- OpenSCAD scripts: a circle or cylinder with a `$fn` of 1 to 8 is now the polygon it is in
  OpenSCAD, so `cylinder(r = 5, h = 3, $fn = 6)` is a hexagon and no longer round. Convert scripts
  like that again.
- OpenSCAD scripts: a value of the wrong kind or length, such as `translate(5)` or
  `cube([1, 2])`, stops with its line, and `for (i = [0:0.1:0.3])` runs four times, as in OpenSCAD.
