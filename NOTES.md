# Outward hole reproduction

All geometry here is synthetic: a 10 mm cube and a 2 mm bore at its top.
No native, private, or third-party CAD file was used.

## Measured volumes

Each document was evaluated with `solidcraft-cli eval FILE.sc` using the installed
0.58.0 and 0.60.1 Linux CLIs. Both exited successfully.

| Document | 0.58.0 mm³ | 0.60.1 mm³ |
| --- | ---: | ---: |
| Single outward hole, format 23, `single: true` | 968.5840734641022 | 968.5840734641022 |
| Identical hole, format 78 | 1000.0 | 1000.0 |
| Two outward holes, format 23, `flip: true` | 1000.0 | 1000.0 |
| Two outward holes, format 78, `flip: true` | 1000.0 | 1000.0 |

Format 77 still removes material; 78 is the first checked format that preserves
the direction. Formats 79–85 also preserve it in 0.60.1. Explicitly setting
`mirror_outward: false` at format 23 does not bypass the migration.

## Cause and fix

There are **no** VersionGates enabled at 0.60 but disabled at 0.58:
every minimum in verify.rs is at or below 0.54. The hole, sketch, extent,
direction, and document target branches likewise do not change between these
targets. Both used the fixed `solidcraft/23` design format.
The CLI command contract describes `mirror_outward` as legacy behavior for old
designs. The format-boundary probes show that the loader migrates a format 23
single hole to that behavior even with its explicit outward direction.

The failing integration test also parsed the CLI release but then called
`written()`, whose detected target is capped at the default 0.52. That omits the
`single`/`flip` fields entirely. It now writes explicitly for the parsed release.

The writer now uses format 78 only when a single sketch-point hole requests
`single: true` and the target is at least 0.58 (the oldest target checked here).
Other documents and older targets retain their existing format and checks.
The bore, sketch location, direction, and extent are unchanged; no approximation
or reversed direction is involved. Tests assert the format and hole fields at
0.58 and 0.60. Multi-point holes keep their working format 23 representation.

## Recreate the two hand documents

Use the JSON below as `document.json`. For the first document change only
`format` to `solidcraft/23`; for the second keep `solidcraft/78`.
Each `.sc` is a ZIP containing this `document.json` and a `container.json` with
`{"format":"solidcraft-container/1"}`. Python's `zipfile.ZipFile` can write both
members without running any model generator. Then run each CLI's
`solidcraft-cli eval FILE.sc` and read `total.volume_mm3`.

```json
{
  "format": "solidcraft/78",
  "name": "Synthetic outward hole",
  "units": "mm",
  "params": [],
  "next_id": 4,
  "features": [
    {
      "id": 1,
      "name": "Cube",
      "type": "box",
      "suppressed": false,
      "operation": "new_body",
      "corner": [
        0,
        0,
        0
      ],
      "length": "10 mm",
      "width": "10 mm",
      "height": "10 mm"
    },
    {
      "id": 2,
      "name": "Locations",
      "type": "sketch",
      "suppressed": false,
      "plane": {
        "type": "custom",
        "plane": {
          "origin": [
            0,
            0,
            10
          ],
          "x_dir": [
            1,
            0,
            0
          ],
          "y_dir": [
            0,
            1,
            0
          ]
        }
      },
      "sketch": {
        "points": [
          {
            "id": "p1",
            "pos": [
              5,
              5
            ],
            "fixed": true
          }
        ],
        "curves": [],
        "constraints": []
      }
    },
    {
      "id": 3,
      "name": "Outward hole",
      "type": "hole",
      "suppressed": false,
      "diameter": "2 mm",
      "direction": [
        0,
        0,
        1
      ],
      "position": [
        5,
        5,
        10
      ],
      "hole": {
        "type": "simple"
      },
      "points": {
        "sketch": 2,
        "ids": [
          "p1"
        ],
        "single": true
      }
    }
  ]
}
```

## Validation

The direct CLI probes above completed. No cargo build or tests were run, per
lane instructions. The targeted history tests and Rust checks remain for CI.
