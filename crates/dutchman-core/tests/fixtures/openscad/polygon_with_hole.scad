// Written for Dutchman's tests and dedicated to the public domain (CC0-1.0).
linear_extrude(height = 4)
  polygon(
    points = [[0, 0], [10, 0], [10, 10], [0, 10], [3, 3], [7, 3], [7, 7], [3, 7]],
    paths = [[0, 1, 2, 3], [4, 5, 6, 7]]);
