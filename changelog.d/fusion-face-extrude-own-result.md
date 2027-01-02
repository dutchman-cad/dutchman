### History

- A Fusion extrude of an imported body's face also keeps its history where a later step that
  isn't converted yet changes the finished bodies.
- In a part of an assembly, such an extrude is kept on a nearly symmetric imported body too:
  the matching face on the other side no longer leaves open which of the two it starts from.
