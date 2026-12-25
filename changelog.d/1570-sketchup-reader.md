### Formats
- Recognize SketchUp models (.skp). A build with the optional `import-skp` feature converts groups and components as placed parts, with their colors, sealed cavities, and hidden state; the feature is off in release builds while the reader is new.
- For a SketchUp model, say why bodies stay surfaces and where to look, count the faces with a
  fault, the scenes, and what is not read, and say what a file without faces holds.
- Write a SketchUp model's round holes, rods, countersinks, balls, and rings as true round surfaces,
  read from its own arcs, and its drawn lines as sketches, split where they leave their plane, so a
  drawing without faces converts too.
- Join the pieces of a SketchUp model that are stored in groups of their own and meet along their
  edges, and make a solid of each room of a body with walls inside.
- With the Full preset, give simple parts of a SketchUp model sketches and extrusions, worked out
  from the shape, with the depth and the radius of each circle to change.
- State an accuracy that a SketchUp shape really keeps, at most 0.001 inch, so SolidCraft opens
  bodies whose corners are slightly off their faces much faster.
- Write faces that a SketchUp model has twice in the same place only once, so SolidCraft no longer
  takes a sheet drawn twice for a solid.
