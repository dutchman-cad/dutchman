# Solid Edge: what converts today, and what stands in the way

Dutchman doesn't convert Solid Edge parts, sheet-metal parts or assemblies yet. cadmpeg, which
reads every native file for Dutchman, doesn't have a Solid Edge codec yet, and Dutchman doesn't
read native bytes itself. The codec is being built in
[cadmpeg/cadmpeg#1862](https://github.com/cadmpeg/cadmpeg/issues/1862). Each Dutchman step waits
on its part of that work and is tracked under
[#840](https://github.com/dutchman-cad/dutchman/issues/840).

This page says what Dutchman does with each Solid Edge file today and which issue changes
that. It is updated as each step lands.

## What happens to each file today

| File | What Dutchman does |
|---|---|
| Part (`.par`) | Not recognized yet. Converting it on its own stops with "Dutchman does not convert this kind of file", followed by the list of formats it does convert; the JSON report's `input.format` is `null`. In a folder, it's counted as skipped. |
| Sheet-metal part (`.psm`) | The same as a part: not recognized yet. |
| Assembly (`.asm`) | The same as a part: not recognized yet. |
| Drawing (`.dft`) | Recognized and identified, but its sheets aren't read yet, so no drawing is written. The report lists what was found and asks for the file so the reader can be built. See [Drawings](formats.md#drawings). |

`dutchman formats` lists only the Solid Edge drawing today. When a format below starts to
convert, it gains its own row there and in the [formats table](formats.md).

If you have a STEP export of a Solid Edge part, convert that instead: Dutchman converts STEP
files today.

## What has to land first

Each of these waits on cadmpeg's Solid Edge codec. Nothing on this page converts until the
first two land.

| Step | What it brings | Issue |
|---|---|---|
| Detect `.par`, `.psm` and `.asm` | The files are recognized and handed to cadmpeg's codec, with a plain report when the codec can't read one. | [#841](https://github.com/dutchman-cad/dutchman/issues/841) |
| Part bodies | Parts convert as geometry, with a report that the history isn't read yet. | [#842](https://github.com/dutchman-cad/dutchman/issues/842) |
| Units and template settings | The part's units carried into SolidCraft. | [#843](https://github.com/dutchman-cad/dutchman/issues/843) |
| Synchronous-mode parts | A plain report for parts with no ordered history to replay. | [#844](https://github.com/dutchman-cad/dutchman/issues/844) |
| Sketches and profiles | Editable sketches. | [#845](https://github.com/dutchman-cad/dutchman/issues/845) |
| Extrudes and revolves | Protrusions and cutouts as editable features. | [#846](https://github.com/dutchman-cad/dutchman/issues/846) |
| Holes | Hole features. | [#847](https://github.com/dutchman-cad/dutchman/issues/847) |
| Rounds and chamfers | Rounds and chamfers, including setbacks. | [#848](https://github.com/dutchman-cad/dutchman/issues/848) |
| Patterns and mirrors | Pattern and mirror features. | [#849](https://github.com/dutchman-cad/dutchman/issues/849) |
| Sheet metal (`.psm`) | Sheet-metal parts to SolidCraft sheet metal. | [#850](https://github.com/dutchman-cad/dutchman/issues/850) |
| Assemblies (`.asm`) | Assemblies to SolidCraft assemblies. | [#851](https://github.com/dutchman-cad/dutchman/issues/851) |
| Desktop app and plugin | The formats listed in the desktop app and the SolidCraft plugin. | [#852](https://github.com/dutchman-cad/dutchman/issues/852) |
| Fixture Builder | Recipes for synthetic Solid Edge test files. | [#854](https://github.com/dutchman-cad/dutchman/issues/854) |

## Testing

There are no Solid Edge test files yet. Tests use synthetic files only; Solid Edge ones will come
from cadmpeg's encoders once the codec exists
([#854](https://github.com/dutchman-cad/dutchman/issues/854)). The `.dft` drawing tests build
their files in code.

## Resolved hole history

When cadmpeg supplies holes in shared model history, Dutchman uses the same hole
mapper as for other formats. Synthetic CADIR tests cover simple, drilled,
counterbore and countersink holes, including metric cosmetic thread labels. The
resolved bore and entry dimensions are kept; blind drill-point depths are measured
to the cylindrical shoulder in SolidCraft. Existing SolidCraft version gates still
apply, including those for entry-recess drill points and thread details.

An unresolved entry form, counterbore dimensions or countersink dimensions leaves
the source geometry in place with a specific reason. A missing extent is refused
rather than guessed to mean through all, and the bore diameter must be positive.
Native hole tables are not interpreted by Dutchman. Design-only hole operations
still require projection into shared model history; these tests do not establish
native Solid Edge hole decoding or comparison against a STEP export.
