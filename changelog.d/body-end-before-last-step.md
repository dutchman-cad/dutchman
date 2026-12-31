### History
- A design keeps its history when one of its bodies ends before its last step, as a FreeCAD body
  does when its tip is an earlier feature. That body keeps its finished shape, and the report names
  each later step. Until now the whole design lost its history.
- A design of one FreeCAD body that ends before its last step opens at that step, with its later
  steps after the timeline marker. Until now every step ran: the history was given up, and with
  `--no-verify` the shape was too large.
