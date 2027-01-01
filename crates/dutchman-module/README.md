# dutchman-module

For people who write [Dutchman](https://github.com/dutchman-cad/dutchman) modules in Rust: types
for everything Dutchman hands over, a reader for the folder, the geometry a writer needs, and the
command line. You write what is special about your format.

The crate isn't published yet. Use it from a checkout of Dutchman.

## Start in ten lines

```rust,no_run
use dutchman_module::{Error, Handover, Info, Module, Report};
struct Mine;
impl Module for Mine {
    fn info(&self) -> Info { Info::new("mine", "0.1.0").writes(&["txt"]) }
    fn write(&self, design: &Handover, out: &std::path::Path, _: &mut Report) -> Result<(), Error> {
        Ok(std::fs::write(out, &design.manifest().name)?) // Each step is reported as dropped.
    }
}
fn main() -> std::process::ExitCode { dutchman_module::main(&Mine) }
```

Name the program `dutchman-mine`, and try it:

```sh
dutchman module write part.FCStd --with ./target/debug/dutchman-mine --out part.txt
dutchman module check ./target/debug/dutchman-mine
```

[`examples/dutchman-readable.rs`](examples/dutchman-readable.rs) is a complete module. It writes a
design as text: parameters, steps with their sizes and boundaries, bodies, and the instances and
joints of an assembly. A note says what the text leaves out.

## What is in it

| Module | What it does |
|---|---|
| `history` | Types for `dutchman.history/1`: steps, sketches, parameters, and bodies. |
| `assembly` | Types for `dutchman.assembly/1`: parts, instances, and joints. |
| `manifest` | The type for `manifest.json`. |
| `folder` | `Handover` reads a folder, with size limits, and never outside it. |
| `geometry` | Points on every kind of curve, boundaries as ordered pieces, sketch to model coordinates, the places of a pattern's copies, and total placements. Each has its formula. |
| `contract` | `Module`, `Info`, `Report`, and `main`. |
| `package` | The parts and models that a module which reads files hands back. |

[The history a module gets](../../docs/module-history.md) and
[What a module gets for an assembly](../../docs/module-assembly.md) say what each field means.
[Modules](../../docs/modules.md) has the whole contract.

## What you can rely on

- **Nothing is guessed.** What the file doesn't state is `None`, `NotStated`, or `Unread`, and a
  helper that would need it gives `None`.
- **Newer documents keep working.** A field we don't know is ignored. A kind we don't know becomes
  `Unknown`, with its raw JSON. Your `match` has an arm for it, so the compiler reminds you.
- **`null` and a missing field stay apart** where they mean different things. Those fields have the
  type `Field`.
- **Every step is reported once.** A step you don't mention is reported as dropped, never as
  mapped. So is one that Dutchman could not read, and one with a kind in it that this crate doesn't
  know, such as a new end of an extrude, also when you call it mapped.
- **Standard output belongs to the reply.** A module must not print there itself, also not from a
  thread or through a library: Dutchman reads all of it as one JSON object. Use `Report::note` for
  the person, and `eprintln!` for a log.
- **Messages are for people.** Return an `Error` with a sentence, and Dutchman shows it.

## Test your writer

`dutchman_module::run` is `main` with arguments and an output of your own, so a test can run your
whole module on a folder. The folders in
[docs/examples/module-history](../../docs/examples/module-history) are small designs to begin with,
and `dutchman module export` makes one from a file of yours.

This crate needs only `serde` and `serde_json`. It is licensed under Apache-2.0, like the rest of
Dutchman.

A module must not print anything else to standard output. Write diagnostics to standard error.

New operation records preserve fields that have no dedicated Rust type as JSON.
Missing and null values stay distinct in these fields. These records are not yet
recipes the crate can interpret, so reports cannot claim them as mapped.
