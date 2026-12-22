### Assemblies

- **Scripts:** `convert` now exits with code 3, not 0, when linked parts or part files that a
  design needs were not supplied. The design is still written. The JSON report has `ok: false`
  and `verification.status: "partial"`, and `convert-all` exits with code 1. Accept code 3 if
  you want to keep incomplete designs. The same applies to a part that could not be used, such
  as a damaged part file, which the report names in `parts_left_out`.
- A part that the source design suppresses no longer counts as missing.
- JSON reports name part files that were not supplied in the new `missing_parts` field.
- `convert-all` and the web page count designs that were written but are incomplete apart from
  failed ones; its JSON report adds `incomplete` and keeps counting them in `failed`.
