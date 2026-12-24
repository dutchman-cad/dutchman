//! Whether the written geometry holds everything the source does.
//!
//! The result decides, not the losses on the way: a part is incomplete when it opens with
//! fewer faces or bodies than the source holds, or when a source solid opens as an open
//! surface or without a volume. Faces that SolidCraft merges are not missing.

use cadmpeg_ir::declared_measures::{DeclaredQuantity, DeclaredTarget};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::topology::BodyKind;
use dutchman_core::{MissingGeometry, Model, Report, Severity, Stage};

use crate::{verify::Opened, GEOMETRY};

/// The code for the note that bodies of the written design are open surfaces.
const OPEN_SURFACE: &str = "geometry/open-surface";

/// What the source holds of one part.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Source {
    name: String,
    faces: u64,
    unread_faces: u64,
    /// Only the first of several features is there, rebuilt by the reader, so an unknown part of
    /// the shape is missing.
    first_feature_only: bool,
    unread_edges: u64,
    solids: u64,
    bodies: u64,
    /// The volume of its solids together, when the source states it.
    volume: Option<f64>,
}

impl Source {
    pub(crate) fn of(model: &Model) -> Self {
        let geometry = &model.ir.geometry;
        let unread_surfaces: std::collections::HashSet<_> = geometry
            .surfaces
            .iter()
            .filter(|surface| {
                matches!(
                    surface.geometry.solved(),
                    Some(SolvedSurfaceGeometry::Unknown { .. })
                )
            })
            .map(|surface| &surface.id)
            .collect();
        let unread_curves: std::collections::HashSet<_> = geometry
            .curves
            .iter()
            .filter(|curve| {
                matches!(
                    curve.geometry.solved(),
                    Some(SolvedCurveGeometry::Unknown { .. })
                )
            })
            .map(|curve| &curve.id)
            .collect();
        // The source's own bodies. A solid made of several regions may open as one body (built
        // from history) or as one per region (imported); both are whole.
        // A body without faces (a profile) has nothing SolidCraft could open.
        let shells: std::collections::HashMap<_, _> = geometry
            .shells
            .iter()
            .map(|shell| (&shell.id, &shell.region))
            .collect();
        let regions: std::collections::HashMap<_, _> = geometry
            .regions
            .iter()
            .map(|region| (&region.id, &region.body))
            .collect();
        let with_faces: std::collections::HashSet<_> = geometry
            .faces
            .iter()
            .filter_map(|face| {
                shells
                    .get(&face.shell)
                    .and_then(|region| regions.get(region))
            })
            .collect();
        let solids = geometry
            .bodies
            .iter()
            .filter(|body| body.kind == BodyKind::Solid && with_faces.contains(&&body.id))
            .count();
        let sheets = geometry
            .bodies
            .iter()
            .filter(|body| {
                matches!(body.kind, BodyKind::Sheet | BodyKind::General)
                    && with_faces.contains(&&body.id)
            })
            .count();
        Self {
            name: model.name.clone(),
            faces: geometry.faces.len() as u64,
            unread_faces: geometry
                .faces
                .iter()
                .filter(|face| unread_surfaces.contains(&face.surface))
                .count() as u64,
            unread_edges: geometry
                .edges
                .iter()
                .filter(|edge| {
                    edge.curve()
                        .is_some_and(|curve| unread_curves.contains(curve))
                })
                .count() as u64,
            solids: solids as u64,
            bodies: solids.saturating_add(sheets) as u64,
            first_feature_only: false,
            volume: stated_volume(model),
        }
    }

    /// A part converted on its own, with the faces its reader names as left out. An assembly's
    /// report doesn't say which part a loss belongs to, so its parts go by [`Self::of`].
    fn alone(model: &Model, report: &Report) -> Self {
        let source = Self::of(model);
        let named = left_out_faces(report);
        // Faces of a feature that the reader rebuilt itself are there, though it names them.
        let any_rebuilt = named > 0 && model.ir.geometry.bodies.iter().any(rebuilt);
        let left_out = if any_rebuilt { 0 } else { named };
        Self {
            // A body that was read beside a rebuilt one may lack some of the faces named.
            first_feature_only: any_rebuilt
                && !(only_feature(model) && model.ir.geometry.bodies.iter().all(rebuilt)),
            faces: source.faces.saturating_add(left_out),
            unread_faces: source.unread_faces.saturating_add(left_out),
            ..source
        }
    }

