### Assemblies

- An Inventor or Solid Edge assembly whose components can't be read is refused with the reason, also when something else in it was read. An assembly that holds only bodies or meshes of its own keeps them.
- In every format, a design that would come out empty although its file holds parts, sketches, or steps is refused with the reason and what to do next. This includes STEP files that hold only curves or points, also inside a parts package. A design whose components are all empty in its own program still converts.
- A SolidWorks assembly with every component suppressed now says so, and no longer counts as unreadable in an assembly that uses it.
