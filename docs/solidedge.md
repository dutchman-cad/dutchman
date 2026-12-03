# Solid Edge: what converts today, and what stands in the way

Dutchman recognizes Solid Edge parts (`.par`), sheet-metal parts (`.psm`), and assemblies
(`.asm`) and reads their geometry through cadmpeg. The desktop app's Open and Add dialogs
and the SolidCraft plugin's File > Open offer all three extensions.

Parts and sheet-metal parts convert as geometry; feature history is not read yet. Assemblies
convert the bodies stored in the file; component placements are not read yet. See the
[formats table](formats.md#solid-edge) for the current reader behavior.

Drawings (`.dft`) are recognized, but their sheets are not read yet and the plugin does not
register them. See [Drawings](formats.md#drawings).

The remaining work is tracked under [#840](https://github.com/dutchman-cad/dutchman/issues/840).

## What has to land first

The steps below track detection, geometry, and the remaining history and assembly work.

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

## Design-layer rounds and chamfers

When CADIR supplies design-layer blend groups, Dutchman projects constant-radius rounds
and chamfer dimensions into the shared history mapper. Named edges selected at the feature's
input are bound only to that feature's unique historical input topology. The existing
SolidCraft replay must still prove the selected edges before a blend is kept editable;
final-body edges are never substituted for missing input geometry.

Vertex setbacks are not supported yet and receive a named refusal, keeping the stored
geometry. Variable rounds require a proven chain direction and are refused without it.
Missing input topology, parameter-bound dimensions and native selections retain explicit
refusal reasons. This projection does not add a native Solid Edge decoder.
