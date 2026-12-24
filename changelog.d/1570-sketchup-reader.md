### Formats
- Recognize SketchUp models (.skp). A build with the optional `import-skp` feature converts groups and components as placed parts, with their colors, sealed cavities, and hidden state; the feature is off in release builds while the reader is new.
- For a SketchUp model, say why bodies stay surfaces and where to look, count the faces with a
  fault, the scenes, and what is not read, and say what a file without faces holds.
- Write a SketchUp model's round holes, rods, countersinks, balls, and rings as true round surfaces,
  read from its own arcs, and its drawn lines as sketches, so a drawing without faces converts too.
- Join the pieces of a SketchUp model that are stored in groups of their own and meet along their
  edges, and make a solid of each room of a body with walls inside.
- State how exact a SketchUp shape really is, to at most 0.001 inch, so SolidCraft has less to
  repair where corners are slightly off their faces.
