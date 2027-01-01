//! The refusal of an assembly whose part files are missing and which holds nothing without
//! them: written out, it would be a finished-looking design with nothing in it.

use std::collections::BTreeSet;

use super::{nothing_placed, Assembly, LeftOut, MAX_DEPTH};
use crate::{Error, Format, Loss, Model, Report, Severity};

/// How many missing files the refusal names before it says there are more.
const NAMED: usize = 3;

/// The refusal that names the part files in `missing`.
pub(super) fn none_found(missing: &BTreeSet<&str>) -> Error {
    let named: Vec<&str> = missing.iter().copied().take(NAMED).collect();
    Error::Assembly(format!(
        "none of the assembly's parts could be found or read ({}{}); if they are elsewhere, \
         give the project folder that holds them",
        named.join(", "),
        if missing.len() > named.len() {
            ", ..."
        } else {
            ""
        }
    ))
}

/// What `report` says of a body, a component, or a history in the source of `model` that was not
/// read. It holds only for a design without any shape: in others, the loss can be of anything.
#[must_use]
pub fn unread_content<'a>(model: &Model, report: &'a Report) -> Option<&'a Loss> {
    let format = model
        .source_file
        .as_deref()
        .and_then(|file| Format::from_path(std::path::Path::new(file)));
    let assembly = format.is_none_or(Format::is_assembly);
    report
        .losses()
        .iter()
        .find(|loss| may_hide_content(assembly, loss))
}

/// Whether `loss` can mean that a body or a component of the source was not read. An `assembly`
/// file, which keeps its parts in other files, can say that it holds no geometry of its own, so
/// there only what was dropped counts, and a history that failed its checks.
fn may_hide_content(assembly: bool, loss: &Loss) -> bool {
    let code = loss.code.as_deref().unwrap_or_default();
    // These are about spreadsheets, expressions and machining, not about a shape.
    if code != crate::report::SHAPE_MISSING
        && (code.starts_with("freecad/") || code == "f3d/cam-not-converted")
    {
        return false;
    }
    let shape = code
        .split_once('/')
        .is_some_and(|(_, kind)| kind.starts_with("geometry.") || kind.starts_with("topology."));
    loss.severity == Severity::Dropped
        || code == crate::report::HISTORY_LEFT_OUT
        || (loss.severity == Severity::Degraded && shape && !assembly)
}

/// Refuses `model`, read with the parts it places, when nothing is left to write and a part is
/// missing or something in the source was not read. Every format and every output passes here,
/// between reading and writing. A design that is empty in its source too is left alone, and so
/// is an assembly of which one part holds bodies or sketches.
pub(crate) fn refuse_without_parts(
    format: Format,
    model: &Model,
    report: &Report,
) -> Result<(), Error> {
    if holds_something(model, 0) {
        return Ok(());
    }
    let mut left_out = Vec::new();
    if let Some(assembly) = &model.assembly {
        collect_left_out(assembly, &mut left_out, 0);
    }
    let mut missing: BTreeSet<&str> = report.missing_parts().iter().map(String::as_str).collect();
    missing.extend(left_out.iter().filter_map(|left| left.file.as_deref()));
    if !missing.is_empty() {
        return Err(none_found(&missing));
    }
    // An Onshape bundle holds its parts in studios, not files: each left out is one it lacks.
    if format == Format::OnshapeBundle && !left_out.is_empty() {
        return Err(nothing_placed(&left_out));
    }
    let design = &model.ir.design;
    let only_parameters = design.features.is_empty() && !design.parameters.is_empty();
    // A design's own sketches are still written, and the writer refuses a part without geometry.
    if !design.sketches.is_empty() || (model.assembly.is_none() && !only_parameters) {
        return Ok(());
    }
    // A linked design that isn't there keeps its place, and the result says it is incomplete.
    if report.missing_links().is_some()
        || crate::parts::empty_parts(model)
            .iter()
            .any(|part| part.cause == crate::parts::EmptyCause::UnresolvedLink)
    {
        return Ok(());
    }
    if !left_out.is_empty() {
        return Err(nothing_placed(&left_out));
    }
    match report
        .losses()
        .iter()
        .find(|loss| may_hide_content(format.is_assembly(), loss))
    {
        Some(loss) => Err(Error::Assembly(format!(
            "nothing in it could be converted, and part of it could not be read: {}. Dutchman \
             does not write an empty design. Export a STEP file from the source program and \
             convert that instead",
            loss.detail.trim().trim_end_matches('.')
        ))),
        None => Ok(()),
    }
}

