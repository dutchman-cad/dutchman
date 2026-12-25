### History
- A Delete Face step now changes only the body it belongs to. Where another part of the design had
  a face at the same spot, SolidCraft could delete that face instead: the other part came out
  wrong, and the step's own part kept the face. This could happen from 0.2.6 to 0.6.5 in designs with several
  parts or bodies and Delete Face steps in their history. Convert those designs again.
- A Delete Face step whose body can't be found is now left out and named in the report.