    /// A record of this part with nothing missing yet.
    fn record(&self) -> MissingGeometry {
        MissingGeometry {
            name: self.name.clone(),
            faces: self.faces,
            solids: self.solids,
            bodies: self.bodies,
            ..MissingGeometry::default()
        }
    }
}

/// Whether the reader built `body` itself, from the first feature of the part. It does so only when
/// it gave the stored faces of that feature up, so these are no missing faces.
fn rebuilt(body: &cadmpeg_ir::topology::Body) -> bool {
    ["creo:feature:extrusion#", "creo:feature:revolution#"]
        .iter()
        .any(|built| body.id.as_str().starts_with(built))
}

/// Whether the history in `rows` has exactly one feature that can shape the part. A suppressed
/// one shapes nothing; one whose kind is not known counts.
fn one_shaping_feature(rows: &[serde_json::Value]) -> bool {
    use serde_json::Value;
    let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
    let mut shaping = rows.iter().filter(|row| {
        let kind = match text(row.pointer("/definition/kind")).as_deref() {
            Some("operation") => text(row.pointer("/definition/value/kind")),
            kind => kind.map(str::to_owned),
        };
        let shapes_nothing = kind.is_some_and(|kind| {
            kind.starts_with("datum")
                || matches!(kind.as_str(), "sketch" | "spatial_sketch" | "tree_node")
        });
        !shapes_nothing && row.get("suppressed").and_then(Value::as_bool) != Some(true)
    });
    shaping.next().is_some() && shaping.next().is_none()
}

/// Whether the part's history has exactly one feature that can shape it.
fn only_feature(model: &Model) -> bool {
    serde_json::to_value(&model.ir.model.features)
        .ok()
        .and_then(|rows| rows.as_array().map(|rows| one_shaping_feature(rows)))
        .unwrap_or(false)
}

/// The volume the source states for all its solids together. Any other statement (of some
/// bodies, or of an earlier state) is not comparable.
fn stated_volume(model: &Model) -> Option<f64> {
    let mut volumes = model
        .ir
        .model
        .declared_measures
        .iter()
        .filter_map(|measure| {
            let DeclaredQuantity::Volume { value } = &measure.quantity else {
                return None;
            };
            let whole = match &measure.target {
                DeclaredTarget::Bodies { bodies } => model
                    .ir
                    .geometry
                    .bodies
                    .iter()
                    .filter(|body| body.kind == BodyKind::Solid)
                    .all(|body| bodies.contains(&body.id)),
                DeclaredTarget::Definition { .. } => model.ir.model.product_definitions.len() == 1,
                _ => false,
            };
            whole.then(|| value.get())
        });
    let volume = volumes.next()?;
    (volumes.next().is_none() && volume > 0.0).then_some(volume)
}

/// How many faces the reader names as left out of the geometry: those of a component in one note,
/// and a face it gives up by itself in a note of its own. A face that both name counts once.
fn left_out_faces(report: &Report) -> u64 {
    const LEFT_OUT: &str = "creo/geometry.brep-compact-frame-component-unresolved";
    const GIVEN_UP: &str = "decode/record.undecoded";
    let given_up = report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some(GIVEN_UP))
        .filter_map(|loss| {
            let record = loss.detail.strip_prefix("record creo:visibgeom:face#")?;
            record.split_once(" given up: ")?.0.parse().ok()
        });
    let faces: std::collections::BTreeSet<u32> = report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some(LEFT_OUT))
        .filter_map(|loss| loss.detail.split_once('[')?.1.split_once(']'))
        .flat_map(|(list, _)| list.split(','))
        .filter_map(|face| face.trim().parse().ok())
        .chain(given_up)
        .collect();
    faces.len() as u64
}

/// Records the faces that the reader names as left out of a part written as its display mesh alone.
pub(crate) fn behind_mesh(model: &Model, report: &mut Report) {
    let faces = left_out_faces(report);
    if faces == 0 {
        return;
    }
    report.record_missing_geometry(MissingGeometry {
        faces,
        faces_missing: faces,
        ..Source::of(model).record()
    });
}

