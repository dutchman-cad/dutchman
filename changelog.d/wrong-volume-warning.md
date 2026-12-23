### Reports

- Warn when a converted solid's volume disagrees with the volume or the closed display mesh in
  the source file. The report names the solid with both volumes, and the exit code is 3; the
  design is still written.
- Compare the parts of an assembly too. A wrong part is named with both volumes and gives exit
  code 3; parts that couldn't be compared are named together in one note.
- Say in the JSON report when the file has nothing reliable to compare a part's shape with.
