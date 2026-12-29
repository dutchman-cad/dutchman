### History

- A Fusion Base Feature that a later step changes keeps its place in the history when the file
  stores its body anywhere before that step, also behind sketches, planes, and joints.
- A Base Feature of several bodies is imported body by body, also when a later step changes only
  some of them, and a stored state of another body is no longer mistaken for one of them.
- A body that an earlier step already made is no longer imported twice, and a later step no longer
  applies twice to a body the file stores only as the design ends.
