# PR #1293 screenshot status

Blocked: no screenshots were produced or visually verified during this run.
The retry was waited on for more than three hours, including its queue time.
At the final snapshot, job `1796443968.788181-9588f623` was still RUNNING on
flyer (9,289 seconds of runtime, with a three-hour runtime cap). It had not
reported completion of `cargo build --release` or started packaging/capture.
The job was left running; no duplicate job was queued.

## Build and capture checks

- `wasm-tools` 1.263.0 installed successfully in the buildq worker.
- The locked release wasm build used `-j 3`, LTO disabled, debug information
  disabled, and 16 codegen units. Its last output was compilation of
  `dutchman-plugin`; no compiler error or successful completion was reported.
- Packaging, plugin installation, opening the public cube, screenshot dimensions,
  and English/German visual verification remain untested.
- The initial job `1796442335.991578-dd3d98dc` exited 127 because buildq did not
  stage `.lane/shots.sh`. The retry used the brief's root `.shots.sh` and
  `.shots/` paths. Those temporary root helpers have now been removed; copies
  remain under `.lane/` and are not intended for commit.

## Intended PNG paths (not yet present)

| Path | Intended content |
| --- | --- |
| `out/shots/import-dialog-en.png` | English import dialog for `~/Documents/cube.f3d`, 1280×800 |
| `out/shots/import-dialog-de.png` | German import dialog for the same public cube, 1280×800 |
| `out/shots/plugins-prefs-en.png` | English Plugins preferences page, 1280×800 |
| `out/shots/plugins-prefs-de.png` | German Plugins preferences page, 1280×800 |
| `out/shots/import-dialog-en-de.png` | English left, German right; 2560×800 comparison |
| `out/shots/plugins-prefs-en-de.png` | English left, German right; 2560×800 comparison |

The harness copies only the public synthetic
`crates/dutchman-core/tests/fixtures/generated_unit_cube.f3d` to each temporary
application home's `Documents/cube.f3d`. It uses the supplied pbe helper under
Xvfb, hides Donate/Discord, and installs the packaged ZIP using dry-run approval.
No extra dialog state has been captured.

## Locale selection

The harness requests `App(sc_binary, name, lang="en")` and then `lang="de"`.
The helper sets SolidCraft's preference through `ui.prefs` with `language` set
to that tag. Each app has its own temporary home and settings directory.

`crates/dutchman-plugin/src/settings.rs::field_updates` selects the German
catalog only when the host-supplied dialog context has a `locale` whose first
language component is `de` (case insensitive, splitting on `-` or `_`).
Missing/unsupported locales retain the English manifest text. The plugin
explicitly does not consult environment variables or stored options.
Translations come from `crates/dutchman-plugin/locales/de.json`; examples are
“Bearbeitbaren Verlauf beibehalten”, “Aufwärtsachse”, and “Ausgeblendete Körper
einschließen”. These are source catalog strings, not visually verified text.

Whether SolidCraft 0.54.1 forwards its language preference into that dialog
context remains unverified. No fallback locale mechanism was established,
and no forced translation or substituted manifest was used.
