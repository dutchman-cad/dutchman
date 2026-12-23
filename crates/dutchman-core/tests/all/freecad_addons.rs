//! Assembly3 and Assembly4 files. We have no file from either add-on:
//! `fixtures/freecad-assembly-addons.py` makes the documents.
#![cfg(feature = "freecad")]
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use dutchman_core::placement::{compose, IDENTITY};
use dutchman_core::{read_in, Assembly, Format, Model, PartSearch, Report};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn converted(path: &Path) -> (Model, Report) {
    let mut report = Report::default();
    let folder = PartSearch::project(path.parent().unwrap());
    let model = read_in(Format::FreeCadDocument, path, &folder, &mut report).unwrap();
    (model, report)
}

/// Each placed component as `outer/inner`, with where its origin and its x axis are in the
/// design, and whether it or anything around it is hidden.
type Placed = (String, [f64; 3], [f64; 3], bool);

fn tree(model: &Model) -> Vec<Placed> {
    fn walk(
        assembly: &Assembly,
        (path, world, hidden): (&str, &[[f64; 4]; 3], bool),
        out: &mut Vec<Placed>,
    ) {
        for placement in &assembly.placements {
            let part = &assembly.parts[placement.part];
            let path = format!("{path}/{}", part.name);
            let world = compose(world, &placement.transform);
            let round = |v: f64| (v * 1e6).round() / 1e6 + 0.0;
            let hidden = hidden || placement.hidden;
            out.push((
                path.trim_start_matches('/').to_owned(),
                [0, 1, 2].map(|row| round(world[row][3])),
                [0, 1, 2].map(|row| round(world[row][0])),
                hidden,
            ));
            if let Some(inner) = &part.assembly {
                walk(inner, (&path, &world, hidden), out);
            }
        }
    }
    let mut out = Vec::new();
    walk(
        model.assembly.as_ref().unwrap(),
        ("", &IDENTITY, false),
        &mut out,
    );
    out
}

fn expect(rows: &[(&str, [f64; 3], [f64; 3], bool)]) -> Vec<Placed> {
    rows.iter()
        .map(|(path, at, x, hidden)| ((*path).to_owned(), *at, *x, *hidden))
        .collect()
}

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];

#[test]
fn assembly3_containers_keep_their_parts_nesting_and_positions() {
    let (model, _) = converted(&fixture("freecad-assembly3.FCStd"));
    assert_eq!(
        tree(&model),
        expect(&[
            ("Assembly", [100.0, 0.0, 0.0], X, false),
            ("Assembly/Plate", [100.0, 0.0, 0.0], X, false),
            ("Assembly/Pin", [110.0, 5.0, 5.0], X, false),
            ("Assembly/Pin", [130.0, 5.0, 5.0], Y, true),
            ("Assembly/Lid", [100.0, 0.0, 35.0], Y, false),
            // One, two, and three millimeters along the turned axes of the lid.
            ("Assembly/Lid/Cap", [98.0, 1.0, 38.0], Y, false),
        ])
    );
    let top = &model.assembly.as_ref().unwrap().parts[0];
    let inside = top.assembly.as_ref().unwrap();
    assert_eq!(inside.parts.len(), 3, "the pin is one part, used twice");
    assert_eq!(inside.placements[1].part, inside.placements[2].part);
    for part in &inside.parts {
        if part.assembly.is_none() {
            assert_eq!(part.ir.geometry.bodies.len(), 1, "{}", part.name);
        }
    }
}

#[test]
fn assembly3_constraints_are_named() {
    let (_, report) = converted(&fixture("freecad-assembly3.FCStd"));
    let named: Vec<_> = report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some("freecad/assembly-workbench"))
        .map(|loss| loss.subject.as_str())
        .collect();
    assert_eq!(named, ["Seat"]);
}

#[test]
fn assembly4_links_place_each_part_once_and_hidden_ones_hidden() {
    let (model, report) = converted(&fixture("freecad-assembly4.FCStd"));
    assert_eq!(
        tree(&model),
        expect(&[
            ("Assembly", [0.0, 0.0, 0.0], X, false),
            ("Assembly/Plate", [0.0, 0.0, 0.0], X, false),
            ("Assembly/Plate/PlateSolid", [0.0, 0.0, 0.0], X, false),
            ("Assembly/Pin", [10.0, 5.0, 5.0], X, false),
            ("Assembly/Pin/PinSolid", [10.0, 5.0, 5.0], X, false),
            ("Assembly/Pin", [30.0, 5.0, 5.0], Y, true),
            ("Assembly/Pin/PinSolid", [30.0, 5.0, 5.0], Y, true),
            ("Assembly/Lid", [0.0, 0.0, 35.0], Y, false),
            ("Assembly/Lid/Cap", [-2.0, 1.0, 38.0], Y, false),
            ("Assembly/Lid/Cap/CapSolid", [-2.0, 1.0, 38.0], Y, false),
        ])
    );
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.detail.contains("4 hidden original part(s)")));
}

fn joints(assembly: &Assembly) -> usize {
    assembly.joints.len()
        + assembly
            .parts
            .iter()
            .filter_map(|part| part.assembly.as_ref())
            .map(joints)
            .sum::<usize>()
}

#[test]
fn assembly4_attachments_that_hold_are_rigid_and_the_moved_one_is_named() {
    let (model, report) = converted(&fixture("freecad-assembly4.FCStd"));
    let assembly = model.assembly.as_ref().unwrap();
    // The plate, the lid, and the cap to their assemblies, and the first pin to the plate.
    assert_eq!(joints(assembly), 4, "{:?}", assembly.joint_notes);
    assert!(assembly.joints.iter().all(|joint| !joint.conflicting));
    let named: Vec<_> = report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some("freecad/assembly-workbench"))
        .map(|loss| (loss.subject.as_str(), loss.detail.as_str()))
        .collect();
    assert_eq!(named.len(), 1, "{named:?}");
    assert_eq!(named[0].0, "Pin_2");
    assert!(named[0].1.contains("LCS_Pin"), "{named:?}");
}

