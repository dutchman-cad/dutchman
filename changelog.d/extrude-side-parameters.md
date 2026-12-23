### History

- Two-sided extrudes that run against their sketch and have unequal sides come out the right size
  when a parameter sets the first side. Before, that side's parameter also replaced the length of
  the second side: 7 mm and 2 mm came out as 7 mm and 7 mm, with nothing in the report. If you
  converted such a design, convert it again.
- Both sides of a two-sided extrude keep the parameter that sets them, so you can edit either one.
- An extrude length typed as a number no longer follows another of the extrude's parameters that
  happens to have the same value.
