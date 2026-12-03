// Written for Dutchman's tests and dedicated to the public domain (CC0-1.0).
difference() {
  cube([10, 10, 10]);
  translate([2, 2, -1]) difference() {
    cube([6, 6, 12]);
    translate([1, 1, -1]) cube([4, 4, 14]);
  }
}
