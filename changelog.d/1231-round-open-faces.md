### Reports

- An open surface with cylinders, cones, or arcs among its flat faces is no longer reported with
  missing faces, and exit code 3, just because SolidCraft shows neighbors that are almost on one
  surface as one. One such surface also no longer turns this check off for the flat surfaces
  beside it.
- When only a tiny face of an open surface can be gone, the report no longer counts merged faces as
  missing too. The exit code stays 3.
