## What changes

- A box turned off the model axes, or a torus about any axis, no longer stops the editable
  history on SolidCraft 0.45 and newer. It becomes the solid, with its own sizes to edit, and a
  move that turns and shifts it into place. The move keeps the feature's name; the solid is
  named after it, as in "Cube (box)".
- A turned box or tilted torus that joins, cuts, or intersects is made as its own body, moved,
  and then combined with the body before it. That body never moves.
- The report still gives a reason when this can't be done:
  - the target is older than SolidCraft 0.45 (the reason names that version);
  - the box's frame is mirrored or stretched;
  - the solid joins, cuts, or intersects, and the history before it does not make exactly one
    body that the file names;
  - a pattern repeats a solid placed by a move.
- Boxes along the model axes and tori about Z are written as before.

## Tests

New tests cover 45 degrees about Z, a general axis with an offset origin, a half turn, tilted
tori, mirrored and stretched frames, older targets, join, cut, and intersect, and later steps
(an extrude, a body move, and a pattern). With SolidCraft present, they compare volume, center of
mass, and bounding box with numbers worked out by hand.

`primitives_solidcraft_cannot_place_flatten_the_history` now covers only what is still refused.
