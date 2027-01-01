# Modules

The included electronics module reads Altium boards (`.PcbDoc`) and projects (`.PrjPcb`),
KiCad 4 to 10 boards (`.kicad_pcb`), Eagle boards (`.brd`, also from Fusion Electronics), IPC-2581
files (`.xml`, revisions B to C), and ODB++ jobs as a ZIP. It also reads tscircuit boards (see
[tscircuit boards](#tscircuit-boards)).

## Infrastructure status and scope

This is the current contract for issue #1005. Its original proposal predates the
implementation: Electronics is now bundled, rather than a download that everyone must
opt into. It remains a separate executable, released independently and called only when
needed; it is not linked into the mechanical decoders.

The implementation lives in these places:

| Responsibility | Implementation |
|---|---|
| Companion executable discovery and direct `dutchman electronics ...` dispatch | `dutchman-launcher` (`find_tool`, `module_candidates`, `exec`) |
| Electronics selection, cached info, detection, bounded subprocess reads and option negotiation | `dutchman-core/src/module.rs` |
| The bounded subprocess runner both kinds of module use | `dutchman-core/src/module_process.rs` |
| Removing a module's folder, also when the module took rights away | `dutchman-core/src/module_folder.rs` |
| Stopping a module with everything it started | `dutchman-core/src/module_tree.rs` (with a table of what ends what), `module_hold.rs`, and `dutchman-launcher/src/job.rs` |
| Finding, listing, asking, and running modules that write | `dutchman-core/src/module_host.rs` |
| STEP models, placements, overlays, and package limits | `dutchman-core/src/package.rs`, then the existing SolidCraft writer |
| Conversion and format listings | `dutchman` and `dutchman-core` format/tool-library paths |
| Per-user module updates | `dutchman-gui/src/module_update.rs` and `updates/sources/electronics.rs` |
| Bundled release pin | `packaging/electronics.lock` and `scripts/fetch-electronics.sh` |

Electronics is the one module Dutchman starts on its own for a file: it knows it by name. Any other
module that reads files is used only when the person names it, see
[Reading with a community module](#reading-with-a-community-module). Dutchman does not run `info`
on every `dutchman-*` program, since companion tools such as Print are not modules. Modules that **write** another program's files are the second kind,
described in [Modules that write](#modules-that-write). They are found by name in the per-user
modules folder, or by a path, and are run with the same bounded runner as Electronics, with a few
more limits. Listing a writing module among the formats `dutchman formats` shows is not supported
yet.

The small compatibility step here checks explicit `info` schema and name fields before
caching a reply. `schema` must be `dutchman.module-info/1` and `name` must be
`electronics`. A different value (including a non-string) gives an actionable error;
unknown additional fields are ignored. Older replies omitting either field remain
accepted. New module authors should always send both. Interface compatibility remains
a separate check at read time (`interface: 1`); schema and interface are not release versions.

The placed-parts contract below supersedes the proposed neutral Board writer: the module
supplies STEP geometry, and Dutchman uses its existing assembly writer. Editable board
history is not promised by this contract. Sync currently tracks the selected source and
any advertised source inputs; automatic re-conversion on a module version change still
needs a module identity/version in the link record and a defined upgrade policy.

## How Dutchman finds and runs a module

A module is a separate program named `dutchman-<name>` (the electronics module is
`dutchman-electronics`). Every Dutchman download since 0.4.0 bundles the electronics module beside the Dutchman executables.
Dutchman compares the bundled and per-user copies using the SemVer version from `info --json`
and uses the newer copy; equal versions use the bundled copy (build metadata does not break a tie).
A Dutchman release candidate may bundle a release candidate of the module (for example 0.2.0-rc.2);
a final Dutchman release bundles a final module. A candidate module sorts below its final version,
so the final module replaces it when it is published.
The version a download bundles is pinned in `packaging/electronics.lock`: electronics module 0.3.0 in
Dutchman 0.5.2 to 0.6.5, 0.5.0 in 0.6.6, and 0.6.1 after that.
A copy whose info fails or whose version is not SemVer is skipped with a report note, allowing the
other copy to run. PATH is used only when neither copy exists, even if both copies fail info.
Non-module companion programs keep the order: beside the program, per-user folder, then PATH.
Settings shows one line with the selected version and source (included or your modules folder),
alongside Check for update and the update controls.
The recommended modules folder survives updates: `~/Library/Application Support/Dutchman/modules`
on macOS, `%LOCALAPPDATA%\Dutchman\modules` on Windows, and
`$XDG_DATA_HOME/dutchman/modules` on Linux (default `~/.local/share/dutchman/modules`
when unset or empty). Missing folders are skipped silently. Source builds can get the module from
https://github.com/dutchman-cad/dutchman-electronics/releases.

Desktop Settings can update the electronics module from its release manifest. Updates go into the per-user modules folder. A newer copy with a supported interface wins over the included copy; the bundled program is never modified. Downloads are checked against the manifest SHA-256 before installation.

When checking a newly downloaded module, we briefly retry if the system reports "text file
busy" because a write handle is still open. These waits count toward the existing query
time limit. Other start errors keep their usual messages.

Dutchman talks to a module with three commands, each with `--json`:

1. `info --json` (`dutchman.module-info/1`) names the module, its version, its interface
   number and every extension it reads. Dutchman remembers the answer per module file (path, modification time, and size), so an
   upgraded module is asked again and a failed `info` is retried. It refuses a module whose
   `interface` is not 1, saying which versions to match.
2. `detect <file> --json` (`dutchman.module-detect/1`) answers `yes`, `maybe_by_name` or `no`
   for that file. Dutchman runs it for a file whose extension `info` lists, and treats `no` as
   "not a board" with a note. Detection needs the extension as well as the contents, so a board
   renamed to another extension is not read.
3. `read <file> --out <folder> [--bodies standard|file|none] [--copper all] [--accept-overlay <kind>]... --json` writes a placed-parts package (below) into a temporary
   folder and prints the manifest. Dutchman reads the package and deletes the folder.

   Dutchman adds `--copper all` only when the person asks for inner copper layers (`--copper all` on the
   command line, the `copper` option of the MCP tools, or **Inner copper layers** under Advanced in the app).
   A module that rejects the option is run again without it, and the report carries a `Degraded` note that only
   the outer layers were read.

   Dutchman also passes one `--accept-overlay <kind>` for each overlay kind it can load that a module sends only
   when told (`laminate` today). Without the flag a module sends no laminate and an opaque solder mask, so the
   board is still right. A module that rejects an option is read once more without it: an error naming
   `--accept-overlay` alone keeps `--copper all`; one naming `--copper`, or neither option, leaves both out. The
   report notes each option that was dropped. A new kind is added in one place, `ACCEPTED_OVERLAY_KINDS`.

The conversion then goes on like any other: Results card, report, `--json`.

- **Missing module.** A file with a known board extension (`.PcbDoc`, `.circuit.json`) is recognized and the
  message says to install the electronics module. It is never reported as an unknown file.
- **Module cannot run.** If the module is found but `info` fails, a board file gets "the electronics module is installed but could not be run: <reason>".
- **Failure.** A non-zero exit, or `{"ok": false, "message": ...}`, is an error that shows the
  module's own message, or its stderr; its stderr also goes into the report as a note. A
  module that finishes without writing `manifest.json` is an error too.
- **Limits.** `read` is stopped after 10 minutes (at least 330 seconds for a tscircuit file); the module may leave at most 4 GiB and
  100,000 files in its folder, and Dutchman keeps at most 16 MiB of its output on stdout and
  64 KiB on stderr. The package itself is limited as described below.

## Community modules

Other people make modules too. The **list of community modules** is one public file on GitHub,
`https://raw.githubusercontent.com/dutchman-cad/modules/main/index.json`, with one entry per
module. There is no website. Five commands read it:

```sh
dutchman module list [WORD...] [--reads EXT] [--writes EXT] [--json]
dutchman module info NAME [--json]
dutchman module install NAME [--yes] [--force]
dutchman module update [NAME...] [--yes] [--json]
dutchman module remove NAME [--force]
```

**A module is a full program made by someone else.** It runs with all of your rights: it can do
anything you can do on this computer, there is no sandbox, we do not maintain it, and we have not
done a security review of it. Install only modules whose author you trust.

`list` shows every module on the list with its version, author, standing (`official`,
`community`, or `unverified`), the extensions it reads and writes, whether you have it, and
whether a newer version is listed. Then it shows the modules you have that are not on the list,
and a warning, with the reason given, for each one you have that was withdrawn. When there is no
connection, it shows the copy of the list saved last time and says how old it is. Words after
`list` search it as the search box in the desktop app does, and `--reads EXT` and `--writes EXT`
show only the modules for a file type.

`info` shows everything the list says about one module, whether it runs on this computer, what of
it is installed, and what to do next, with the command. It also names the repository and the author
the installed program came from when the list names others now.

An entry can also say whether the module takes an assembly, and name a page with help. Both are
shown by `info` and before an install. When the entry does not say, `info` says so; it is not
taken for a no.

`list` and `info` start none of your modules. They know the version of a module from the record made
when you installed it. For a program you put there yourself, one that changed since, or one they
can't read, they show the name and say that the version is not known.

`install` shows who made the module, its repository, license, standing, and version, and the
warning above, then asks (the answer is no unless you type `y`). Without a terminal it needs
`--yes`; `--yes` still prints the warning. Then it:

1. downloads the file into a temporary folder inside your modules folder;
2. checks its size and SHA-256 against the list before it opens anything;
3. takes out only the one program (a `.zip` or `.tar.gz` must hold exactly that program, named
   `dutchman-NAME` (`dutchman-NAME.exe` for Windows), and nothing else; no folders, links, or other
   files, also not the hidden `._` files macOS adds or a `./` before the name);
4. runs the program once to ask `info`, and checks its name, version, and interface against the
   list; when it reads or writes other file types than the list says, or the two differ about
   assemblies, that is noted after the install;
5. moves it into your modules folder in one step. If anything fails, the old version stays.

**What the checksum proves:** the list and the download come from two places. The checksum is in the
list, where it was set when the entry was merged, and the file comes from the author's own releases.
A match means you got the file the entry was made for, and that nobody has swapped it since. It
doesn't say who really made the file, or that it is safe.

It refuses a module that was withdrawn, has no download for this computer, or uses a module
interface this Dutchman does not. Installing a name again updates it; the same or an older
version says so and changes nothing. A program of the same name that we did not install (or that
changed since we installed it) is not replaced without `--force`. What we installed is recorded
in `modules-installed.json` in your modules folder (`dutchman.modules-installed/1`: name,
version, SHA-256 of the program, repository, author, time, and the extensions it reads and
writes, as the list gave them; a record made before these were kept has none, and they are then
not known).

`update` does what `install` does for each installed module that has a newer version listed (or
only for the names you give), with the same checks, the same warning, and the same rule that a
program we did not install, or that changed since, is never replaced. It shows one table of what
would change, asks once, and then goes one by one: a module that fails keeps its old version and
does not stop the others, and the exit status says whether any failed. A module the list withdrew
is never updated; it is named with its reason and the command to remove it. When the list left out the entry of a module you
installed, `update` says that it could not check it, and why. It needs the current
list, so without a connection it changes nothing, and without a terminal it needs `--yes`.

**A change of repository or author needs its own yes.** A module that moves to another repository
or another author is not the project you chose to trust. When the list names a different
repository, or a different author than the one recorded at install time, `update` shows both and
asks about that module apart; `--yes` never answers it, and without a terminal the module is left
as it is. The desktop app shows the same warning in its question before **Update**.

`remove` removes only a program we recorded and whose SHA-256 still matches; otherwise it says
why and needs `--force`. It never removes the Electronics module (it has its own updater), never
follows a link, and never touches anything outside your modules folder.

The desktop app does the same from **Settings > Community modules** (see
[The desktop app](desktop.md#community-modules)): the same list, the same checks, and the same
warning in a question before **Install** or **Update**, which you answer before anything is
downloaded. It offers no `--force`; for a program of the same name that we did not install, the
row names the command to run.

The list is untrusted input. Dutchman refuses a list over 4 MiB or with more than 2,000 modules,
leaves out an entry that breaks the format or has a field twice (with a note) and keeps the rest,
leaves out both of two entries with one name, and refuses text with control characters or others
that can't be seen. When a name looks like another one on the list, such as `widget` and `w1dget`,
`info` and `install` say so. A withdrawn module is still named and warned about when its downloads
are gone. A download must be an
`https` release file of the entry's own repository. The format is
[dutchman.module-list-1.schema.json](schemas/dutchman.module-list-1.schema.json); how to get a
module listed, the script that writes an entry from your release files, and what we check before we
list it are in the list's own README (its starting content is `packaging/module-list/` in the Dutchman repository). The list and the saved copy
are fetched only when you run these commands; see [Privacy](privacy.md). Set
`DUTCHMAN_NO_DOWNLOADS=1` to turn the downloads off: `list` then shows the saved copy, and
`install` is refused.

## Reading with a community module

A community module that lists extensions in its `info` answer (see
[`info --json`](#info---json)) can read a file Dutchman does not. It reads it through the same
[placed-parts package](#the-placed-parts-package) the electronics module uses, so the result
converts like any other design.

```sh
dutchman convert plate.boxes --with boxes
dutchman convert plate.boxes --with ./target/debug/dutchman-boxes -o plate.sc --json
dutchman convert project --with boxes
```

`--with` takes a module's name, or a path, as [`module write --with`](#modules-that-write) does. It
does not go with `--part` or `--to dxf`, and `convert-all` does not take it. For the file you name,
Dutchman then:

1. looks the module up, asks it `info`, and checks the answer as strictly as for a module that
   writes (the schema, the name in the program's file name, interface 1, a SemVer version);
2. refuses the file, without running `read`, unless its name ends with an extension the module
   listed, and says which ones the module reads;
3. runs `dutchman-NAME read FILE --out FOLDER --json` in a scratch folder of its own, without
   environment variables whose names look like secrets. It stops the module after 10 minutes, when
   it leaves more than 4 GiB or 100,000 files, or when it prints more than 16 MiB. A failure
   (a non-zero exit, or `{"ok": false, "message": ...}`) shows the module's own message;
4. reads `manifest.json` and the models with the package reader, with every check and limit
   in [Limits and safety](#limits-and-safety).

In a folder, the module reads only the files whose type it lists and Dutchman does not read itself.
Dutchman reads the others as it does without `--with`, so a `.step` file in the folder is never the
module's, whatever it lists. A module that lists only types Dutchman reads itself is refused for a
folder; name the file to read one of those with it. The report of each file the module read has
`community_module`, and a STEP file beside such a file, with the same name, is converted too.
Naming a module does not change what the other designs are called: with `plate.boxes` and `plate.f3d`
in one folder, `plate.f3d` still becomes `plate.sc`, and the module's file becomes `plate-2.sc`. When
the module read no file, the text says so.

A design read this way gets no [link record](command-line.md#link-records), so `dutchman sync` leaves
it alone. Convert the file again to update it.

Dutchman does not run `detect` for these modules, and passes none of the electronics options
(`--copper`, `--bodies`, and so on): the module gets `read`, the file, `--out`, and `--json`.

The rules that keep this safe:

- **A module never starts because a file has its extension.** When a file's type is not one
  Dutchman knows and an installed module is known to read it, the error names the module and the
  exact command to run, and starts nothing. For a file name that a shell could act on, the command
  says `FILE` in its place. The module has to have been installed with
  `dutchman module install`, and unchanged since, for this hint, and its record has to say which
  types it reads (one made by an older Dutchman may not; updating or reinstalling the module adds
  them).
- **In the desktop app,** such a file gets a card that names the module, its version, and its
  author, with a button that converts it (see [Convert a file with an installed
  module](desktop.md#convert-a-file-with-an-installed-module)). The module starts only when the button is
  pressed, only while its program's SHA-256 is the recorded one, and the choice is not remembered.
- **A module never takes over a type Dutchman reads itself,** or the electronics module's types,
  unless you name it with `--with`. Without the option, a `.step` file is read by Dutchman, whatever
  an installed module lists.
- **`electronics` is not a name for `--with`.** The electronics module keeps its own discovery,
  messages, and options, and a name Dutchman already uses is refused.

The report says which module read the file: the text output adds a line, the JSON report has
`community_module` with the module's `name` and `version` (see
[the JSON reference](json.md)), and the report's notes carry an `Info` note to the same effect.
Modules are not part of Dutchman, and a module can read anything you can: name only modules you
trust. The desktop app's result card says the same.

[`examples/module-summary`](../examples/module-summary/README.md) holds a test module of this kind,
`dutchman-readbox`, which reads an invented list of boxes; its tests are the working example.

## tscircuit boards

The electronics module reads [tscircuit](https://tscircuit.com) boards from two kinds of file:

- A `.circuit.json`, or the `circuit.json` that `tsci build` saves as `dist/<entry>/circuit.json`.
  Dutchman matches the end of the file name, without regard to case, so `board.circuit.json`
  and `circuit.json` both count. It takes the suffixes from the module's own `info --json`
  (`circuit.json` and `tsx` today), not from a list of its own.
- A `.tsx` board file. Dutchman passes the file, never a folder; the module finds the project
  root and uses the saved build, or runs `tsci export` itself. This needs the tscircuit CLI
  (`tsci`) installed. Without it the module fails with a message that says to install the CLI or
  export a `.circuit.json`, and Dutchman shows that message as it is.

A plain `.json` file is not guessed from its name. When the module reads tscircuit, Dutchman asks
`dutchman-electronics detect <file> --json` and treats the file as a board only when the answer is
`yes`; `maybe_by_name` counts only for a `.circuit.json` or `.tsx` name. Every other `.json` file
is skipped as before. The question is bounded to five seconds, and a missing module, a timeout or
a failure all mean "not a board". Folder scans ask once per file.

Building a project can take up to 300 seconds (the module's own limit). Dutchman does not stop a
tscircuit read before 330 seconds, even when the module's default limit has been lowered. Downloads
of linked models follow `--no-downloads` (`DUTCHMAN_NO_DOWNLOADS`) like any board.

Re-import: the module's `manifest.json` carries `circuit_json_source` (`mode`, `path`) and
`source_inputs` (project-relative paths with SHA-256): the saved `circuit.json` in follow-build
mode, or the entry, its local imports and the package, tsconfig, and lock files in build mode.
Dutchman keeps that list in the design's [link record](command-line.md#link-records) as
`source.inputs`, so [keeping a design up to date](keep-up-to-date.md#boards-built-from-more-than-one-file)
notices an edit to any of those files, not only the one you chose. A module that reports no
`source_inputs` (any other board format) leaves the record as it was, and the one file you chose
is the only one checked.

## The placed-parts package

A module that reads a file Dutchman does not (a circuit board, for example) hands Dutchman its result as a
**placed-parts package**: a folder of model files and a manifest, `manifest.json`, in that folder. Dutchman reads each STEP file the way it reads any
STEP file, places the parts, and writes the design. Dutchman learns nothing about what the parts are.

The manifest is JSON with `"schema": "dutchman.parts/1"`. Fields Dutchman does not know are ignored.

| Field | Meaning |
|---|---|
| `name` | The design's display name. |
| `units` | `mm` (default), `cm`, `m`, or `in`: the unit of translations in `transform` and of every overlay coordinate. The STEP files carry their own units. |
| `models` | Each geometry file once: `{"id", "file", "name"?, "format"?}`. `format` defaults to `step`; `sldprt` and `sat` are also supported. `file` is a model file named relative to the package folder, with `/` separators. |
| `parts` | Placed instances: `{"name", "model", "transform", "notes"}`. `model` is a model `id`. `transform` is 3 rows of 4 numbers, the rotation in the first three columns and the translation in the last: `x' = R x + t`. It defaults to the identity. |
| `overlays` | Flat graphics on a part, see below. |
| `notes` | `{"severity": "Info" or "Degraded" or "Dropped", "message"}`: anything the module read but left out. They go into the conversion report as they are. |

A model used by a hundred parts is one STEP file and one definition in the design. A part's `name` is its stable
identity: converting the same package twice gives the same names, so a part that only moves stays the same part.
Names must be unique; a repeated name gets ` (2)` and a note.

### Groups (folders)

A part or an overlay may carry `"group"`, a text such as `"Components top"` or `"Layers"`. Dutchman makes one folder for
each distinct group (a sub-assembly of that name, placed at the origin) and puts the parts and overlays of that group in
it, each keeping its own transform, so the design's browser shows the folders and nothing moves. A part or overlay with
no `group`, a blank one, or one that is not text (that one gets a `Degraded` note) stays at the top level, in its
place. A folder sits where its first member was. A package makes at most 64 folders; members of the rest stay at the
top level, with a note. Overlays still follow the part they are drawn on, whatever folder either is in.

### Overlays

An overlay is a flat layer drawn on one part, such as copper or silkscreen on a board. The module does all the
geometry and hands over finished areas.

```json
{
  "name": "Copper top",
  "kind": "copper",
  "finish": "masked",
  "side": "top",
  "part": "Board",
  "z": 1.601,
  "color": "#1f7a3d",
  "areas": [ { "outer": [[0, 0], [5, 0], [5, 5], [0, 5]], "holes": [[[1, 1], [1, 4], [4, 4], [4, 1]]] } ]
}
```

- `kind` is `copper`, `silkscreen`, `mask`, or `laminate`. `finish` (`masked` or `bare`) tells the two kinds of copper apart and
  appears only on copper. `side` (`top`, `bottom`, or `inner`) says which way a thick overlay grows (down for `bottom`, up otherwise). An
  overlay with any other `side` is left out, with a `Degraded` note, and the rest converts. An `inner` overlay is
  inner copper (a board's `read --copper all`): it also carries `layer`, the board's name for that layer such as
  `In1.Cu`, and its body is named `<name> (<layer>)`, for example `Inner copper (In1.Cu)`. It is placed by its `z`
  and `thickness` like any other overlay.
- A `laminate` overlay is the opaque board material at one face (`side` `top` or `bottom`), drawn under the copper and
  the mask like any other overlay, with `z` and `thickness`; without `color` it is FR-4 tan. A `kind` Dutchman does not
  know leaves that overlay out with a `Dropped` note, and the rest converts.
- A `mask` overlay is the solder mask on one face: the board outline minus the mask openings (the pads) and minus the
  drills, as holes. The module draws it between the copper and the silkscreen, at `z` = thickness + 0.005 on top and
  -0.005 below.
- `part` is the `name` of the part the overlay is drawn on. The overlay takes that part's transform, so `areas` and
  `z` are in the part's own frame. An overlay naming no part in the package is dropped, with a note.
- `z` is the height of the overlay's face in the part's frame, in the package's unit.
- `thickness` is optional, in mm, with 0 < `thickness` <= 1. With it, the overlay is solid: each area extruded
  from `z` away from the part (up when `side` is `top`, or missing; down when `side` is `bottom`) by `thickness`,
  holes included. Without it, or at 0, the overlay is a zero-thickness sheet at `z`, as before. A value out of range
  refuses that overlay by name, and the rest converts.
- Areas in one overlay never overlap or touch. Each area becomes its own closed prism, a solid with a top face, a
  bottom face, and one planar side face for each edge of its outer loop and of every hole, all with outward normals.
  The prisms of one overlay are one part with one look, and each keeps its own volume. SolidCraft names the first
  `Body (<overlay>)` and the others `Body (2)`, `Body (3)` and so on.
- The module sets the stacking through `z`. Dutchman moves nothing.
- Dutchman caps the faces of all thick overlays in a package at 250,000 (each extruded area costs 2 plus the number of straight or circular edges,
  holes included). An overlay that would pass the cap is drawn as a sheet, with a `Degraded` note naming it.
- `metallic` and `roughness` are optional on every overlay and every part, each a number from 0 to 1. When given, they
  are written into the body's appearance beside the color (SolidCraft's PBR look: `metallic`, `roughness` clamped to
  at least 0.045, and a fixed dielectric IOR of 1.5; a missing one of the pair is 0 for `metallic` and 0.5 for
  `roughness`). A value out of range refuses that overlay or part by name. When both are missing nothing extra is
  written. They go with a color: on a part without `color`, and on an overlay with an `opacity` below 1, SolidCraft's
  look cannot hold them and they are left out with a `Degraded` note.
- `color` is optional, `#rrggbb` in sRGB. Without it: masked copper and mask are solder mask green, bare copper gold,
  silkscreen white. A value that is not `#rrggbb` refuses that overlay or part by name, and the rest converts.
- `opacity` is optional and appears on `mask` only: a number from 0 to 1 (1 = opaque). Dutchman passes it through to
  the design's surface style (written as transparency, 1 - `opacity`), it does not ignore it. A value outside 0 to 1
  refuses that overlay by name.
- A part may carry `color` too, `#rrggbb`, used for that part's bodies. The board part's color is its substrate (the
  edge you see). A part named `Plating`, when present, is the copper or finish inside plated holes: thin tubes, one
  model, placed like any other part.
- Each area is `outer` (counter-clockwise, at least 3 points) and `holes` (clockwise, each inside `outer`). An area
  with fewer than 3 points, a point that is not a finite number, the wrong winding, a hole inside another hole, or
  loops that cross, share part of an edge or touch themselves is left out of the overlay and reported as `Degraded` with the overlay's name; the other areas are kept.

Loops of one area may touch at a single point (a hole touching the outer loop, or two holes touching). Points closer
than 1e-6 mm are one point.

Overlay areas can optionally include `outer_arcs` and `holes_arcs` (Electronics 0.1.4).
Each arc is `{ "from": 0, "to": 2, "center": [1, 1], "radius": 1, "ccw": true }`:
zero-based indices refer to the original ring before duplicate-point cleanup and follow it
forward, wrapping; equal indices describe a full circle.
`holes_arcs` contains one list per hole. Runs replace at least two edges and cannot overlap.
Centers and radii use the ring's units and Y direction. Endpoints must lie on the circle
within 0.000001 mm; intermediate vertices must be within 0.02 mm of the directed swept arc.
An unusable list keeps that ring's original segments and adds a `Degraded` note. Accepted runs become circular STEP
edges and, for thick overlays, cylindrical side faces. Omitted keys preserve existing output.

Each overlay becomes one body named after it: a sheet with one planar face per area, or, with a `thickness`, a solid for each area, all in the one body (SolidCraft keeps the separate pieces together, so a board with hundreds of areas opens with one body per overlay). The `Plating` part's tubes are one body the same way. `dutchman contents` on a board lists the solids the module drew (one per area and tube), before they are joined; the converted design holds one body per overlay.
Color and opacity apply to every face of either.

### Limits and safety

The package is treated as untrusted. Dutchman refuses a whole package for a manifest over 16 MiB or not valid, another
schema, more than 1,000 models, 100,000 parts or 64 overlays, or any model `file` that is absolute, uses `..`, or
leaves the folder through a link. A STEP file that is missing, over 1 GiB, or that does not decode is a `Dropped`
note naming the model, and every part that uses it is left out; the rest converts.

Dutchman explicitly sends `--bodies standard|file|none` (default `file`) on each board read so results do not depend on the module version. File preserves the board models and fills only missing models with stand-ins per part. Standard selects Dutchman packages. Module 0.1.0/0.1.1 accept these values but default to file; 0.1.2 defaults to standard. Optional top-level `read_options` advertises options as objects with `values` arrays and optional `default` values. Dutchman consults known bodies, copper, and accept_overlay values and ignores unknown options. When absent, the original bodies, copper, and laminate values are accepted. A rejection of `--bodies` retries without that flag and records a note.

Circuit board mask and variants: `--board-mask conformal|flat` (MCP `board_mask`) selects a solder mask that follows copper (default), or a flat sheet. Advanced › Circuit boards offers Solder mask when the module advertises it. Older modules use their default if the option is rejected.

After conversion, available variants appear on the result card. Choose Convert a variant… to convert one, or pass `--board-variant NAME` (MCP `board_variant`). The module must advertise variant support or list the selected name in its manifest. Reports add optional `board_mask` and `board_variant` strings naming the modes used, and `board_variants`, an array of available names.

Electronics module 0.1.3 advertises its read options in `info --json`:

```json
{"bodies":{"values":["standard","file"],"default":"standard"},"copper":{"values":["outer","all"],"default":"outer"},"mask":{"values":["conformal","flat"],"default":"conformal"},"accept_overlay":{"values":["laminate"]}}
```

Dutchman forwards mask choices as `read INPUT --out DIR --json --mask conformal|flat`.
Named variants use `--variant NAME`. A manifest `variants` array can contain names
or objects with a `name` string. Info notes beginning `Available variants: ` supply
a comma-separated list, ending before `; the base design was converted`. Dutchman
offers these names when variant support is advertised or the manifest contains
`variants`. When only the manifest advertises support, a base read discovers the
available names before Dutchman requests a named variant.

Dutchman passes a selected models folder as `read --models DIR`. Model resolution belongs to the electronics module. Optional bounded package fields `model_sources`, `missing_models`, `kicad_install_found` and `kicad_version_used` describe the result; see the JSON report documentation.

Embedded model entries may include `format`: `step` (also the default), `sldprt`, or
`sat`. Dutchman passes `--accept-model sldprt`
only for values advertised in `info --json` under
`read_options.accept_model.values`. Modules without that option receive no extra
arguments. IGES and standalone Parasolid text have no usable Dutchman reader and
are not requested. SAT remains supported by the package reader but is not offered:
the electronics module does not send it yet. Models use the same guarded decode, byte limits, and placements
as STEP; an unknown format or unreadable model produces named losses for its parts
while the rest of the board remains readable.

For circuit boards, we also offer `none` (app: **None (placed parts only)**) for part bodies when the installed electronics module advertises `bodies.values` containing `none` in `info --json`. This places components without 3D bodies or missing-model notes. We keep `file` as the default. Older modules receive no `--bodies none` flag; the report explains an unsupported selection. Saved settings and worker commands retain the selected mode.

For board artwork, we pass each explicit mapping as a separate
`--layer SOURCE=ROLE` argument, in order. The module must advertise the
`layer` read option; older modules refuse mappings with an update message.
We use `layers <file> [--board NAME] --json` for the
`dutchman.module-layers/1` list. Format-specific refusals are shown to the user.

#### Environment variables a module does not get

A community module, whether it reads or writes, does not get the environment variables that look
like a secret. Upper and lower case count the same. We take out a variable when:

- **Its name contains** `TOKEN`, `SECRET`, `PASSWORD`, `PASSWD`, `PASSPHRASE`, `CREDENTIAL`,
  `API_KEY`, `APIKEY`, `ACCESS_KEY`, `ACCESSKEY`, `PRIVATE_KEY`, `PRIVATEKEY`, `CONNECTION_STRING`,
  `CONNECTIONSTRING`, or `WEBHOOK`.
- **One word of its name is** `KEY`, `KEYS`, `PAT`, `PASS`, `PWD`, `SSHPASS`, `AUTH`, `CRED`,
  `CREDS`, `JWT`, `BEARER`, `COOKIE`, `COOKIES`, or `DSN`. Anything but a letter or a digit
  separates words, and digits at the end of a word don't count, so `GH_PAT`, `OPENAI_KEY2`, and
  `SSH_AUTH_SOCK` are taken out, and `PATH`, `KEYBOARD`, and `GIT_AUTHOR_NAME` stay. `PWD` and `OLDPWD` by themselves stay too: they name a folder.
- **Its name is** `BW_SESSION`, or starts with `OP_SESSION`: the open session of a password manager.
- **Its value holds** a web address with a password in it, such as
  `postgres://user:password@host/`, a list of settings with `Password`, `Pwd`, `AccountKey`, or
  `SharedAccessKey` in it, such as `Server=host;Password=word`, or a private key. A proxy address with a password is one of
  these, so behind such a proxy a module may not reach the network.

Everything else is passed on. This keeps a key from reaching a module by accident. It is not a
wall: a secret under a name that doesn't say so gets through, and a module can read your files. The
electronics module gets the whole environment.

## Modules that write

A module can also write a design as a file of another program, such as a part file with its
feature history. It receives the folder that `dutchman module export` writes (see
[The history a module gets](module-history.md)), and writes one file. Dutchman checks that file
before it puts it where the person asked.

Try one on a design with `module write`:

```sh
dutchman module write part.FCStd --with summary
dutchman module write part.FCStd --with ./target/debug/dutchman-summary --out part.txt --json
```

For a folder of designs, or several files, give the results a folder with `--out-dir`:

```sh
dutchman module write designs --with summary --out-dir summaries
```

The module is still started once for each design, exactly as for one file, and gets one handover
folder each time. It needs nothing new for this. See [Several files and
folders](command-line.md#several-files-and-folders) for what is skipped, the counts, and what an
interrupt does.

To see whether a module you wrote keeps the contract, use [`module check`](#check-a-module-you-wrote).

`--with` takes a module's name, or a path (anything with a `/` or `\` in it) for an author
trying a build. [`examples/module-summary`](../examples/module-summary/README.md) is a small module
that writes a text summary, made to be copied. If you don't write Rust,
[`examples/module-python`](../examples/module-python/README.md) is the same idea in one Python file
that needs nothing but Python 3.
[`examples/module-python-parts`](../examples/module-python-parts/README.md) takes an assembly and
writes a parts list, also in Python. [Write a module, step by step](module-tutorial.md) goes from an
empty folder to a listed module.

Two more Python examples make something out of a design:
[`examples/module-python-drawing`](../examples/module-python-drawing/README.md) draws its sketches, and
[`examples/module-python-report`](../examples/module-python-report/README.md) describes it on one HTML
page, also when it is an assembly.

### Names and where Dutchman looks

A module's program is `dutchman-<name>` (`.exe` on Windows). The name has 1 to 40 characters:
lowercase letters, digits, and hyphens, starting with a letter and not ending in a hyphen. Names
Dutchman already uses cannot be module names: its own tools (`electronics`, `print`, `printers`,
`pilot`, `fixtures`, `mcp`, `web`, `serve`, `sync`, `gui`, and so on) and its commands (`convert`,
`formats`, `module`, `help`, and so on).

- **A name** is looked up in the per-user modules folder (see above), then beside the Dutchman
  program, then on `PATH`. The person named it, so any of these is fine.
- **A path** is used as it is.
- **Listing** starts no program. It looks only in the per-user modules folder, and only at regular
  files named `dutchman-<valid name>`, at most 200, sorted by name. It leaves out links, folders, and
  anything else. A program there may start a server when it is run, so Dutchman runs `info` only when
  you install or name a module.

### `info --json`

```json
{
  "schema": "dutchman.module-info/1",
  "name": "workpiece",
  "display_name": "Workpiece",
  "version": "0.3.0",
  "interface": 1,
  "extensions": [],
  "writes": ["wpc"],
  "author": "A. Person",
  "homepage": "https://example.com/workpiece"
}
```

Dutchman is strict about these, and says what to fix:

- `schema` must be `dutchman.module-info/1`, `name` must be the name in the program's file name,
  and `version` must be a [SemVer](https://semver.org) version.
- `interface` must be 1. A module with a higher number needs a newer Dutchman, and one with a lower
  number needs an update of its own.
- `extensions` (what it reads) and `writes` (what it writes) are optional lists. Each entry is 1 to
  16 characters of `a-z`, `0-9`, and `.`, shown in lowercase without a leading dot, and a list has
  at most 64. A module may not claim `sc` or `solidcraft`: Dutchman writes those itself.
- `assemblies` is optional: `true` says that the module takes an assembly, which it then gets as a
  folder per part (see [What a module gets for an assembly](module-assembly.md)). Without it, or
  with `false`, `module write` refuses an assembly before it starts the module, and says to use one
  of the part files.
- `step_shapes` is optional: `true` says that the module wants the shape after each step, where the
  file stores it (see [The shape after each step](module-history.md#the-shape-after-each-step)).
  Without it, or with `false`, the folder has only the final shape. `module check` checks the field,
  but hands over no step shapes, also with `--file`.
- `display_name`, `author`, and `homepage` are optional text for people. `homepage` must start with
  `https://` or `http://`.
- The reply is at most 1 MiB and must arrive within 15 seconds. Dutchman remembers a good answer per
  program file (path, modification time, and size), and asks again about a failure.

### `write <folder> --out <file> --json`

Dutchman runs `dutchman-<name> write <folder> --out <file> --json`, where `<folder>` holds
`manifest.json`, `history.json`, and `shape.step`, and `<file>` is a path in a temporary folder
that only this module run uses. The file has the name and extension the person asked for. Dutchman
refuses a name whose extension is not in `writes` before it starts the module.

The module writes that one file and prints one JSON object on its standard output. On success:

```json
{
  "schema": "dutchman.module-written/1",
  "ok": true,
  "history": "partly",
  "steps": [
    {"id": "s1", "outcome": "mapped"},
    {"id": "s2", "outcome": "frozen", "reason": "The result is kept as imported geometry."},
    {"id": "s3", "outcome": "dropped", "reason": "Lofts are not supported yet."}
  ],
  "notes": [{"severity": "Degraded", "message": "Fillet sizes were rounded to 0.01 mm."}]
}
```

or, when it could not write:

```json
{"ok": false, "message": "This design has no body to write."}
```

A non-zero exit status is an error too. Dutchman shows the module's `message` when it has one, and
otherwise what it wrote on standard error.

| Field | Meaning |
|---|---|
| `history` | `kept` (all of the history is in the file), `partly`, or `none` (the file holds the shape only). Required. |
| `steps[].id` | A step id from `history.json`. |
| `steps[].outcome` | `mapped` (the step is a step in the file), `frozen` (the step's result is in the file as imported geometry), or `dropped` (it is not in the file). |
| `steps[].reason` | Why, shown to the person. At most 500 characters. |
| `notes` | `{"severity": "Info" or "Degraded" or "Dropped", "message"}`, at most 1,000 of them, each at most 1,000 characters. |

Dutchman checks the reply against the history it handed over, and ignores fields it does not know:

- An id that is not in `history.json` is ignored, with a note.
- A step the module does not mention gets the outcome `not_reported`.
- An id that appears twice keeps its first answer, with a note.
- An entry with no id, or with an outcome other than the three above, is ignored, with a note.
- A note with a severity other than the three above is kept as `Degraded`.

### What Dutchman checks about the file

The module writes into a temporary folder. When it has finished, Dutchman requires exactly one
entry there: a regular file with the asked name, not a link or a folder, not empty, and no larger
than the limit. Only then does it move the file to the output through the same atomic write as
every other file it makes, and it replaces an existing file only when the person asked
(`--force`). When anything fails, the output is as it was and nothing is left behind.

The desktop app has the same steps behind a button (see [Write a design for another
program](desktop.md#write-a-design-for-another-program)). It offers a module only when the record
of what Dutchman installed says it writes something, starts nothing until the button is pressed,
asks before replacing a file, and has a **Cancel** that stops the module: the module is killed
the way it is at the time limit, with the programs it started, and nothing is kept.

### Limits

| Limit | Value |
|---|---|
| Time for `write` | 10 minutes; the module is stopped at the end. |
| Time for `info` | 15 seconds. |
| Files the module leaves while it runs | 4 GiB and 100,000 files and folders, nested at most 100 folders deep, measured about every 250 milliseconds, and also at the end. A module over the limit is stopped. |
| The reply on standard output | 16 MiB for `write`, 1 MiB for `info`. A longer reply is an error, not a cut one: the module is stopped. |

A link in the module's folder counts as itself, and what it points to is not measured. A folder
the module took its own read rights from gets them back, so its files count too.

Dutchman removes the module's folder after every end, also when folders in it are nested very deep or
have no rights left. On Linux and macOS this also happens when Dutchman itself closes, crashes, or is
killed. On Windows, the folder of a module that was still running then stays in the system's temporary
folder, under a name that starts with `dutchman-module-`. So does what the system refuses to remove.

A module is not finished while a program it started still holds its output open. Until that program
ends or closes the output, the time goes on and every limit counts.

When Dutchman stops a module (for one of these limits, a **Cancel**, or Ctrl+C in the terminal), it
also ends the programs the module started. The same happens when Dutchman closes, crashes, or is
killed. There is no warning first, so a module can't clean up. Between Dutchman and the module runs a
second, small copy of Dutchman that starts the module and sees to this:

- On Windows, the module and its programs are in one job object from their first moment. When Windows
  does not allow that, the module is not started, and the message says so.
- On Linux, every program below the module is ended, also one in another process group or session.
- On macOS too, except a program that left the module's process group and whose parent has ended.

A program that something else starts for the module, such as a system service, is not ended. A
program that is still running after the module ended normally, and that no longer holds the module's
output open, is left alone. The electronics module stays in Dutchman's own process group, and only
its own process is stopped.

### What the module gets

Its standard input is empty. Its working folder is its own temporary folder, which Dutchman removes
afterwards. Environment variables that look like a secret are not passed on, so a key in your
environment does not reach a module by accident: see
[what is taken out](#environment-variables-a-module-does-not-get). The rest (`PATH`, `HOME`, `TEMP`,
`SystemRoot`, and so on) is.

### From an assistant

An assistant that uses Dutchman through its [MCP server](mcp.md#modules-list-them-read-a-history-write-with-one)
can list the installed modules (`list_modules`), read a design's feature history as
[`dutchman.history/1`](module-history.md) whole, by a range of steps, or as a summary with the
count of steps per kind and the reason of each `unread` step (`design_history`), and write a
design with an installed module (`module_write`). For an assembly it can read the parts, how many there
are of each, and the joints as [`dutchman.assembly/1`](module-assembly.md) (`assembly_structure`), and the
feature history of one of its parts (`assembly_part_history`). Reading starts no program. What was read of the last assembly stays in a private temporary folder for a
short time ([more](mcp.md#read-an-assembly)). The write tool takes a module's name, never a
path, and starts only a module that Dutchman installed and that has not changed since (its
recorded SHA-256 matches; `list_modules` shows this as `usable`). A program put in the folder by
hand, or one that changed, is refused, and a person can use it with `dutchman module write`. It refuses a file that is already there
unless `overwrite` is true, and its result names the module and says what became of each step.
Installing and removing a module are left to a person, with `dutchman module install` and
`dutchman module remove` or in Settings. A module's own text, and text from a design file, reaches
the assistant with control characters taken out and marked as data.

### Check a module you wrote

```sh
dutchman module check ./target/debug/dutchman-workpiece
dutchman module check workpiece --file part.FCStd --json
dutchman module check workpiece --file assembly.iam
```

`module check` runs the program you name, and no other, and says for each point of this page
whether it keeps the contract. A point is **passed**, **failed** with a sentence about what to
change, or **not checked** with the reason. The command exits 0 only when no point failed. A point
that is not checked is not a pass: it says what stopped the check from looking.

The check uses the same code as `module write`: the same limits, the same reading of `info`, the
same reading of the reply, and the same look at the file. A module that passes the check is not
refused by `module write` for any of these reasons.

Without `--file`, the module gets a small design built into Dutchman: a block with a pad, a pocket,
and a fillet, from a public FreeCAD file ([the first example](examples/module-history/README.md)),
so you need no design file. It has no exact shape (`shape` in the manifest is `null`). With
`--file`, the module gets what `module export` writes for that file, shape included.

When `info` says `"assemblies": true`, the module also gets a small made-up assembly
([the example of two parts](examples/module-history/assembly-two-parts/assembly.json)) with that
block as its readable part. It has two steps of its own, a hidden instance, a hinge, and a part, an
instance, and a joint that are `unread`. A module must write what it can of it. With `--file` and an
assembly, the module gets that assembly instead, and the built-in block for the points about a part.
When the module wrote that assembly well, it gets two more, always built in: one that holds the
made-up assembly as a sub-assembly, placed twice, and one with a field it doesn't know in every object.
For a module that takes only parts, the `assembly` points are **not checked**, and that is not a
failure. If you give such a module an assembly with `--file`, the check says that the module doesn't
take assemblies, never asks it to write, and doesn't exit 0.

| Group | What is checked |
|---|---|
| `program` | The program is found, and its file name is `dutchman-NAME` with a name Dutchman accepts. A program with another name is never started. |
| `info` | `info --json` starts, ends with status 0, and writes no files; answers within 15 seconds, with at most 1 MiB, with a JSON object; and each field is as [described above](#info---json). The check goes on to `write` only when the schema, name, and interface are right and `writes` names an extension. |
| `write` | `write` ends with status 0 and `ok: true` for a small design, within 10 minutes, with at most 16 MiB of reply, and without leaving more than 4 GiB or 100,000 files. The reply is one `dutchman.module-written/1` object with `ok` and `history`. A module that is stopped for time, size, or files is not started again. |
| `file` | The file is where `--out` said (the check asks for `check-output.EXT`, with the first extension of `writes`), nothing else is beside it, it is a plain file, and it is not empty or too large. |
| `handover` | Nothing is written into the folder the module reads. |
| `steps` | Every step id is one of `history.json`, every step of `history.json` is reported, none twice, every entry has an id and one of the three outcomes, and reasons and notes are within their limits with a severity from the list. Dutchman works around each of these, so a module that breaks them is not refused, but its report is not what it meant. |
| `refusal` | Given a folder with no history, `write` fails (a status other than 0, or `ok: false`) and says why, in `message` or on standard error. |
| `future` | A copy of the design with one more field in every object is written as before, and a copy with one more step of a kind that does not exist is written with that step reported as `dropped` or `frozen`, not `mapped`: [new fields and kinds can appear within version 1](module-history.md#rules-for-the-whole-document), and a kind you do not know is like `unread`. |
| `assembly` | Only when `info` says that the module takes assemblies. `write` ends with status 0 and `ok: true` for an assembly, within the same limits; the reply is one `dutchman.module-written/1` object; the file is as in the `file` group; every step of the assembly's own `history.json` is reported once, and no step of a part folder; every step entry, reason, and note is as in the `steps` group; and nothing is written into the folder or its part folders. An assembly that holds a sub-assembly is written too, and so is one with one more field in every object, also in `assembly.json` and the part folders. When the assembly's own history has no steps, the point about steps is not checked. |

Everything the module says is shown as plain text, cut to a length that fits, with control
characters taken out. The check starts the program up to five times (once for `info`, and up to four
times for `write`), and up to three times more for `write` when the module takes assemblies, so up to
eight times.
Each time is in a folder of its own, with the same environment as `module write`. After a `write` that
was stopped or could not be started, the program is not started again.
It starts nothing else, and it never looks for modules on its own. Like `module write`, it runs a
program with your rights: check only a program you trust. See [the report](json.md#check-a-module-dutchmanmodule-check1)
for the JSON form.

### What is not checked

A module is a full program with your rights, not a sandbox. It can read your files, use the
network, and start other programs, whatever the limits above. They stop a module that misbehaves,
not one that is hostile. Install modules you trust. Dutchman does not check that the file a module
writes is a good file of its kind, or that its `mapped` steps are what it says. For `frozen`
and `dropped` steps it shows the module's reason as the module gave it.
