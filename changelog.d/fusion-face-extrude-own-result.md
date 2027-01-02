### History

- A Fusion extrude of an imported body's face also keeps its history where a later step that
  isn't converted yet changes the finished bodies.
- On a nearly symmetric imported body, such an extrude is kept too: the matching face on the other
  side no longer leaves open which of the two it starts from.
