#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
//! Synthetic Creo assemblies: cadmpeg's own product records, and component lists written as
//! `docs/formats/creo_prt.md` section 9 describes them. No Creo file is read here.
use super::*;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;
use std::cell::RefCell;

use ProductDefinitionKind::{Assembly as Asm, Part};

const IN_PLACE: Placement3x4 = IDENTITY;

/// A quarter turn about z, then a move to `at`.
fn turned(at: [f64; 3]) -> Placement3x4 {
    [
        [0.0, -1.0, 0.0, at[0]],
        [1.0, 0.0, 0.0, at[1]],
        [0.0, 0.0, 1.0, at[2]],
    ]
}

fn moved(at: [f64; 3]) -> Placement3x4 {
    let mut out = IDENTITY;
    for (row, value) in out.iter_mut().zip(at) {
        row[3] = value;
    }
    out
}

/// One row of a component list, as cadmpeg states it.
struct Row {
    name: &'static str,
    kind: Option<ProductDefinitionKind>,
    at: Placement3x4,
    version: Option<&'static str>,
    family_version: bool,
}

fn row(name: &'static str, kind: ProductDefinitionKind, at: Placement3x4) -> Row {
    Row {
        name,
        kind: Some(kind),
        at,
        version: None,
        family_version: false,
    }
}

/// The document cadmpeg makes of a Creo assembly that lists `rows`.
fn listed_assembly(rows: &[Row]) -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let id = |key: &str| {
        ProductDefinitionId::try_from(format!("creo:model:product_definition#{key}")).unwrap()
    };
    let mut root = ProductDefinition::root(id("root"), ExternalDocument::default());
    root.kind = Some(Asm);
    let mut definitions = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        // The rows of one model share its definition.
        let first = rows
            .iter()
            .position(|other| other.name == row.name && other.kind == row.kind)
            .unwrap();
        let prototype = id(&format!("member-{first}"));
        if first == index {
            let mut document = ExternalDocument::default().with_object(row.name);
            document.version = row
                .version
                .and_then(|version| cadmpeg_core::text::NonBlankString::new(version.to_owned()));
            let mut definition =
                ProductDefinition::new(prototype.clone(), Storage::External(document));
            definition.source_name = Some(row.name.to_owned());
            definition.kind = row.kind;
            definition.unstated = row.family_version.then_some(Unstated::Members);
            definitions.push(definition);
        }
        let occurrence =
            OccurrenceId::try_from(format!("creo:model:occurrence#member-{index}")).unwrap();
        let mut placed = Occurrence::new(
            occurrence.clone(),
            prototype,
            Some(Transform::affine(row.at).unwrap()),
        );
        placed.name = Some(row.name.to_owned());
        ir.model.occurrences.push(placed);
        root.occurrences.push(occurrence);
    }
    ir.model.product_definitions.push(root);
    ir.model.product_definitions.extend(definitions);
    ir
}

fn cube() -> Model {
    crate::read(
        Format::InventorPart,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/synthetic_cube.ipt"),
        &mut Report::default(),
    )
    .unwrap()
}

/// A folder of placeholder files, the component list of each assembly in it by its lower-case
/// name without the save number, and the files decoded so far.
struct Folder {
    dir: tempfile::TempDir,
    cube: Model,
    assemblies: BTreeMap<&'static str, Vec<Row>>,
    decoded: RefCell<Vec<String>>,
}

