### History

- Fusion 3D sketches keep their curves and points when some were projected, intersected, or
  included from model geometry, such as a model edge included in the sketch, or when a sketch
  constraint cannot be read. The report says how many no longer follow the model, and which
  kinds of constraint are not carried. A curve projected onto a curved face comes in as a drawn
  curve. A 3D sketch with curves or points is no longer reported as an empty placeholder.
- A curve that a Fusion 3D sketch cannot hold, such as an ellipse, is left out and reported on
  its own, and the rest of the sketch is kept.
- A Fusion Sketch item with no readable plane or curves is left out with a note, and the history
  after it keeps rebuilding.
