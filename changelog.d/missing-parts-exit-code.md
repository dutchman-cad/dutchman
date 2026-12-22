### Assemblies

- **Scripts:** `convert` now exits with code 3, not 0, when linked parts or part files that a
  design needs were not supplied. The design is still written. The JSON report has `ok: false`
  and `verification.status: "partial"`, and `convert-all` counts the design as failed and exits
  with code 1. Accept code 3 if you want to keep incomplete designs.
- A part that the source design suppresses no longer counts as missing.
- JSON reports name part files that were not supplied in the new `missing_parts` field.
