# Test fixtures

Every file here is a synthetic test input from cadmpeg (<https://github.com/cadmpeg/cadmpeg>,
Apache-2.0; its donated FreeCAD corpus is CC0-1.0), or a CC0 CAD Fixture Recipes model.
None is a real design.

The CLI test `oversized_input_reports_size_cap_and_next_step` creates a sparse,
zero-filled file one byte over `MAX_INPUT_BYTES` at runtime using `File::set_len`.
It contains no CAD design or third-party data.

The CLI test `convert_synthetic_igs_directs_to_solidcraft_without_writing_files`
authors an empty IGES envelope in code with start and terminate records and no
geometry. It uses no external design or fixture file.

| File | What it is | Where it came from |
|---|---|---|
| `generated_unit_cube.f3d` | A generated Fusion archive holding one solid 10 mm cube (one body, six faces). | Copied unchanged from cadmpeg `main` at `f816fb00fb54` (cadmpeg PR #257), `crates/cadmpeg-codec-f3d/tests/golden/fixtures/`. |
| `container_metadata_only.f3d` | A Fusion archive with container metadata and no geometry. | Copied unchanged from cadmpeg `main` at `5f01055eb1fd`, same folder. |
| `design_sketch_constraints.f3d` | A Fusion design whose history is one sketch on XY: an arc, points, dimensions and two parameters. | Copied unchanged from cadmpeg `main` at `5d345a29ccd6`, same folder. |
| `design_copy_paste.f3d` | A Fusion design placing one component twice (a copy and paste), whose component does not list its bodies. | Copied unchanged from cadmpeg `main` at `5d345a29ccd6`, same folder as the other Fusion files. |
| `extrude_two_sided_signs.f3d` | A Fusion design (CC0-1.0, by tommrazek) of seven two-sided extrudes, each with a stored state. | Copied unchanged from cadmpeg's corpus, `corpus/f3d/` at `main` `8763b86798` (SHA-256 `0678d40f…d49f25`). |
| `joint_revolute_limits.f3d` | A Fusion design (CC0-1.0, by tommrazek) of two components with one extruded body each, joined by a revolute joint. | As above (SHA-256 `b8b10e17…7eb7a`). |
| `synthetic_cube.ipt` | An Inventor part envelope holding one solid 10 mm cube (one body, six faces) as its ASM kernel stream. | Generated (see below). |
| `synthetic_cube.eprt` | A synthetic eDrawings part holding one solid 10 mm cube (one body, six faces) as a display mesh. | Copied unchanged from cadmpeg, `crates/cadmpeg-codec-edrawings/tests/golden/fixtures/`, written by that crate's synthetic test writer (`UPDATE_GOLDEN_FIXTURES=1`). |
| `synthetic_assembly.easm` | A synthetic eDrawings assembly holding two bodies, three leaf instances, a group nested in a group, a turned shell instance and a display state hiding one instance, all in the one file. | Same folder and writer as `synthetic_cube.eprt`. |
| `synthetic_sw_assembly.easm` | A synthetic eDrawings assembly in the dialect SolidWorks writes directly (stream version 18.00): three bodies, a part two groups deep, a two-body part, a second part re-using that body set, a shell instance taken from another body, a hidden group and a hidden part (default display state), a part hidden by default and a part with a colour override. | Same folder and writer as `synthetic_cube.eprt`, from cadmpeg's eDrawings test builder. |
| `solidworks_cube.sldprt` | A SolidWorks part holding one solid 10 mm cube (one body, six faces) as a Parasolid partition in an authored native envelope, with no feature history. | Generated at cadmpeg `f4f0e51c299a556c3359be91e9e325100c25b0eb` (see below). |
| `body_history.sldprt` | A SolidWorks part with a one-triangle body and an encoder-generated Keywords history summary, deliberately ignored by cadmpeg#2608 because SolidWorks does not store native history there. | Copied unchanged from cadmpeg `892efade6b496a0af7ac409568d4b165644b88d4`, `crates/cadmpeg-codec-sldprt/tests/golden/fixtures/authored_complete_history.sldprt` (introduced in PR #286, commit `3134762abc`). |
| `container_metadata.sldprt` | An authored SolidWorks native envelope with a synthetic metadata token and no geometry. | Generated with cadmpeg's test helpers at the same commit (see below). |
| `core_design_product.FCStd` | A FreeCAD document: exact geometry (five bodies, 22 faces), persistent names, sketch constraints, design properties, a product link and a spreadsheet. | Copied unchanged from cadmpeg's corpus, `corpus/freecad_fcstd/fixtures/` at `main` `377eb82352dd`: authored in FreeCAD 1.1.1 by the cadmpeg project and dedicated CC0-1.0 (`corpus/manifest.toml`, SHA-256 `69c6aa00…989ba`). |
| `design_history.FCStd` | A FreeCAD PartDesign Body with constrained sketches, an additive Pad, a subtractive Pocket and an edge Fillet. | As above (SHA-256 `c71da85e…ea0d7`). |
| `product_assembly.FCStd` | A FreeCAD Assembly with groups, nested, array and external occurrences, grounding, and a limited revolute joint. | As above (SHA-256 `b8e0e92c…d8340`). |
| `freecad_preexisting_error.FCStd` | A FreeCAD 1.1.4 PartDesign Body with a sketch, a Pad and a Fillet whose 500 mm radius fails to recompute: FreeCAD saved that Fillet (labelled "Edge rounding") as `Invalid="1"` with an `Error` message. | Authored for this project in FreeCAD 1.1.4 with a short script (a rectangle sketch, a 5 mm Pad, a 500 mm Fillet on two edges) and dedicated CC0-1.0 (SHA-256 `639895849738afbaf930972323b3c73151b6a9f265c1ecb4e29f9616d134a1b4`). |
| `inventor_parameter_expressions.ipt` | An Inventor 2016 part: a 40 x 25 x 30 mm block with two through holes (6 and 12 mm; 25758.85 mm³, one body, eight faces), whose user parameters (`Width` = 40 mm, `Height` = Width / 2, `Hole` = 6 mm) and model parameters `d0` to `d6` carry expressions that read each other. | Purpose-made in Inventor Professional 2016 for CC0 CAD fixtures, with the author fields neutral and the file cleaned of builder names, and dedicated CC0-1.0 (SHA-256 `15c8e413…c53fe`). |

`alibre-cc0/` contains an unchanged CC0-1.0 Alibre Design part from cadmpeg's corpus
(`corpus/alibre/` at `main` `4246c96b3535`, listed in its `corpus/manifest.toml`), authored in
Alibre Design Expert 28.1.1 by the cadmpeg project with the repository GUID and local times
scrubbed in place:

| File | What it is | SHA-256 |
|---|---|---|
| `P01a.AD_PRT` | P01a: a 20 x 30 mm rectangle sketch extruded 10 mm. | `c29e5781a594201b8ed4eec4768f6a99489d66891d4c02eb6428476c020f6f73` |

`freecad-1.1.4-A01/` contains unchanged CC0-1.0 CAD Fixture Recipes booklet 1.30 files,
authored in FreeCAD 1.1.4 (`generated/freecad-1.1.4/manifest.json`):

| File | Recipe and purpose | SHA-256 |
|---|---|---|
| `A01a.FCStd` | A01a: Assembly workbench links to two sibling part documents, with P01a grounded and P02a translated 70 mm along X. | `2538b7c90010aafaecb78df2f948b9994871f76d6f6d21e457ae5527e473b153` |
| `P01a.FCStd` | P01a: box, 6000 mm³; bounds (-10, -15, 0) to (10, 15, 10) mm. | `a306278dd58bb7abb306463887db3df3c032278109358718c5ad3c8b5c103f64` |
| `P02a.FCStd` | P02a: turned part, 62831.8530718 mm³; bounds after A01a placement (40, -30, 0) to (100, 30, 40) mm. | `1a3fbd0781d5468290fcbbba4509c0cd7009286e40b0c257f06d935e0ca0bd82` |

`freecad-1.1.4-N04/` contains unchanged CC0-1.0 CAD Fixture Recipes booklet 1.30
files from the public release
[freecad-1.1.4-recipes-v1.30](https://github.com/dutchman-cad/fixtures/releases/tag/freecad-1.1.4-recipes-v1.30),
asset `freecad-1.1.4-recipes-v1.30.zip`, authored in FreeCAD 1.1.4. The files were copied
from a locally cached copy of that release asset.

| File | Recipe and purpose | SHA-256 |
|---|---|---|
| `N04a.FCStd` | N04a: uniform quadratic periodic sketch B-spline with equal weights and a pad. | `c55205033fe8d9931abcfacf4a827a4feb94b68db1815ff0047fb410d43befdd` |
| `N04b.FCStd` | N04b: a second uniform quadratic periodic sketch B-spline case with equal weights and a pad. | `ff9e07c4aa712b1dbb7686b3d4ee1af7a77942d70ea2de7c63ad12f0a785e12a` |

At the pinned cadmpeg revision, both stop in native sketch decoding because the compact
periodic knot vector is not expanded to CADIR's full vector and corresponding poles.
They record that end-to-end reader gap; periodic mapping tests use synthetic full CADIR.

The three cubes hold `cadmpeg_ir::examples::unit_cube()`, the 10 mm example cube, as fixed in
cadmpeg PR #257 (`main` `f816fb00fb54`): before it, the example's face loops ran clockwise
about their outward normals, so the cube read back inside out (cadmpeg/cadmpeg#255). Each reads
in SolidCraft as a 1000 mm³ solid with six faces, which CI's round-trip job checks.

cadmpeg publishes no Inventor part with geometry, so `synthetic_cube.ipt` was generated from
cadmpeg's own synthetic sources, at cadmpeg `main` `f816fb00fb54`:

1. The `FusionAssetName[Active]/Breps.BlobParts/BREP.generated.smbh` entry of
   `generated_unit_cube.f3d` above: the cube as an `ASM BinaryFile8` kernel stream, written by
   cadmpeg's f3d encoder.
2. That stream wrapped in an Inventor part envelope by cadmpeg-codec-inventor's test fixture
   builder, `primary_envelope_fixture_with_kernel(EnvelopeDeclarations::default(), &stream)`
   (`src/test_support/test_fixtures.rs`).

cadmpeg #589 corrected the SolidWorks coedge layout, so the earlier cube (written at
`892efade6b`) read inside out on later revisions; this one is written with the corrected encoder.

The original SolidWorks cube was regenerated at `f816fb00fb54` in Dutchman PR #42
(`e73c5f0`). cadmpeg PR #286 replaced the old synthetic envelopes with conforming authored
fixtures. The SolidWorks cube is now generated with cadmpeg's own encoder and test helpers
at `f4f0e51c299a556c3359be91e9e325100c25b0eb`:

1. `cadmpeg_ir::examples::unit_cube()` (the 10 mm example cube), prepared as
   cadmpeg-codec-sldprt's test builder `source_less_cube()` does
   (`src/test_support/ir.rs`): body and face names cleared, edge parameter ranges cleared.
2. Planned with `test_support::plan_fixture_with_native_envelope(EncodeInput::new(&ir, None),
   TargetRequest::Inherit)` and written with `write_to`. This helper supplies the authored
   native envelope now required by `SldprtCodec.plan`. The output is deterministic.

`container_metadata.sldprt` uses `test_support::container::outer_header()`, followed by
`make_block(0, "FixtureEnvelopeTokenSource", b"authored envelope fixture")`, wrapped with
`native_envelope_fixture`. These are the same helpers and metadata token used by the
encoder's fixture envelope context. It exercises a readable envelope without geometry,
rather than a malformed directory.

All three SolidWorks fixtures use cadmpeg's public synthetic sources under Apache-2.0.

Format detection tests also construct short byte signatures in Rust: ZIP/OLE markers,
Creo `#UGC:1`/`#UGC:2`, NX `SPLMSSTR`, CATIA `V5_CFV2`, Rhino's archive header,
ACIS text/binary markers, STEP Part 21 and an IGES start record. They contain no design
data and are generated only in temporary test folders. Creo and NX signatures are passed
to cadmpeg's detector; all other suffixes identify the format without reading the contents.
IGES refusal tests use synthetic text and missing files to check that no decoding occurs.
They also generate an empty input, a partial Global section, and Directory records pointing
to an absent Parameter record in Rust. Both path and byte readers retain the same refusal;
section and line diagnostics require IGES decoder support in cadmpeg.

The STEP and Rhino conversion tests generate inputs in temporary folders with the
pinned cadmpeg encoders from `cadmpeg_ir::examples::unit_cube()`. Face names are cleared,
as in cadmpeg's Rhino measured-geometry tests, because that writer does not carry face
names. No generated interchange files are stored here.

`dutchman/tests/all/mcp.rs::inspect_matches_cli_json_for_a_generated_step` also builds
`cadmpeg_ir::examples::unit_cube()` with the pinned cadmpeg STEP encoder in a temporary
folder. It compares the complete CLI inspection report with both MCP report representations;
no external design or stored STEP fixture is used.

The Rhino incomplete-input regression in `tests/all/decode.rs` uses that same encoder-generated
synthetic cube, truncates it at several lengths in memory, and overwrites its header in
memory. It stores no damaged files and copies no external design data.

The circular extrude-extent tests in `dutchman-solidcraft/tests/all/history.rs` build
CADIR in Rust on cadmpeg's example cube, adding generic circle/arc/line trims and
rigid placements. Their engine replay cases construct disc and half-disc sketches.
Dimensions and placements are synthetic and chosen in the test helpers.

### FreeCAD Assembly workbench joints

The 37 documents in `freecad-assembly-joints/` (265 KB together) were made by running FreeCAD
26.3 as an external program on `make.py` beside them, which uses only its public Python
scripting API. Each is one Assembly of synthetic 20 × 10 × 5 mm boxes and small cylinders, with
the joints its file name says and every placement written in the script. Every part starts where
its joints hold it, away from their zero, and the script stops when FreeCAD's solver fails or
moves a part. In the `unsolved` documents a part is then moved off its joint before saving. No installed template or third-party CAD file was copied. They are authored for
this project and dedicated CC0-1.0.

Regenerate with `DUTCHMAN_FIXTURE_OUT=/path/to/output flatpak run
--env=QT_QPA_PLATFORM=offscreen --command=FreeCADCmd org.freecad.FreeCAD make.py`.

### FreeCAD TechDraw pages

`techdraw.FCStd` (4.9 KB) and `techdraw-pages.FCStd` (2.8 KB) were made by running FreeCAD
1.1.4 as an external program on `techdraw.py`, which uses only FreeCAD's public Python
scripting API. They contain only authored synthetic objects: a 30 × 20 × 10 mm box, front
(scale 2) and top views, a length dimension, a two-line annotation, and an authored SVG
template; the second file has two pages with text and templates and no model body. No
installed template or third-party CAD file was copied. The script writes the template itself
and checks the dimension's 30 mm value and the template's title field before saving.

Regenerate with `DUTCHMAN_FIXTURE_OUT=/path/to/output flatpak run
--command=FreeCADCmd org.freecad.FreeCAD techdraw.py`.

### FreeCAD PartDesign steps

`freecad-partdesign/` holds 43 small documents made for this project by running FreeCAD 26.3
(revision 49480) as an external program on `partdesign_steps.py`, which uses only FreeCAD's
public Python scripting API. The script and the documents are dedicated CC0-1.0. Each document
is a 40 × 30 × 10 mm plate with one PartDesign step, which its file name says, and a round
pocket named `Hole` after it, so a test can see that the step after stays editable. No
third-party CAD file was used.

`steps.json` lists them. `rebuilt` gives the step's name and the finished Body's volume, as
FreeCAD measured it when it saved the document. FreeCAD's volume of a whole ellipsoid is
about 0.0014 % off the exact one, so the tests allow 0.01 %. `refused` gives a part of the
reason the report must state.

Regenerate with `DUTCHMAN_FIXTURE_OUT=/path/to/output flatpak run
--env=QT_QPA_PLATFORM=offscreen --command=FreeCADCmd org.freecad.FreeCAD partdesign_steps.py`.
FreeCAD writes new ids and dates each time, so the SHA-256 of a new document differs.

| File | SHA-256 |
|---|---|
| `additive_box.FCStd` | `c57914513f22a0dd80841fb28701bbe98a28daa444d0b5d0848b40add849a41e` |
| `additive_cone_part.FCStd` | `67a607206135cc3a4c4bcc709ec47fad04fd6a87e5030fbcdd66f076c6649889` |
| `additive_cylinder_part.FCStd` | `40f297c08631b770757b98c0aa40edb2df5764db66866886e492ae8e4eb79f9c` |
| `additive_cylinder_skewed.FCStd` | `c58716e7a42e5f9d5c9502c87a144338b508d87d335b98e8e6975373f8c258c6` |
| `additive_ellipsoid.FCStd` | `ad569d665314e8cc6bea51557c002d49aefa0e02f27627d7a303f9712d5d1e81` |
| `additive_ellipsoid_part.FCStd` | `c569a805edc682787d0d7ee5b6abf9207db46dd55dbe364b7e1e46c0033c0e7f` |
| `additive_ellipsoid_round.FCStd` | `02359df5855f1673b625e6b6fb878c78a48c6464f4adc337713f8e8ca11e03c4` |
| `additive_prism.FCStd` | `84cc9fec6e96ac194d4be0b08e2220dc7dd9a995fc3fbc026e7f1a6df20f809a` |
| `additive_sphere.FCStd` | `accea92bfe228dc44e84b0b3f6464726b3cea445f3c5d3adee9782b95b3e0dac` |
| `additive_sphere_part.FCStd` | `9f55bcd931b1cfafe5c8b3c2bfa53b7d37a7a691aaa8b5353687424b44204ac0` |
| `additive_torus.FCStd` | `5c047cb4330813c47a9fbe2eae373cf83bc8c11d7b6c13e55507ac9f5b3f8f0b` |
| `additive_torus_open.FCStd` | `33ca944f3d9b97a1aa67dd42b5ad0143d6f392c210a5d61eea5f3f26f77c04ee` |
| `additive_torus_part.FCStd` | `93241f1c7f30dc734935aa5ddcf376aad8084aad1bc1b566afb6079240e8e0f2` |
| `additive_wedge.FCStd` | `a5eefcd229a955c5a5fd5c3d9a5c65f32f6275f5fbbf1e0dcbaa00c133db9d60` |
| `boolean_chain_hidden.FCStd` | `50d4898f8d3d8f760651dc918584739358bec918fd969e706db24d39b3adcbbb` |
| `boolean_common.FCStd` | `743954284ad64c0adf0c7a38c1dc0a22d1f3304325fbdbcc0a048a0551eabbaf` |
| `boolean_cut.FCStd` | `5dee05579e163aa167daafb4dd34d5e6a67f46c882224b94da957609c912f07c` |
| `boolean_cut_hidden.FCStd` | `717f4b85e7a692175ebf69584921350d2296cd194d25ce23c9415e65169a6e0d` |
| `boolean_fuse.FCStd` | `99fdb15a202e1d06dae48f8c6b4bb8e1997b6e060a2f9ad9de6d8f4e8aac4264` |
| `draft_datum.FCStd` | `d1018e2a452e9bd90c361fbad958f7e8d9b0f23ac82d7470a6f9205c1696e75f` |
| `draft_face.FCStd` | `3560e74dd6fb6f3cec437f642674717c26f0e4729652439268f29d6dfd094adf` |
| `draft_from_far_side.FCStd` | `7900a260ab34f81c3fcca9fbd21cadbbb395d7d75055a144b7056bbf5abd19c3` |
| `draft_from_ledge.FCStd` | `1282e2a1ec47f4642eb1cf9b983ee31b28ca63e54a741fd549dfcbbc0d8399a1` |
| `draft_from_side.FCStd` | `b8218ee2944b2385eadd4dc831e908a50f71ddae32e57d313e90ff19033d59ed` |
| `draft_from_top.FCStd` | `664e35d57f8acd393f21f65fc8eba430fc7db02b38858a0d48a69d526fbcb4e1` |
| `draft_two_faces_reversed.FCStd` | `5b113d5ab046477973b9f7c1b687099ce1f9a70d5d594405726e40767e21f75e` |
| `groove_through_all.FCStd` | `aacdb11a1206c27b5ea29fafd24624c8f4105fb44b386f1622b438faf277d516` |
| `pad_custom_slanted.FCStd` | `8c6eb81a925b8d6406b8b9ab1d3c4a939ce307b94ac04e9d3b78717439400f2d` |
| `pad_up_to_face.FCStd` | `5c26c27174cd64755735a75be803126dae3703b4f74278020dd7602bca46e953` |
| `pad_up_to_face_offset.FCStd` | `ae5f62b9a6d16f439d3c3f9422d7bc14880bc2f29e1c7003fc4d725440c0f259` |
| `pad_up_to_first.FCStd` | `1fb3919e1a4943f4839b8e745a5866f9156a75121f2067f83fb22d7e5a82c6dc` |
| `pad_up_to_first_offset.FCStd` | `9079d9fd5015148296205cf73bdac5a6a2c54bf441623c4b04a2eaf38d7ba35d` |
| `pad_up_to_last.FCStd` | `e5605de9e35eae95d6af3daaef5d66345581b23b84f535f62c12156cca4ee54d` |
| `pad_up_to_last_offset.FCStd` | `236ff9f153af356f4d1fc90bd71c33790576b6cbc26307190d461e8aabb8162e` |
| `pad_up_to_shape_offset.FCStd` | `ba564afe4f3a2f36623f540a51b980df15766b8c584cf950fc4b0999fd838b76` |
| `pocket_up_to_face.FCStd` | `84014cda36e52de387fcc20fd992505142da76ec5c955f0bd125922fd5c18af1` |
| `pocket_up_to_first.FCStd` | `46c6efb86d027f90f5481050f25e3b37a0ded0b86db93f764c78794b5675fcd2` |
| `subtractive_box.FCStd` | `37169ddf3cc88aacfa0f409f19b3b573750ee871f7b29d6607635b239610a774` |
| `subtractive_loft_ruled.FCStd` | `3ba98af663008983b0aef1f3b57b97edd5ebabd90faf25d83d11eb1a943eb3f4` |
| `subtractive_prism.FCStd` | `dabdf31937fe53187d0222ddade3de802185f2dab6a46db2b945195b69bf2b71` |
| `subtractive_sphere_part.FCStd` | `0e42770d6ef61df0d0aa05c1fd1bae280bcaaf20c2e0905b5c2b5df1dcb01d41` |
| `subtractive_torus_part.FCStd` | `3cf81273dd93d46105141596d5620a16a9b5b1d296778f27f20d21dae64dd57b` |
| `subtractive_wedge.FCStd` | `a5bf498ab87b20b9556f5c7c1ad4ba0794e52f359b4aa1c4dc4ed89c0b6cf7b9` |

### FreeCAD Part workbench trees

The `part-*.FCStd` files were made by running FreeCAD 26.3.0 as an external program on
`freecad_part.py`, which uses only FreeCAD's public Python scripting API. They hold authored
synthetic objects with generic sizes. The script compares FreeCAD's volume with its own
arithmetic before it keeps a document, and writes each object's visibility into
`GuiDocument.xml`, because the console saves none: the inputs of a Boolean are hidden, as the
app leaves them. The files are CC0-1.0.

| File | What it holds | Shown volume, mm³ | SHA-256 |
|---|---|---|---|
| `part-cut-of-fuse.FCStd` | A 30 × 20 × 10 mm box fused with a cylinder, and a cylinder cut from both. | 6961.327352 | `2add3199492c4496c6cd2d2456d23712c3994b30682f4034e2cb97c2ec7d886f` |
| `part-extrude.FCStd` | A 24 × 16 mm sketch with a round hole, extruded 9 mm. | 3201.530995 | `8d6b94aabc868cd607cfe79a1f3cfe285c9477f033abb9ec2a4978da3427017d` |
| `part-nested.FCStd` | A common of a cut of a multi-fuse; the result sorts before some of its inputs by name. | 5696.814211 | `9f69094e546d47726d9f5ef51f74825b3c124692ce56eb5c0a8eb530e2d154f1` |
| `part-reuse.FCStd` | A cut and a common of the same two boxes, the common placed 40 mm along X. | 3000 and 1000 | `d2b23c55555cec15fea8dff59d489b52c67aeb5ba86450d678ea3dd6e60ab184` |
| `part-solids.FCStd` | A turned box, a torus about Y, a sphere, a turned cone, a compound, and a full revolution, fused and placed with a quarter turn. | 5849.062578 | `d53ea92924a78a82674050aff6f9dd407eb79dbf800eb45911499d8661a360a6` |
| `part-refused.FCStd` | A cut, and a filleted box whose edge pick is not supported yet. | 3717.256661 and 991.415927 | `a1fd6db94da6bb5d6eae3c2801eaba90ed4b6811d4fa7b21fc12f30721c47a42` |
| `part-failed.FCStd` | A cut, and a shown fillet that FreeCAD fails to compute. | 750 | `9f712f4caf98625c8430f9cc8ac53b4acf9033dd8f65a9008c0e236944d91286` |
| `part-overlap.FCStd` | A compound of two overlapping boxes, with a square hole cut from it. | 1960 | `e70de4767b0485f22aa562a2a151d258fb0b5ca49525dc446be18cdbcc1f9d30` |
| `part-skew.FCStd` | A skewed cylinder with a square hole. | 745.398163 | `57f073711ccbf63e5cada7f65293f33d024c30819cfea3099add2021a4f38825` |
| `part-placed.FCStd` | A cut inside an `App::Part` placed 50 mm up. | 750 | `3925b57d54c01a40cf72985bb0da657c8d30d6833e87847a77d17f96f9ee28f9` |

Regenerate with `DUTCHMAN_FIXTURE_OUT=<dir> flatpak run --env=QT_QPA_PLATFORM=offscreen
--filesystem=<dir> --command=FreeCADCmd org.freecad.FreeCAD freecad_part.py`. A new run has
new dates inside, so its hashes differ. `../all/freecad_part.rs` checks the projected rows, and
`dutchman-solidcraft/tests/all/freecad_part.rs` converts and replays the same files.

### FreeCAD sketches with external geometry

`freecad-external-geometry/` holds nine documents authored for this project by running
FreeCAD 26.3.0 as an external program on `external_geometry.py`, which uses only FreeCAD's
public Python scripting API, and dedicated CC0-1.0. Each has one PartDesign Body whose second
sketch uses an edge or a corner of the part as external geometry. All dimensions are
synthetic. The volumes are FreeCAD's own.

| File | What its sketch uses | Volume (mm³) | SHA-256 |
| --- | --- | --- | --- |
| `edge.FCStd` | Two straight edges of the plate, with a hole 8 mm and 7 mm from them. | 11717.256661 | `3be5b68e363b1005c5ecb91b21568c530fc70a3e645bdc555c44307e39c401e9` |
| `circle.FCStd` | The rim of a disk, with a hole concentric with it. | 4511.327051 | `b7cf1a9299d35341dc446aeef18250c98f4cb8765a86c6d067dade02a4f374bd` |
| `vertex.FCStd` | A corner of the plate, with a hole 9 mm and 6 mm from it. | 11497.345175 | `e817ecf41dde3ce9d728bd6718d7813ea01b2ae55176d676abadea710627358e` |
| `edge_changed.FCStd` | As `edge.FCStd`; a later chamfer takes the first edge away. | 11657.256661 | `b260700dc0cd0cd515d64d1dcbeca3be597dbc69c54ad80ec570cc8fafce1e46` |
| `edge_removed.FCStd` | An edge of the Pad that a chamfer before the sketch took away. | 11657.256661 | `d3b57504bdffb3d5f10fe5109ab25def92e7fb101cdf3bf4654ca08e3d5fa09d` |
| `defining.FCStd` | A defining edge that closes the profile of a step. | 10200 | `c8fdc3c25c772290d8056c3c058ee649c68d4103c21b94c7e1cb02b0f7ba3eb3` |
| `corner.FCStd` | A defining edge and a helper sketch's line that meet and close a wedge cut. | 10200 | `b28036377c8c62d4945f61a6613bf1dc933a34a764592c06da24d0ac9c8b0bb2` |
| `broken.FCStd` | A chamfer edge the part no longer has: FreeCAD saves the reference as missing. | 11657.256661 | `433cade59015af3dc41bd7e4648e8771758a222ba5c917a05a4e71874b18f7ee` |
| `placed.FCStd` | As `edge.FCStd`, in an App::Part that a link places a second time. | 11717.256661 | `4fb1463130b26175b381e79b30ce20a415b5e58aa570e616dfc320fcd2cd9d13` |

Regenerate with `EXTERNAL_GEOMETRY_OUT=/path/to/output flatpak run
--command=FreeCADCmd org.freecad.FreeCAD external_geometry.py`. FreeCAD writes new
timestamps and ids, so the hashes change.

### FreeCAD carbon copies

`freecad-carbon-copy/parallel.FCStd`, `rotated.FCStd`, `construction.FCStd`, `closed.FCStd`,
and `placed.FCStd` (about 25 KB each) were made by running FreeCAD 26.3.0 as an external program on
`carbon-copy.py`, which uses only FreeCAD's public Python scripting API. Each is an authored
60 × 40 × 30 mm plate with a pad and a pocket made from carbon copies of two sketches: on
parallel planes, on rotated planes, as construction lines around the copy's own circle, and
with the copy's own line closing the profile, and the first one in an App::Part that a link places
a second time. The script checks each volume and that every
sketch is fully constrained before saving. They are dedicated CC0-1.0.

Regenerate with `DUTCHMAN_FIXTURE_OUT=/path/to/output flatpak run
--command=FreeCADCmd org.freecad.FreeCAD carbon-copy.py`.

### FreeCAD variable sets

`freecad-variable-sets.FCStd`, `freecad-variable-sets-width-50.FCStd`,
`freecad-variable-sets-two-bodies.FCStd`, and `freecad-variable-sets-loose-bodies.FCStd` were made by running FreeCAD 26.3.0 as an external program on `freecad-variable-sets.py`, which uses only FreeCAD's
public Python scripting API. They contain only authored synthetic objects: a 40 × 20 × 10 mm
plate whose sketch and pad take their sizes from two variable sets, one of them inside an
`App::Part`, and from a property added to the sketch. The second file is the same plate after
`Plate.Width` changes from 40 to 50 mm. The script checks the volumes FreeCAD gives, 8000 and
11,250 mm³, before saving. The third has two 20 × 10 × 10 mm blocks in two bodies that share one
set, each inside an `App::Part`; the script checks 2000 mm³ each, and 3600 mm³ each with the set
at 24 and 15 mm. The fourth is the same without the `App::Part`s. All are
dedicated to the public domain under CC0-1.0.

Regenerate with `flatpak run --no-documents-portal --env=QT_QPA_PLATFORM=offscreen
--env=DUTCHMAN_FIXTURE_OUT=/path/to/output --filesystem=/path/to/output
--command=FreeCADCmd org.freecad.FreeCAD freecad-variable-sets.py`.

### FreeCAD assembly add-on files

We made these documents ourselves; we have no file saved by Assembly3 or Assembly4. FreeCAD
26.3.0 ran `freecad-assembly-addons.py` as an external program, using only FreeCAD's Python
scripting API and its Draft workbench. Neither add-on was installed, and none of their code was
read or copied: the script gives synthetic boxes the properties we expect the add-ons to store.
So the tests show what Dutchman does with these documents, not with the add-ons' own.

- `freecad-assembly3.FCStd` (6.4 KB) and `freecad-assembly4.FCStd` (11.4 KB): a plate, a pin used
  twice (the second one hidden), and a cap in a nested assembly. The Assembly3 file has one
  constraint and a part with its own choice named `Type`. The Assembly4 file has four attachments
  that agree with the stored positions and one that doesn't.
- `freecad-assembly3-shaped.FCStd` (8.0 KB): the outer assembly also stores a compound shape.
- `freecad-assembly3-linked.FCStd` (7.8 KB): the nested assembly stores a compound shape and is
  used a second time through a link.
- `freecad-draft-link-array.FCStd` (4.7 KB): an ordinary document with a Draft link array.

No third-party CAD file was copied. SHA-256: Assembly3 `25aa96b4…95b89`, Assembly4
`a7a550ec…adc20`, shaped `7c51808f…46618`, linked `05a240f7…ca0d8`, and array
`f367cb1a…8a985`.

Regenerate with `DUTCHMAN_FIXTURE_OUT=/path/to/output flatpak run
--command=FreeCADCmd org.freecad.FreeCAD freecad-assembly-addons.py < /dev/null`.

### Neutral TechDraw content fixtures

`techdraw.FCStd`, `techdraw-pages.FCStd`,
`cadmpeg-techdraw-views.FCStd`, `cadmpeg-techdraw-dimensions.FCStd`, and
`cadmpeg-techdraw-variants.FCStd` are copied unchanged from cadmpeg
`f63ba7ea67b6cbcf185534d874a0cd7f4ba1f6d6`,
`corpus/freecad_fcstd/fixtures/techdraw*.FCStd` (excluding `techdraw_annotations`).
They are CC0 fixtures authored by `corpus/freecad_fcstd/author_techdraw_fixture.py`
using FreeCAD 1.1.4 through its public scripting interface (version and CC0
dedication recorded in cadmpeg’s `corpus/manifest.toml`). The first two are byte-identical
to the retained draft fixtures; no duplicate copies are stored. They exercise neutral template primitives,
resolved editable text, projected curves, dimensions, and text height.

### Diagnostic log archive tests

`crates/dutchman/tests/all/diagnostics.rs` builds temporary `.f3z` archives from the repository's
`generated_unit_cube.f3d`, with a synthetic `Manifest.json` naming its root and an empty
`DesignDescription.json` graph, following cadmpeg's public `test_support::assembly_test`
recipe at `43fbc10c4910f2c549d7ca79001acb11429aea3f`. These temporary files exercise
anonymous member lists and decode events; no third-party models are used or retained.

Minimum-reproduction checks in `crates/dutchman/src/repro/tests.rs` combine independent
copies of `generated_unit_cube.f3d` in memory, rename their identities, and add a periodic
NURBS use-curve whose range crosses its carrier's stored parameter domain. The 88-finding
case groups several cube regions into one body. These models use cadmpeg's public CADIR
types and the existing synthetic cube only; no additional native design file is stored.
The member-session check wraps two unchanged copies of that cube in a temporary F3Z using
cadmpeg's public synthetic manifest recipe.

The parallel archive reading tests in `crates/dutchman-core/src/decode.rs` build `.f3z`
archives in memory with the same recipe: three unchanged copies of `generated_unit_cube.f3d`,
one member holding a short line of plain text in place of a design, a synthetic
`Manifest.json` naming the root and an empty `DesignDescription.json`, stored and deflated.
For archives whose root places other designs, a copy of the cube gains a synthetic
`RedirectionsStream.dat` with authored `XREF` rows to two unchanged leaf cubes, following
cadmpeg `8460f16`'s public `test_support/assembly_fixture.rs` recipe; the names, identifiers
and lineage strings are placeholders. No archive is written to disk or added to the
repository. The archive link placement regression reuses this synthetic archive to
check that resolved member occurrences remain placed when their original link records
do not repeat a pose; separate placement tests retain explicit decoder refusals.

The on-demand measurement in `crates/dutchman-core/tests/all/archive_parallel.rs` builds larger
archives the same way: a root copy of `generated_unit_cube.f3d` whose synthetic
`RedirectionsStream.dat` places 16 to 255 unchanged leaf copies of the cube, with a
synthetic `Manifest.json` and an empty `DesignDescription.json`, deflated. It writes them
to the system temporary folder only while it runs and deletes them afterwards.

`placed_cubes.sldasm` is generated by `create_solidworks_assembly.py`, using cadmpeg
`6118386f19e0`'s public synthetic block and native envelope helpers
(`cadmpeg-codec-sldprt/src/test_support/container.rs`) and an authored component tree.
It references the synthetic `solidworks_cube.sldprt` twice through an absolute Windows
path, with one rotated and translated placement. Two more references are suppressed and
mirrored, respectively, to exercise cadmpeg's losses. No real assembly supplied its
names, geometry, structure or placements. Regenerate with `python3
crates/dutchman-core/tests/fixtures/create_solidworks_assembly.py`.

`nested_cubes.sldasm` uses the same generator and envelope as `placed_cubes.sldasm`,
with authored references to that synthetic assembly instead of the cube part. It tests
project root selection and recursive resolution; no third-party design supplied its data.

`local_cubes.sldasm` uses that generator with an authored local sub-assembly holder
and an embedded cube reference. It covers matching a local holder's neutral source name
to a saved sub-assembly file when choosing project roots.

`freecad-variable-formulas.FCStd` was made the same way by `freecad-variable-formulas.py`: a
20 × 10 mm block whose thickness comes from variables that FreeCAD and SolidCraft would read
differently as written. FreeCAD gives it 3801.034 mm³. Its SHA-256 is
`cbb3985cf733acde84886053a671530027088ceee0d690645fa8b8e051a9ac66`.

## Onshape bundles

`onshape-plate-fillet.onshape-bundle`, `onshape-revolve.onshape-bundle`,
`onshape-hole.onshape-bundle`, `onshape-hole-forms.onshape-bundle` (invented counterbored,
countersunk and tapped blind holes in a 30 × 10 × 10 mm plate, its STEP from SolidCraft CLI
0.44.0), and `onshape-unsupported.onshape-bundle` are synthetic.
`onshape.py` constructs their REST response objects from Onshape's public OpenAPI
schemas (`BTFeatureListResponse-2457`, `BTMSketch-151`, `BTMFeature-134`, and
`BTExportModelBodiesResponse-734`) and the Dutchman bundle v1 specification. It
creates elementary shapes from scratch with SolidCraft CLI 0.40.1 and exports
their exact STEP reference bodies. No Onshape account, real document data, vendor
sample, or third-party design was used. Run `python3 onshape.py` to regenerate, or
`python3 onshape.py --only onshape-hole-forms` for that bundle alone.
The plate is 20 × 10 × 2 mm with one 1 mm vertical-edge fillet; the ring is a full
turn of a 5–10 mm radial rectangle; the hole has a 2 mm bore through a plate below
XY. The unsupported custom feature is a synthetic no-op after the plate.

`onshape-default-plane-regions.onshape-bundle` is generated from scratch by
`onshape-regions.py` with SolidCraft CLI 0.43.0: an invented 20 × 10 mm rectangle
on Top, a construction point, and a 5 mm extrude. Its JSON uses the REST generic
`BTMIndividualQuery-138`, `deterministicIds`, `queryStatement`, and `queryString`
fields, with literal and zlib `qCompressed` records. The query encoder authors
its own dictionary references and topology disambiguation to named sketch curves;
all identifiers and geometry are invented. It includes default features and empty
rollback bodydetails, rather than fabricated sketch faces in bodydetails. No
private query, identifier or geometry is copied. Regenerate with
`python3 onshape-regions.py --cli /path/to/solidcraft-cli`.

The Onshape tests in `src/onshape/tests.rs` and `tests/onshape.rs` also build
synthetic variants in memory: zlib cap queries with booleans, shared-vertex tangent
chains, diameter `length` dimensions, hole `locations` and entry forms, construction
line axes, origin and midpoint relations, assigned-variable symmetric extrudes, and
up-to-next bounds on axis-aligned and slanted synthetic boxes. The slanted box is
built by raising the top vertices linearly along X; no document geometry is used.
All identifiers, dimensions and geometry in those variants were invented for tests.
Custom-feature variants also assign a synthetic namespace to built-in feature types,
omit a custom feature's name, or suppress it. The SolidCraft Onshape tests insert a
synthetic custom feature before a fillet and move its existing rollback selection
response to the fillet's new index. These in-memory bundles test the named frozen-shape
refusal and preservation of the final STEP; they add no captured document data.
`dutchman/tests/onshape.rs` uses a synthetic response client to capture and convert
a sketch-only Part Studio without any STEP request or network connection.
The plugin tests in `crates/dutchman-plugin/src/tests.rs` open
`onshape-plate-fillet.onshape-bundle` and `onshape-unsupported.onshape-bundle`
unchanged through File > Open; they add no new fixture.

### Onshape Derived two-studio bundle

`onshape-derived.onshape-bundle` is generated only by `onshape-derived.py`, using
`onshape.py`'s synthetic OpenAPI-shaped sketch/feature helpers and SolidCraft 0.44.1
for elementary STEP references. It contains a 20 × 10 × 2 mm plate, a second studio's
10 × 5 × 4 mm tool, a whole-studio Derived insert and a cut (300 mm³ remaining).
The Derived reference stores document/version/element IDs directly on its Part Studio
parameter, matching the cadmpeg 0.7.8 reader. The cut stores its explicit
`keepTools: false` choice. Repeated-digit
document/version/element identifiers are invented. No account,
network request, owner design, private dimensions or third-party CAD file is used.
Regenerate only this fixture with `python3 onshape-derived.py --cli /path/to/solidcraft-cli`.

The repeated-carrier tests in `src/onshape/tests.rs` rebuild the default-plane
bundle in memory with a generic ellipse and two solved chords. They encode
intersection-order witnesses independently, including ambiguous endpoints and an
outside region with an unlisted hole. Thin-wall tests in `tests/onshape.rs` and
`dutchman-solidcraft/tests/onshape.rs` rebuild the synthetic plate bundle in memory;
the replay test uses a generic circle and checks analytic annulus volumes. No
private bundle geometry or identifiers enter these tests.

The `onshape_regions.rs` test helper builds a synthetic 20 mm square frame,
circular hole and optional divider meeting the interiors of opposite frame edges.
Reader and writer tests mutate the generated default-plane bundle in memory;
repeated circles and consumers exercise cumulative recovery limits. Arc/ellipse
endpoint and tangent tests construct neutral geometry in code. No private design
geometry or identifiers are used.
Long invented source identifiers also exercise the serialized boundary byte limit.
The isolated-arc and attached-arc cases use invented circular arcs in that same
frame. Disjoint arcs on one carrier and nested carriers exercise separation
certificates; translated contacts use generic large coordinates in code. These
are mathematical constructions, with no private dimensions or geometry copied.

The Onshape P1 admission regressions in `src/onshape/review.rs` and
`src/onshape/tests.rs` edit these code-built bundles in memory. They port generic
cases from cadmpeg commit `6a922b771e`, `crates/cadmpeg-codec-onshape/src/integration_tests/{review,projection}.rs`.
The hole-forms bundle now explicitly states its 118 degree tip angle, shoulder depth
reference, right thread hand and cosmetic presentation, as generated by `onshape.py`;
its synthetic STEP member is unchanged. Missing facts are tested by removing them.
No private design identifiers or geometry are used.

Stored-frame and analytic-proof controls are authored directly in the Rust tests:
translated/rotated planar frames, circle/ellipse lenses, a rounded stadium with
explicit tangent relations, a concave polygon, straight-sided boxes and an
annulus. Missing and contradictory controls are removed or changed in memory.
The very long tangent-line control uses invented coordinates to test numerical
conditioning. These constructions copy no private model geometry or identifiers.

The re-review regressions in `src/onshape/rereview.rs` build bundle ZIPs and JSON
records directly in Rust from the public response shapes. Generic line sketches,
points, a straight edge and a planar face exercise dependency transitions, operand
order, scopes, thread termination, midpoint admission and permissive recovery.
Created-body scope regressions use those same code-built records to distinguish
creation from later modification, unrelated producers, ambiguous creation intervals
and deterministic IDs reused after disappearance.
Additional thin tests extend the generated default-plane bundle in memory with a
synthetic producer and rollback states. No new binary fixture or private design
identifier is used.

The older revolve bundle's deterministic axis has no earlier body-producing feature.
It now intentionally retains a named Native history record; the new code-built tests
supply a separate producer to prove the supported historical-axis case.

The curved hole-entry tests in `dutchman-solidcraft/tests/all/history.rs` build neutral CADIR
in code from `cadmpeg_ir::examples::unit_cube`: a 10 mm box with a 2 mm vertical-edge
fillet and a top-face hole, and a 10 mm plate with two separate 2 mm through holes. Their
feature input samples are authored from those lines, quarter-circle arcs, and circles.
No native design file or external model is used or stored for these tests.

The `spatial_044_*` history tests in `dutchman-solidcraft/tests/all/history.rs` build
neutral CADIR in code on cadmpeg's public synthetic unit cube. They use a square,
a skew quadrilateral, independent spatial lines, points and an arc; no native
CAD file or third-party geometry was added for them.

Closed-circle blend regressions in `dutchman-solidcraft/tests/all/history.rs` use authored
CADIR only, including a hidden synthetic historical wire with exact circular or elliptical
carrier geometry. Writer unit tests cover coincident rims on two bodies and an ellipse
whose source samples coincide with a circle while its replay seam moves independently.

### Stand up fillet regression

`freecad-1.1.4-P04/P04a.FCStd` is the unchanged CC0-1.0 CAD Fixture Recipes P04a
model from the public fixtures project at commit `200abefef33bd206a362e5166f61e07e326e633a`,
`generated/freecad-1.1.4/P04a.FCStd` (booklet 1.30, FreeCAD 1.1.4).
SHA-256: `86a50bb953ba0e6b5e963657dac5173ba297e2f813faca82057a1fca71ede876`.
It is an authored 20 × 30 × 10 mm pad with one R2 vertical-edge fillet: volume
5991.41592654 mm³, bounds (-10, -15, 0) to (10, 15, 10) mm, from that set's
`manifest.json`. The component harness maps and replays its fillet with Stand up.

Linked-component completeness tests in `dutchman-core/src/lib.rs` use synthetic
CADIR product definitions and occurrences on `generated_unit_cube.f3d`. They cover
unresolved links and embedded component geometry without additional native files.

The `unproven_positions_in_a_flattened_design_override_verified_replay` unit test
builds three synthetic component definitions around copies of the generated unit
cube's body, with overlapping stored frames and no expanded occurrences. Reader
findings are constructed in code; no archive from a user is used. The
`unproven_positions_account_for_bodies_without_occurrences` unit test adds one
synthetic body and an uninstantiated definition to the authored Inventor cube.
These tests add no fixture files.

## Fusion tool library

| File | What it is | Where it came from |
|---|---|---|
| `fusion_tool_library_cc0.json`, `fusion_tool_library_cc0.tools` | One Fusion tool library of 11 tools (mills, drill, tap, thread mill, and four turning tools, millimetres and inches), as a `.json` export and as a `.tools` archive. | Made from scratch in Autodesk Fusion for Dutchman's tests, 2026-11-22; no tool copied from Autodesk's sample libraries; CC0 1.0. |

`electronics-smoke.kicad_pcb` is a synthetic rectangular board written for the release packaging smoke check, with generic dimensions and no third-party design data. It declares the KiCad 9 format version supported by the bundled electronics module.

Send to App tests (`crates/dutchman/tests/all/from_solidcraft.rs` and
`crates/dutchman-gui/tests/all/send_to_app.rs`) build their own generic source bytes,
minimal design ZIP, provenance mark and link records in temporary folders. Window
screenshots use synthetic English and German bracket names. No external CAD files
or private design dimensions are used.

Progress hierarchy tests compose copies of `synthetic_cube.ipt` in memory into a
nested assembly. The desktop progress screenshot test similarly composes the
existing `design_history.FCStd` model and captures an actual mapping event; no
additional native fixture is stored. English and German names are synthetic.

The board model-source report fixture at `crates/dutchman-gui/tests/fixtures/board-models.json`
is synthetic metadata written for presentation tests, with invented counts and generic labels.
It contains no native CAD bytes or third-party geometry.

`electronics-0.1.4.json` is the trimmed package manifest supplied by the owner from electronics PR #200 for `user-like.kicad_pcb`, a synthetic KiCad 10 board with stock footprints. Only model entries, part names/model sources and package model-source metadata are retained; no geometry or native board bytes are copied.

`electronics-0.1.4-missing.json` is the same synthetic sample read by the supplied module in this lane with `--bodies file`, without a KiCad model library installed and without reproducible-run options. It retains only the same metadata fields; it exercises explicit null fallbacks (normalized to absent in reports), three stand-ins and four missing models. No geometry or native board bytes are copied.

The GUI's Onshape STEP-save tests build temporary ZIP bundles in Rust
(`crates/dutchman-gui/src/onshape.rs` and `src/app.rs`): a synthetic manifest and
opaque synthetic STEP attachment bytes, with and without the attachment. No CAD
file from another source is used or stored for these tests.

The through-next extrusion regressions in `dutchman-solidcraft/tests/all/history.rs`
use generic box input faces built in code. A refusal regression uses
`generated_unit_cube.f3d` as its stored final geometry; its generation is recorded
above. No member geometry or member file bytes are used.

The Fusion mesh placement writer cases in `dutchman-solidcraft/tests/all/assembly.rs`
build synthetic CADIR triangles in code alongside the existing synthetic Inventor
cube. Their generic translations and rotations model the decoded document-coordinate
contract; they contain no native Fusion file or third-party geometry. Native Fusion
Move/Align decoding is not exercised by these cases.

`fusion_tool_mapping_contract.json` was hand-authored for issue #960 using generic
flat end mills and a radius mill; it contains no copied library or design data.
The paired metric/inch tools express identical dimensions and feeds. Their holders
explicitly use millimeters. The unsupported tool and populated ramp/coolant fields
exercise named conversion losses. This is a regression contract, not schema evidence.

`openscad/` holds OpenSCAD scripts written for these tests, each dedicated to the public
domain (CC0-1.0) in its first line. None uses a library or another file; their expected volumes
are worked out by hand in `crates/dutchman-solidcraft/tests/all/openscad.rs`.

| File | What it is |
|---|---|
| `cube_with_hole.scad` | A 20 x 30 x 10 block with a round hole (radius 4) cut through it by a `difference`; four top-level variables. |
| `parameterized_cylinder.scad` | A cylinder whose radius and length are variables. |
| `extruded_polygon.scad` | A concave L-shaped `polygon` run through `linear_extrude`, its height a variable. |
| `polygon_with_hole.scad` | A square `polygon` with a square hole, given by two `paths`, run through `linear_extrude`. |
| `revolved_square.scad` | A `square` moved off the axis and run through `rotate_extrude`: a ring. |
| `circular_pattern.scad` | A disc with six holes cut by a `for` loop that rotates by 60 degrees. |
| `transform_stack.scad` | A cube turned 45 degrees about Z and a cube turned 90 degrees about Y, each under a `translate`. |
| `hull_of_parts.scad` | A `hull` of a cube and a sphere: a construct the reader does not evaluate. |
| `intersection_of_cube_and_sphere.scad` | A cube cut down by a sphere with `intersection`. |
| `nested_difference.scad` | A `difference` whose tool is itself a `difference`. |
| `linear_pattern.scad` | Four cubes made by a `for` loop that translates by 8 mm. |
| `cones.scad` | Two cones, one pointed at the top and one at the base. |

`fusion_tool_mapping_contract.json` was hand-authored for issue #960 using generic
flat end mills and a radius mill; it contains no copied library or design data.
The paired metric/inch tools express identical dimensions and feeds. Their holders
explicitly use millimeters. The unsupported tool and populated ramp/coolant fields
exercise named conversion losses. This is a regression contract, not schema evidence.

`openscad/` holds OpenSCAD scripts written for these tests, each dedicated to the public
domain (CC0-1.0) in its first line. None uses a library or another file; their expected volumes
are worked out by hand in `crates/dutchman-solidcraft/tests/all/openscad.rs`.

| File | What it is |
|---|---|
| `cube_with_hole.scad` | A 20 x 30 x 10 block with a round hole (radius 4) cut through it by a `difference`; four top-level variables. |
| `parameterized_cylinder.scad` | A cylinder whose radius and length are variables. |
| `extruded_polygon.scad` | A concave L-shaped `polygon` run through `linear_extrude`, its height a variable. |
| `polygon_with_hole.scad` | A square `polygon` with a square hole, given by two `paths`, run through `linear_extrude`. |
| `revolved_square.scad` | A `square` moved off the axis and run through `rotate_extrude`: a ring. |
| `circular_pattern.scad` | A disc with six holes cut by a `for` loop that rotates by 60 degrees. |
| `transform_stack.scad` | A cube turned 45 degrees about Z and a cube turned 90 degrees about Y, each under a `translate`. |
| `hull_of_parts.scad` | A `hull` of a cube and a sphere: a construct the reader does not evaluate. |
| `intersection_of_cube_and_sphere.scad` | A cube cut down by a sphere with `intersection`. |
| `nested_difference.scad` | A `difference` whose tool is itself a `difference`. |
| `linear_pattern.scad` | Four cubes made by a `for` loop that translates by 8 mm. |
| `cones.scad` | Two cones, one pointed at the top and one at the base. |

`fusion_tool_mapping_contract.json` was hand-authored for issue #960 using generic
flat end mills and a radius mill; it contains no copied library or design data.
The paired metric/inch tools express identical dimensions and feeds. Their holders
explicitly use millimeters. The unsupported tool and populated ramp/coolant fields
exercise named conversion losses. This is a regression contract, not schema evidence.

`openscad/` holds OpenSCAD scripts written for these tests, each dedicated to the public
domain (CC0-1.0) in its first line. None uses a library or another file; their expected volumes
are worked out by hand in `crates/dutchman-solidcraft/tests/all/openscad.rs`.

| File | What it is |
|---|---|
| `cube_with_hole.scad` | A 20 x 30 x 10 block with a round hole (radius 4) cut through it by a `difference`; four top-level variables. |
| `parameterized_cylinder.scad` | A cylinder whose radius and length are variables. |
| `extruded_polygon.scad` | A concave L-shaped `polygon` run through `linear_extrude`, its height a variable. |
| `polygon_with_hole.scad` | A square `polygon` with a square hole, given by two `paths`, run through `linear_extrude`. |
| `revolved_square.scad` | A `square` moved off the axis and run through `rotate_extrude`: a ring. |
| `circular_pattern.scad` | A disc with six holes cut by a `for` loop that rotates by 60 degrees. |
| `transform_stack.scad` | A cube turned 45 degrees about Z and a cube turned 90 degrees about Y, each under a `translate`. |
| `hull_of_parts.scad` | A `hull` of a cube and a sphere: a construct the reader does not evaluate. |
| `intersection_of_cube_and_sphere.scad` | A cube cut down by a sphere with `intersection`. |
| `nested_difference.scad` | A `difference` whose tool is itself a `difference`. |
| `linear_pattern.scad` | Four cubes made by a `for` loop that translates by 8 mm. |
| `cones.scad` | Two cones, one pointed at the top and one at the base. |

`tests/alibre.rs` authors a synthetic CFB envelope with only an unrelated `STEP`
stream, without the required `SAB_DATA` ACIS body and `STEP_DATA` feature model.
It checks refusal guidance, not geometry decoding. The decode unit tests check
Dutchman's history-loss note directly. No Alibre design or private geometry is copied.

The issue #858 regression in `src/assembly.rs` builds a neutral Fusion occurrence graph
in code around the existing synthetic cube (`nested` helper). Its holder and two repeated
children have generic translations and right-angle rotations; expected world transforms
are calculated independently. No geometry, names or dimensions from the issue attachment
are included. This tests assembly projection, not native Fusion decoding or STEP agreement.

The checkpoint batching regression in `dutchman-solidcraft/src/checkpoint_tests.rs` reads
`generated_unit_cube.f3d` above and overlays generic synthetic feature IDs and checkpoint
measurements. It compares batched rollback answers with isolated prefix answers, including
missing measurements and evaluator failures. No member-file geometry or names are used.

`fusion_tool_mapping_contract.json` was hand-authored for issue #960 using generic
flat end mills and a radius mill; it contains no copied library or design data.
The paired metric/inch tools express identical dimensions and feeds. Their holders
explicitly use millimeters. The unsupported tool and populated ramp/coolant fields
exercise named conversion losses. This is a regression contract, not schema evidence.

`openscad/` holds OpenSCAD scripts written for these tests, each dedicated to the public
domain (CC0-1.0) in its first line. None uses a library or another file; their expected volumes
are worked out by hand in `crates/dutchman-solidcraft/tests/all/openscad.rs`.

| File | What it is |
|---|---|
| `cube_with_hole.scad` | A 20 x 30 x 10 block with a round hole (radius 4) cut through it by a `difference`; four top-level variables. |
| `parameterized_cylinder.scad` | A cylinder whose radius and length are variables. |
| `extruded_polygon.scad` | A concave L-shaped `polygon` run through `linear_extrude`, its height a variable. |
| `polygon_with_hole.scad` | A square `polygon` with a square hole, given by two `paths`, run through `linear_extrude`. |
| `revolved_square.scad` | A `square` moved off the axis and run through `rotate_extrude`: a ring. |
| `circular_pattern.scad` | A disc with six holes cut by a `for` loop that rotates by 60 degrees. |
| `transform_stack.scad` | A cube turned 45 degrees about Z and a cube turned 90 degrees about Y, each under a `translate`. |
| `hull_of_parts.scad` | A `hull` of a cube and a sphere: a construct the reader does not evaluate. |
| `intersection_of_cube_and_sphere.scad` | A cube cut down by a sphere with `intersection`. |
| `nested_difference.scad` | A `difference` whose tool is itself a `difference`. |
| `linear_pattern.scad` | Four cubes made by a `for` loop that translates by 8 mm. |
| `cones.scad` | Two cones, one pointed at the top and one at the base. |

The CLI fixture `crates/dutchman/tests/fixtures/mech-layer-kinds.layers.json` is the
electronics module's layer report (after 0.3.0, with its 3D body counts) for our CC0 `mech-layer-kinds.PcbDoc`
Altium test board, supplied with the layer-table task. Its neighboring `.txt`
file records the expected terminal table; no native board bytes are included.
`vias-blind-buried.layers.json` beside it is the module's report (with its via counts, after
0.3.0) for our CC0 `vias-blind-buried.PcbDoc` Altium test board.

The move-face design-port tests build scope, selection, and evaluation records in code.
The cross-crate parity test uses `cadmpeg_ir::examples::unit_cube()` for synthetic topology
and adds generic offset, translation, and rotation motions. No external CAD files are used.
The Fusion `design_sketch_constraints.f3d` CLI regression contains a synthetic sheet that
cannot be restated as an importable body; it is not a Solid Edge sketch-only part.
The design dress-up reader tests construct their input evaluation geometry with
`cadmpeg_ir::examples::unit_cube` at the workspace pin. Draft and shell selections,
parameters, timelines and evaluations are synthetic and built in the tests.
The assembly variants in `tests/onshape.rs` are ZIP bundles built in memory from the
public synthetic `onshape-plate-fillet.onshape-bundle` above. They duplicate that
studio under two invented element IDs and add invented instances, a quarter-turn,
and optional missing references. No private document contributes geometry, names,
identifiers or dimensions.

Alibre assembly fixtures in `alibre-asm-cc0/` are copied from cadmpeg’s public
`corpus/alibre`; dimensions, authorship, and SHA-256 hashes are recorded in that
directory’s README, carried by Dutchman commit 631d9775 (PR #1569).

The unused coordinate-frame regression in `dutchman-solidcraft/tests/helpers.rs`
builds typed design records in code over `cadmpeg_ir::examples::unit_cube()` at the
workspace pin: a 10 mm square pad and an independent resolved frame. The FreeCAD
prefix regressions in `dutchman-freecad/src/tests.rs` give copied reference sketches
their own design identities, owners and entities; their topology is the same generated
example cube. These inputs contain no third-party design data.

The code-built bundles in `src/onshape/rereview.rs` reuse only the STEP export
from `onshape-default-plane-regions.onshape-bundle` as synthetic final geometry.
Their feature responses and historical body-detail snapshots are built independently
in code. The STEP member has the same synthetic origin documented above.

The point-to-coordinate-frame helper regression also uses the in-code 10 mm pad
above. Its resolved frame explicitly picks the synthetic datum point through a
design-layer datum reference; it does not depend on a legacy FreeCAD reader's
object links. The long-note CLI regression supplies a typed synthetic `Report`
to the public note renderer; no CAD diagnostic fixture is needed for that check.

The CLI partial-history advice and low-memory history regressions build their
inputs in code from the synthetic `onshape-unsupported.onshape-bundle` above.
They preserve the sketch/extrude records and exact STEP reference; the low-memory
variant removes only the unsupported suffix from the synthetic feature response.
The tests assert that cadmpeg supplies typed sketch/extrude design records before
checking advice or retained-history visibility. No private geometry is used.

The missing-source subshape-binder regression in `dutchman-solidcraft/tests/helpers.rs`
uses the same synthetic typed pad, with a source-native binder record and an explicit
sketch-plane datum pick. It supplies no resolved binder source geometry, so the
original helper refusal is checked independently of FreeCAD object decoding.

The historical-face assembly metadata regression authors its rectangular region
with an independent synthetic typed design consumer in `assembly.rs`. This makes
the profile index explicit without relying on the removed legacy model profile
table. Its dimensions, entities and placements are constructed entirely in code.

The Onshape spline-domain regression builds its four-pole polynomial curve in
code. It checks source-domain admission on the retained geometry adapter, then
constructs typed design records to check projection of the complete knot domain
and native fallback for a rejected trimmed source curve.

The FreeCAD MCP/CLI contents parity regression uses the existing public CC0
`freecad-1.1.4-A01/P01a.FCStd` recipe above. It is copied unchanged to the test's
project folder; no native object summaries are manufactured or edited. Its
feature-count/verdict, CLI parity and no-output/no-evaluator assertions remain.

The attachment-frame regression in `onshape/tests.rs` authors its plane, support
and rectangular sketch in code. It tests the retained source frame adapter and
then typed design projection, preserving translated placement and native fallback
for absent, contradictory and off-plane source frames.

The baseline plane-and-selected-region regression in `onshape/tests.rs` now
constructs its sketch and extrusion through typed design records. Each rectangular
side is selected as a full-span fragment so the check retains a four-edge trimmed
boundary, the resolved XY plane and a synthetic 5 mm extrusion depth.

The unresolved-variable dimension regression authors its typed timeline and native
constraint in code. Source quantity admission checks the unresolved latest binding;
projection checks that the refused dimension has no fabricated parameter, while
an inactive depth leaves a through-all extrusion unchanged. Source codec variable
resolution is separate from these core admission and projection checks.

The next-face coverage regression projects a synthetic typed rectangular sketch
before calling the retained complete-profile admission checker. Its target planes
retain the original missing-boundary-evidence cases; a closed profile and supported
ADD operation are checked first so refusal exercises target coverage. A typed
native operation separately verifies fallback and neutral validity.

Region resolver unit fixtures in `design_history/sketch.rs` and
`design_history/loft/tests.rs` supply synthetic circles and lines deserialized as
cadmpeg typed planar sketch entities. Whole-loop, hole and consumer selections
therefore have real carriers; the resolved-interval unit case checks that its
partial carriers remain trimmed rather than becoming whole sketch profiles.

The repeated-sketch assembly recipe preserves historical-face selections as typed
native text picks containing the complete synthetic operand (state, face IDs and
fallback names). An empty native placeholder cannot exercise historical-face
metadata recovery. The regression checks the projected operand before slicing and
retains all original sketch-ownership and face-fallback assertions.

Cross-stream blend state fixtures name their producing feature as a typed
feature-result target, retaining the same resolved historical edge. Native
selection locators have a separate schema and are not interchangeable with
arbitrary codec/text objects. Validation assertions remain strict and put their
diagnostic rules before the large entity census in CI failure output.


The `solidworks_outside_datum_model` helper in
`dutchman-solidcraft/tests/history.rs` builds synthetic CADIR in code: a 30 × 20 × 10 mm
block, a centered 10 × 6 mm outside cut 4 mm deep, and, separately, a 4 mm bore
started on a datum 3 mm above the top face. No native CAD file is used.

The `shell_box` helper in `dutchman-solidcraft/tests/history.rs` constructs synthetic
CADIR for a 30 × 20 × 10 mm box with an open top, using the unit-cube history
helper and resized sketch and historical face coordinates. It tests inward,
outward, both-sided, and unstated shell directions; no native file is copied.

Outside-cut bounds regressions also construct selected-loop profiles and two-sided stock
in code using the same generic block fixture; no CAD files are added.


The CLI test `convert_all_reports_case_insensitive_output_collisions_on_every_platform`
generates two OpenSCAD cuboids in code with generic dimensions, in separate input folders.
It adds no fixture files.

The incomplete STEP tests in `tests/all/decode.rs` generate
`cadmpeg_ir::examples::unit_cube()` through cadmpeg's STEP AP214 encoder entirely
in memory. They cut the resulting text halfway through DATA or immediately
before `END-ISO-10303-21;` and check that main's permissive reader retains
recoverable faces. Reader refusals and their recovery advice are covered separately
by the cause-and-line unit test. No fixture file or external design is used.

The Solid Edge incomplete-input tests in `../decode.rs` author their bytes entirely
in memory: prefixes of the compound-file signature and a 512-byte version-3
compound-file header with independently damaged signature, byte order, or sector
size. They contain no native design and use no external fixture.

The SolidWorks incomplete-file tests in `tests/all/decode.rs` cut
`solidworks_cube.sldprt` at several byte counts. Storage-header damage tests use
an authored 512-byte compound header with damaged signature, byte order, or sector
size; the cube now uses a native envelope rather than compound storage. No native
files are added.

The Onshape bundle recovery tests in `src/onshape/tests.rs` build ZIP containers in
memory with an empty JSON manifest or a text attachment, then cut off the archive
or omit the manifest. They use no downloaded documents or CAD geometry.

The incomplete Inventor input regressions in `tests/all/decode.rs` cut
`synthetic_cube.ipt` at several lengths and damage its compound-file byte-order
marker in memory. They use only the generated synthetic fixture listed above;
no additional native files are stored.

### FreeCAD input error containers

`tests/freecad_input_errors.rs` builds ZIP containers and minimal two-object
`Document.xml` content in code. Its present shape is `Box.Shape.brp` from the
CC0 `core_design_product.FCStd` fixture documented above; the second shape is
intentionally absent. The non-ZIP and missing-document inputs are built entirely
in code. No additional CAD files are stored.

The CLI test `empty_and_truncated_inputs_give_recovery_advice` creates zero-byte
files, authored STEP and ZIP header prefixes, an authored OLE signature for `.par`,
and 32-byte prefixes of `solidworks_cube.sldprt` and `synthetic_cube.ipt` above.
These are generated in the test directory; no private designs are used.

The CLI watch inbox lifecycle tests build small OpenSCAD scripts (`cube([2, 3, 4]);`)
and unreadable archive placeholders in temporary directories. These synthetic inputs
exercise settling, renames, deletion, output-name collisions, and Unicode paths.

The `from_solidcraft` tests in `dutchman-gui/src/send_to_app.rs` generate minimal
SolidCraft ZIPs with `container.json` and an empty `document.json`, including a
synthetic future container format, plain text named `.sc`, and Unicode paths.
The desktop interaction tests also generate these minimal containers in code.

The repro JSON golden in `crates/dutchman/tests/golden/repro-anonymous.json` is generated
by `repro::tests::repro_anonymous_json_golden` from `seam_model(1)`: copies of the
synthetic `generated_unit_cube.f3d` with an in-memory periodic NURBS use-curve range
crossing its carrier domain. No private design is used. Version strings alone are
normalized. Refresh with `DUTCHMAN_UPDATE_GOLDEN=1` when running that test.

The contents JSON golden in `crates/dutchman/tests/golden/contents.json` is produced
entirely in code by `contents_json_matches_golden`, using cadmpeg's public
`examples::unit_cube()` with a synthetic body name, parameter, and mapping verdict.
No native design file is used.
Project ZIP path safety tests in `crates/dutchman-web/src/upload.rs` build their ZIPs
in code with `zip::ZipWriter`, using arbitrary entry names and short text payloads.
They contain no CAD designs.

The `convert_all_keeps_flattened_duplicate_names_and_reports_each_output` CLI test
copies `generated_unit_cube.f3d` above unchanged into two temporary subfolders
to exercise colliding output names. No additional CAD fixture is stored.
The convert-all selection examples in `docs/guide.md` are tested in
`crates/dutchman/src/batch.rs` with temporary folders and empty files created
in code. These synthetic path-only inputs are never decoded as CAD files.

`tests/alibre.rs` also truncates in-memory copies of `alibre-cc0/P01a.AD_PRT`
and replaces its header signature with zeros to check incomplete-file messages.
No modified native files are stored.
The `assembly::solidworks` missing-part regression builds minimal synthetic CADIR references
in code and uses empty placeholder paths with a test decoder returning `solidworks_cube.sldprt`.
It adds no native assembly fixture or third-party design.
CATPart recovery tests cut the synthetic `V5_CFV2` signature above at every byte and
replace each header byte with zero in memory. They contain no design data and add no
native files. A complete public CATPart fixture is not present in this worktree.
The incomplete-bundle regression in `tests/onshape.rs` rebuilds the synthetic
`onshape-derived.onshape-bundle` and `onshape-plate-fillet.onshape-bundle` archives
in memory, removing reference members or truncating the root features response.
It uses no external CAD data.
The SolidCraft `end_to_end::step_input_units_keep_their_size_in_mm`
test generates STEP from `cadmpeg_ir::examples::unit_cube()` at runtime. It changes
only synthetic unit declarations to exercise millimeters, meters, conversion-based
inches (25.4 mm), and an unspecified length unit. No external design is used.
The test reads the embedded STEP payload back through cadmpeg and checks its extent
in millimeters, using the example cube's current 10 mm side length. Unit reporting is not asserted until the STEP reader exposes the
declared unit and any default assumption.

The STEP no-shapes conversion regression authors a product and a point
in code and uses a recording writer. It adds no external design or fixture.
STEP length-unit regressions in `dutchman-solidcraft/src/step.rs` build a unit cube
with `cadmpeg_ir::examples::unit_cube()` and cadmpeg's AP214 encoder entirely in
memory. They replace its millimeter declaration with meters or a conversion-based
inch declaration, adding a synthetic millimeter conversion measure. The unmapped
unit case uses an authored context-dependent unit named `workshop_length`.
No external STEP file or design is used.


`../freecad_omissions.rs` builds minimal FreeCAD ZIP documents in memory from
Document.xml strings authored for issue #919. They cover sketch references,
spreadsheet aliases, expressions, and Assembly3/Assembly4 markers. No external
CAD file supplies their contents.

The truncated-script tests in `src/openscad.rs` build synthetic OpenSCAD text inline:
an unclosed module body, an unterminated string, and a call ending after an argument's
equals sign. No external designs or files are used.

The written reproduction-kit privacy test in `crates/dutchman/src/repro/tests.rs` uses
`seam_model`, built from `generated_unit_cube.f3d` with synthetic repeated bodies,
private-name sentinels, and a generated periodic NURBS use-curve. All names, paths,
and dimensions are invented in code; no additional native file is stored.
