### History

- Fusion 3D sketches keep their curves and points when some were projected, intersected, or
  included from model geometry, such as onto a curved face, or when a sketch constraint cannot
  be read. The report says how many no longer follow the model, and which kinds of constraint
  are not carried.
- A curve that a Fusion 3D sketch cannot hold, such as an ellipse, is left out and reported on
  its own, and the rest of the sketch is kept.
- A Fusion Sketch item with no readable plane or curves is left out with a note, and the history
  after it keeps rebuilding.
