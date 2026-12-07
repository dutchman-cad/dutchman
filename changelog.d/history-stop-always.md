### Reports

- A design or assembly part whose feature history Dutchman can't rebuild at all is reported as
  `flattened` with the reason, never as having no history to check, for SolidCraft and FreeCAD
  output alike.
- An assembly that isn't fully checked names each part that wasn't, and why; the design's own
  sketches no longer stop an otherwise verified assembly from being reported as verified.
