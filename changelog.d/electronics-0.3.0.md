### Formats

- We bundle electronics module 0.3.0 in place of 0.2.0. It opens plain Gerber sets by their
  file names, takes drill plating from KiCad's `-PTH`/`-NPTH` names (otherwise unplated, with a
  warning), lists and counts Gerber layers, maps layers by purpose (`purpose:CourtyardTop=...`),
  and reads Altium flex and rigid-flex boards as flat boards at one stack's thickness.
