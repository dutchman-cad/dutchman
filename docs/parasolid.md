# Parasolid

Dutchman recognizes standalone Parasolid transmit files: text (`.x_t`) and binary
(`.x_b`), regardless of extension case. Native decoding is handled by cadmpeg's Parasolid
reader, and the file is written as geometry in the output design, through STEP, the same
way as ACIS.

- **Read:** the bodies, faces, edges and vertices a file holds, with the surfaces and
  curves they lie on. Solids and surfaces SolidCraft can import come across; anything else
  is named in the report.
- **History:** none. A transmit file carries the finished body, not the feature
  history, so no history is written.
- **Not read:** assemblies placed by reference to other files.

If a file cannot be read, export STEP from the program that wrote it and convert that
export instead.
