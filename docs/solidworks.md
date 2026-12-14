# SolidWorks helix and Wrap history

See [SolidWorks conversion](sldprt.md) for geometry and history support.

Standalone Helix/Spiral curves cannot currently be written as editable SolidCraft
history. The existing coil writer creates a solid from a section profile; it does
not create a standalone path. Dutchman keeps the original geometry and reports
this distinction instead of silently inventing a solid section. Missing resolved
placement, radius and law operands receive reasons naming the missing value.
Taper, start angle and handedness cannot yet be carried into a standalone curve.

Wrap/emboss keeps the original geometry and reports that the SolidCraft writer
has no matching surface-wrap command. It is not supported yet.
