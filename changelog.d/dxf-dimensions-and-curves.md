### Formats

- FreeCAD drawings written as DXF now have real dimensions by default, and those of a scaled or
  turned view reach the points they measure. `--plain-dimensions` writes them as plain lines and
  text, for programs that skip real dimensions.
- The DXF of a FreeCAD page has the dimensions but not the part's outline, because FreeCAD does
  not save a view's drawn edges. The report says so.
- In DXF drawings, ellipses and periodic splines stay curves, and leaders, balloons, detail
  circles, and clip windows are now drawn. Line types, colors, and widths tell the kinds of line
  apart.
