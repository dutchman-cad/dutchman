### History

- SolidCraft can refuse an original shape the first time it opens a design and accept it later on
  the same computer. The final check now opens the finished design as a new computer would, so
  such a design is reported as incomplete, with the step that fails, instead of as fine.
  Each design is checked with a new folder for its imported bodies, also when
  `SOLIDCRAFT_IMPORT_CACHE_DIR` names another one.
