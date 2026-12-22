### Formats

- Y-up Fusion designs now stand upright, without an export manifest: the up axis is read from
  the design file itself. The SolidCraft plug-in follows the same rule, also for SolidWorks
  files, which it used to leave lying down. `--keep-axes` keeps the file's axes.
- A file you converted earlier stays as it is, also when it is linked and updated. To stand it
  up, convert it again: `dutchman convert SOURCE OUTPUT --stand-up --replace`, or **Convert
  again** in the desktop app. An update that leaves a Y-up design lying down says so, and for a
  design that `watch` published it says how to stand it up with `watch`.
- A new conversion over an earlier one follows today's rule, so it can stand a design up that
  was lying down. The report says so, and `--keep-axes` keeps it lying.
- Joints to the design itself, and an assembly's own sketches, now turn with the parts.
- A circuit board no longer stands up because one of its part models is a SolidWorks file. An
  update keeps a board that was stood up this way standing, and a new conversion of it says
  that the board keeps its own axes. Diagnose no longer reports placement differences that only
  come from standing a design up.