/// A copy of a fixture whose `Document.xml` has `old` replaced by `new`.
fn changed(name: &str, changes: &[(&str, &str)], to: &Path) {
    let input = std::fs::File::open(fixture(name)).unwrap();
    let mut archive = zip::ZipArchive::new(input).unwrap();
    let mut writer = zip::ZipWriter::new(std::fs::File::create(to).unwrap());
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let entry_name = entry.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if entry_name == "Document.xml" {
            let mut text = String::from_utf8(bytes).unwrap();
            for (old, new) in changes {
                assert!(text.contains(old), "{old}");
                text = text.replace(old, new);
            }
            bytes = text.into_bytes();
        }
        writer
            .start_file(entry_name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&bytes).unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn a_part_in_a_file_that_is_not_there_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assembly.FCStd");
    changed(
        "freecad-assembly3.FCStd",
        &[(
            "<XLink file=\"\" stamp=\"\" name=\"Pin\"",
            "<XLink file=\"pin-elsewhere.FCStd\" stamp=\"\" name=\"Pin\"",
        )],
        &path,
    );
    let (model, report) = converted(&path);
    let completeness = model.assembly.as_ref().unwrap().completeness();
    assert_eq!(
        completeness
            .left_out
            .iter()
            .filter(|left| left.file.as_deref() == Some("pin-elsewhere.FCStd"))
            .map(|left| left.count)
            .sum::<u64>(),
        2,
        "{:?}",
        completeness.left_out
    );
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.to_string().contains("pin-elsewhere.FCStd")));
    // The parts that are there stay in their containers.
    let paths: Vec<_> = tree(&model).into_iter().map(|row| row.0).collect();
    assert!(paths.contains(&"Assembly/Plate".to_owned()), "{paths:?}");
    assert!(paths.contains(&"Assembly/Lid/Cap".to_owned()), "{paths:?}");
}

#[test]
fn containers_that_hold_each_other_are_named_and_the_parts_still_convert() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assembly.FCStd");
    // The lid lists the assembly that holds it, in place of its cap.
    changed(
        "freecad-assembly3.FCStd",
        &[("<Link value=\"Cap\"/>", "<Link value=\"Assembly\"/>")],
        &path,
    );
    let (_, report) = converted(&path);
    assert!(
        report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("holds itself")),
        "{:?}",
        report.losses()
    );
}

/// How many bodies the converted design shows.
fn shown_bodies(model: &Model) -> usize {
    fn walk(assembly: &Assembly) -> usize {
        assembly
            .placements
            .iter()
            .filter(|placement| !placement.hidden)
            .map(|placement| {
                let part = &assembly.parts[placement.part];
                part.ir.geometry.bodies.len() + part.assembly.as_ref().map_or(0, walk)
            })
            .sum()
    }
    model
        .assembly
        .as_ref()
        .map_or(model.ir.geometry.bodies.len(), walk)
}

/// The report names why the containers of `name` were not followed.
fn assert_not_applied(report: &Report, name: &str) {
    let why = format!("because {name} stores a shape of its own");
    assert!(
        report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains(&why)),
        "{:?}",
        report.losses()
    );
}

#[test]
fn an_assembly_with_a_shape_of_its_own_keeps_hidden_parts_hidden() {
    let (model, report) = converted(&fixture("freecad-assembly3-shaped.FCStd"));
    assert_not_applied(&report, "Assembly");
    // The compound the assembly stores is all that FreeCAD's visibility shows.
    assert_eq!(shown_bodies(&model), 1, "{:?}", report.losses());
}

#[test]
fn a_shaped_assembly_used_through_a_link_is_not_written_twice() {
    let (model, report) = converted(&fixture("freecad-assembly3-linked.FCStd"));
    assert_not_applied(&report, "Lid");
    if let Some(assembly) = &model.assembly {
        assert!(assembly.parts.iter().all(|part| part.assembly.is_none()));
    }
}

#[test]
fn an_ordinary_draft_link_array_is_not_taken_for_an_assembly() {
    let (model, report) = converted(&fixture("freecad-draft-link-array.FCStd"));
    assert!(
        !report.losses().iter().any(|loss| {
            loss.code.as_deref() == Some("freecad/assembly-workbench") || loss.subject == "assembly"
        }),
        "{:?}",
        report.losses()
    );
    let assembly = model.assembly.as_ref().unwrap();
    // The array's three elements and the peg stay at the top, in no component of the array.
    assert_eq!(assembly.placements.len(), 4);
    assert!(assembly.parts.iter().all(|part| part.assembly.is_none()));
}

#[test]
fn a_part_listed_many_times_has_short_identities() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("assembly.FCStd");
    let repeated = format!(
        "<Link value=\"Lid\"/>{}",
        "<Link value=\"Plate\"/>".repeat(499)
    );
    changed(
        "freecad-assembly3.FCStd",
        &[
            ("<LinkList count=\"4\">", "<LinkList count=\"503\">"),
            ("<Link value=\"Lid\"/>", &repeated),
        ],
        &path,
    );
    let (model, _) = converted(&path);
    let occurrences = &model.ir.model.occurrences;
    assert!(occurrences.len() > 500, "{}", occurrences.len());
    assert!(occurrences.iter().all(|row| row.id.as_str().len() < 200));
    let plates = tree(&model)
        .into_iter()
        .filter(|row| row.0 == "Assembly/Plate")
        .count();
    assert_eq!(plates, 500);
}
