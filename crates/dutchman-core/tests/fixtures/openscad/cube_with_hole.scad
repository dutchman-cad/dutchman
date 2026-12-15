// Written for Dutchman's tests and dedicated to the public domain (CC0-1.0).
width = 20;
depth = 30;
height = 10;
hole_r = 4;
difference() {
  cube([width, depth, height]);
  translate([10, 15, -1]) cylinder(h = height + 2, r = hole_r);
}
