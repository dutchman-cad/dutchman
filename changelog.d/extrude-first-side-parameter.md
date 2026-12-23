### History

- Two-sided extrudes that run against their sketch and have unequal sides come out the right size
  when a parameter sets the first side. Before, that parameter also replaced the second side's
  length: 20 mm and 5 mm became 20 mm and 20 mm. The check in SolidCraft caught this in
  completely rebuilt histories and kept the original shape in place of the extrude. Without that
  check, the file had the wrong size. In a partly rebuilt history, the step could stay with the
  wrong length, and the report said that it could not be confirmed.
