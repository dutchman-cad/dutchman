### Formats

- By default, FreeCAD drawings written as DXF now have real dimensions with extension lines,
  arrows, and tolerances instead of loose lines and text. Dimensions of a scaled or turned view
  reach the points they measure.
- Simple viewers and machine software may not show real dimensions in a DXF. `--plain-dimensions`
  writes them as plain lines and text in the same places.
- Ellipses and periodic splines in DXF stay curves, notes keep their alignment, and line
  colors and widths tell visible, hidden, center, and dimension lines apart.
- DXF drawings now show leaders, balloons, and the circle around a detail, and cut views at the
  window of a clip. The report names section hatches, section lines, and captions it leaves out.
