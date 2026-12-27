//! The refusal of an assembly whose part files are missing and which holds nothing without
//! them: written out, it would be a finished-looking design with nothing in it.

use std::collections::BTreeSet;

use super::{nothing_placed, Assembly, LeftOut, MAX_DEPTH};
use crate::{Error, Format, Model, Report};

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

/// Refuses `model`, read with the parts it places, when at least one of those parts is
/// missing and nothing is left to write. Every format and every output passes here, between
/// reading and writing. A design that is empty with no part missing is left alone, and so is
/// an assembly of which one part holds bodies or sketches.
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
    Ok(())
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
    fn a_design_empty_with_nothing_missing_is_left_alone() {
        assert_eq!(check(&empty(), &Report::default()), Ok(()));
        let model = assembly(vec![empty()], &[]);
        assert_eq!(check(&model, &Report::default()), Ok(()));
    }
}
