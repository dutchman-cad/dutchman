// Written for Dutchman's tests and dedicated to the public domain (CC0-1.0).
thickness = 5;
linear_extrude(height = thickness)
  polygon([[0, 0], [12, 0], [12, 4], [4, 4], [4, 10], [0, 10]]);
