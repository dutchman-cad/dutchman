### Formats

- Y-up Fusion designs now stand upright, without an export manifest: the up axis is read from
  the design file itself. The SolidCraft plug-in follows the same rule, also for SolidWorks
  files, which it used to leave lying down. `--keep-axes` keeps the file's axes.
- An update does not turn a design you converted earlier: `sync`, the desktop app's update,
  Dutchman Sync, and `watch` keep the orientation it has, unless you give `--stand-up` or
  `--keep-axes`. The SolidCraft plug-in does not change designs that it imported earlier. An
  update that leaves a Y-up design lying down says so, and how to stand it up.
- A new conversion follows today's rule, also over an earlier output: `dutchman convert
  SOURCE OUTPUT --replace`, **Convert again** in the desktop app, a new import with the
  plug-in, or `watch` on a source whose published design you removed. It can stand up a design
  that was lying down.
- You are told before such a design is written over. `convert` and `convert-all` print a line
  for each design that will, or may, stand up. The desktop app asks you to confirm. In the
  plug-in, the help under **Up axis** says it. To keep a design lying, use `--keep-axes`,
  **Keep the file's axes** in the desktop app, or **As in the file** in the plug-in.
- An assembly stands up as a whole: its parts keep their places relative to each other,
  whatever up axis the designs inserted in it have.
- Joints to the design itself, and an assembly's own sketches, now turn with the parts.
- A circuit board no longer stands up because one of its part models is a SolidWorks file. An
  update keeps a board that was stood up this way standing, and a new conversion of it says
  that the board keeps its own axes. Diagnose no longer reports placement differences that only
  come from standing a design up.
