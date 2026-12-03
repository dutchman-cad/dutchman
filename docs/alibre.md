# Alibre Design

Dutchman recognizes `.AD_PRT` parts and `.AD_SMP` sheet-metal parts, regardless of
extension case. Native extraction is handled by cadmpeg's Alibre reader. When the
file contains readable embedded STEP geometry, Dutchman converts its solids and
surfaces to geometry in the output design.

Alibre feature history, sketches and parameters are not supported yet. The report
names this loss as `alibre/history.not-supported`. Keep the original Alibre file
for history edits; the converted geometry can be edited in SolidCraft.

A file without usable embedded geometry is refused with guidance to export STEP
from Alibre Design and convert that export instead. ACIS-only files are not
promised by this first-stage route. Alibre assemblies (`.AD_ASM`) are not supported
yet.
