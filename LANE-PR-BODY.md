A tapped hole in a Fusion design has two sizes: the drill size typed in its dialog, and the minor
diameter of its cosmetic thread. The wall has the minor diameter. The two often differ by a few
thousandths of a millimeter, and Dutchman wrote the drill size, so the hole's step was left out
because its body did not match.

- The hole now gets the thread's minor diameter when the file proves it: the finished part, or the
  state stored right after the hole, has a wall of that size on the hole's axis, and neither has
  one of the drill size along the hole.
- The bore is then a plain value. The report says that the typed drill size no longer drives it.
- A drill point's depth, and the wall that a hole to the first face ends with, follow the bore
  that is written. Counterbore and countersink diameters don't change.
- Without that proof, or when the walls disagree, the hole keeps its drill size as before.
- Where the file does not name the body a tapped hole drills, a new wall of the thread's size now
  identifies that body too, not only one of the drill size.
