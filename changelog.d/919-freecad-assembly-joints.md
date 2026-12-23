### Assemblies

- Joints of FreeCAD's own Assembly workbench now convert, with their limits and current position:
  fixed, revolute, slider, cylindrical, ball, parallel, perpendicular, angle, and most distance
  joints, also inside a sub-assembly.
- FreeCAD gears, belts, racks, and screws become motion links, so the parts still move together.
- A FreeCAD joint that can't convert is named in the report as it is named in FreeCAD.
- A joint to a part inside a flexible FreeCAD sub-assembly moves that part, and a part placed more
  than once through links gets the joints of each place.
