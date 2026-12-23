### Assemblies

- When Dutchman checks a Fusion design's stored positions against its joints, it reads a joint to a part
  inside a component where that part is. Before, such a joint could make it turn down right positions.
- A joint to a part inside a component that is placed more than once is converted for the later copies
  too.
- A joint to a linked part inside a component, when the linked file is missing, holds the component where
  the part is.
- A joint to a part inside a component that the design doesn't place is left out with a note, not put on
  the component around it.
