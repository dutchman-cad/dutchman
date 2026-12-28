### History

- A Fusion Split Body by joined lines, arcs, and splines of one sketch keeps its editable history,
  with "Extend Splitting Tool" on or off. Separate straight lines, alone or with planes, also
  convert with extension off when each reaches past the whole body.
- A Fusion Split Body by a circle, an ellipse, or another closed sketch curve, which cuts out a
  core, stays editable when SolidCraft's result matches the bodies stored in the file.
- When such a split can't be rebuilt, the report says why, for example that the curve ends inside
  the body with "Extend Splitting Tool" off. All of this needs SolidCraft 0.69 or newer.
