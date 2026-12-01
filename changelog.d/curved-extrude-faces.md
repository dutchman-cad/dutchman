### History
- Resolve planar extrude faces bounded by circular edges and analytic curved end faces on SolidCraft 0.52 or newer, retaining replay verification.
- Recover inconsistent circular start references only when one candidate matches every source body and its surfaces, and report the inferred face.
- Retain checkpoint-confirmed editable prefixes when a later mapped extent fails replay, with the stop on the failing feature.
