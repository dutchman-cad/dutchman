### Formats

- We bundle electronics module 0.5.0 in place of 0.3.0. New circuit board formats: Eagle and Fusion
  Electronics `.brd`, KiCad 4 and 5, and IPC-2581 revision C and ODB++ (as a ZIP) in
  millimeters. The module can also write a
  board as KiCad 10 or tscircuit:
  `dutchman-electronics convert board.PcbDoc --to kicad --out board.kicad_pcb`.
- When a KiCad file holds several separate boards, the report now gives the size and place of the
  largest one it leaves out.
- Known issue: when you fill the zones again in KiCad, a board converted from Eagle or Fusion
  Electronics can lose very narrow copper. The module's report names the zones; compare them before
  you order.
