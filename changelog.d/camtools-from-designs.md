### Formats

- The CAM tools inside a Fusion design (`.f3d`, `.f3z`) convert to CamCraft's `.camtools`
  (`dutchman design.f3d -o tools.camtools`, or `--to camtools`). Only values whose name and
  unit are confirmed are used, and tools that need an angle or an insert width are not written.
  Tested on synthetic designs and one public Fusion design, but not yet compared with a tool
  library exported by Fusion: check sizes and speeds before cutting.
