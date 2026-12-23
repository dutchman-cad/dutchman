### Assemblies

- Joints of FreeCAD's own Assembly workbench now convert, with their limits and current position,
  also inside a sub-assembly: fixed, revolute, slider, cylindrical, ball, parallel, perpendicular,
  angle, and most distance joints. A joint that can't convert is named in the report as it is
  named in FreeCAD.
- FreeCAD gears, belts, racks, and screws become motion links, so the parts still move together.
- A hinge whose limits reach past half a turn now keeps them, from every format.
