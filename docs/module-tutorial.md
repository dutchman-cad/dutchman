# Write a module, step by step

This guide goes from an empty folder to a module on the public list: first in Python, then in Rust. A **module**
is a separate program that Dutchman runs. This kind takes a design with its feature history and writes it as a
file of another program. You don't need a design file of your own: the
[examples](examples/module-history/README.md) hold every kind of step.

This page is the way through. The facts are on these pages, and every section says where:

- [Modules that write](modules.md#modules-that-write): what Dutchman asks of your program.
- [The history a module gets](module-history.md): every field of a step, a sketch, and a body.
- [What a module gets for an assembly](module-assembly.md): parts, placements, and joints.

> **Draft.** The format isn't fixed yet, and the commands are not in a released version of Dutchman. Build it from
> source, as below, and tell us what you need in [#1999](https://github.com/dutchman-cad/dutchman/issues/1999).

## 1. Get Dutchman and the examples

You need Git, Rust, and Python 3.

```sh
cd ~
git clone https://github.com/dutchman-cad/dutchman
cd dutchman
cargo build --release
export PATH="$HOME/dutchman/target/release:$PATH"
```

This guide takes `~/dutchman` as the place. The last line counts for this terminal only. On Windows, use the
same folders with `\`, and call `dutchman.exe` by its path.

## 2. Look at what you get

Dutchman hands your program a folder. Make one from a small public file:

```sh
cd ~
dutchman module export dutchman/crates/dutchman-core/tests/fixtures/design_history.FCStd --out handover
```

```text
Wrote handover: 5 steps, 0 of them not readable yet.
```

| File | What to do with it |
|---|---|
| `manifest.json` | Read it first. It names the other files, and it says when there is no exact shape. |
| `history.json` | The recipe: parameters, sketches, steps, and bodies. |
| `shape.step` | The result. Compare with it, or import it when you can't follow the recipe. |

Open `history.json` and read one step from top to bottom. `operation.kind` says what it does, and the other
fields of `operation` depend on it. The list of kinds is in [Steps](module-history.md#steps).

## 3. Write the smallest module in Python

A module answers two questions: `info` (who are you?) and `write` (make this file). See
[Modules that write](modules.md#modules-that-write).

1. Make a folder, and a file in it whose name starts with `dutchman-`. The rest of the name is the module's name:

   ```sh
   mkdir ~/mynotes
   cd ~/mynotes
   touch dutchman-mynotes
   chmod +x dutchman-mynotes
   ```

2. Put this in `dutchman-mynotes`. It writes the boxes of a design as text, and says of every other step that it
   didn't:

   ```python
   #!/usr/bin/env python3
   """dutchman-mynotes: writes the boxes of a design as plain text."""
   import json
   import os
   import sys


   def info():
       return {
           "schema": "dutchman.module-info/1",
           "name": "mynotes",
           "display_name": "My notes",
           "version": "0.1.0",
           "interface": 1,
           "writes": ["txt"],
       }


   def read(folder, name, schema):
       with open(os.path.join(folder, name), encoding="utf-8") as file:
           value = json.load(file)
       if value.get("schema") != schema:
           raise ValueError(f"{name} is not {schema}. Update this module or Dutchman.")
       return value


   def describe(step):
       """(text, None) for a step we can write, and (None, reason) for one we can't."""
       if step["suppressed"] or step["rolled_back"]:
           return None, "The design leaves this step out."
       operation = step["operation"]
       if operation["kind"] == "unread":
           return None, operation["reason"]
       if operation["kind"] == "box":
           x, y, z = (size["value"] for size in operation["size"])
           return f"{step['name']}: a box of {x} x {y} x {z} mm", None
       return None, f"This module can't write a step of the kind {operation['kind']} yet."


   def write(folder, out):
       manifest = read(folder, "manifest.json", "dutchman.handover/1")
       history = read(folder, os.path.basename(manifest["history"]), "dutchman.history/1")
       lines, steps = [f"Design: {manifest['name']}"], []
       for step in history["steps"]:
           text, reason = describe(step)
           if text is None:
               steps.append({"id": step["id"], "outcome": "dropped", "reason": reason[:500]})
           else:
               lines.append(text)
               steps.append({"id": step["id"], "outcome": "mapped"})
       with open(out, "w", encoding="utf-8") as file:
           file.write("\n".join(lines) + "\n")
       mapped = sum(step["outcome"] == "mapped" for step in steps)
       kept = "none" if mapped == 0 else "kept" if mapped == len(steps) else "partly"
       return {"schema": "dutchman.module-written/1", "ok": True, "history": kept, "steps": steps, "notes": []}


   def main(args):
       if args[:1] == ["info"]:
           return info()
       if args[:1] == ["write"] and len(args) >= 4 and args[2] == "--out":
           return write(args[1], args[3])
       raise ValueError("use `info --json` or `write FOLDER --out FILE --json`")


   if __name__ == "__main__":
       try:
           print(json.dumps(main(sys.argv[1:])))
       except (OSError, KeyError, ValueError) as error:
           print(json.dumps({"ok": False, "message": str(error)}))
           sys.exit(1)
   ```

3. Ask it who it is:

   ```sh
   ./dutchman-mynotes info --json
   ```

   It prints one line of JSON. `name` has to be the name in the file name, `interface` has to be 1, and `writes`
   lists the extensions you write. Every field is in [`info --json`](modules.md#info---json).

[`examples/module-python`](../examples/module-python/README.md) is a longer one to copy, with more care for odd
input.

## 4. Run it on an example

You can run it by hand, without Dutchman. Any folder of the examples will do:

```sh
./dutchman-mynotes write ~/dutchman/docs/examples/module-history/revolves-and-primitives --out notes.txt --json
cat notes.txt
```

```text
Design: revolves-and-primitives
Stop: a box of 4.0 x 6.0 x 5.0 mm
Box: a box of 10.0 x 20.0 x 30.0 mm
```

The program also prints its reply: the outcome of each of the 12 steps. Two are `mapped`, ten are `dropped` with a
reason, and `history` is `partly`. The three outcomes are explained in
[Modules that write](modules.md#modules-that-write):

- `mapped`: the step is a step in your file.
- `frozen`: its result is in your file, but only as imported geometry.
- `dropped`: it isn't in your file.

Report every step, and give a reason for each one that isn't `mapped`. The person sees your reason.

## 5. Let Dutchman check it

```sh
dutchman module check ./dutchman-mynotes
```

It starts with the module it checked, and then has one line for each point:

```text
[passed] The program is found
[passed] The program's file name is dutchman-NAME, with a name Dutchman accepts
[passed] `info --json` starts, ends with status 0, and writes no files
```

A point that says `[FAILED]` has a line under it with what to change, and `[not checked]` says what stopped the
check. The last line counts them. The command ends with status 0 only when nothing failed, so you can use it in a
script. The check has a small design of its own; `--file part.FCStd` takes yours. What each point means is in
[Check a module you wrote](modules.md#check-a-module-you-wrote).

It can't tell whether your file is a good file of its kind. That stays with you: see
[What is not checked](modules.md#what-is-not-checked).

## 6. Run it through Dutchman

```sh
dutchman module write ~/dutchman/crates/dutchman-core/tests/fixtures/design_history.FCStd --with ./dutchman-mynotes --out design.txt
```

```text
Wrote design.txt with the mynotes module.
5 steps: 0 mapped, 0 frozen, 5 dropped, 0 not reported.
History: none of it is in the file.
Steps that are not mapped:
  PadSketch: dropped. This module can't write a step of the kind sketch yet.
  Pad: dropped. This module can't write a step of the kind extrude yet.
  PocketSketch: dropped. This module can't write a step of the kind sketch yet.
  Pocket: dropped. This module can't write a step of the kind extrude yet.
  Fillet: dropped. This module can't write a step of the kind fillet yet.
```

That is the list of what to write next. A second run says that `design.txt` already exists: add `--force`.

`--with` takes a path when it has a `/` or `\` in it. To use the plain name, copy the program into your
[modules folder](modules.md#names-and-where-dutchman-looks), and write `--with mynotes`.

## 7. Teach it more steps

Take one kind at a time, in this order. Each row has an example with round numbers.

| Learn | Example | Read |
|---|---|---|
| Sketches | [sketch-curves](examples/module-history/sketch-curves/history.json) | [Sketches](module-history.md#sketches) |
| Extrudes that end at a distance | [extrude-ends](examples/module-history/extrude-ends/history.json), the first two steps | [Profiles](module-history.md#profiles) and [Extrude and revolve](module-history.md#extrude-and-revolve) |
| Joining and cutting | [extrude-ends](examples/module-history/extrude-ends/history.json), the rest | [What happens to which bodies](module-history.md#what-happens-to-which-bodies) |
| Fillets, chamfers, and picked edges | [fillet-chamfer-shell-draft](examples/module-history/fillet-chamfer-shell-draft/history.json) | [Picked edges and faces](module-history.md#picked-edges-and-faces) |
| Holes and patterns | [holes-and-threads](examples/module-history/holes-and-threads/history.json) and [patterns-and-mirrors](examples/module-history/patterns-and-mirrors/history.json) | [Hole](module-history.md#hole) and [Pattern and mirror](module-history.md#pattern-and-mirror) |

The other folders are in the [list of examples](examples/module-history/README.md#written-by-hand).

An extrude is the first real one. This is how to read it:

1. `profile.sketch` names an entry in `sketches`. Find the entry by its `id`, not by its place in the list.
2. Take `plane` from that sketch. A point `[x, y]` of the sketch lies at
   `origin` + x · `x_axis` + y · `y_axis` in the model.
3. Walk each boundary of the profile. A piece names its `curve` and the range from `from` to `to`, and
   `reversed: true` means that you walk it backward. The outer boundary runs counterclockwise, and holes run
   clockwise.
4. Go along `direction` by `first`, and the other way by `second` when there is one.
5. Look at `effect`: a `new_body`, or a `join`, `cut`, or `intersect` with the bodies it names.

**Keep the parameters.** A size has its `value` and, when we know it, the `parameter` behind it with a `factor`.
Write the link into your file if your program has parameters, and the plain value if it doesn't. See
[Sizes](module-history.md#sizes).

**Test each kind.** The README of the examples has the
[volume of the simple bodies](examples/module-history/README.md#volumes-to-compare-with), so you can see whether what
you built is right.

## 8. Treat `unread` as a normal answer

Real files have steps we can't describe yet. They stay in the list, with `kind` `unread` and a `reason` for people.
Three examples are made for this part: run your module on each before you go on.

| Example | What your module has to do |
|---|---|
| [unread-and-null](examples/module-history/unread-and-null/history.json) | Finish, and guess nothing where it says `null`, `not_stated`, or `unread`. |
| [unknown-kinds](examples/module-history/unknown-kinds/history.json) | Finish, and treat every kind that starts with `future_` like `unread`. |
| [assembly-joints-and-nulls](examples/module-history/assembly-joints-and-nulls/assembly.json) | Only if `info` says `"assemblies": true`: read the parts, and skip what is `unread`. |

- **Pass the reason on.** Report the step as `dropped` with our `reason`, or with one of your own.
- **Stop rebuilding there.** After an `unread` step you usually can't rebuild anything, because the later steps
  build on it ([Steps](module-history.md#steps)). A good way out: import `shape.step` as one body, and report the
  steps it stands for as `frozen`. When there is no `shape.step`, say in a note what is missing.
- **An unknown kind inside a step counts too.** When you know `extrude` but not the kind of its end, the whole step
  is `unread` for you. The same goes for the layout of a pattern: see
  [Layouts with arms, stages, points, or a table](module-history.md#layouts-with-arms-stages-points-or-a-table).
- **An unknown field is harmless.** Ignore it. The rule is in
  [Rules for the whole document](module-history.md#rules-for-the-whole-document).
- **`null` isn't `false`, and it isn't 0.** `"suppressed": null` means that the file doesn't say. Build the step, and
  let the comparison below tell you whether that was right.

Read [`state`](module-history.md#state) first: `read` has no `unread` step, `partial` has at least one, and `none` has
no steps at all, with a `reason`. Then read the [notes](module-history.md#notes): they say what we assumed.

## 9. Compare with `shape.step`

The history says how a design was made, and `shape.step` says what came out. If the two don't agree, trust the shape.

1. Look at `shape` in the manifest. When it is `null`, `shape_missing` says why, and there is nothing to compare with.
   That is so for all examples written by hand and for `module check` without `--file`.
2. Rebuild the design up to the end. Leave out steps that are `suppressed` or `rolled_back`: the final shape doesn't
   include them.
3. Match the bodies. `shape_items` of each entry in `bodies` names its items in the file, such as `#176`. When it says
   `not_stated`, we can't tell which item it is, so compare all the bodies together. Never match them by order. See
   [Bodies and `shape.step`](module-history.md#bodies-and-shapestep).
4. Compare the volume, the box around the body, and the number of faces, with a small tolerance. A volume alone can
   agree by chance, for example when a cut went to the wrong side.
5. If they agree, the steps are `mapped`. If they don't, don't report `mapped`: import the shape, and report the steps
   as `frozen` with the reason.

For a first comparison, use the folder from section 2: `handover/shape.step` is the exact shape of its five steps.

## 10. The same module in Rust

A module can be in any language. In Rust it becomes one program that needs nothing else on the person's computer.

1. Make the project. Its name is the program's name:

   ```sh
   cd ~
   cargo new dutchman-mynotes
   cd dutchman-mynotes
   cargo add serde_json
   ```

2. Put this in `src/main.rs`:

   ```rust
   use std::path::Path;
   use std::process::ExitCode;

   use serde_json::{json, Value};

   fn info() -> Value {
       json!({
           "schema": "dutchman.module-info/1",
           "name": "mynotes",
           "display_name": "My notes",
           "version": env!("CARGO_PKG_VERSION"),
           "interface": 1,
           "writes": ["txt"],
       })
   }

   fn read(folder: &Path, name: &str, schema: &str) -> Result<Value, String> {
       let path = folder.join(name);
       let text = std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
       let value: Value =
           serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
       if value["schema"].as_str() != Some(schema) {
           return Err(format!("{name} is not {schema}. Update this module or Dutchman."));
       }
       Ok(value)
   }

   /// The text for a step we can write, or the reason why we can't.
   fn describe(step: &Value) -> Result<String, String> {
       if step["suppressed"] == true || step["rolled_back"] == true {
           return Err("The design leaves this step out.".to_owned());
       }
       let operation = &step["operation"];
       match operation["kind"].as_str() {
           Some("box") => {
               let size = |at: usize| {
                   operation["size"][at]["value"].as_f64().ok_or("A size of the box is missing.")
               };
               let name = step["name"].as_str().unwrap_or("Box");
               Ok(format!("{name}: a box of {} x {} x {} mm", size(0)?, size(1)?, size(2)?))
           }
           Some("unread") => {
               let reason = operation["reason"].as_str();
               Err(reason.unwrap_or("Dutchman could not read this step.").to_owned())
           }
           Some(kind) => Err(format!("This module can't write a step of the kind {kind} yet.")),
           None => Err("The step doesn't say what it does.".to_owned()),
       }
   }

   fn write(folder: &Path, out: &str) -> Result<Value, String> {
       let manifest = read(folder, "manifest.json", "dutchman.handover/1")?;
       let history_file = manifest["history"]
           .as_str()
           .filter(|name| !name.contains(['/', '\\']))
           .ok_or("manifest.json names no history file.")?;
       let history = read(folder, history_file, "dutchman.history/1")?;
       let mut text = format!("Design: {}\n", manifest["name"].as_str().unwrap_or(""));
       let mut steps = Vec::new();
       let mut mapped = 0;
       for step in history["steps"].as_array().into_iter().flatten() {
           match describe(step) {
               Ok(line) => {
                   text.push_str(&line);
                   text.push('\n');
                   mapped += 1;
                   steps.push(json!({"id": step["id"], "outcome": "mapped"}));
               }
               Err(reason) => {
                   let reason: String = reason.chars().take(500).collect();
                   steps.push(json!({"id": step["id"], "outcome": "dropped", "reason": reason}));
               }
           }
       }
       std::fs::write(out, text).map_err(|error| format!("{out}: {error}"))?;
       let kept = if mapped == 0 {
           "none"
       } else if mapped == steps.len() {
           "kept"
       } else {
           "partly"
       };
       Ok(json!({
           "schema": "dutchman.module-written/1",
           "ok": true,
           "history": kept,
           "steps": steps,
           "notes": [],
       }))
   }

   fn main() -> ExitCode {
       let args: Vec<String> = std::env::args().skip(1).collect();
       let words: Vec<&str> = args.iter().map(String::as_str).collect();
       let reply = match words.as_slice() {
           ["info", ..] => Ok(info()),
           ["write", folder, "--out", out, ..] => write(Path::new(folder), out),
           _ => Err("use `info --json` or `write FOLDER --out FILE --json`".to_owned()),
       };
       match reply {
           Ok(reply) => {
               println!("{reply}");
               ExitCode::SUCCESS
           }
           Err(message) => {
               println!("{}", json!({"ok": false, "message": message}));
               ExitCode::FAILURE
           }
       }
   }
   ```

3. Build it, and check it as before:

   ```sh
   cargo build --release
   dutchman module check ./target/release/dutchman-mynotes
   ./target/release/dutchman-mynotes write ~/dutchman/docs/examples/module-history/unread-and-null --out notes.txt --json
   ```

The answers are the same as in Python, except that Rust writes `4` where Python writes `4.0`.

[`examples/module-summary`](../examples/module-summary/README.md) is a longer one to copy. Its `Cargo.toml` belongs to
Dutchman's workspace: outside it, put your own values in the place of the lines that end in `.workspace = true`, and
remove `[dev-dependencies]`, `[lints]`, and the two programs that are only for tests.

## 11. Put it on the list

The [list of community modules](modules.md#community-modules) is how other people find your module. It is still empty.
The steps are in [Get a module listed](../packaging/module-list/README.md#get-a-module-listed). In short:

1. Pass `dutchman module check` with nothing failed, and run your module on every example.
2. Publish the code in a public GitHub repository, with a license.
3. Make a release with one file for each kind of computer you support. It is the program, or a `.zip` or `.tar.gz`
   with only the program in it. A Python file runs as it is on macOS and Linux when Python is there, and Windows needs
   an `.exe`: see [One program for each system](../examples/module-python/README.md#one-program-for-each-system).
4. Work out the size and the SHA-256 of each file, and fill in a copy of the example entry.
5. Run `python3 build-index.py`, and open a pull request with your entry and the new `index.json`.

We look at the entry and the downloads, not at your code: see [What we check](../packaging/module-list/README.md#what-we-check).
When it is merged, `dutchman module list` shows it, and `dutchman module install mynotes` installs it.

## The mistakes people make first

| What goes wrong | What to do | More |
|---|---|---|
| Something else is printed on standard output, such as a progress line. | Print one JSON object there, and everything else on standard error. | [Modules that write](modules.md#modules-that-write) |
| A log or a temporary file lies beside the file from `--out`. | Write only that file. Keep the rest in your working folder, which is a temporary one. | [What Dutchman checks about the file](modules.md#what-dutchman-checks-about-the-file) |
| `name` in `info` isn't the name in the file name. | Change both when you rename the module. | [`info --json`](modules.md#info---json) |
| Only the steps that worked are reported. | Report every step once, with its `id` unchanged. | [Check a module you wrote](modules.md#check-a-module-you-wrote) |
| Angles come out 57 times too small. | Angles are in radians, and lengths in millimeters, whatever the design used. | [Rules for the whole document](module-history.md#rules-for-the-whole-document) |
| A hole is filled, or the solid is inside out. | `areas` have clockwise holes, and in `boundaries` all of them run counterclockwise. | [Profiles](module-history.md#profiles) |
| An ellipse ends in the wrong place. | `from` and `to` are the ellipse's own parameter, not an angle from its center. | [Where a piece of a curve begins and ends](module-history.md#where-a-piece-of-a-curve-begins-and-ends) |
| A symmetric extrude is twice as long. | `first` and `second` each have their half already. | [Extrude and revolve](module-history.md#extrude-and-revolve) |
| A pattern has one copy too many. | `count` includes the original. | [Pattern and mirror](module-history.md#pattern-and-mirror) |
| A fillet lands on the wrong edge. | Find an edge by its geometry, not by its `id` in your program. When `known` is `no`, don't pick one. | [Picked edges and faces](module-history.md#picked-edges-and-faces) |
| An extrude with a wall becomes a solid block. | `thin_extrude` is a kind of its own. If you don't know it, it is `unread` for you. | [Walls and changing radii](module-history.md#walls-and-changing-radii) |
| A module that worked fails on a newer file. | Ignore unknown fields, and treat an unknown kind like `unread`. Test with `unknown-kinds`. | [Rules for the whole document](module-history.md#rules-for-the-whole-document) |
