### Reports

- An open surface with only flat faces is no longer reported with missing faces, and exit code 3,
  just because SolidCraft shows neighbors that are almost in one plane as one. We now compare its
  area as well, so a small missing face beside such neighbors is reported, which it wasn't before.