impl Folder {
    fn new(files: &[&str], assemblies: Vec<(&'static str, Vec<Row>)>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for file in files {
            let path = dir.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
        Folder {
            dir,
            cube: cube(),
            assemblies: assemblies.into_iter().collect(),
            decoded: RefCell::default(),
        }
    }

    fn decode(&self, format: Format, path: &Path) -> Result<Model, Error> {
        let file = path.file_name().unwrap().to_string_lossy().into_owned();
        self.decoded.borrow_mut().push(file.clone());
        let mut model = self.cube.clone();
        model.name.clone_from(&file);
        model.source_file = Some(file.clone());
        if format == Format::CreoAssembly {
            let name = Format::part_revision(path)
                .map_or_else(|| path.to_path_buf(), |(part, _)| part)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_lowercase();
            model.ir = listed_assembly(&self.assemblies[name.as_str()]);
        } else {
            assert_eq!(format, Format::CreoPart, "{file}");
        }
        Ok(model)
    }

    fn read(&self, file: &str, report: &mut Report) -> Result<Model, Error> {
        read(
            Format::CreoAssembly,
            &self.dir.path().join(file),
            report,
            &|format, path, _| self.decode(format, path),
            &Finder::new(&PartSearch::project(self.dir.path())),
            &mut Vec::new(),
        )
    }
}

fn dropped(report: &Report) -> Vec<(String, String)> {
    report
        .losses()
        .iter()
        .filter(|loss| loss.severity == Severity::Dropped)
        .map(|loss| (loss.subject.clone(), loss.detail.clone()))
        .collect()
}

#[test]
fn parts_nested_assemblies_missing_files_and_cycles() {
    let folder = Folder::new(
        &[
            "top.asm.2",
            "arm.ASM.3",
            "bracket.prt.2",
            "BRACKET.PRT.10",
            "bracket.prt",
            "Pin.prt",
        ],
        vec![
            (
                "top.asm",
                vec![
                    row("BRACKET", Part, moved([340.0, 408.0, 0.0])),
                    row("BRACKET", Part, turned([-355.0, 2.5, 619.0])),
                    row("ARM", Asm, turned([100.0, 0.0, 0.0])),
                    row("GASKET", Part, IN_PLACE),
                ],
            ),
            (
                "arm.asm",
                vec![
                    row("PIN", Part, moved([10.0, 0.0, 5.0])),
                    row("TOP", Asm, IN_PLACE),
                ],
            ),
        ],
    );
    let mut report = Report::default();
    let assembly = folder
        .read("top.asm.2", &mut report)
        .unwrap()
        .assembly
        .unwrap();

    // The highest save number, once however often it is placed; 10 is above 2.
    let decoded = folder.decoded.borrow();
    assert_eq!(
        decoded.iter().filter(|f| f.contains("PRT.10")).count(),
        1,
        "{decoded:?}"
    );
    assert!(!decoded.iter().any(|f| f.starts_with("bracket.prt")));

    let names: Vec<_> = assembly.parts.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["BRACKET", "ARM"]);
    let placed: Vec<_> = assembly
        .placements
        .iter()
        .map(|p| (p.name.as_deref().unwrap(), p.part, p.transform))
        .collect();
    assert_eq!(
        placed,
        [
            ("BRACKET", 0, moved([340.0, 408.0, 0.0])),
            ("BRACKET", 0, turned([-355.0, 2.5, 619.0])),
            ("ARM", 1, turned([100.0, 0.0, 0.0])),
        ]
    );
    // The pin at (10, 0, 5) in the arm: a quarter turn puts x on y, then the arm's 100 in x.
    let arm = assembly.parts[1].assembly.as_ref().unwrap();
    assert_eq!(arm.placements.len(), 1);
    assert_eq!(arm.parts[0].name, "PIN");
    let pin = compose(
        &assembly.placements[2].transform,
        &arm.placements[0].transform,
    );
    assert_eq!(pin.map(|row| row[3]), [100.0, 10.0, 5.0]);

    let losses = dropped(&report);
    assert!(
        losses.iter().any(|(subject, detail)| {
            subject == "occurrence \"GASKET\"" && detail.starts_with("GASKET.prt: not found")
        }),
        "{losses:?}"
    );
    assert!(
        losses
            .iter()
            .any(|(_, detail)| detail.contains("places itself through its sub-assemblies")),
        "{losses:?}"
    );
    let counts = assembly.completeness();
    assert_eq!((counts.placed, counts.left_out_count()), (4, 2));
    assert!(counts
        .left_out
        .iter()
        .any(|group| group.file.as_deref() == Some("GASKET.prt")));
}

#[test]
fn a_named_save_and_the_nearest_folder_are_used() {
    let mut old = row("PLATE", Part, IN_PLACE);
    old.version = Some("2");
    let folder = Folder::new(
        &[
            "work/top.asm",
            "work/plate.prt.2",
            "work/plate.prt.3",
            "parts/bolt.prt.4",
            "parts/bolt.prt.5",
            "parts/bolt.prt.x",
            "parts/bolt_long.prt.9",
        ],
        vec![(
            "top.asm",
            vec![old, row("BOLT", Part, moved([1.0, 2.0, 3.0]))],
        )],
    );
    let mut report = Report::default();
    folder.read("work/top.asm", &mut report).unwrap();
    assert_eq!(
        *folder.decoded.borrow(),
        ["top.asm", "plate.prt.2", "bolt.prt.5"]
    );
    assert!(
        !report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("files in the project have this name")),
        "saves of one file are not several files: {report:?}"
    );
}

