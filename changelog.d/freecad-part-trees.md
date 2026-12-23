### History

- FreeCAD Part workbench documents keep editable steps: boxes, cylinders, cones, spheres, tori,
  cuts, fuses, commons, compounds, and extrusions and revolutions of sketches, each with the
  file's sizes and positions.
- An object two Booleans use is copied or kept, so both results rebuild.
- An unsupported object that is refused while the tree is arranged stops only the objects that
  use it.
- A sphere or a torus that states its full range is rebuilt, from every input format. It was
  refused as partial.
- A compound whose objects may touch or overlap is joined only when a SolidCraft check matches
  the original.
