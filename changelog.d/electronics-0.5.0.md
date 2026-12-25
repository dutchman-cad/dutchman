### Formats

- We bundle electronics module 0.5.0 in place of 0.3.0. New circuit board formats: Eagle and Fusion
  Electronics `.brd`, IPC-2581 revision C, ODB++, and KiCad 6 to 8. The module can also write a
  board as KiCad 10 or tscircuit:
  `dutchman-electronics convert board.PcbDoc --to kicad --out board.kicad_pcb`.
- A KiCad file with several separate boards now gives the largest one, and the report names the
  largest of the others.
- Known issue: when you fill the zones again in KiCad, a board converted from Eagle or Fusion
  Electronics can lose very narrow copper. The module's report names the zones; compare them before
  you order.