#[test]
fn positions_that_are_not_rigid_and_family_versions_are_left_out() {
    let mut scaled = moved([5.0, 0.0, 0.0]);
    scaled[0][0] = 2.0;
    let mut mirrored = IDENTITY;
    mirrored[2][2] = -1.0;
    let mut version = row("BOLT_M8", Part, IN_PLACE);
    version.family_version = true;
    let mut unknown = row("SKETCH", Part, IN_PLACE);
    unknown.kind = None;
    let folder = Folder::new(
        &["top.asm", "plate.prt", "lid.prt", "foot.prt"],
        vec![(
            "top.asm",
            vec![
                row("PLATE", Part, scaled),
                row("LID", Part, mirrored),
                version,
                unknown,
                row("FOOT", Part, moved([7.0, 0.0, 0.0])),
            ],
        )],
    );
    let mut report = Report::default();
    let assembly = folder
        .read("top.asm", &mut report)
        .unwrap()
        .assembly
        .unwrap();
    assert_eq!(assembly.placements.len(), 1);
    assert_eq!(assembly.placements[0].transform, moved([7.0, 0.0, 0.0]));
    assert_eq!(assembly.completeness().left_out_count(), 4);
    let losses = dropped(&report);
    for (name, reason) in [
        ("PLATE", "not a rotation and a translation"),
        ("LID", "not a rotation and a translation"),
        ("BOLT_M8", "family table is not supported yet"),
        ("SKETCH", "this type of component is not supported yet"),
    ] {
        assert!(
            losses.iter().any(|(subject, detail)| {
                *subject == format!("occurrence \"{name}\"") && detail.contains(reason)
            }),
            "{name}: {losses:?}"
        );
    }
}

#[test]
fn an_assembly_with_no_components_is_empty() {
    let folder = Folder::new(&["top.asm"], vec![("top.asm", Vec::new())]);
    let mut report = Report::default();
    let model = folder.read("top.asm", &mut report).unwrap();
    assert!(model.assembly.unwrap().placements.is_empty());
    assert!(report
        .losses()
        .iter()
        .all(|loss| !loss.detail.contains("Inventor")));
}

/// A component list row for [`written`]: number, type byte, name, family name, frame.
type WrittenRow<'a> = (u8, u8, &'a str, &'a str, [f64; 12]);

/// A minimal Creo assembly file with one component list, laid out as section 9 of cadmpeg's
/// `creo_prt.md` states and framed as the builder of cadmpeg's public test suite does.
/// `unit` is the file's unit system: `3` is millimeters, `6` is inches.
fn written(unit: u8, declared: u8, rows: &[WrittenRow]) -> Vec<u8> {
    let slots = |values: &[f64]| -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| std::iter::once(0xed).chain(value.to_be_bytes()))
            .collect()
    };
    let mut list = b"\xe0\x00Sld_NeutAssem\0\xe3\xe0\x00members\0\xf1\xf8".to_vec();
    list.push(declared);
    list.extend(b"\xf7\x44\xfb\xe3");
    for (index, (number, kind, name, family, frame)) in rows.iter().enumerate() {
        if index == 0 {
            list.extend(b"\xe0\x01id\0");
            list.push(*number);
            list.extend(b"\xe0\x01type\0");
            list.push(*kind);
            for (field, text) in [("name", name), ("family_name", family)] {
                list.extend(b"\xe0\x0a");
                list.extend(format!("{field}\0{text}\0").as_bytes());
            }
            for (field, values) in ["e1", "e2", "e3", "origin"].iter().zip(frame.chunks(3)) {
                list.extend(b"\xe0\x02");
                list.extend(format!("{field}\0").as_bytes());
                list.extend(b"\xf8\x03");
                list.extend(slots(values));
            }
        } else {
            list.extend([*number, *kind]);
            list.extend(format!("{name}\0{family}\0").as_bytes());
            list.extend(slots(frame));
        }
        list.push(if index + 1 == rows.len() { 0xf4 } else { 0xe3 });
    }
    list.push(0x04);
    let mut units = b"_principal_sys_units_id\0".to_vec();
    units.push(b'0' + unit);
    let mut out = b"#UGC:2 ASSEMBLY 2562 2120\n#-END_OF_UGC_HEADER\n#UGC_TOC\ntoc entry line\n#END_OF_TOC_HEADER\n".to_vec();
    for (name, payload) in [
        ("BasBasData", b"\xe0\x0amodel_name\0TOP\0".to_vec()),
        ("VisibGeom", units),
        ("NeuAsmSld", list),
    ] {
        out.extend(format!("#\n#{name}\n").as_bytes());
        out.extend(payload);
    }
    out
}

