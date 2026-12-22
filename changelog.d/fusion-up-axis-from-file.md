### Formats

- Fusion designs that are Y-up now come in standing upright without an export manifest: the up
  axis is read from the design file itself. The SolidCraft plug-in follows the same rule, also
  for SolidWorks files, which it used to leave lying down. `--keep-axes` keeps the file's axes.
- Designs that are already linked do not turn: an update keeps the orientation the design has.
  When that leaves a Y-up design lying down, the report says so. To stand it up, convert the
  source again to the same output with `--stand-up --replace`.
- A circuit board no longer stands up because one of its part models is a SolidWorks file, and
  Diagnose no longer reports placement differences that only come from standing a design up.