/// Whether `model`, or a part it places, has a body, a mesh or a sketch to write. The sketches
/// of an assembly's own file don't count: its parts are what it is made of.
fn holds_something(model: &Model, depth: usize) -> bool {
    if !model.ir.geometry.bodies.is_empty()
        || !model.ir.model.tessellations.is_empty()
        || model.source_step.is_some()
        || model.openscad.is_some()
    {
        return true;
    }
    match &model.assembly {
        Some(assembly) => {
            depth < MAX_DEPTH
                && assembly
                    .parts
                    .iter()
                    .any(|part| holds_something(part, depth + 1))
        }
        None => !model.ir.design.sketches.is_empty(),
    }
}

fn collect_left_out(assembly: &Assembly, left_out: &mut Vec<LeftOut>, depth: usize) {
    left_out.extend(assembly.left_out.iter().cloned());
    if depth >= MAX_DEPTH {
        return;
    }
    for part in &assembly.parts {
        if let Some(sub) = &part.assembly {
            collect_left_out(sub, left_out, depth + 1);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::{Placement, Stage};

    fn cube() -> Model {
        let mut model = crate::read(
            Format::FusionArchive,
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/generated_unit_cube.f3d"),
            &mut Report::default(),
        )
        .unwrap();
        model.assembly = None;
        model
    }

    fn empty() -> Model {
        let mut model = cube();
        *model.ir = cadmpeg_ir::CadIr::empty();
        model
    }

    /// An assembly placing `parts` once each, with the files in `missing` left out.
    fn assembly(parts: Vec<Model>, missing: &[&str]) -> Model {
        let placements = (0..parts.len())
            .map(|part| Placement {
                name: None,
                part,
                transform: crate::placement::IDENTITY,
                hidden: false,
                unproven: false,
            })
            .collect();
        let mut model = empty();
        model.assembly = Some(Assembly {
            own_part: None,
            parts: parts.into(),
            placements,
            joints: Vec::new(),
            left_out: missing
                .iter()
                .map(|file| LeftOut {
                    part_without_file: None,
                    name: None,
                    file: Some((*file).to_owned()),
                    reason: format!("{file}: not found"),
                    stage: Stage::Input,
                })
                .collect(),
            held: Vec::new(),
            joint_notes: Vec::new(),
            recorded_joints: Vec::new(),
            stored_placements: Vec::new(),
            identities: Vec::new(),
            definitions: Vec::new(),
        });
        model
    }

    fn check(model: &Model, report: &Report) -> Result<(), String> {
        refuse_without_parts(Format::FreeCadDocument, model, report).map_err(|e| e.to_string())
    }

    #[test]
    fn an_assembly_with_every_part_missing_is_refused() {
        // The parts are left out inside a container that is itself placed.
        let container = assembly(Vec::new(), &["b.FCStd", "a.FCStd", "c.FCStd", "d.FCStd"]);
        let why = check(&assembly(vec![container], &[]), &Report::default()).unwrap_err();
        assert!(
            why.contains(
                "none of the assembly's parts could be found or read \
                 (a.FCStd, b.FCStd, c.FCStd, ...)"
            ),
            "{why}"
        );
    }

    #[test]
    fn placements_kept_empty_for_missing_files_are_refused() {
        let mut report = Report::default();
        report.record_missing_part("gone.par");
        let why = check(&assembly(vec![empty()], &[]), &report).unwrap_err();
        assert!(why.contains("(gone.par)"), "{why}");
    }

    #[test]
    fn one_part_of_two_converts() {
        let model = assembly(vec![cube()], &["gone.FCStd"]);
        assert_eq!(check(&model, &Report::default()), Ok(()));
    }

    #[test]
    fn placed_parts_that_are_all_empty_are_refused_when_something_was_not_read() {
        let model = assembly(vec![empty()], &[]);
        let with = |format, severity, code: &str| {
            let mut report = Report::default();
            report.push_coded(severity, "decode", code, "a shape is damaged.");
            refuse_without_parts(format, &model, &report).map_err(|error| error.to_string())
        };
        let why = with(
            Format::EdrawingsAssembly,
            Severity::Dropped,
            "decode/record.undecoded",
        )
        .unwrap_err();
        assert!(
            why.contains("not be read: a shape is damaged. Dutchman"),
            "{why}"
        );
        assert!(why.contains("does not write an empty design"), "{why}");
        let geometry = "rhino/geometry.unread";
        assert!(with(Format::Rhino, Severity::Degraded, geometry).is_err());
        let shown = crate::report::SHAPE_MISSING;
        assert!(with(Format::FreeCadDocument, Severity::Dropped, shown).is_err());
        // An assembly file has no geometry of its own to read.
        let own = "sldprt/geometry.other";
        assert!(with(Format::SolidWorksAssembly, Severity::Degraded, own).is_ok());
        // The sketches and steps of a part are gone with its history.
        let history = crate::report::HISTORY_LEFT_OUT;
        assert!(with(Format::InventorAssembly, Severity::Degraded, history).is_err());
        // Neither notes about other things nor smaller ones say that a shape is missing.
        for (severity, code) in [
            (Severity::Dropped, "freecad/spreadsheet-layout"),
            (Severity::Dropped, "f3d/cam-not-converted"),
            (Severity::Degraded, "f3d/material.other"),
            (Severity::Info, geometry),
        ] {
            assert!(
                with(Format::FusionArchive, severity, code).is_ok(),
                "{code}"
            );
        }
    }

    #[test]
    fn unread_content_follows_the_kind_of_the_source_file() {
        let mut report = Report::default();
        let face = "sldprt/geometry.other";
        report.push_coded(Severity::Degraded, "decode", face, "a face");
        let mut model = empty();
        for (file, unread) in [
            (Some("block.sldprt"), true),
            (Some("pair.sldasm"), false),
            (None, false),
        ] {
            model.source_file = file.map(str::to_owned);
            let found = unread_content(&model, &report).is_some();
            assert_eq!(found, unread, "{file:?}");
        }
        report.push(Severity::Dropped, "decode", "a record");
        assert_eq!(unread_content(&model, &report).unwrap().detail, "a record");
    }

    #[test]
    fn empty_places_of_linked_designs_are_kept() {
        let mut report = Report::default();
        report.push(Severity::Dropped, "Lid", "the linked design is not there");
        report.record_missing_links(&["Lid".to_owned()]);
        assert_eq!(check(&assembly(vec![empty()], &[]), &report), Ok(()));
    }

    #[test]
    fn an_empty_part_does_not_stand_in_for_parts_left_out_without_a_file() {
        let mut model = assembly(vec![empty()], &["lid"]);
        model.assembly.as_mut().unwrap().left_out[0].file = None;
        let why = check(&model, &Report::default()).unwrap_err();
        assert!(why.contains("none of the assembly's parts"), "{why}");
    }

    #[test]
    fn a_design_empty_with_nothing_missing_is_left_alone() {
        assert_eq!(check(&empty(), &Report::default()), Ok(()));
        let model = assembly(vec![empty()], &[]);
        assert_eq!(check(&model, &Report::default()), Ok(()));
    }
}
