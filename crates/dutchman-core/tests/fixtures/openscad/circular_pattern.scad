// Written for Dutchman's tests and dedicated to the public domain (CC0-1.0).
difference() {
  cylinder(h = 5, r = 20);
  for (i = [0:5]) rotate(i * 60) translate([12, 0, -1]) cylinder(h = 7, r = 2);
}
