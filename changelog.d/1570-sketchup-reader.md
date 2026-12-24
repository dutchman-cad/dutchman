### Formats
- Recognize SketchUp models (.skp). A build with the optional `import-skp` feature converts groups and components as placed parts, with their colors, sealed cavities, and hidden state; the feature is off in release builds while the reader is new.
- For a SketchUp model, say why bodies stay surfaces and where to look, count the faces with a
  fault and what is not read, and say what a file without faces holds.
- Write round holes, rods, and rounded edges of a SketchUp model as true cylinders, read from its own
  arcs, so a hole can be picked and has a radius. Countersinks, chamfered rims, and tapered pins are
  true cones in the same way, and balls, domes, and rings true spheres and tori. Other faces stay
  flat.
- Write the drawn lines, arcs, and circles of a SketchUp model that belong to no face as sketches of
  their component, so a drawing without faces converts too.
