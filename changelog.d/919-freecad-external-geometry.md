### History

- FreeCAD sketches with external geometry now follow the model in SolidCraft: a hole placed from
  an edge or a corner of the part moves with it when a dimension changes, in single parts and in
  parts of assemblies.
- External geometry that cannot follow the model stays where FreeCAD saved it, and the report
  names each reference and says why, including references the file marks as missing.
- FreeCAD sketches without external geometry no longer get a report line about a reference that
  was left out.
