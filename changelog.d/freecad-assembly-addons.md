### Assemblies

- FreeCAD files made with the Assembly3 or Assembly4 add-on can keep their component tree: each
  part is one component, used wherever the file places it, and hidden parts stay hidden. Where a
  container can't be followed, such as one that stores a shape of its own, the parts convert as
  stored, and the report says why. Real Assembly3 files may often store such a shape. We tested
  this on documents we made ourselves, not on files saved by either add-on.
- An Assembly4 attachment becomes a rigid joint when it puts its part exactly where the file
  stores it. Other attachments, and Assembly3 constraints, are named in the report.
