### History

- A Creo shell that removes a face of the extrude before it is now rebuilt when the surface
  the file states for the face fits exactly one of that extrude's faces. The report says the
  face was found this way. Fillets and chamfers may come between the extrude and the shell when
  the point picked on the face is farther from its edges than anything they can have trimmed.
  Where no such point can be picked, a face stated by its plane is looked for on the rebuilt
  body.
- That shell is now also rebuilt when the Creo file doesn't say which body the extrude made, as
  long as the extrude can only have made one.
