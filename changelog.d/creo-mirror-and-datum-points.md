### History

- A Creo mirrored feature no longer keeps later steps from using the only body of the part.
- Creo datum point features with several points no longer stop the history. Nothing is built from
  them unless a later feature uses them.
- A Creo datum plane that only the unused sketch of a mirrored copy could refer to is left out
  instead of stopping the history.