/// The twelve numbers of a row that turns nothing: the axes, then the origin.
fn unturned(at: [f64; 3]) -> [f64; 12] {
    let [x, y, z] = at;
    [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, x, y, z]
}

/// Reads `bytes` as the assembly `top.asm` through cadmpeg, beside a cube named `bracket.prt`.
fn read_written(bytes: &[u8], report: &mut Report) -> Result<Model, Error> {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().join("top.asm");
    std::fs::write(&top, bytes).unwrap();
    std::fs::write(dir.path().join("bracket.prt.1"), b"").unwrap();
    assert_eq!(Format::from_path(&top), Some(Format::CreoAssembly));
    let part = cube();
    read(
        Format::CreoAssembly,
        &top,
        report,
        &|format, path, report| match format {
            Format::CreoAssembly => {
                crate::decode::decode_with_progress(format, path, bytes, report, None)
            }
            _ => Ok(part.clone()),
        },
        &Finder::new(&PartSearch::project(dir.path())),
        &mut Vec::new(),
    )
}

#[test]
fn the_assemblys_own_unit_sets_its_positions() {
    // The part keeps the size its own file gives it; only the positions are in inches.
    for (unit, scale) in [(3, 1.0), (6, 25.4)] {
        let bytes = written(
            unit,
            2,
            &[
                (42, 2, "BRACKET", "BRACKET", unturned([1.0, 2.0, 0.0])),
                (43, 2, "BRACKET", "BRACKET", unturned([0.0, 0.0, -4.0])),
            ],
        );
        let mut report = Report::default();
        let assembly = read_written(&bytes, &mut report).unwrap().assembly.unwrap();
        assert_eq!(assembly.parts.len(), 1);
        let origins: Vec<_> = assembly
            .placements
            .iter()
            .map(|p| p.transform.map(|row| row[3]))
            .collect();
        for (found, expected) in origins.iter().zip([[1.0, 2.0, 0.0], [0.0, 0.0, -4.0]]) {
            for (found, expected) in found.iter().zip(expected) {
                assert!(
                    (found - expected * scale).abs() < 1e-9,
                    "{unit}: {origins:?}"
                );
            }
        }
        assert_eq!(assembly.completeness().left_out_count(), 0, "{report:?}");
    }
}

#[test]
fn refused_and_missing_rows_are_counted_and_the_rest_converts() {
    let mut scaled = unturned([1.0, 0.0, 0.0]);
    scaled[0] = 2.0;
    let bytes = written(
        3,
        3,
        &[
            (42, 2, "BRACKET", "BRACKET", unturned([9.0, 0.0, 0.0])),
            (43, 2, "BRACKET", "BRACKET", scaled),
        ],
    );
    let mut report = Report::default();
    let assembly = read_written(&bytes, &mut report).unwrap().assembly.unwrap();
    assert_eq!(assembly.placements.len(), 1);
    assert_eq!(assembly.completeness().left_out_count(), 2, "{report:?}");
    for (code, subject) in [(NOT_RIGID, "component 43"), (UNREAD, "assembly")] {
        assert!(
            report
                .losses()
                .iter()
                .any(|loss| loss.code.as_deref() == Some(code) && loss.subject == subject),
            "{code}: {report:?}"
        );
    }
}

#[test]
fn a_list_that_is_not_there_is_refused_rather_than_written_empty() {
    let mut bytes = written(3, 0, &[]);
    let at = bytes
        .windows(9)
        .position(|window| window == b"NeuAsmSld")
        .unwrap();
    bytes.truncate(at - 3);
    let error = read_written(&bytes, &mut Report::default()).unwrap_err();
    assert!(
        error.to_string().contains("components could not be read"),
        "{error}"
    );
}

#[test]
fn missing_rows_come_from_the_counts_in_the_note() {
    for (detail, missing) in [
        (
            "component table at offset 9 declares 5 rows; 3 rows decoded before offset 80: x",
            2,
        ),
        (
            "component table at offset 9 declares 1 row; 2 rows decoded before offset 80: x",
            0,
        ),
        (
            "the header declares an assembly, but no section holds a component table; none",
            0,
        ),
        ("no counts", 0),
    ] {
        assert_eq!(missing_rows(detail), missing, "{detail}");
    }
}