/// Records what is already known to be missing when the part is written: faces whose surface
/// was not read, and `open` solids written as open surfaces. SolidCraft's own measure
/// replaces this when it opens the part.
pub(crate) fn written(model: &Model, open: usize, report: &mut Report) {
    let source = Source::of(model);
    let count = |n: u64, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    if source.unread_faces > 0 {
        report.push_coded_at(
            Stage::Write,
            Severity::Degraded,
            GEOMETRY,
            "geometry/faces-not-read",
            format!(
                "{} of \"{}\" could not be read yet and {} left out",
                count(source.unread_faces, "face", "faces"),
                source.name,
                if source.unread_faces == 1 {
                    "is"
                } else {
                    "are"
                },
            ),
        );
    }
    if source.unread_edges > 0 {
        report.push_coded_at(
            Stage::Write,
            Severity::Degraded,
            GEOMETRY,
            "geometry/edges-not-read",
            format!(
                "{} of \"{}\" could not be read yet",
                count(
                    source.unread_edges,
                    "edge has a curve that",
                    "edges have a curve that"
                ),
                source.name,
            ),
        );
    }
    if source.unread_faces > 0 || open > 0 {
        report.record_missing_geometry(MissingGeometry {
            faces_missing: source.unread_faces,
            open_solids: open as u64,
            ..source.record()
        });
    }
}

/// Records the part as SolidCraft opens it: what is missing, or that nothing is.
pub(crate) fn opened(model: &Model, opened: &Opened, report: &mut Report) {
    report.record_missing_geometry(judge(&Source::of(model), opened));
}

/// Says how many bodies of the written design are open surfaces. What was said of a design opened
/// earlier no longer holds and goes, also when SolidCraft didn't open this one (`None`), and so does
/// what was said of a part of the assembly by itself, whose note names the part. A surface model has
/// open surfaces too, so this is a note and leaves the exit code alone.
pub(crate) fn note_open_surfaces(opened: Option<&Opened>, report: &mut Report) {
    let earlier: Vec<(String, String)> = report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some(OPEN_SURFACE))
        .map(|loss| (loss.subject.clone(), loss.detail.clone()))
        .collect();
    for (subject, detail) in earlier {
        report.withdraw(&subject, &detail);
    }
    let detail = match opened.map_or(0, |opened| opened.open_surfaces) {
        0 => return,
        1 => "1 body is an open surface, not a solid.".to_owned(),
        n => format!("{n} bodies are open surfaces, not solids."),
    };
    report.push_coded_at(
        Stage::SolidCraft,
        Severity::Info,
        GEOMETRY,
        OPEN_SURFACE,
        detail,
    );
}

/// As [`opened`], for a part converted on its own.
pub(crate) fn opened_alone(model: &Model, opened: &Opened, report: &mut Report) {
    let source = Source::alone(model, report);
    report.record_missing_geometry(judge(&source, opened));
}

/// As [`unchecked`], for a part converted on its own.
pub(crate) fn unchecked_alone(model: &Model, report: &mut Report) {
    record_unchecked(&Source::alone(model, report), report);
}

/// Records that SolidCraft did not open the part, so what was read is all there is to go by.
pub(crate) fn unchecked(model: &Model, report: &mut Report) {
    record_unchecked(&Source::of(model), report);
}

fn record_unchecked(source: &Source, report: &mut Report) {
    let record = source.record();
    let known = report
        .missing_geometry()
        .find(|known| known.same_part(&record))
        .cloned();
    if known.is_none()
        && source.unread_faces == 0
        && source.unread_edges == 0
        && !source.first_feature_only
    {
        return;
    }
    let known = known.unwrap_or(record);
    report.record_missing_geometry(MissingGeometry {
        faces: known.faces.max(source.faces),
        faces_missing: known.faces_missing.max(source.unread_faces),
        edges_unread: source.unread_edges,
        first_feature_only: source.first_feature_only,
        unchecked: true,
        ..known
    });
}

/// Records a part that is left out of its assembly with all its bodies.
pub(crate) fn left_out(part: &Model, report: &mut Report) {
    let source = Source::of(part);
    // A part with no faces (a sketch or profile only) has no geometry to miss.
    if source.bodies == 0 && source.faces == 0 {
        return;
    }
    report.record_missing_geometry(MissingGeometry {
        bodies_missing: source.bodies.max(1),
        bodies: source.bodies.max(1),
        ..source.record()
    });
}

