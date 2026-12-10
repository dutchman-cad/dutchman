File-open routing

Done:
- Audited Format, source decoding, plugin admission, and Cargo features. The plugin
  enables Fusion, Inventor, SolidWorks, FreeCAD, and Onshape (including STEP for
  bundle contents). Solid Edge was claimed but its decoder was not enabled;
  removed those claims and admission. Alibre is not compiled in. AD_ASM and
  standalone Parasolid have no Format mapping here, so neither is claimed.
- Shared the runtime admission policy with an integration consistency test;
  check both directions, duplicates, lowercase claims, and uppercase filenames.
  The host documentation requires lowercase claims and lowercase file extension
  facts, but does not explicitly promise case-insensitive routing. The test
  covers Dutchman's handling of preserved filename case, not host internals.
- Audited launch/read-only contract: no new guest parameters or path handling
  needed. Host supplies FileInfo and source capabilities and owns read-only mode.
  Kept file_first, factored options for an integration regression test checking
  schema defaults against empty launch options and no ambient path/folder grant.
- Added user documentation and changelog.

Validation:
- No cargo commands run, as requested. CI must run the new routing integration
  tests and existing plugin tests, formatting, clippy, and component/host tests.
- Launch UI, OS association, and read-only behavior belong to SolidCraft and need
  host end-to-end validation; this repository tests its manifest/options contract.

Checks run: changelog validation passed after using the allowed Formats heading.
Formatting check could not run: rustfmt is not on PATH.
