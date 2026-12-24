# Building on dutchman-core

`dutchman-core` is the library under Dutchman: it reads a CAD file into one model. A program
that needs only some formats can name them, and then links only those readers.

## Two ways to build on Dutchman

- **Link `dutchman-core`** (this page), when your program has to read CAD files by itself, with no
  Dutchman installed. It carries the readers you name, so it grows with them.
- **Be a module**, when your program only turns a design into another format and your users can
  install Dutchman. Dutchman reads the file and hands your module a folder, so your module links
  no reader at all. The history in that folder, `dutchman.history/1`, is
  [still a draft](module-history.md), and Dutchman does not run modules that write yet.

The API is not stable. It may change between any two releases, so pin a release tag and read
the [changelog](../CHANGELOG.md) before moving to the next one. The crate is not published on
crates.io. Rust 1.89 or newer is needed.

## Cargo.toml

For the Siemens NX reader alone. Naming only the formats fully works from 0.7.1 on (earlier
versions link the Fusion reader too); replace `RELEASE_TAG` with the tag of such a release:

```toml
[dependencies]
dutchman-core = { git = "https://github.com/dutchman-cad/dutchman", tag = "RELEASE_TAG", default-features = false, features = ["nx"] }
```

Without `default-features = false`, every format but FreeCAD is linked.

| Feature | Reads |
| --- | --- |
| `fusion` | Fusion |
| `inventor` | Inventor |
| `solidworks` | SolidWorks |
| `solidedge` | Solid Edge |
| `nx` | Siemens NX |
| `creo` | Creo |
| `pvz` | Creo View |
| `catia` | CATIA |
| `alibre` | Alibre Design |
| `edrawings` | eDrawings |
| `rhino` | Rhino |
| `step` | STEP |
| `sat` | ACIS |
| `onshape` | Downloaded Onshape files (brings `step`) |
| `iges` | Links cadmpeg's IGES reader; Dutchman does not convert IGES yet |
| `freecad` | FreeCAD documents |
| `formats` | All of the above except `freecad` |

OpenSCAD scripts are read in every build.

## A minimal program

This is [`examples/embed-read`](../examples/embed-read/src/main.rs), which CI builds. It reads a
file and prints the rows of its design history. `design_history::project` is internal to
Dutchman, so its names and rows may change between releases.

```rust
//! Reads one CAD file with dutchman-core and prints the rows of its design history.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use dutchman_core::{design_history, Error, Format, Report};

/// The readers follow deeply nested files, so give them more than a thread's usual stack.
const STACK: usize = 64 << 20;

fn main() -> ExitCode {
    let Some(input) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("Give a CAD file to read.");
        return ExitCode::from(2);
    };
    let reader = std::thread::Builder::new().stack_size(STACK);
    match reader.spawn(move || read(&input)).map(|run| run.join()) {
        Ok(Ok(Ok(summary))) => {
            println!("{summary}");
            ExitCode::SUCCESS
        }
        Ok(Ok(Err(error))) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
        Ok(Err(_)) | Err(_) => {
            eprintln!("The reader could not run.");
            ExitCode::FAILURE
        }
    }
}

fn read(input: &Path) -> Result<String, Error> {
    let format = Format::from_path(input).ok_or_else(|| Error::UnknownFormat {
        path: input.to_path_buf(),
    })?;
    // What could not be carried across is recorded in the report.
    let mut report = Report::default();
    let model = dutchman_core::read(format, input, &mut report)?;
    // Internal to Dutchman: these names and rows may change between releases.
    Ok(match design_history::project(&model.ir, &mut report) {
        Some((rows, _)) => format!("{rows:#}"),
        None => "No design history was read from this file.".to_owned(),
    })
}
```

In this repository, run it with:

```sh
cargo run --release -p dutchman-embed-read --features nx -- part.prt
```

In a `Cargo.toml` of your own it needs only the `dutchman-core` line above.

`Model::ir` holds cadmpeg's neutral model in millimeters and radians. The model and report types
come from `dutchman-core`; the geometry types come from `cadmpeg-ir`. To name those, add it with
the same URL and `rev` as in the `Cargo.toml` of the Dutchman release you use, or the types will
not match:

```toml
cadmpeg-ir = { git = "https://github.com/raykholo/cadmpeg", rev = "3d671587b292cd405d53ffe166075bef13ac326a" }
```

To write SolidCraft
designs instead, add `dutchman-solidcraft` from the same tag, also with
`default-features = false`; it links the STEP reader and writer, which the design needs.

`.prt` files are told apart by their contents, and only for the readers in the build.

## A format that is not in the build

`Format::can_convert()` is false, `Format::missing_feature()` names the feature to add, and
`read` returns `Error::NotSupportedYet`, which prints for example:

```text
CATIA part (.CATPart) files need a build of dutchman-core with the `catia` feature; Dutchman's release builds convert them: https://dutchmancad.xyz/download
```

A `.prt` file of a program whose reader is left out is not recognized as that program's.

## Release profile

Cargo takes the profile from your own workspace, not from Dutchman's. Keep
`panic = "unwind"` (the default): `dutchman-core` catches a panic inside a reader and returns
it as an error, and `panic = "abort"` turns that into a crash of your program.

## License

Dutchman is licensed under the [Apache License, Version 2.0](../LICENSE); see also
[NOTICE](../NOTICE). The readers come from [cadmpeg](https://github.com/cadmpeg/cadmpeg), and
every dependency keeps its own license.
