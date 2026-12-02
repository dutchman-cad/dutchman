### Formats

- A Fusion design whose bodies are meshes (an imported STL, OBJ or 3MF, or a scan) now converts: each mesh body is kept as a SolidCraft mesh body, in its own component, with its placement, millimetre units, name, colour and shading normals, and the report says "mesh kept as a mesh body". It was refused with "it has mesh bodies (N), which Dutchman doesn't convert yet". Meshes beside solids are written after the solids are checked, instead of being skipped. FreeCAD and SolidWorks output of meshes alone still gives the old message.