/// Whether an assembly's parts need a look one by one: something is known to be missing, or
/// the opened design has a body without a volume that is not one of its `sheets`, or fewer
/// bodies than its distinct `parts` hold.
pub(crate) fn parts_in_doubt(
    parts: &[&Model],
    sheets: usize,
    opened: &Opened,
    report: &Report,
) -> bool {
    let bodies = parts.iter().fold(0u64, |total, part| {
        let expected = crate::expected_bodies(part);
        total.saturating_add(expected.solids.saturating_add(expected.sheets) as u64)
    });
    report.missing_geometry().next().is_some()
        || opened.omitted
        || opened.bodies.saturating_sub(opened.with_volume) > sheets as u64
        || opened.bodies < bodies
}

fn judge(source: &Source, opened: &Opened) -> MissingGeometry {
    let bodies_missing = source.bodies.saturating_sub(opened.bodies);
    let without_volume = source
        .solids
        .saturating_sub(opened.with_volume)
        // A body that is missing has no volume either; it is counted once.
        .saturating_sub(bodies_missing);
    let no_volume = opened.closed_without_volume.min(without_volume);
    let short = opened
        .faces
        .map_or(0, |faces| source.faces.saturating_sub(faces));
    let solids_whole = bodies_missing == 0 && without_volume == 0;
    let volume_matches = source.volume.map(|stated| {
        (opened.volume - stated).abs() <= crate::VOLUME_TOLERANCE * stated.max(opened.volume)
    });
    let complete = solids_whole
        && (volume_matches == Some(true)
            // Every face was read and every solid closes: SolidCraft merged faces that share
            // a surface.
            || (volume_matches.is_none() && source.unread_faces == 0 && !opened.omitted)
            || (opened.faces.is_some() && short == 0));
    // Nothing but a matching volume shows that later features changed nothing.
    let first_feature_only = source.first_feature_only && volume_matches != Some(true);
    if complete && !first_feature_only {
        return source.record();
    }
    MissingGeometry {
        faces_missing: short.max(source.unread_faces),
        open_solids: without_volume.saturating_sub(no_volume),
        no_volume,
        first_feature_only,
        bodies_missing,
        ..source.record()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> Source {
        Source {
            name: "Cover".to_owned(),
            faces: 27,
            solids: 1,
            bodies: 1,
            ..Source::default()
        }
    }

    fn solid(faces: u64) -> Opened {
        Opened {
            bodies: 1,
            with_volume: 1,
            closed_without_volume: 0,
            faces: Some(faces),
            open_surfaces: 0,
            volume: 1000.0,
            omitted: false,
        }
    }

    fn message(source: &Source, opened: &Opened) -> Option<String> {
        let found = judge(source, opened);
        (!found.is_none()).then(|| found.message())
    }

    #[test]
    fn a_solid_that_opens_as_a_surface_names_its_missing_faces() {
        let source = Source {
            unread_faces: 4,
            ..source()
        };
        let opened = Opened {
            with_volume: 0,
            volume: 0.0,
            ..solid(22)
        };
        assert_eq!(
            message(&source, &opened).as_deref(),
            Some("5 of 27 faces are missing from \"Cover\"; it opens as an open surface, not a solid.")
        );
    }

    #[test]
    fn an_open_solid_with_every_face_is_still_incomplete() {
        let opened = Opened {
            with_volume: 0,
            ..solid(27)
        };
        assert_eq!(
            message(&source(), &opened).as_deref(),
            Some("\"Cover\" opens as an open surface, not a solid.")
        );
    }

    #[test]
    fn a_closed_solid_without_a_volume_is_incomplete() {
        let opened = Opened {
            with_volume: 0,
            closed_without_volume: 1,
            ..solid(27)
        };
        assert_eq!(
            message(&source(), &opened).as_deref(),
            Some("SolidCraft can't measure a volume for \"Cover\", so it isn't a complete solid.")
        );
    }

    #[test]
    fn a_missing_body_is_incomplete() {
        let source = Source {
            solids: 3,
            bodies: 3,
            ..source()
        };
        let opened = Opened {
            bodies: 2,
            with_volume: 2,
            ..solid(27)
        };
        assert_eq!(
            message(&source, &opened).as_deref(),
            Some("1 of 3 bodies is missing from \"Cover\".")
        );
    }

    #[test]
    fn merged_faces_of_a_closed_solid_are_not_missing() {
        assert_eq!(message(&source(), &solid(20)), None);
        // Even with a face that was not read, when the volume is the one the source states.
        let stated = Source {
            unread_faces: 1,
            volume: Some(1000.0),
            ..source()
        };
        assert_eq!(message(&stated, &solid(26)), None);
    }

    #[test]
    fn fewer_faces_without_a_matching_volume_are_missing() {
        let unread = Source {
            unread_faces: 2,
            ..source()
        };
        let expected = Some("2 of 27 faces are missing from \"Cover\".");
        assert_eq!(message(&unread, &solid(25)).as_deref(), expected);
        let stated = Source {
            volume: Some(1200.0),
            ..source()
        };
        assert_eq!(message(&stated, &solid(25)).as_deref(), expected);
    }

    #[test]
    fn faces_that_solidcraft_leaves_out_are_missing_however_the_rest_closes() {
        let opened = Opened {
            omitted: true,
            ..solid(25)
        };
        assert_eq!(
            message(&source(), &opened).as_deref(),
            Some("2 of 27 faces are missing from \"Cover\".")
        );
    }

    #[test]
    fn unread_geometry_that_nothing_checked_is_incomplete() {
        let record = MissingGeometry {
            edges_unread: 2,
            unchecked: true,
            ..source().record()
        };
        assert_eq!(
            record.message(),
            "2 edges of \"Cover\" are incomplete: we can't read their curves yet; SolidCraft didn't check the result."
        );
    }

    #[test]
    fn surfaces_need_no_volume() {
        let sheets = Source {
            solids: 0,
            ..source()
        };
        let opened = Opened {
            with_volume: 0,
            volume: 0.0,
            ..solid(27)
        };
        assert_eq!(message(&sheets, &opened), None);
    }

    #[test]
    fn several_solids_count_the_open_ones() {
        let source = Source {
            solids: 3,
            bodies: 3,
            faces: 135,
            unread_faces: 47,
            ..source()
        };
        let opened = Opened {
            bodies: 2,
            with_volume: 0,
            faces: Some(74),
            volume: 0.0,
            ..solid(74)
        };
        assert_eq!(
            message(&source, &opened).as_deref(),
            Some("1 of 3 bodies is missing from \"Cover\"; 61 of 135 faces are missing; 2 of its 3 solids open as open surfaces.")
        );
    }

    fn part() -> Model {
        Model {
            ir: cadmpeg_ir::CadIr::empty(),
            fidelity: None,
            name: "Cover".to_owned(),
            source_file: None,
            assembly: None,
            source_step: None,
            configuration_geometry: Default::default(),
            merge_bodies: false,
            openscad: None,
        }
    }

    /// The surface body that opens with the faces that were read.
    fn open_surface(faces: u64) -> Opened {
        Opened {
            with_volume: 0,
            volume: 0.0,
            ..solid(faces)
        }
    }

    #[test]
    fn faces_the_reader_names_as_left_out_are_missing_without_a_mesh() {
        let mut report = Report::default();
        report.push_coded_at(
            Stage::Project,
            Severity::Degraded,
            GEOMETRY,
            "creo/geometry.brep-compact-frame-component-unresolved",
            "source component has unresolved faces [56, 65, 74]; its admitted face set is incomplete",
        );
        let expected = "3 of 3 faces are missing from \"Cover\"";
        opened_alone(&part(), &open_surface(0), &mut report);
        assert_eq!(
            report.missing_geometry_message(),
            Some(format!("{expected}."))
        );
        assert!(report.incomplete_message().is_some());
        unchecked_alone(&part(), &mut report);
        assert_eq!(
            report.missing_geometry_message(),
            Some(format!("{expected}; SolidCraft didn't check the result."))
        );

        // The faces that were read count along with the ones left out.
        let source = Source {
            faces: 27 + 3,
            unread_faces: 3,
            solids: 0,
            ..source()
        };
        assert_eq!(
            message(&source, &open_surface(27)).as_deref(),
            Some("3 of 30 faces are missing from \"Cover\".")
        );
    }

    #[test]
    fn faces_the_reader_gives_up_one_by_one_are_missing() {
        let mut report = Report::default();
        let mut note = |code: &str, detail: &str| {
            report.push_coded_at(Stage::Project, Severity::Degraded, GEOMETRY, code, detail);
        };
        let given_up = "decode/record.undecoded";
        note(
            given_up,
            "record creo:visibgeom:face#273 given up: no loops",
        );
        note(
            given_up,
            "record creo:visibgeom:face#273 given up: no carrier",
        );
        note(given_up, "record creo:visibgeom:face#56 given up: no loops");
        // Neither another kind of record nor another code is a face.
        note(
            given_up,
            "record creo:visibgeom:curve#7 given up: no carrier",
        );
        note(
            "creo/other",
            "record creo:visibgeom:face#8 given up: no loops",
        );
        note(
            "creo/geometry.brep-compact-frame-component-unresolved",
            "source component has unresolved faces [56, 65]; its admitted face set is incomplete",
        );
        opened_alone(&part(), &open_surface(0), &mut report);
        assert_eq!(
            report.missing_geometry_message().as_deref(),
            Some("3 of 3 faces are missing from \"Cover\".")
        );
    }

    #[test]
    fn the_last_opened_design_says_how_many_surfaces_are_open() {
        let surface_open = |open_surfaces| Opened {
            open_surfaces,
            ..open_surface(6)
        };
        let mut report = Report::default();
        for (count, said) in [
            (0, None),
            (2, Some("2 bodies are open surfaces, not solids.")),
            (1, Some("1 body is an open surface, not a solid.")),
            (0, None),
        ] {
            note_open_surfaces(Some(&surface_open(count)), &mut report);
            let notes: Vec<_> = report
                .losses()
                .iter()
                .map(|loss| (loss.severity, loss.detail.as_str()))
                .collect();
            let expected: Vec<_> = said
                .map(|said| (Severity::Info, said))
                .into_iter()
                .collect();
            assert_eq!(notes, expected);
            assert_eq!(report.incomplete_message(), None);
        }
        note_open_surfaces(Some(&surface_open(1)), &mut report);
        note_open_surfaces(None, &mut report);
        assert!(report.losses().is_empty());
    }

    #[test]
    fn the_whole_assembly_replaces_what_a_part_said_of_its_open_surfaces() {
        let surface_open = |open_surfaces| Opened {
            open_surfaces,
            ..open_surface(6)
        };
        let with_part_notes = || {
            let mut assembly = Report::default();
            for part in ["Cover", "Base"] {
                let mut report = Report::default();
                note_open_surfaces(Some(&surface_open(1)), &mut report);
                assembly.append_prefixed(report, part);
            }
            assert_eq!(assembly.losses().len(), 2);
            assembly
        };
        let mut report = with_part_notes();
        note_open_surfaces(Some(&surface_open(3)), &mut report);
        let notes: Vec<_> = report
            .losses()
            .iter()
            .map(|loss| (loss.subject.as_str(), loss.detail.as_str()))
            .collect();
        assert_eq!(
            notes,
            [(GEOMETRY, "3 bodies are open surfaces, not solids.")]
        );
        for opened in [None, Some(&surface_open(0))] {
            let mut report = with_part_notes();
            note_open_surfaces(opened, &mut report);
            assert!(report.losses().is_empty());
        }
    }

    /// The cube as the reader leaves it after it rebuilt the first feature of a Creo part itself,
    /// with `features` as its history.
    fn rebuilt_cube(features: serde_json::Value) -> Model {
        let model = crate::testing::cube();
        let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        let body = wire["geometry"]["bodies"][0]["id"].clone();
        let wire = wire
            .to_string()
            .replace(&body.to_string(), "\"creo:feature:extrusion#7:body\"");
        let ir = dutchman_core::ir_wire::from_str(&wire).unwrap();
        let mut model = crate::testing::with(
            Model {
                ir,
                name: "Cover".to_owned(),
                ..model
            },
            features,
            serde_json::json!([]),
        );
        model.ir.model.declared_measures.clear();
        model
    }

    #[test]
    fn only_a_feature_that_can_shape_the_part_counts() {
        use serde_json::json;
        let row = |kind: &str, suppressed: bool| {
            json!({"suppressed": suppressed,
                "definition": {"kind": "operation", "value": {"kind": kind}}})
        };
        let (plane, sketch) = (row("datum_plane", false), row("sketch", false));
        let (extrude, hole) = (row("extrude", false), row("hole", false));
        assert!(one_shaping_feature(&[
            plane.clone(),
            sketch.clone(),
            extrude.clone()
        ]));
        assert!(one_shaping_feature(&[extrude.clone(), row("hole", true)]));
        assert!(!one_shaping_feature(&[extrude.clone(), hole]));
        // What is not known may shape the part.
        assert!(!one_shaping_feature(&[extrude.clone(), row("native", false)]));
        assert!(!one_shaping_feature(&[extrude, json!({})]));
        assert!(!one_shaping_feature(&[plane, sketch]));
        assert!(!one_shaping_feature(&[]));
    }

    #[test]
    fn later_features_that_were_not_read_make_a_rebuilt_part_incomplete() {
        let source = Source {
            first_feature_only: true,
            ..source()
        };
        let expected = "only the first feature of \"Cover\" could be read, so later changes to its shape may be missing.";
        assert_eq!(message(&source, &solid(27)).as_deref(), Some(expected));
        // The stated volume of the finished part shows that nothing is missing.
        let stated = |volume| Source {
            volume: Some(volume),
            ..source.clone()
        };
        assert_eq!(message(&stated(1000.0), &solid(27)), None);
        assert!(message(&stated(900.0), &solid(27)).is_some());
    }

    #[test]
    fn a_part_rebuilt_from_its_only_feature_misses_no_face() {
        use crate::testing::feature;
        let one = |key| {
            feature(
                key,
                u64::from(key),
                "Mesh",
                serde_json::json!({"kind": "mesh_import", "value": {
                    "tessellations": {"kind": "tessellations", "value": []}}}),
            )
        };
        // The reader names two stored faces of the feature that it gave up.
        let mut report = Report::default();
        for face in [273, 274] {
            report.push_coded_at(
                Stage::Project,
                Severity::Degraded,
                GEOMETRY,
                "decode/record.undecoded",
                format!("record creo:visibgeom:face#{face} given up: no carrier"),
            );
        }
        let single = rebuilt_cube(serde_json::json!([one(1)]));
        let faces = single.ir.geometry.faces.len() as u64;
        opened_alone(&single, &solid(faces), &mut report);
        assert_eq!(report.missing_geometry_message(), None);
        unchecked_alone(&single, &mut report);
        assert_eq!(report.missing_geometry_message(), None);
        // A second feature may have changed the shape.
        let two = rebuilt_cube(serde_json::json!([one(1), one(2)]));
        opened_alone(&two, &solid(faces), &mut report);
        assert_eq!(
            report.missing_geometry_message().as_deref(),
            Some("only the first feature of \"Cover\" could be read, so later changes to its shape may be missing.")
        );
        // Beside a rebuilt body, one that was read may lack the faces that the reader names.
        let mut mixed = single;
        let mut read = mixed.ir.geometry.bodies.first().unwrap().clone();
        read.id = cadmpeg_ir::ids::BodyId::mint("creo:brep:body#1").unwrap();
        mixed.ir.geometry.bodies.push(read);
        opened_alone(&mixed, &solid(faces), &mut report);
        assert!(report.incomplete_message().is_some());
    }

    #[test]
    fn a_part_without_left_out_faces_stays_complete() {
        let mut report = Report::default();
        opened_alone(&part(), &open_surface(0), &mut report);
        unchecked_alone(&part(), &mut report);
        assert_eq!(report.missing_geometry_message(), None);
        assert_eq!(report.incomplete_message(), None);
    }

    #[test]
    fn the_check_replaces_what_was_known_while_writing() {
        let mut report = Report::default();
        let known = |faces_missing, unchecked| MissingGeometry {
            faces_missing,
            unchecked,
            ..source().record()
        };
        report.record_missing_geometry(known(4, false));
        assert_eq!(report.missing_geometry().count(), 1);
        // No check adds its note and keeps what was known.
        report.record_missing_geometry(known(4, true));
        assert_eq!(
            report.missing_geometry_message().as_deref(),
            Some("4 of 27 faces are missing from \"Cover\"; SolidCraft didn't check the result.")
        );
        report.record_missing_geometry(source().record());
        assert_eq!(report.missing_geometry_message(), None);
        assert_eq!(report.incomplete_message(), None);
    }
}
