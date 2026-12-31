//! SketchUp files (`.skp`), read by the `dutchman-skp` crate.
//!
//! The crate returns planar faces, parts, and placements in millimeters. This module states them
//! as the neutral model: every body is a B-rep, solid when its faces close (its cavities as inner
//! shells) and a sheet when they don't. Its faces are flat, except where the file's own arcs say
//! that rows of flat strips are a cylinder, a cone, a sphere, or a torus, which then takes their
//! place. Colors are appearance bindings on faces, tags are presentation layers, and hidden bodies
//! and placements are marked not visible. Lines that no face uses are sketches of their component.
//! The unit the file shows lengths in is stated on each component definition; every length stays in
//! millimeters. When a history is asked for, bodies that are outlines pushed along one direction also
//! have sketches and extrusions, worked out from the shape.
//!
//! A component is one definition however often it is placed, except where placements give its
//! unpainted faces different colors: the model has no color for one placement that a writer
//! keeps, so each color then has its own definition.
//!
//! The crate marks the outside of a body, and each cavity, hidden or tagged only when all faces there
//! agree. A body here is hidden when its outside and all its cavities are, so a single hidden face
//! shows. It has the tag of its outside and those of its cavities.

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod accuracy_tests;
mod cones;
mod contents;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::print_stdout)]
mod cost;
mod history;
mod round;
mod scenes;
mod turned;

use std::collections::hash_map::{DefaultHasher, Entry};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};

use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::units::{UnitSymbol, UnitSystem};
use cadmpeg_ir::document::Design;
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::{
    derive_reference_direction, Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CoedgeId, CurveId, EdgeId, FaceId, Identity,
    IdentityKey, LayerId, LoopId, OccurrenceId, PointId, ProductDefinitionId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Color, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::{identity_key, identity_namespace, CadIr};

use crate::{sketchup_notes, Error, Report, Severity, SketchUpContents, MAX_INPUT_BYTES};

pub use cones::CONES;
pub use contents::{BODIES_DIVIDED, DRAWN_NOT_WRITTEN, PIECES_JOINED};
use round::{corner, Counts, Grid, RoundFace, Rounds};
pub use scenes::SCENES_NOT_WRITTEN;
pub use turned::SPHERES_AND_TORI;
use wires::Drawings;

pub use crate::sketchup_notes::{
    COLOR_LIMIT, COPIED_FOR_COLOR, FACES_OPPOSED, FACES_UNREAD, FACE_DEGENERATE, FACE_DOUBLED,
    FACE_FAULTS, HIDDEN_FACES_SHOWN, HISTORY_LEFT_OUT, HISTORY_WORKED_OUT, LEFT_OUT,
    NO_FACES_INSIDE, OLDER_LARGE, OPEN_BODIES, ROUND_FACES, TAGS_NOT_WRITTEN, TAG_FOLDERS_UNREAD,
    TAG_UNNAMED,
};

/// The size from which reading an older file can take minutes, in bytes.
const LARGE: usize = 20_000_000;

/// Faces that copies made for their colors may add, as painted copies multiply a small file.
const MOST_REPAINTED_FACES: usize = 1_000_000;

/// RGBA as the crate states it.
type Paint = [u8; 4];
type Paints = BTreeMap<Paint, AppearanceId>;

macro_rules! id {
    ($type:ident, $kind:literal, $key:expr) => {
        $type::compose(&identity_namespace!("skp", "model", $kind), $key)
    };
}

// After the macro, which it uses.
mod wires;

pub use wires::{HIDDEN_LINES, LINES_IN_SKETCHES, LINES_NOT_WRITTEN};

/// Reads the file into the neutral model, before Dutchman's own checks. `name` is what the design
/// is called. With `with_history`, sketches and extrusions are worked out from the shape. Where there
/// are any, the design as it is without them comes with the model.
pub(crate) fn read(
    bytes: &[u8],
    name: &str,
    with_history: bool,
    report: &mut Report,
) -> Result<(CadIr, Option<Design>), Error> {
    let limits = dutchman_skp::Limits {
        max_bytes: MAX_INPUT_BYTES,
        ..Default::default()
    };
    let options = dutchman_skp::Options {
        cylinders: true,
        wires: true,
        sew: true,
        cells: true,
        slabs: with_history,
        ..Default::default()
    };
    let document = dutchman_skp::read_with(bytes, &limits, &options)
        .and_then(|document| with_rigid_placements(&document, &limits))
        .map_err(refusal)?;
    if let Some(faces) = document.older_faces {
        report_older(faces, bytes.len(), name, report);
    }
    if let Some(version) = &document.version {
        report.record_source_version(version.clone());
    }
    let (ir, plain) = build_owned(document, with_history, report)?;
    if ir.geometry.bodies.is_empty() && ir.design.sketches.is_empty() {
        return Err(Error::SketchUp(sketchup_notes::NO_SKETCH.to_owned()));
    }
    Ok((ir, plain))
}

/// What to know about a file from before SketchUp 2021: whether the reader reached all its faces,
/// and that reading a large one takes long.
fn report_older(faces: dutchman_skp::OlderFaces, size: usize, name: &str, report: &mut Report) {
    let missing = faces.in_file.saturating_sub(faces.read);
    if missing > 0 {
        report.record_missing_geometry(crate::MissingGeometry {
            name: name.to_owned(),
            faces_missing: missing as u64,
            faces: faces.in_file as u64,
            ..Default::default()
        });
        report.push_coded(
            Severity::Degraded,
            "faces",
            FACES_UNREAD,
            format!(
                "{} of about {} faces read, so part of the design may be missing. If you have SketchUp, save the file in the format of version 2021 or later and convert that one",
                faces.read, faces.in_file
            ),
        );
    }
    if size > LARGE {
        report.push_coded(
            Severity::Info,
            "file",
            OLDER_LARGE,
            "reading this file can take several minutes",
        );
    }
}

/// The document with no scaled placements. Its `thin_faces` are then only those that
/// [`FACE_DEGENERATE`] does not count.
fn with_rigid_placements(
    document: &dutchman_skp::Document,
    limits: &dutchman_skp::Limits,
) -> Result<dutchman_skp::Document, dutchman_skp::Error> {
    // The reader also counts the thin faces it keeps, which we leave out and count ourselves.
    // Those that scaling makes thin are all kept, so what it counts from here on is ours too.
    let bodies = document.parts.iter().flat_map(|part| &part.bodies);
    let faces = bodies.flat_map(|body| body.all_faces());
    let ours = faces.filter(|face| normal(&face.outer).is_none()).count();
    let mut rigid = document.with_rigid_placements(limits)?;
    rigid.thin_faces = document.thin_faces.saturating_sub(ours);
    Ok(rigid)
}

fn refusal(error: dutchman_skp::Error) -> Error {
    use dutchman_skp::Error as Skp;
    Error::SketchUp(match error {
        Skp::Unreadable(why) => explained(sketchup_notes::UNREADABLE, why),
        Skp::Incomplete { .. } => explained(sketchup_notes::INCOMPLETE, error),
        Skp::Empty => sketchup_notes::EMPTY.to_owned(),
        Skp::NoFaces(left_out) => no_faces(&left_out),
        other => explained(sketchup_notes::NOT_CONVERTED, other),
    })
}

/// A refusal, followed by what the reader says.
fn explained(refusal: &str, why: impl std::fmt::Display) -> String {
    format!("{refusal} Details: {why}")
}

/// The refusal for a file that holds something, but no face and no line that a sketch could state.
/// The edges counted are those with no length or no usable end, as the others are lines.
fn no_faces(left_out: &dutchman_skp::LeftOut) -> String {
    let refusal = match (left_out.edges > 0, left_out.unplaced_components > 0) {
        (true, true) => sketchup_notes::EDGES_AND_UNPLACED,
        (true, false) => sketchup_notes::ONLY_EDGES,
        (false, true) => sketchup_notes::ONLY_UNPLACED,
        (false, false) => sketchup_notes::NO_FACES,
    };
    explained(refusal, format_args!("it holds only {left_out}"))
}

/// The model without a history.
#[cfg(test)]
fn build(document: &dutchman_skp::Document, report: &mut Report) -> Result<CadIr, Error> {
    build_with(document, false, report).map(|(ir, _)| ir)
}

#[cfg(test)]
fn build_with(
    document: &dutchman_skp::Document,
    with_history: bool,
    report: &mut Report,
) -> Result<(CadIr, Option<Design>), Error> {
    build_owned(document.clone(), with_history, report)
}

/// The model, and its design as it is without a history when it has one.
fn build_owned(
    document: dutchman_skp::Document,
    with_history: bool,
    report: &mut Report,
) -> Result<(CadIr, Option<Design>), Error> {
    build_retaining(document, with_history, false, report)
}

fn build_retaining(
    mut document: dutchman_skp::Document,
    with_history: bool,
    retain: bool,
    report: &mut Report,
) -> Result<(CadIr, Option<Design>), Error> {
    let mut ir = CadIr::empty();
    let mut written = Definitions {
        unit: document.unit.map(unit_symbol),
        ..Definitions::default()
    };
    let needs_paint = needs_paint(&document);
    let holds = holds_shapes(&document);
    let file_contents = contents(&document, &holds);
    let mut open = Report::default();
    report_open(&document, &mut open);
    let sizes: Vec<Size> = document.parts.iter().map(Size::of).collect();
    let root_at = match document.root {
        Some(part) => written.add(&document, part, None, root())?,
        None => {
            written.list.push(root());
            written.looks.push(None);
            written.list.len() - 1
        }
    };
    let mut tags: BTreeMap<&str, BTreeSet<InstanceTarget<PresentationItem>>> = BTreeMap::new();
    // The color each instance hands down, the definition it places, and the first instance that
    // places each definition: every copy holds the same children, so the first states them.
    let mut paints: Vec<Option<Paint>> = Vec::with_capacity(document.instances.len());
    let mut placed_as = Vec::with_capacity(document.instances.len());
    let mut first_copy = HashMap::new();
    for (index, instance) in document.instances.iter().enumerate() {
        let above = instance
            .parent
            .and_then(|at| paints.get(at).copied().flatten());
        let paint = instance.color.or(above);
        paints.push(paint);
        if holds.get(index) == Some(&false) {
            // Nothing inside this one has a shape either, so no placement below it is missed.
            placed_as.push(usize::MAX);
            continue;
        }
        let owner = match instance.parent {
            None => Some(root_at),
            Some(parent) => placed_as
                .get(parent)
                .copied()
                .filter(|above| first_copy.get(above) == Some(&parent)),
        };
        let Some(owner) = owner else {
            placed_as.push(usize::MAX);
            continue;
        };
        let paint = paint.filter(|_| needs_paint.get(instance.part) == Some(&true));
        let faces = sizes.get(instance.part).ok_or_else(missing_part)?.faces;
        let definition = written.placed(&document, instance.part, paint, faces)?;
        placed_as.push(definition);
        first_copy.entry(definition).or_insert(index);
        let occurrence = id!(OccurrenceId, "occurrence", index as u64);
        let mut placed = Occurrence::new(
            occurrence.clone(),
            definition_id(definition),
            Some(transform(&instance.transform)?),
        );
        placed.name = instance.name.clone();
        placed.visible = Some(!instance.hidden);
        ir.model.occurrences.push(placed);
        if let Some(tag) = &instance.layer {
            tags.entry(tag).or_default().insert(InstanceTarget::new(
                PresentationItem::Occurrence {
                    occurrence: occurrence.clone(),
                },
            ));
        }
        if let Some(owner) = written.list.get_mut(owner) {
            owner.occurrences.push(occurrence);
        }
    }
    written.write_bodies(&mut ir, &mut document.parts, &sizes, with_history || retain)?;
    for (body, tag) in &written.tagged {
        tags.entry(tag)
            .or_default()
            .insert(InstanceTarget::new(PresentationItem::Body {
                body: body.clone(),
            }));
    }
    for (index, (name, items)) in tags.into_iter().enumerate() {
        ir.model.presentation_layers.push(PresentationLayer {
            id: LayerId::from(Identity::compose(
                &identity_namespace!("skp", "model", "layer"),
                index as u64,
            )),
            name: name.to_owned(),
            parent: None,
            description: None,
            visible: None,
            items,
            native_ref: None,
        });
    }
    let plain = if with_history {
        history::file(&mut ir, &document, &written, report)
    } else {
        let none = history::Steps::new();
        written.drawings.file(&mut ir, &written.list, &none);
        None
    };
    ir.model.product_definitions = std::mem::take(&mut written.list);
    written.report(&ir, &document, report);
    written.drawings.report(report);
    report.record_sketchup(file_contents);
    report_empty(&holds, report);
    report_shown(&document, report);
    report.append(open);
    report_faults(&document, report);
    scenes::report(&document.scenes, report);
    contents::report(&document, report);
    report_left_out(&document.left_out, report);
    ir.finalize();
    Ok((ir, plain))
}

fn unit_symbol(unit: dutchman_skp::Unit) -> UnitSymbol {
    use dutchman_skp::Unit;
    match unit {
        Unit::Inch => UnitSymbol::In,
        Unit::Foot => UnitSymbol::Ft,
        Unit::Millimeter => UnitSymbol::Mm,
        Unit::Centimeter => UnitSymbol::Cm,
        Unit::Meter => UnitSymbol::M,
        Unit::Yard => UnitSymbol::Yd,
    }
}

/// One note for the bodies that stay surfaces: how many, why, and where to look in the first.
/// Each component counts once for each size it is placed at, as a scaled copy is a part of its own.
fn report_open(document: &dutchman_skp::Document, report: &mut Report) {
    use dutchman_skp::OpenReason;

    let mut reasons: BTreeMap<OpenReason, usize> = BTreeMap::new();
    let mut first = None;
    for (index, part) in document.parts.iter().enumerate() {
        for open in part.bodies.iter().filter_map(|body| body.open) {
            *reasons.entry(open.reason).or_default() += 1;
            first.get_or_insert((index, part, open.at));
        }
    }
    let Some((index, part, at)) = first else {
        return;
    };
    let count: usize = reasons.values().sum();
    let mut reasons: Vec<_> = reasons.into_iter().collect();
    // The most common first; the sort keeps the reader's order between equals.
    reasons.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
    let why: Vec<String> = reasons
        .into_iter()
        .map(|(reason, count)| {
            let what = match reason {
                OpenReason::ManyFaces => {
                    "an edge shared by three or more faces, such as at a wall inside"
                }
                OpenReason::OneFace => "an edge that has only one face, such as at a gap",
                OpenReason::FaceTwice => "a face that runs along one of its edges twice",
                OpenReason::OneSided => "a surface that has only one side",
                OpenReason::NoVolume => "a flat shell that encloses no space",
                OpenReason::ThinFace => "a face too thin to have a plane",
                OpenReason::BentFace => "a face whose corners do not lie in one plane",
                OpenReason::ShortEdge => "an edge too short to keep its two ends apart",
            };
            format!("{count} with {what}")
        })
        .collect();
    let stay = if count == 1 {
        "body stays a surface, not a solid, as its faces do not close"
    } else {
        "bodies stay surfaces, not solids, as their faces do not close"
    };
    let name: String = part
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    let place = if document.root == Some(index) {
        "the loose geometry".to_owned()
    } else if name.is_empty() {
        "a part with no name".to_owned()
    } else {
        format!("the part \"{name}\"")
    };
    // To a tenth of a millimeter. Adding zero drops the sign of a negative zero.
    let [x, y, z] = at.map(|value| (value * 10.0).round() / 10.0 + 0.0);
    report.push_coded(
        Severity::Degraded,
        "bodies",
        OPEN_BODIES,
        format!(
            "{count} {stay}: {}. To find the first, look in {place} at ({x}, {y}, {z}) mm, in its own coordinates.",
            why.join("; ")
        ),
    );
}

/// What the checks of the model say about an edge whose two faces run along it the same way, once
/// for each of the two.
const SAME_WAY: &str = "two-member radial ring has equal coedge senses";

/// One note with a count in place of what the checks say for each edge.
pub(crate) fn sum_up_checks(report: &mut Report) {
    let edges = report.withdraw_uncoded(SAME_WAY).div_ceil(2);
    if edges > 0 {
        let join = if edges == 1 {
            "edge joins"
        } else {
            "edges join"
        };
        report.push_coded(
            Severity::Degraded,
            "bodies",
            FACES_OPPOSED,
            format!("{edges} {join} two faces whose front sides face opposite ways; the faces are written as they are"),
        );
    }
}

/// One note for the faces the reader found a fault in, by kind, as a face can have more than one.
/// The reader counts each once per part. The thin ones are those we don't leave out ourselves.
fn report_faults(document: &dutchman_skp::Document, report: &mut Report) {
    let kinds = [
        (document.thin_faces, "too thin to have a plane"),
        (
            document.bent_faces,
            "with corners out of one plane, split into triangles where that is certain",
        ),
        (
            document.invalid_faces,
            "with an outline that crosses or touches itself or another, or a hole outside it, kept as drawn",
        ),
        (
            document.unchecked_faces,
            "not checked for such outlines, as that would take too long",
        ),
    ];
    let found: Vec<String> = kinds
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| format!("{count} {what}"))
        .collect();
    if found.is_empty() {
        return;
    }
    report.push_coded(
        Severity::Degraded,
        "faces",
        FACE_FAULTS,
        format!("faces with a fault in the file: {}", found.join("; ")),
    );
}

/// Notes for what shows here though SketchUp hides it, or may hide it.
fn report_shown(document: &dutchman_skp::Document, report: &mut Report) {
    let hidden = document.shown_hidden_faces;
    if hidden > 0 {
        let faces = if hidden == 1 {
            "hidden face shows"
        } else {
            "hidden faces show"
        };
        report.push_coded(
            Severity::Degraded,
            "faces",
            HIDDEN_FACES_SHOWN,
            format!(
                "{hidden} {faces}, counted once per component: a body or a cavity can only be hidden as a whole, and not all of its faces are"
            ),
        );
    }
    if document.unread_tag_folders {
        report.push_coded(
            Severity::Degraded,
            "tags",
            TAG_FOLDERS_UNREAD,
            "the file's tag folders could not be read, so what a hidden folder hides in SketchUp may show",
        );
    }
}

/// One note for what the file holds that is not read.
fn report_left_out(left_out: &dutchman_skp::LeftOut, report: &mut Report) {
    if *left_out == dutchman_skp::LeftOut::default() {
        return;
    }
    let mut text = format!("not read from the file: {left_out}");
    if left_out.edges > 0 {
        text.push_str("; the edges counted are those that no face uses, and that have no length or no usable end");
    }
    if left_out.textures > 0 {
        text.push_str("; a textured material keeps only its color");
    }
    report.push_coded(Severity::Info, "contents", LEFT_OUT, text);
}

/// Which placements to write: those with a body or a drawn line, their own or in a placement inside
/// them. When the reader did not reach all faces of an older file, that is every one, as a component
/// that looks empty may be one of those it missed.
fn holds_shapes(document: &dutchman_skp::Document) -> Vec<bool> {
    let missed = |faces: dutchman_skp::OlderFaces| faces.read < faces.in_file;
    if document.older_faces.is_some_and(missed) {
        return vec![true; document.instances.len()];
    }
    let own = |instance: &dutchman_skp::Instance| {
        let part = document.parts.get(instance.part);
        // A missing part is refused later, so it is not left out here.
        part.is_none_or(|part| !part.bodies.is_empty() || !part.wires.is_empty())
    };
    let mut holds: Vec<bool> = document.instances.iter().map(own).collect();
    // Children come after their parents.
    for (index, instance) in document.instances.iter().enumerate().rev() {
        if holds.get(index) == Some(&true) {
            if let Some(above) = instance.parent.and_then(|at| holds.get_mut(at)) {
                *above = true;
            }
        }
    }
    holds
}

/// What the file holds, for a person who looks before converting. `holds` says which placements
/// are written; the others are not counted.
fn contents(document: &dutchman_skp::Document, holds: &[bool]) -> SketchUpContents {
    use dutchman_skp::Unit;

    let placed = document.instances.iter().zip(holds);
    let placed: Vec<usize> = placed
        .filter(|(_, holds)| **holds)
        .map(|(instance, _)| instance.part)
        .collect();
    let bodies = || document.parts.iter().flat_map(|part| &part.bodies);
    let closed = bodies().filter(|body| body.closed).count();
    SketchUpContents {
        unit: document.unit.map(|unit| match unit {
            Unit::Inch => "inch",
            Unit::Foot => "foot",
            Unit::Millimeter => "millimeter",
            Unit::Centimeter => "centimeter",
            Unit::Meter => "meter",
            Unit::Yard => "yard",
        }),
        parts: placed.iter().collect::<BTreeSet<_>>().len(),
        placements: placed.len(),
        closed_bodies: closed,
        open_bodies: bodies().count() - closed,
        drawn_lines: document.parts.iter().map(|part| part.wires.len()).sum(),
    }
}

/// One note for the placements left out, as nothing inside them has a face or a drawn line.
fn report_empty(holds: &[bool], report: &mut Report) {
    let count = holds.iter().filter(|holds| !**holds).count();
    if count == 0 {
        return;
    }
    let what = if count == 1 {
        "placed component or group is left out, as it holds no faces or lines, only things such as guides or texts"
    } else {
        "placed components or groups are left out, as they hold no faces or lines, only things such as guides or texts"
    };
    report.push_coded(
        Severity::Info,
        "components",
        NO_FACES_INSIDE,
        format!("{count} {what}"),
    );
}

/// Which parts show the color they are placed with: those with an unpainted face, their own or
/// in an unpainted placement inside them.
fn needs_paint(document: &dutchman_skp::Document) -> Vec<bool> {
    let mut needs: Vec<bool> = document
        .parts
        .iter()
        .map(|part| {
            let mut faces = part.bodies.iter().flat_map(|body| body.all_faces());
            faces.any(|face| face.color.is_none())
        })
        .collect();
    // Children come after their parents, and every copy of a part holds the same ones.
    for instance in document.instances.iter().rev() {
        if instance.color.is_some() || needs.get(instance.part) != Some(&true) {
            continue;
        }
        let above = instance.parent.and_then(|at| document.instances.get(at));
        if let Some(flag) = above.and_then(|above| needs.get_mut(above.part)) {
            *flag = true;
        }
    }
    needs
}

/// What the bodies of one part take to write once.
#[derive(Clone, Copy, Default)]
struct Size {
    shells: usize,
    faces: usize,
    /// The faces with a color of their own.
    painted: usize,
    loops: usize,
    corners: usize,
}

impl Size {
    fn of(part: &dutchman_skp::Part) -> Size {
        let mut size = Size::default();
        for body in &part.bodies {
            size.shells = size
                .shells
                .saturating_add(body.cavities.len().saturating_add(1));
            for face in body.all_faces() {
                size.faces = size.faces.saturating_add(1);
                size.painted = size
                    .painted
                    .saturating_add(usize::from(face.color.is_some()));
                size.loops = size
                    .loops
                    .saturating_add(face.holes.len().saturating_add(1));
                size.corners = face.holes.iter().fold(
                    size.corners.saturating_add(face.outer.len()),
                    |sum, hole| sum.saturating_add(hole.len()),
                );
            }
        }
        size
    }

    /// Adds what one more definition with these bodies takes.
    fn add(&mut self, other: &Size, painted: bool) {
        let bound = if painted { other.faces } else { other.painted };
        self.shells = self.shells.saturating_add(other.shells);
        self.faces = self.faces.saturating_add(other.faces);
        self.painted = self.painted.saturating_add(bound);
        self.loops = self.loops.saturating_add(other.loops);
        self.corners = self.corners.saturating_add(other.corners);
    }

    /// About how many edges there are: two faces share each one of a closed body. A little more,
    /// for bodies that are not closed.
    fn edges(&self) -> usize {
        (self.corners / 2).saturating_add(self.corners / 16)
    }

    /// About how many vertices there are, from the count of the rest in a closed body.
    fn vertices(&self) -> usize {
        self.edges()
            .saturating_add(self.loops)
            .saturating_add(self.shells.saturating_mul(2))
            .saturating_sub(self.faces.saturating_mul(2))
    }
}

impl Size {
    fn reserve(&self, ir: &mut CadIr) {
        let geometry = &mut ir.geometry;
        let _ = geometry.faces.try_reserve_exact(self.faces);
        let _ = geometry.surfaces.try_reserve_exact(self.faces);
        let _ = geometry.loops.try_reserve_exact(self.loops);
        let _ = geometry.coedges.try_reserve_exact(self.corners);
        let _ = geometry.edges.try_reserve_exact(self.edges());
        let _ = geometry.curves.try_reserve_exact(self.edges());
        let _ = geometry.vertices.try_reserve_exact(self.vertices());
        let _ = geometry.points.try_reserve_exact(self.vertices());
        let _ = ir.model.appearance_bindings.try_reserve_exact(self.painted);
    }
}

/// The definitions written so far, and what to say about them.
#[derive(Default)]
struct Definitions {
    looks: Vec<Option<(usize, Option<Paint>)>>,
    list: Vec<ProductDefinition>,
    /// The definition for each part in each color it is placed with.
    by_look: HashMap<(usize, Option<Paint>), usize>,
    /// The first definition of each part.
    first: HashMap<usize, usize>,
    /// The appearances stated so far.
    paints: Paints,
    tagged: Vec<(BodyId, String)>,
    degenerate: usize,
    /// Faces left out as they lie on another one.
    doubled: usize,
    round: Counts,
    copies: usize,
    repainted_faces: usize,
    unpainted_copies: usize,
    drawings: Drawings,
    /// Where each definition with a part comes from.
    origins: Vec<history::Origin>,
    /// The unit the file shows lengths in, for each component definition. The root definition
    /// does not state it, as writers would then take it for a component of its own.
    unit: Option<UnitSymbol>,
}

impl Definitions {
    /// The definition that places `part` with `paint`, made the first time it is asked for.
    fn placed(
        &mut self,
        document: &dutchman_skp::Document,
        part: usize,
        paint: Option<Paint>,
        faces: usize,
    ) -> Result<usize, Error> {
        if let Some(&at) = self.by_look.get(&(part, paint)) {
            return Ok(at);
        }
        let source = document.parts.get(part).ok_or_else(missing_part)?;
        if let Some(&first) = self.first.get(&part) {
            let faces = self.repainted_faces.saturating_add(faces);
            if faces > MOST_REPAINTED_FACES {
                self.unpainted_copies += 1;
                return Ok(first);
            }
            self.repainted_faces = faces;
            self.copies += 1;
        }
        let mut definition =
            ProductDefinition::new(definition_id(self.list.len()), Storage::Embedded);
        definition.source_name = Some(source.name.clone()).filter(|name| !name.is_empty());
        definition.units = self.unit.map(|length| UnitSystem {
            length,
            angle: None,
            mass: None,
            time: None,
        });
        let at = self.add(document, part, paint, definition)?;
        self.by_look.insert((part, paint), at);
        self.first.entry(part).or_insert(at);
        Ok(at)
    }

    /// Adds `definition` with the bodies of `part`.
    fn add(
        &mut self,
        document: &dutchman_skp::Document,
        part: usize,
        paint: Option<Paint>,
        definition: ProductDefinition,
    ) -> Result<usize, Error> {
        let source = document.parts.get(part).ok_or_else(missing_part)?;
        let number = self.list.len();
        self.looks.push(Some((part, paint)));
        // Validate the part before adding it to the plan.
        let _ = source;
        self.list.push(definition);
        Ok(number)
    }

    /// Writes in definition order and gives up each source body at its last use.
    fn write_bodies(
        &mut self,
        ir: &mut CadIr,
        parts: &mut [dutchman_skp::Part],
        sizes: &[Size],
        history: bool,
    ) -> Result<(), Error> {
        let mut all = Size::default();
        let mut last = vec![None; parts.len()];
        for (number, look) in self.looks.iter().enumerate() {
            let Some((part, paint)) = *look else { continue };
            let size = sizes.get(part).ok_or_else(missing_part)?;
            all.add(size, paint.is_some());
            *last.get_mut(part).ok_or_else(missing_part)? = Some(number);
        }
        all.reserve(ir);
        for number in 0..self.looks.len() {
            let Some((part, paint)) = *self.looks.get(number).ok_or_else(missing_part)? else {
                continue;
            };
            let source = parts.get_mut(part).ok_or_else(missing_part)?;
            let release = !history && last.get(part) == Some(&Some(number));
            let mut cylinders_by_body = Vec::with_capacity(source.bodies.len());
            // A consuming iterator drops one body at a time on the last use.
            let owned = if release {
                std::mem::take(&mut source.bodies)
            } else {
                Vec::new()
            };
            let mut add = |at: usize, body: &dutchman_skp::Body| -> Result<(), Error> {
                let key = IdentityKey::from(number as u64).colon(at as u64);
                let (lost, round, cylinders) = add_body(ir, &key, body, paint, &mut self.paints)?;
                self.degenerate += lost.degenerate;
                self.doubled += lost.doubled;
                self.round.add(round);
                cylinders_by_body.push((body.closed && lost.degenerate == 0).then_some(cylinders));
                let body_id = id!(BodyId, "body", key);
                let hollows = body.cavities.iter().map(|cavity| &cavity.layer);
                for tag in std::iter::once(&body.layer).chain(hollows).flatten() {
                    self.tagged.push((body_id.clone(), tag.clone()));
                }
                self.list
                    .get_mut(number)
                    .ok_or_else(missing_part)?
                    .bodies
                    .push(body_id);
                Ok(())
            };
            if release {
                for (at, body) in owned.into_iter().enumerate() {
                    add(at, &body)?;
                }
            } else {
                for (at, body) in source.bodies.iter().enumerate() {
                    add(at, body)?;
                }
            }
            self.drawings.add(ir, number, &source.wires)?;
            if release {
                source.wires.clear();
            }
            self.origins.push(history::Origin {
                definition: number,
                part,
                bodies: cylinders_by_body,
            });
        }
        Ok(())
    }

    fn report(&self, ir: &CadIr, document: &dutchman_skp::Document, report: &mut Report) {
        let mut say =
            |count: usize, severity: Severity, subject: &str, code: &str, one: &str, many: &str| {
                if count > 0 {
                    let text = if count == 1 { one } else { many };
                    report.push_coded(severity, subject, code, format!("{count} {text}"));
                }
            };
        say(
            self.degenerate,
            Severity::Dropped,
            "faces",
            FACE_DEGENERATE,
            "face left out, counting each copy written: too thin to have a plane",
            "faces left out, counting each copy written: too thin to have a plane",
        );
        say(
            self.doubled,
            Severity::Info,
            "faces",
            FACE_DOUBLED,
            "face left out, counting each copy written: it lies exactly on another face of its body, which stays",
            "faces left out, counting each copy written: they lie exactly on other faces of their body, which stay",
        );
        say(
            self.round.cylinders,
            Severity::Info,
            "faces",
            ROUND_FACES,
            "round hole, rod, or rounded edge, counting each copy written, is a true cylinder, read from SketchUp's own arcs, so the volume differs slightly from SketchUp's faceted model",
            "round holes, rods, or rounded edges, counting each copy written, are true cylinders, read from SketchUp's own arcs, so the volume differs slightly from SketchUp's faceted model",
        );
        say(
            self.round.cones,
            Severity::Info,
            "faces",
            CONES,
            "countersink, chamfered rim, or tapered pin, counting each copy written, is a true cone, read from SketchUp's own arcs, so the volume differs slightly from SketchUp's faceted model",
            "countersinks, chamfered rims, or tapered pins, counting each copy written, are true cones, read from SketchUp's own arcs, so the volume differs slightly from SketchUp's faceted model",
        );
        say(
            self.round.turned,
            Severity::Info,
            "faces",
            SPHERES_AND_TORI,
            "ball, dome, or ring, counting each part and each copy written, is a true sphere or torus, read from SketchUp's own arcs, so the volume differs slightly from SketchUp's faceted model",
            "balls, domes, or rings, counting each part and each copy written, are true spheres or tori, read from SketchUp's own arcs, so the volume differs slightly from SketchUp's faceted model",
        );
        say(
            ir.model.presentation_layers.len(),
            Severity::Degraded,
            "tags",
            TAGS_NOT_WRITTEN,
            "SketchUp tag is not in a SolidCraft design, which has no tags; a body it hides stays hidden when all its faces are",
            "SketchUp tags are not in a SolidCraft design, which has no tags; a body they hide stays hidden when all its faces are",
        );
        say(
            document.untagged_faces,
            Severity::Degraded,
            "tags",
            TAGS_NOT_WRITTEN,
            "tagged face, counted once per component, is in a body or a cavity whose faces do not all have that tag, so the tag is not kept with the body",
            "tagged faces, counted once per component, are in bodies or cavities whose faces do not all have the same tag, so their tags are not kept with the body",
        );
        say(
            document.unnamed_wires,
            Severity::Degraded,
            "tags",
            TAG_UNNAMED,
            "drawn line has a tag the file does not name: its sketch is not named after it, and shows even if SketchUp hides the tag",
            "drawn lines have a tag the file does not name: their sketches are not named after it, and show even if SketchUp hides the tag",
        );
        say(
            document.unnamed_tags,
            Severity::Degraded,
            "tags",
            TAG_UNNAMED,
            "face has a tag the file does not name: it is untagged, and shows even if SketchUp hides the tag",
            "faces have a tag the file does not name: they are untagged, and show even if SketchUp hides the tag",
        );
        say(
            document.unnamed_placement_tags,
            Severity::Degraded,
            "tags",
            TAG_UNNAMED,
            "placed component or group has a tag the file does not name: it is untagged, and shows even if SketchUp hides the tag",
            "placed components or groups have a tag the file does not name: they are untagged, and show even if SketchUp hides the tag",
        );
        say(
            self.copies,
            Severity::Info,
            "components",
            COPIED_FOR_COLOR,
            "extra copy of a component is written, as it is placed in more than one color",
            "extra copies of components are written, as they are placed in more than one color",
        );
        say(
            self.unpainted_copies,
            Severity::Degraded,
            "colors",
            COLOR_LIMIT,
            "component color is shown as on an earlier copy: its own would take too many faces",
            "component colors are shown as on earlier copies: their own would take too many faces",
        );
    }
}

fn missing_part() -> Error {
    Error::SketchUp(sketchup_notes::MISSING_PART.to_owned())
}

fn root() -> ProductDefinition {
    ProductDefinition::root(
        id!(
            ProductDefinitionId,
            "product-definition",
            identity_key!("document")
        ),
        ExternalDocument::default(),
    )
}

fn definition_id(part: usize) -> ProductDefinitionId {
    id!(ProductDefinitionId, "product-definition", part as u64)
}

/// From column-major 4 x 4 to rows.
fn transform(m: &[f64; 16]) -> Result<Transform, Error> {
    let &[a, b, c, _, d, e, f, _, g, h, i, _, x, y, z, _] = m;
    Transform::affine([[a, d, g, x], [b, e, h, y], [c, f, i, z]])
        .ok_or_else(|| Error::SketchUp(sketchup_notes::NO_PLACEMENT.to_owned()))
}

/// The corners and edges of one body, each stated once and shared by the faces that meet there.
#[derive(Default)]
struct Shared {
    first: First,
    vertices: HashMap<[u64; 3], usize>,
    /// Number of each straight edge, by its two corners, the lower-numbered one first.
    edges: HashMap<(usize, usize), usize>,
    /// What takes the place of flat strips.
    rounds: Rounds,
    /// Edge number by arc number.
    arcs: HashMap<usize, usize>,
    edge_count: usize,
    uses: Vec<(usize, Side)>,
}

/// Arena offsets let references share the text of an existing identity.
#[derive(Clone, Copy, Default)]
struct First {
    vertices: usize,
    edges: usize,
}

impl First {
    fn of(ir: &CadIr) -> Self {
        Self {
            vertices: ir.geometry.vertices.len(),
            edges: ir.geometry.edges.len(),
        }
    }

    fn vertex(self, ir: &CadIr, number: usize) -> Result<VertexId, Error> {
        self.vertices
            .checked_add(number)
            .and_then(|at| ir.geometry.vertices.get(at))
            .map(|row| row.id.clone())
            .ok_or_else(|| geometry("a corner is missing"))
    }

    fn edge(self, ir: &CadIr, number: usize) -> Result<EdgeId, Error> {
        self.edges
            .checked_add(number)
            .and_then(|at| ir.geometry.edges.get(at))
            .map(|row| row.id.clone())
            .ok_or_else(|| geometry("an edge is missing"))
    }
}

/// One face at an edge.
#[derive(Clone, Copy)]
struct Side {
    /// Its coedge, as a place in the model's coedge list.
    coedge: usize,
    /// The way into the face, square to the edge, when the face is flat.
    inward: Option<Vector3>,
}

/// How many faces of a body are not written.
#[derive(Clone, Copy, Default)]
struct Lost {
    /// Those without a plane.
    degenerate: usize,
    /// Those that lie exactly on another one.
    doubled: usize,
}

/// Adds a body and returns how many of its faces are not written, how many round surfaces were written, and the
/// first strip of each cylinder among these. Unpainted faces take `paint`.
fn add_body(
    ir: &mut CadIr,
    key: &IdentityKey,
    body: &dutchman_skp::Body,
    paint: Option<Paint>,
    paints: &mut Paints,
) -> Result<(Lost, Counts, BTreeSet<usize>), Error> {
    let region = id!(RegionId, "region", key.clone());
    let body_id = id!(BodyId, "body", key.clone());
    let mut shells = Vec::with_capacity(body.cavities.len() + 1);
    let (mut dropped, mut round) = (Lost::default(), Counts::default());
    let mut cylinders = BTreeSet::new();
    let mut grids = grids_by_shell(body).into_iter();
    let mut start = 0;
    // The outside first, then each cavity, whose faces already look into the hollow.
    for (number, faces) in std::iter::once(&body.faces)
        .chain(body.cavities.iter().map(|cavity| &cavity.faces))
        .enumerate()
    {
        let shell_key = if number == 0 {
            key.clone()
        } else {
            key.clone().colon(number as u64)
        };
        let shell = id!(ShellId, "shell", shell_key.clone());
        let on_shell = grids.next().unwrap_or_default();
        let rounds = Rounds::of(faces, start, body.closed, &on_shell);
        start += faces.len();
        round.add(rounds.counts);
        cylinders.extend(rounds.cylinders.iter().copied());
        let doubled = if body.closed {
            HashSet::new()
        } else {
            doubled(faces)
        };
        let painted = (paint, &mut *paints);
        let lost = add_shell(ir, &shell_key, &shell, faces, &doubled, painted, rounds)?;
        dropped.degenerate += lost.degenerate;
        dropped.doubled += lost.doubled;
        if number == 0 || lost.degenerate < faces.len() {
            ir.geometry
                .shells
                .push(Shell::new(shell.clone(), region.clone()));
            shells.push(shell);
        }
    }
    ir.geometry
        .regions
        .push(Region::new(region, body_id.clone(), shells));
    ir.geometry.bodies.push(Body {
        id: body_id,
        kind: if body.closed && dropped.degenerate == 0 {
            BodyKind::Solid
        } else {
            BodyKind::Sheet
        },
        transform: None,
        name: None,
        color: None,
        visible: Some(!(body.hidden && body.cavities.iter().all(|cavity| cavity.hidden))),
        unstated: None,
    });
    Ok((dropped, round, cylinders))
}

/// The round surfaces on each shell of a body, the outside first.
fn grids_by_shell(body: &dutchman_skp::Body) -> Vec<Vec<Grid<'_>>> {
    let cylinders = body.cylinders.iter();
    let mut grids: Vec<Grid<'_>> = cylinders
        .filter_map(|cylinder| round::cylinder(cylinder, None))
        .collect();
    grids.extend(body.cones.iter().filter_map(cones::cone));
    grids.extend(turned::grids(&body.turned));
    if grids.is_empty() {
        return Vec::new();
    }
    // Where the faces of each shell start among all of the body.
    let mut starts = vec![0];
    let mut end = body.faces.len();
    for cavity in &body.cavities {
        starts.push(end);
        end += cavity.faces.len();
    }
    let mut shells = vec![Vec::new(); starts.len()];
    for grid in grids {
        let first = grid.strips.first();
        let after = first.map_or(0, |&face| starts.partition_point(|&start| start <= face));
        let shell = after.checked_sub(1).and_then(|at| shells.get_mut(at));
        if let Some(on_shell) = shell {
            on_shell.push(grid);
        }
    }
    shells
}

/// The faces that have the same sides as an earlier one, whichever way they look.
///
/// SolidCraft joins the edges of such a pair, and takes a sheet drawn twice for a solid.
fn doubled(faces: &[dutchman_skp::Face]) -> HashSet<usize> {
    let mut first: HashMap<u64, usize> = HashMap::with_capacity(faces.len());
    let mut doubled = HashSet::new();
    for (index, face) in faces.iter().enumerate() {
        let own = sides_of(face);
        let mut hasher = DefaultHasher::new();
        own.hash(&mut hasher);
        match first.entry(hasher.finish()) {
            Entry::Vacant(place) => {
                place.insert(index);
            }
            Entry::Occupied(earlier) => {
                if faces.get(*earlier.get()).map(sides_of).as_ref() == Some(&own) {
                    doubled.insert(index);
                }
            }
        }
    }
    doubled
}

/// The sides of a face by the corners they join, the same for each way to list them.
fn sides_of(face: &dutchman_skp::Face) -> Vec<[[u64; 3]; 2]> {
    let mut sides = Vec::with_capacity(face.outer.len());
    for points in std::iter::once(&face.outer).chain(&face.holes) {
        for (&from, &to) in points.iter().zip(points.iter().cycle().skip(1)) {
            let mut ends = [corner(from), corner(to)];
            ends.sort_unstable();
            sides.push(ends);
        }
    }
    sides.sort_unstable();
    sides
}

/// Adds the faces of one shell but the `doubled` ones, joined along their edges, and returns how
/// many are not written.
fn add_shell(
    ir: &mut CadIr,
    key: &IdentityKey,
    shell: &ShellId,
    faces: &[dutchman_skp::Face],
    doubled: &HashSet<usize>,
    (paint, paints): (Option<Paint>, &mut Paints),
    rounds: Rounds,
) -> Result<Lost, Error> {
    let mut shared = Shared {
        first: First::of(ir),
        rounds,
        ..Shared::default()
    };
    let first = (ir.geometry.edges.len(), ir.geometry.curves.len());
    let corners = faces
        .iter()
        .flat_map(|face| std::iter::once(&face.outer).chain(&face.holes))
        .fold(0_usize, |sum, ring| sum.saturating_add(ring.len()));
    let _ = shared.uses.try_reserve_exact(corners);
    let _ = shared.edges.try_reserve(corners / 2);
    let _ = shared.vertices.try_reserve(corners / 4);
    let mut lost = Lost::default();
    for (index, face) in faces.iter().enumerate() {
        let face_key = key.clone().colon(index as u64);
        if shared.rounds.is_strip(index) {
            let Some(round) = shared.rounds.take_face(index) else {
                continue;
            };
            let added = add_round_face(ir, key, face_key.clone(), shell, &round, &mut shared)?;
            if let Some(color) = face.color.or(paint) {
                paint_face(ir, face_key, color, paints, added);
            }
        } else if doubled.contains(&index) {
            lost.doubled += 1;
        } else if !add_face(ir, key, face_key.clone(), shell, face, &mut shared)? {
            lost.degenerate += 1;
        } else if let Some(color) = face.color.or(paint) {
            paint_face(ir, face_key, color, paints, true);
        }
    }
    let edge_count = shared.edge_count;
    let uses = std::mem::take(&mut shared.uses);
    drop(shared);
    join_faces(ir, key, first, edge_count, uses);
    Ok(lost)
}

/// Two faces that leave an edge closer together than this, in radians, count as one on the other.
const ONE_ANGLE: f64 = 1e-3;

/// Joins compact edge uses in the same order as the original edge lists. The first
/// shell edge whose sides cannot alternate gets a free side only if none is free already.
fn join_faces(
    ir: &mut CadIr,
    body: &IdentityKey,
    first: (usize, usize),
    mut edge_count: usize,
    mut uses: Vec<(usize, Side)>,
) {
    uses.sort_unstable_by_key(|(edge, side)| (*edge, side.coedge));
    let mut sides = Vec::new();
    let mut has_free = false;
    let mut first_bad = None;
    for around in uses.chunk_by(|a, b| a.0 == b.0) {
        let Some(&(edge, _)) = around.first() else {
            continue;
        };
        sides.clear();
        sides.extend(around.iter().map(|(_, side)| *side));
        if sides.len() > 2 {
            for side in take_overlaps(&mut sides) {
                if own_edge(ir, body, first, edge, edge_count, side) {
                    edge_count = edge_count.saturating_add(1);
                    has_free = true;
                }
            }
        }
        has_free |= sides.len() == 1;
        if first_bad.is_none() && sides.len() > 2 && !take_turns(ir, &sides) {
            first_bad = Some((edge, sides.clone()));
        }
        link_sides(ir, &sides);
    }
    if let Some((edge, mut sides)) = first_bad.filter(|_| !has_free) {
        if let Some(side) = sides.pop() {
            own_edge(ir, body, first, edge, edge_count, side);
            link_sides(ir, &sides);
        }
    }
}

fn link_sides(ir: &mut CadIr, sides: &[Side]) {
    for (side, next) in sides.iter().zip(sides.iter().cycle().skip(1)) {
        let next = ir
            .geometry
            .coedges
            .get(next.coedge)
            .map(|row| row.id.clone());
        if let (Some(coedge), Some(next)) = (ir.geometry.coedges.get_mut(side.coedge), next) {
            coedge.radial_next = next;
        }
    }
}

/// Gives one face an edge of its own in the place of edge `number`, which it must be taken out of.
fn own_edge(
    ir: &mut CadIr,
    body: &IdentityKey,
    first: (usize, usize),
    number: usize,
    new_number: usize,
    side: Side,
) -> bool {
    let edge = ir
        .geometry
        .edges
        .get(first.0.saturating_add(number))
        .cloned();
    let curve = ir
        .geometry
        .curves
        .get(first.1.saturating_add(number))
        .cloned();
    let Some((mut edge, mut curve)) = edge.zip(curve) else {
        return false;
    };
    let key = body.clone().colon(new_number as u64);
    let Ok(carrier) = EdgeCarrier::new(
        Some(id!(CurveId, "curve", key.clone())),
        edge.carrier.param_range().map(|range| range.get()),
    ) else {
        return false;
    };
    curve.id = id!(CurveId, "curve", key.clone());
    edge.id = id!(EdgeId, "edge", key);
    edge.carrier = carrier;
    if let Some(coedge) = ir.geometry.coedges.get_mut(side.coedge) {
        coedge.edge = edge.id.clone();
    }
    ir.geometry.curves.push(curve);
    ir.geometry.edges.push(edge);
    if let Some(coedge) = ir.geometry.coedges.get_mut(side.coedge) {
        coedge.radial_next = coedge.id.clone();
    }
    true
}

/// Whether the faces around an edge surely have material and space between them in turn, so that each
/// runs along the edge the other way than the next.
fn take_turns(ir: &CadIr, sides: &[Side]) -> bool {
    let order = angles(sides);
    if order.len() != sides.len() || !sides.len().is_multiple_of(2) {
        return false;
    }
    let senses: Option<Vec<Sense>> = order
        .iter()
        .map(|&(_, at)| Some(ir.geometry.coedges.get(sides.get(at)?.coedge)?.sense))
        .collect();
    // The number is even, so the last differs from the first, too.
    senses.is_some_and(|senses| senses.windows(2).all(|pair| pair.first() != pair.last()))
}

/// The angle of each flat side around the edge, from the first one on, in order, with its place.
fn angles(sides: &[Side]) -> Vec<(f64, usize)> {
    let Some(zero) = sides.iter().find_map(|side| side.inward) else {
        return Vec::new();
    };
    // A quarter turn further, or nothing when all sides leave along one line.
    let quarter = sides
        .iter()
        .filter_map(|side| side.inward)
        .map(|way| zero.cross(way).cross(zero))
        .max_by(|a, b| a.norm().total_cmp(&b.norm()))
        .and_then(Vector3::unit)
        .unwrap_or(Vector3::new(0.0, 0.0, 0.0));
    let mut angles: Vec<(f64, usize)> = sides
        .iter()
        .enumerate()
        .filter_map(|(at, side)| {
            let way = side.inward?;
            let angle = way.dot(quarter).atan2(way.dot(zero));
            // Just before a full turn is the same way as just after the start.
            let angle = angle.rem_euclid(std::f64::consts::TAU);
            let near = std::f64::consts::TAU - angle < ONE_ANGLE;
            Some((if near { 0.0 } else { angle }, at))
        })
        .collect();
    angles.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    angles
}

/// Takes out the sides that lie on another one, which stays.
fn take_overlaps(sides: &mut Vec<Side>) -> Vec<Side> {
    let mut last = f64::NEG_INFINITY;
    let mut apart = BTreeSet::new();
    for (angle, at) in angles(sides) {
        if angle - last < ONE_ANGLE {
            apart.insert(at);
        } else {
            last = angle;
        }
    }
    let mut taken = Vec::with_capacity(apart.len());
    let mut at = 0;
    sides.retain(|side| {
        let stays = !apart.contains(&at);
        if !stays {
            taken.push(*side);
        }
        at += 1;
        stays
    });
    taken
}

/// Binds the appearance of `paint` to a face. A binding, not the face's own color, is what every
/// writer reads.
fn paint_face(ir: &mut CadIr, key: IdentityKey, paint: Paint, paints: &mut Paints, added: bool) {
    let appearances = &mut ir.model.appearances;
    let appearance = paints
        .entry(paint)
        .or_insert_with(|| {
            let id = id!(
                AppearanceId,
                "appearance",
                u64::from(u32::from_be_bytes(paint))
            );

            appearances.push(Appearance {
                id: id.clone(),
                name: None,
                asset_guid: None,
                library_id: None,
                visual_guid: None,
                physical_token: None,
                schema: None,
                category: None,
                base_color: color(paint),
                properties: BTreeMap::new(),
                textures: Vec::new(),
            });
            id
        })
        .clone();
    // Share the identity when a face was added. Preserve the existing binding target
    // for an area-less round face too, rather than coloring its preceding face.
    let face = added
        .then(|| ir.geometry.faces.last().map(|face| face.id.clone()))
        .flatten()
        .unwrap_or_else(|| id!(FaceId, "face", key.clone()));
    ir.model.appearance_bindings.push(AppearanceBinding {
        id: id!(AppearanceBindingId, "appearance-binding", key.clone()),
        target: InstanceTarget::new(AppearanceTarget::Face(face)),
        appearance,
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: BTreeMap::new(),
        native_ref: None,
    });
}

/// Adds a face, or returns false when its outer loop has no area.
fn add_face(
    ir: &mut CadIr,
    body: &IdentityKey,
    key: IdentityKey,
    shell: &ShellId,
    face: &dutchman_skp::Face,
    shared: &mut Shared,
) -> Result<bool, Error> {
    let Some((normal, origin)) = normal(&face.outer).zip(face.outer.first().copied()) else {
        return Ok(false);
    };
    let surface = id!(SurfaceId, "surface", key.clone());
    let plane = PlaneSurface::try_new(point(origin), normal, derive_reference_direction(normal))
        .map_err(geometry)?;
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)),
        source_object: None,
    });
    let loops = std::iter::once(&face.outer).chain(&face.holes);
    add_bounded(
        ir,
        body,
        key,
        (shell, surface, Sense::Forward, Some(normal)),
        loops,
        shared,
    )
}

/// Adds a face on a round surface. Its surface is stated with the first face on it.
fn add_round_face(
    ir: &mut CadIr,
    body: &IdentityKey,
    key: IdentityKey,
    shell: &ShellId,
    round: &RoundFace,
    shared: &mut Shared,
) -> Result<bool, Error> {
    let named_after = body.clone().colon(round.named_after as u64);
    let surface = id!(SurfaceId, "surface", named_after.clone());
    if named_after == key {
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(round.surface.clone()),
            source_object: None,
        });
    }
    // The surface looks away from its axis, or from the middle of its profile.
    let sense = if round.outward {
        Sense::Forward
    } else {
        Sense::Reversed
    };
    let outer = std::iter::once(&round.outer);
    let on = (shell, surface, sense, None);
    add_bounded(ir, body, key, on, outer, shared)
}

/// Adds a face with its loops, the outer one first, or returns false when that has no area.
/// A flat face also states its normal.
fn add_bounded<'a>(
    ir: &mut CadIr,
    body: &IdentityKey,
    key: IdentityKey,
    (shell, surface, sense, flat): (&ShellId, SurfaceId, Sense, Option<Vector3>),
    outlines: impl Iterator<Item = &'a Vec<dutchman_skp::Point>>,
    shared: &mut Shared,
) -> Result<bool, Error> {
    let face_id = id!(FaceId, "face", key.clone());
    let mut loops = Vec::new();
    for (index, points) in outlines.enumerate() {
        let loop_key = key.clone().colon(index as u64);
        if let Some(added) = add_loop(ir, body, loop_key, (&face_id, flat), points, shared)? {
            loops.push(added);
        }
    }
    let mut loops = loops.into_iter();
    let Some(outer) = loops.next() else {
        return Ok(false);
    };
    ir.geometry.faces.push(Face {
        id: face_id,
        shell: shell.clone(),
        surface,
        sense,
        loops: FaceLoops::Classified {
            outer,
            inner: loops.collect(),
        },
        name: None,
        color: None,
        tolerance: None,
    });
    Ok(true)
}

fn add_loop(
    ir: &mut CadIr,
    body: &IdentityKey,
    key: IdentityKey,
    (face, flat): (&FaceId, Option<Vector3>),
    points: &[dutchman_skp::Point],
    shared: &mut Shared,
) -> Result<Option<LoopId>, Error> {
    let mut corners: Vec<dutchman_skp::Point> = Vec::with_capacity(points.len());
    for &at in points {
        if corners.last().map(|&last| corner(last)) != Some(corner(at)) {
            corners.push(at);
        }
    }
    while corners.len() > 1
        && corners.first().map(|&at| corner(at)) == corners.last().map(|&at| corner(at))
    {
        corners.pop();
    }
    if corners.len() < 3 {
        return Ok(None);
    }
    let spans = shared.rounds.spans(&corners);
    let mut places = Vec::with_capacity(spans.len());
    for span in &spans {
        places.push(vertex(ir, body, span.start, shared)?);
    }
    let loop_id = id!(LoopId, "loop", key.clone());
    let mut ring = Vec::with_capacity(spans.len());
    let next = places.iter().cycle().skip(1);
    for (index, (span, (&start, &end))) in spans.iter().zip(places.iter().zip(next)).enumerate() {
        let (edge, forward) = match span.arc {
            Some((arc, forward)) => (arc_edge(ir, body, arc, shared)?, forward),
            None => {
                let edge = edge(ir, body, (start, span.start), (end, span.end), shared)?;
                (edge, start < end)
            }
        };
        let coedge = id!(CoedgeId, "coedge", key.clone().colon(index as u64));
        {
            // Holes run the other way around, so this looks into the face there too.
            let along = minus(span.end, span.start);
            shared.uses.push((
                edge,
                Side {
                    coedge: ir.geometry.coedges.len(),
                    inward: flat.and_then(|normal| normal.cross(along).unit()),
                },
            ));
        }
        let edge = shared.first.edge(ir, edge)?;
        ir.geometry.coedges.push(Coedge {
            id: coedge.clone(),
            owner_loop: loop_id.clone(),
            edge,
            radial_next: coedge.clone(),
            sense: if forward {
                Sense::Forward
            } else {
                Sense::Reversed
            },
            pcurves: Vec::new(),
            use_curve: None,
        });
        ring.push(coedge);
    }
    ir.geometry.loops.push(Loop {
        id: loop_id.clone(),
        face: face.clone(),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).map_err(geometry)?),
    });
    Ok(Some(loop_id))
}

fn vertex(
    ir: &mut CadIr,
    body: &IdentityKey,
    at: dutchman_skp::Point,
    shared: &mut Shared,
) -> Result<usize, Error> {
    let count = shared.vertices.len();
    let index = *shared.vertices.entry(corner(at)).or_insert(count);
    if index == count {
        let key = body.clone().colon(index as u64);
        let position = FinitePoint3::new(point(at)).ok_or_else(|| geometry("no position"))?;
        let point = id!(PointId, "point", key.clone());
        ir.geometry
            .points
            .push(Point::new(point.clone(), position, None));
        ir.geometry.vertices.push(Vertex {
            id: id!(VertexId, "vertex", key),
            point,
            tolerance: None,
        });
    }
    Ok(index)
}

/// The straight edge between two corners, running from the lower-numbered one.
fn edge(
    ir: &mut CadIr,
    body: &IdentityKey,
    start: (usize, dutchman_skp::Point),
    end: (usize, dutchman_skp::Point),
    shared: &mut Shared,
) -> Result<usize, Error> {
    let (from, to) = if start.0 < end.0 {
        (start, end)
    } else {
        (end, start)
    };
    let count = shared.edge_count;
    let index = *shared.edges.entry((from.0, to.0)).or_insert(count);
    if index == count {
        shared.edge_count = shared.edge_count.saturating_add(1);
        let along = minus(to.1, from.1);
        let length = along.norm();
        let unit = Vector3::new(along.x / length, along.y / length, along.z / length);
        let line = LineCurve::try_new(point(from.1), unit).map_err(geometry)?;
        let line = SolvedCurveGeometry::Line(line);
        add_edge(
            ir,
            body,
            index,
            (line, [0.0, length]),
            [from.0, to.0],
            shared.first,
        )?;
    }
    Ok(index)
}

/// The edge along an arc, running the way the arc does.
fn arc_edge(
    ir: &mut CadIr,
    body: &IdentityKey,
    number: usize,
    shared: &mut Shared,
) -> Result<usize, Error> {
    if let Some(&index) = shared.arcs.get(&number) {
        return Ok(index);
    }
    let arc = shared.rounds.arcs.get(number).copied();
    let arc = arc.ok_or_else(|| geometry("an arc is missing"))?;
    let [from, to] = arc.ends;
    let ends = [
        vertex(ir, body, from, shared)?,
        vertex(ir, body, to, shared)?,
    ];
    let index = shared.edge_count;
    shared.arcs.insert(number, index);
    shared.edge_count = shared.edge_count.saturating_add(1);
    let circle = SolvedCurveGeometry::Circle(arc.circle);
    add_edge(ir, body, index, (circle, arc.range), ends, shared.first)?;
    Ok(index)
}

/// Adds edge number `index` with its curve, between two vertices.
fn add_edge(
    ir: &mut CadIr,
    body: &IdentityKey,
    index: usize,
    (geometry_of, range): (SolvedCurveGeometry, [f64; 2]),
    [from, to]: [usize; 2],
    first: First,
) -> Result<(), Error> {
    let key = body.clone().colon(index as u64);
    let curve = id!(CurveId, "curve", key.clone());
    ir.geometry.curves.push(Curve {
        id: curve.clone(),
        geometry: CurveGeometry::Solved(geometry_of),
        parameter_range: None,
        source_object: None,
    });
    let ends = EdgeEnds::new(first.vertex(ir, from)?, first.vertex(ir, to)?);
    ir.geometry.edges.push(Edge {
        id: id!(EdgeId, "edge", key),
        carrier: EdgeCarrier::new(Some(curve), Some(range)).map_err(geometry)?,
        ends: Some(ends),
        tolerance: None,
    });
    Ok(())
}

/// The unit normal a loop winds counterclockwise about.
fn normal(points: &[dutchman_skp::Point]) -> Option<Vector3> {
    let base = *points.first()?;
    let mut sum = Vector3::new(0.0, 0.0, 0.0);
    let mut size = 0.0_f64;
    for pair in points.windows(2) {
        let &[a, b] = pair else { continue };
        let (a, b) = (minus(a, base), minus(b, base));
        sum = Vector3::new(
            sum.x + a.y * b.z - a.z * b.y,
            sum.y + a.z * b.x - a.x * b.z,
            sum.z + a.x * b.y - a.y * b.x,
        );
        size = size.max(b.norm());
    }
    let length = sum.norm();
    (length.is_finite() && length > size * size * 1e-12)
        .then(|| Vector3::new(sum.x / length, sum.y / length, sum.z / length))
}

fn color([r, g, b, a]: [u8; 4]) -> Option<Color> {
    let part = |value: u8| f64::from(value) / 255.0;
    Color::new(part(r), part(g), part(b), part(a))
}

fn point([x, y, z]: dutchman_skp::Point) -> Point3 {
    Point3::new(x, y, z)
}

fn minus([a, b, c]: dutchman_skp::Point, [x, y, z]: dutchman_skp::Point) -> Vector3 {
    Vector3::new(a - x, b - y, c - z)
}

fn geometry(why: impl std::fmt::Display) -> Error {
    Error::SketchUp(explained(sketchup_notes::FACE_NOT_STATED, why))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
pub(crate) mod tests {
    fn old_part_overlaps(
        ir: &mut CadIr,
        body: &IdentityKey,
        first: (usize, usize),
        around: &mut Vec<Vec<Side>>,
    ) {
        for number in 0..around.len() {
            let apart = match around.get_mut(number) {
                Some(sides) if sides.len() > 2 => take_overlaps(sides),
                _ => continue,
            };
            for side in apart {
                old_give_own_edge(ir, body, first, number, side, around);
            }
        }
        old_free_an_edge(ir, body, first, around);
    }

    /// Gives one face an edge of its own in the place of edge `number`, which it must be taken out of.
    fn old_give_own_edge(
        ir: &mut CadIr,
        body: &IdentityKey,
        first: (usize, usize),
        number: usize,
        side: Side,
        around: &mut Vec<Vec<Side>>,
    ) {
        let edge = ir.geometry.edges.get(first.0 + number).cloned();
        let curve = ir.geometry.curves.get(first.1 + number).cloned();
        let Some((mut edge, mut curve)) = edge.zip(curve) else {
            return;
        };
        let key = body.clone().colon(around.len() as u64);
        let Ok(carrier) = EdgeCarrier::new(
            Some(id!(CurveId, "curve", key.clone())),
            edge.carrier.param_range().map(|range| range.get()),
        ) else {
            return;
        };
        curve.id = id!(CurveId, "curve", key.clone());
        edge.id = id!(EdgeId, "edge", key);
        edge.carrier = carrier;
        if let Some(coedge) = ir.geometry.coedges.get_mut(side.coedge) {
            coedge.edge = edge.id.clone();
        }
        ir.geometry.curves.push(curve);
        ir.geometry.edges.push(edge);
        around.push(vec![side]);
    }

    /// Leaves a free edge in a shell that has none, where the faces around an edge can't be the outside
    /// of a solid.
    ///
    /// SolidCraft takes a shell without a free edge for a solid. When the faces around one of its edges
    /// don't have material and space between them in turn, it leaves out the whole body. With one free
    /// edge it is a surface, and all of its faces come in.
    fn old_free_an_edge(
        ir: &mut CadIr,
        body: &IdentityKey,
        first: (usize, usize),
        around: &mut Vec<Vec<Side>>,
    ) {
        if around.iter().any(|sides| sides.len() == 1) {
            return;
        }
        let number = around
            .iter()
            .position(|sides| sides.len() > 2 && !take_turns(ir, sides));
        let Some(number) = number else {
            return;
        };
        if let Some(side) = around.get_mut(number).and_then(Vec::pop) {
            old_give_own_edge(ir, body, first, number, side, around);
        }
    }

    #[test]
    fn compact_edge_uses_match_the_original_shell_join() {
        for overlap in [false, true] {
            for free in [false, true] {
                let mut ir = groups();
                let mut around = vec![Vec::new(); ir.geometry.edges.len()];
                // Three sides at one edge, either apart or with two lying on each other.
                for (coedge, inward) in [
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    if overlap {
                        Vector3::new(1.0, 0.0, 0.0)
                    } else {
                        Vector3::new(-1.0, 0.0, 0.0)
                    },
                ]
                .into_iter()
                .enumerate()
                {
                    around[0].push(Side {
                        coedge,
                        inward: Some(inward),
                    });
                    ir.geometry.coedges[coedge].edge = ir.geometry.edges[0].id.clone();
                }
                if free {
                    around[1].push(Side {
                        coedge: 3,
                        inward: None,
                    });
                    ir.geometry.coedges[3].edge = ir.geometry.edges[1].id.clone();
                }
                let mut original = ir.clone();
                let mut expected = around.clone();
                old_part_overlaps(
                    &mut original,
                    &IdentityKey::from(0_u64),
                    (0, 0),
                    &mut expected,
                );
                for sides in expected {
                    link_sides(&mut original, &sides);
                }
                let count = around.len();
                let uses = around
                    .into_iter()
                    .enumerate()
                    .flat_map(|(edge, sides)| sides.into_iter().map(move |side| (edge, side)))
                    .collect();
                join_faces(&mut ir, &IdentityKey::from(0_u64), (0, 0), count, uses);
                assert_eq!(
                    crate::ir_wire::to_string(&ir).unwrap(),
                    crate::ir_wire::to_string(&original).unwrap()
                );
            }
        }
    }

    #[test]
    fn a_part_is_written_once_for_each_size_and_color() {
        let sized = |size: f64, color| {
            let mut instance = placed(0, None, color);
            for at in [0, 5, 10] {
                instance.transform[at] = size;
            }
            instance
        };
        let in_color = |color| [1.0, 2.0, 1.0, 2.0].map(|size| sized(size, color));
        let colors = [None, Some(RED), Some(BLUE)];
        for (painted, wanted) in [(false, 2 * 3), (true, 2)] {
            let mut faces = cube(0.0, 1.0);
            for face in faces.iter_mut().filter(|_| painted) {
                face.color = Some(RED);
            }
            let document = dutchman_skp::Document {
                parts: vec![part(faces)],
                instances: colors.into_iter().flat_map(in_color).collect(),
                ..Default::default()
            };
            let limits = dutchman_skp::Limits::default();
            let document = with_rigid_placements(&document, &limits).unwrap();
            assert_eq!(document.parts.len(), 2);
            let ir = build(&document, &mut Report::default()).unwrap();
            assert_eq!(ir.model.occurrences.len(), 12);
            assert_eq!(ir.geometry.bodies.len(), wanted);
            // The root has a definition too.
            assert_eq!(ir.model.product_definitions.len(), wanted + 1);
        }
    }

    #[test]
    fn an_unwritten_round_face_does_not_paint_the_previous_face() {
        let mut ir = groups();
        let previous = ir.geometry.faces.last().unwrap().id.clone();
        let key = IdentityKey::from(999_u64);
        paint_face(&mut ir, key.clone(), RED, &mut Paints::new(), false);
        let binding = ir.model.appearance_bindings.last().unwrap();
        let AppearanceTarget::Face(face) = &binding.target.entity else {
            panic!("face binding expected")
        };
        assert_eq!(*face, id!(FaceId, "face", key));
        assert_ne!(*face, previous);
        let missing = First {
            vertices: usize::MAX,
            edges: usize::MAX,
        };
        assert!(missing.vertex(&ir, 1).is_err());
        assert!(missing.edge(&ir, 1).is_err());
    }

    #[test]
    fn a_record_names_another_by_the_same_text() {
        let mut faces = cube(0.0, 10.0);
        faces[0].color = Some(RED);
        faces[4].color = Some(RED);
        let mut hollow = part(faces);
        hollow.bodies[0].cavities = vec![cavity(2.0, 8.0)];
        let document = dutchman_skp::Document {
            parts: vec![part(cube(20.0, 30.0)), hollow],
            instances: vec![placed(0, None, None), placed(1, None, Some(BLUE))],
            ..Default::default()
        };
        let ir = build(&document, &mut Report::default()).unwrap();
        let geometry = &ir.geometry;
        assert_eq!([geometry.edges.len(), geometry.vertices.len()], [36, 24]);
        // One curve for each edge, and one point for each vertex.
        assert_eq!([geometry.curves.len(), geometry.points.len()], [36, 24]);
        let edges = geometry.edges.iter().map(|row| (row.id.as_str(), row));
        let edges: BTreeMap<_, _> = edges.collect();
        let points = geometry.points.iter().map(|row| (row.id.as_str(), row));
        let points: BTreeMap<_, _> = points.collect();
        let vertices = geometry.vertices.iter();
        let vertices: BTreeMap<_, _> = vertices.map(|row| (row.id.as_str(), row)).collect();
        let faces = geometry.faces.iter().map(|row| (row.id.as_str(), row));
        let faces: BTreeMap<_, _> = faces.collect();
        for coedge in &geometry.coedges {
            let edge = edges[coedge.edge.as_str()];
            assert!(std::ptr::eq(edge.id.as_str(), coedge.edge.as_str()));
        }
        for edge in &geometry.edges {
            let ends = edge.ends.as_ref().unwrap();
            let [from, to] = [&ends.start, &ends.end].map(|end| {
                let vertex = vertices[end.as_str()];
                assert!(std::ptr::eq(vertex.id.as_str(), end.as_str()));
                points[vertex.point.as_str()].position().get()
            });
            // The edge is as long as its range says, so these are its own corners.
            let range = edge.carrier.param_range().unwrap().get();
            let away = Vector3::new(to.x - from.x, to.y - from.y, to.z - from.z);
            assert!((away.norm() - range[1]).abs() < 1e-9);
        }
        assert_eq!(ir.model.appearance_bindings.len(), 12);
        for binding in &ir.model.appearance_bindings {
            let AppearanceTarget::Face(face) = &binding.target.entity else {
                panic!("a face expected");
            };
            assert!(std::ptr::eq(
                faces[face.as_str()].id.as_str(),
                face.as_str()
            ));
            // The binding is numbered as its face is.
            let number = |id: &str| id.split_once('#').unwrap().1.to_owned();
            assert_eq!(number(binding.id.as_str()), number(face.as_str()));
        }
    }

    /// A model with loose geometry, a group with a block in it, and that block twice more, once in
    /// another color. The block has a hollow body and an open one with walls on each other, and
    /// both have painted faces.
    pub(crate) fn groups() -> CadIr {
        let mut block = part(cube(0.0, 10.0));
        block.bodies[0].cavities = vec![cavity(2.0, 8.0)];
        block.bodies[0].faces[1].color = Some(RED);
        block.bodies[0].layer = Some("Walls".to_owned());
        let walls = [FLOOR, wall(5.0, 0.0, false), wall(8.0, 0.0, true)];
        let mut open = part(cube(20.0, 30.0)).bodies.remove(0);
        open.closed = false;
        open.faces.extend(walls.map(|outline| dutchman_skp::Face {
            outer: outline.to_vec(),
            holes: Vec::new(),
            color: Some(RED),
            ..Default::default()
        }));
        block.bodies.push(open);
        let mut group = part(cube(40.0, 50.0));
        group.name = "Group".to_owned();
        let mut named = placed(1, Some(0), None);
        named.name = Some("Left".to_owned());
        named.hidden = true;
        named.transform[0] = -1.0;
        block.bodies[0].hidden = true;
        let document = dutchman_skp::Document {
            parts: vec![group, block, part(cube(60.0, 70.0))],
            instances: vec![
                placed(0, None, None),
                named,
                placed(1, None, None),
                placed(1, None, Some(BLUE)),
            ],
            root: Some(2),
            ..Default::default()
        };
        build(&document, &mut Report::default()).unwrap()
    }

    pub(crate) fn drawn_model() -> CadIr {
        let mut block = part(cube(0.0, 10.0));
        block.wires.push(dutchman_skp::Wire {
            points: vec![[0.0; 3], [10.0, 0.0, 0.0]],
            ..Default::default()
        });
        let document = dutchman_skp::Document {
            parts: vec![block],
            instances: vec![placed(0, None, None)],
            ..Default::default()
        };
        build(&document, &mut Report::default()).unwrap()
    }

    #[test]
    fn releasing_source_parts_preserves_bytes_and_every_note() {
        let mut block = part(cube(0.0, 10.0));
        block.bodies.push(part(cube(20.0, 30.0)).bodies.remove(0));
        block.wires.push(dutchman_skp::Wire {
            points: vec![[0.0; 3], [10.0, 0.0, 0.0]],
            ..Default::default()
        });
        block.notes.push(dutchman_skp::Note::default());
        let mut mirror = placed(0, None, Some(RED));
        mirror.transform[0] = -1.0;
        mirror.hidden = true;
        let document = dutchman_skp::Document {
            parts: vec![block, open_part("Lid", dutchman_skp::OpenReason::OneFace)],
            instances: vec![placed(0, None, None), placed(1, None, None), mirror],
            untagged_faces: 3,
            ..Default::default()
        };
        for with_history in [false, true] {
            let read = |retain| {
                let mut report = Report::default();
                let (ir, plain) =
                    build_retaining(document.clone(), with_history, retain, &mut report).unwrap();
                (
                    crate::ir_wire::to_string(&ir).unwrap(),
                    serde_json::to_vec(&plain).unwrap(),
                    format!("{report:?}"),
                )
            };
            assert_eq!(read(false), read(true));
        }
        let sizes: Vec<Size> = document.parts.iter().map(Size::of).collect();
        let mut parts = document.parts;
        let mut written = Definitions {
            looks: vec![Some((0, None)), Some((1, None)), Some((0, Some(RED)))],
            list: (0..3)
                .map(|at| ProductDefinition::new(definition_id(at), Storage::Embedded))
                .collect(),
            ..Definitions::default()
        };
        written
            .write_bodies(&mut CadIr::empty(), &mut parts, &sizes, false)
            .unwrap();
        assert!(parts
            .iter()
            .all(|part| part.bodies.is_empty() && part.wires.is_empty()));
        assert_eq!(
            written
                .list
                .iter()
                .map(|row| row.bodies.len())
                .collect::<Vec<_>>(),
            [2, 1, 2]
        );
    }

    use std::path::Path;

    use super::*;
    use crate::Format;

    /// Our own CC0 fixture: a 100 x 60 x 40 mm box in a group moved by 10, 20, 30 mm.
    const BOX: &[u8] = include_bytes!("../tests/fixtures/sketchup_box_group.skp");

    #[test]
    fn a_box_group_is_one_solid_in_one_placed_part() {
        let mut report = Report::default();
        let path = Path::new("box.skp");
        let model = crate::source::decode_source_bytes(
            Format::SketchUp,
            path,
            BOX,
            false,
            &mut report,
            None,
        )
        .unwrap();
        assert_eq!(report.source_version(), Some("17.0.1"));
        let geometry = &model.ir.geometry;
        assert_eq!(geometry.bodies.len(), 1);
        assert_eq!(geometry.bodies[0].kind, BodyKind::Solid);
        let counts = [
            &geometry.faces.len(),
            &geometry.edges.len(),
            &geometry.vertices.len(),
        ];
        assert_eq!(counts, [&6, &12, &8]);
        let [placed] = model.ir.model.occurrences.as_slice() else {
            panic!("one placement expected");
        };
        let at = placed.transform.unwrap().affine_rows().map(|row| row[3]);
        for (at, wanted) in at.iter().zip([10.0, 20.0, 30.0]) {
            assert!((at - wanted).abs() < 1e-9);
        }
        assert!(report.losses().is_empty(), "{:?}", report.losses());
    }

    const RED: Paint = [255, 0, 0, 255];
    const BLUE: Paint = [0, 0, 255, 128];
    const HERE: [f64; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];

    /// The faces of a cube from `low` to `high`, looking outward.
    fn cube(low: f64, high: f64) -> Vec<dutchman_skp::Face> {
        let corner = |bits: usize| [1, 2, 4].map(|bit| if bits & bit == 0 { low } else { high });
        [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ]
        .map(|side| dutchman_skp::Face {
            outer: side.map(corner).to_vec(),
            ..Default::default()
        })
        .to_vec()
    }

    fn part(faces: Vec<dutchman_skp::Face>) -> dutchman_skp::Part {
        dutchman_skp::Part {
            name: "Block".to_owned(),
            bodies: vec![dutchman_skp::Body {
                faces,
                closed: true,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn placed(part: usize, parent: Option<usize>, color: Option<Paint>) -> dutchman_skp::Instance {
        dutchman_skp::Instance {
            part,
            parent,
            name: None,
            transform: HERE,
            layer: None,
            hidden: false,
            color,
            material: None,
            attributes: Vec::new(),
        }
    }

    fn colors_of(ir: &CadIr, definition: usize) -> BTreeSet<String> {
        let prefix = format!("#{definition}:");
        ir.model
            .appearance_bindings
            .iter()
            .filter(|binding| binding.id.as_str().contains(&prefix))
            .map(|binding| binding.appearance.to_string())
            .collect()
    }

    #[test]
    fn unpainted_faces_take_the_nearest_placement_color() {
        let mut faces = cube(0.0, 1.0);
        faces[0].color = Some(RED);
        let document = dutchman_skp::Document {
            parts: vec![
                dutchman_skp::Part {
                    name: "Group".to_owned(),
                    ..Default::default()
                },
                part(faces),
            ],
            instances: vec![
                placed(0, None, Some(BLUE)),
                placed(1, Some(0), None),
                placed(1, None, None),
                placed(1, None, Some(BLUE)),
            ],
            ..Default::default()
        };
        let mut report = Report::default();
        let ir = build(&document, &mut report).unwrap();
        // The root, the group, the block in blue, and the block unpainted.
        assert_eq!(ir.model.product_definitions.len(), 4);
        assert_eq!(ir.geometry.bodies.len(), 2);
        assert_eq!(ir.model.occurrences.len(), 4);
        assert_eq!(ir.model.appearances.len(), 2);
        assert_eq!(colors_of(&ir, 2).len(), 2);
        assert_eq!(colors_of(&ir, 3).len(), 1);
        assert_eq!(ir.model.appearance_bindings.len(), 7);
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some(COPIED_FOR_COLOR)));
    }

    /// A part with a name and no body.
    fn empty(name: &str) -> dutchman_skp::Part {
        dutchman_skp::Part {
            name: name.to_owned(),
            ..Default::default()
        }
    }

    /// Guides alone, a group of those, and a group that also holds a block two levels down.
    fn with_empty_components() -> dutchman_skp::Document {
        dutchman_skp::Document {
            parts: vec![
                empty("Guides"),
                empty("Group of guides"),
                empty("Group"),
                part(cube(0.0, 1.0)),
                empty("Inner group"),
            ],
            instances: vec![
                placed(0, None, None),
                placed(1, None, Some(RED)),
                placed(0, Some(1), None),
                placed(2, None, None),
                placed(0, Some(3), None),
                placed(4, Some(3), None),
                placed(3, Some(5), None),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn components_with_no_faces_inside_are_left_out_and_counted() {
        let mut report = Report::default();
        let ir = build(&with_empty_components(), &mut report).unwrap();
        // The outer group, the inner one, and the block, each inside the one before.
        assert_eq!(ir.model.occurrences.len(), 3);
        let names = ir.model.product_definitions.iter();
        let names: Vec<_> = names
            .filter_map(|definition| definition.source_name.as_deref())
            .collect();
        assert_eq!(names, ["Group", "Inner group", "Block"]);
        assert_eq!(
            details(&report, NO_FACES_INSIDE),
            [
                "4 placed components or groups are left out, as they hold no faces or lines, only \
              things such as guides or texts"
            ]
        );
    }

    #[test]
    fn a_component_with_only_a_drawn_line_stays() {
        let mut document = with_empty_components();
        document.parts[0].name = "Line".to_owned();
        document.parts[0].wires = vec![dutchman_skp::Wire {
            points: vec![[0.0; 3], [10.0, 0.0, 0.0]],
            ..Default::default()
        }];
        // Neither a line nor a face, still.
        document.parts.push(empty("Guides"));
        let guides = document.parts.len() - 1;
        document.instances.push(placed(guides, None, None));
        let mut report = Report::default();
        let ir = build(&document, &mut report).unwrap();
        // The line by itself, in the group of its own, and in the group with the block.
        assert_eq!(ir.model.occurrences.len(), 7);
        let names = ir.model.product_definitions.iter();
        let names: Vec<_> = names
            .filter_map(|definition| definition.source_name.as_deref())
            .collect();
        assert!(names.contains(&"Line") && names.contains(&"Group of guides"));
        assert!(!names.contains(&"Guides"), "{names:?}");
        assert_eq!(ir.design.sketches.len(), 1);
        assert_eq!(
            details(&report, NO_FACES_INSIDE),
            [
                "1 placed component or group is left out, as it holds no faces or lines, only \
              things such as guides or texts"
            ]
        );
        assert_eq!(report.sketchup().unwrap().drawn_lines, 1);
    }

    #[test]
    fn what_the_file_holds_is_counted_without_what_is_left_out() {
        let mut document = with_empty_components();
        document.unit = Some(dutchman_skp::Unit::Foot);
        document
            .parts
            .push(open_part("Lid", dutchman_skp::OpenReason::OneFace));
        let lid = document.parts.len() - 1;
        document.instances.push(placed(lid, None, None));
        document.instances.push(placed(lid, None, None));
        let mut report = Report::default();
        build(&document, &mut report).unwrap();
        assert_eq!(
            report.sketchup(),
            Some(&SketchUpContents {
                unit: Some("foot"),
                parts: 4,
                placements: 5,
                closed_bodies: 1,
                open_bodies: 1,
                drawn_lines: 0,
            })
        );
    }

    #[test]
    fn components_stay_when_the_reader_did_not_reach_all_faces() {
        let mut document = with_empty_components();
        for (read, written) in [(5, 7), (6, 3)] {
            document.older_faces = Some(dutchman_skp::OlderFaces { read, in_file: 6 });
            let mut report = Report::default();
            let ir = build(&document, &mut report).unwrap();
            assert_eq!(ir.model.occurrences.len(), written);
            assert_eq!(
                details(&report, NO_FACES_INSIDE).is_empty(),
                written == document.instances.len()
            );
        }
    }

    #[test]
    fn a_fully_painted_part_is_one_definition_however_it_is_placed() {
        let mut faces = cube(0.0, 1.0);
        for face in &mut faces {
            face.color = Some(RED);
        }
        let document = dutchman_skp::Document {
            parts: vec![part(faces)],
            instances: vec![placed(0, None, None), placed(0, None, Some(BLUE))],
            ..Default::default()
        };
        let ir = build(&document, &mut Report::default()).unwrap();
        assert_eq!(ir.geometry.bodies.len(), 1);
        assert_eq!(ir.model.appearances.len(), 1);
    }

    /// An open body of flat faces, and how many faces are at each of its edges.
    fn faces_per_edge(outlines: &[[dutchman_skp::Point; 4]]) -> Vec<usize> {
        let faces = outlines.iter().map(|outline| dutchman_skp::Face {
            outer: outline.to_vec(),
            ..cube(0.0, 1.0).remove(0)
        });
        let mut open = part(faces.collect());
        open.bodies[0].closed = false;
        let document = dutchman_skp::Document {
            parts: vec![open],
            root: Some(0),
            ..Default::default()
        };
        let ir = build(&document, &mut Report::default()).unwrap();
        assert_eq!(ir.geometry.faces.len(), outlines.len());
        assert_eq!(ir.geometry.curves.len(), ir.geometry.edges.len());
        let mut counts: Vec<_> = ir
            .geometry
            .edges
            .iter()
            .map(|edge| {
                let at = |coedge: &&Coedge| coedge.edge == edge.id;
                ir.geometry.coedges.iter().filter(at).count()
            })
            .collect();
        counts.sort_unstable();
        counts
    }

    const FLOOR: [dutchman_skp::Point; 4] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 4.0, 0.0],
        [0.0, 4.0, 0.0],
    ];

    /// A rectangle on the floor's first edge, leaning by `lean`, seen from either side.
    fn wall(height: f64, lean: f64, turned: bool) -> [dutchman_skp::Point; 4] {
        let mut wall = [
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, lean, height],
            [0.0, lean, height],
        ];
        if turned {
            wall.reverse();
        }
        wall
    }

    #[test]
    fn walls_that_meet_at_an_edge_share_it() {
        let counts = faces_per_edge(&[FLOOR, wall(5.0, 0.0, false), wall(5.0, -3.0, true)]);
        assert_eq!(counts, [1, 1, 1, 1, 1, 1, 1, 1, 1, 3]);
    }

    #[test]
    fn a_wall_on_another_has_its_own_edge() {
        for turned in [false, true] {
            let on = wall(8.0, 0.0, turned);
            let counts = faces_per_edge(&[FLOOR, wall(5.0, 0.0, false), on]);
            assert_eq!(counts, [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2]);
            // The one that the angles start from is not special.
            let counts = faces_per_edge(&[wall(5.0, 0.0, false), on, FLOOR]);
            assert_eq!(counts, [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2]);
        }
    }

    #[test]
    fn three_walls_on_each_other_have_three_edges() {
        let walls = [3.0, 5.0, 8.0].map(|height| wall(height, 0.0, false));
        assert_eq!(faces_per_edge(&walls), [1; 12]);
    }

    /// The corners of a box, each side seen from outside.
    fn sides(low: dutchman_skp::Point, high: dutchman_skp::Point) -> Vec<[dutchman_skp::Point; 4]> {
        let at = |x: usize, y: usize, z: usize| {
            [
                [low[0], high[0]][x],
                [low[1], high[1]][y],
                [low[2], high[2]][z],
            ]
        };
        vec![
            [at(0, 0, 0), at(0, 1, 0), at(1, 1, 0), at(1, 0, 0)],
            [at(0, 0, 1), at(1, 0, 1), at(1, 1, 1), at(0, 1, 1)],
            [at(0, 0, 0), at(1, 0, 0), at(1, 0, 1), at(0, 0, 1)],
            [at(1, 0, 0), at(1, 1, 0), at(1, 1, 1), at(1, 0, 1)],
            [at(1, 1, 0), at(0, 1, 0), at(0, 1, 1), at(1, 1, 1)],
            [at(0, 1, 0), at(0, 0, 0), at(0, 0, 1), at(0, 1, 1)],
        ]
    }

    #[test]
    fn a_sheet_drawn_twice_is_written_once() {
        let folded = [FLOOR, wall(5.0, 0.0, false)];
        let once = faces_per_edge(&folded);
        // Again from another corner, the second one seen from the other side.
        let mut again = folded;
        again[0].rotate_left(1);
        again[1].reverse();
        let faces = folded
            .iter()
            .chain(&again)
            .map(|outline| dutchman_skp::Face {
                outer: outline.to_vec(),
                ..cube(0.0, 1.0).remove(0)
            });
        let mut open = part(faces.collect());
        open.bodies[0].closed = false;
        let mut document = dutchman_skp::Document {
            parts: vec![open],
            root: Some(0),
            ..Default::default()
        };
        let mut report = Report::default();
        let ir = build(&document, &mut report).unwrap();
        assert_eq!(ir.geometry.faces.len(), 2);
        assert_eq!(ir.geometry.edges.len(), once.len());
        let [note] = details(&report, FACE_DOUBLED).try_into().unwrap();
        assert!(note.starts_with("2 faces left out"), "{note}");
        // One with a hole is not the same as one without.
        let hole = [[1.0, 1.0, 0.0], [2.0, 1.0, 0.0], [2.0, 2.0, 0.0]];
        document.parts[0].bodies[0].faces[2].holes = vec![hole.to_vec()];
        let ir = build(&document, &mut Report::default()).unwrap();
        assert_eq!(ir.geometry.faces.len(), 3);
    }

    #[test]
    fn a_wall_that_keeps_a_body_from_being_a_solid_leaves_a_free_edge() {
        // Two rooms with one wall between them: four edges with three faces, and no free one.
        let mut outlines = sides([0.0; 3], [4.0, 5.0, 6.0]);
        outlines.extend(sides([4.0, 0.0, 0.0], [9.0, 5.0, 6.0]));
        // The second room's own copy of the wall.
        outlines.remove(11);
        let counts = faces_per_edge(&outlines);
        let (free, shared) = (counts[0], &counts[1..]);
        assert_eq!(free, 1);
        assert_eq!(shared.iter().filter(|&&count| count == 3).count(), 3);
        assert_eq!(shared.iter().filter(|&&count| count == 2).count(), 17);
    }

    #[test]
    fn solids_that_touch_along_an_edge_keep_it_whole() {
        let mut outlines = sides([0.0; 3], [4.0, 5.0, 6.0]);
        outlines.extend(sides([4.0, 5.0, 0.0], [9.0, 8.0, 6.0]));
        let counts = faces_per_edge(&outlines);
        assert_eq!(counts.last(), Some(&4));
        assert_eq!(counts[..counts.len() - 1], [2; 22]);
    }

    /// A hollow the shape of a cube, its faces looking inward.
    fn cavity(low: f64, high: f64) -> dutchman_skp::Cavity {
        let mut faces = cube(low, high);
        for face in &mut faces {
            face.outer.reverse();
        }
        dutchman_skp::Cavity {
            faces,
            ..Default::default()
        }
    }

    #[test]
    fn a_cavity_is_an_inner_shell_of_its_solid() {
        let mut hollow = part(cube(0.0, 10.0));
        hollow.bodies[0].cavities = vec![cavity(2.0, 8.0)];
        let document = dutchman_skp::Document {
            parts: vec![hollow],
            root: Some(0),
            ..Default::default()
        };
        let mut report = Report::default();
        let ir = build(&document, &mut report).unwrap();
        assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
        assert_eq!(ir.geometry.regions.len(), 1);
        assert_eq!(ir.geometry.regions[0].stated_shells().count(), 2);
        assert_eq!(ir.geometry.shells.len(), 2);
        assert_eq!(ir.geometry.faces.len(), 12);
        assert_eq!(ir.geometry.edges.len(), 24);
        assert!(report.losses().is_empty(), "{:?}", report.losses());
    }

    #[test]
    fn two_cavities_are_two_inner_shells_after_the_outer_one() {
        let mut hollow = part(cube(0.0, 10.0));
        hollow.bodies[0].cavities = vec![cavity(1.0, 3.0), cavity(5.0, 9.0)];
        let colors: [Paint; 3] = [RED, BLUE, [0, 255, 0, 255]];
        let body = &mut hollow.bodies[0];
        body.faces[0].color = Some(colors[0]);
        body.cavities[0].faces[0].color = Some(colors[1]);
        body.cavities[1].faces[0].color = Some(colors[2]);
        let document = dutchman_skp::Document {
            parts: vec![hollow],
            root: Some(0),
            ..Default::default()
        };
        let mut report = Report::default();
        let ir = build(&document, &mut report).unwrap();
        assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
        let shells: Vec<_> = ir.geometry.regions[0].stated_shells().collect();
        assert_eq!(shells.len(), 3);
        // Each shell has its own six faces, and the painted one tells which shell it is.
        for (shell, paint) in shells.into_iter().zip(colors) {
            let faces = ir.geometry.faces.iter().filter(|face| face.shell == *shell);
            let faces: Vec<_> = faces.map(|face| face.id.clone()).collect();
            assert_eq!(faces.len(), 6);
            let bindings = ir.model.appearance_bindings.iter();
            let painted: Vec<_> = bindings
                .filter(|binding| match &binding.target.entity {
                    AppearanceTarget::Face(face) => faces.contains(face),
                    _ => false,
                })
                .map(|binding| binding.appearance.clone())
                .collect();
            let wanted = id!(
                AppearanceId,
                "appearance",
                u64::from(u32::from_be_bytes(paint))
            );
            assert_eq!(painted, [wanted]);
        }
        assert!(report.losses().is_empty(), "{:?}", report.losses());
    }

    #[test]
    fn a_body_is_hidden_with_its_cavities_and_has_their_tags() {
        for (hidden, visible) in [(true, false), (false, true)] {
            let mut hollow = part(cube(0.0, 10.0));
            hollow.bodies[0].hidden = true;
            hollow.bodies[0].layer = Some("Walls".to_owned());
            let mut inner = cavity(2.0, 8.0);
            inner.hidden = hidden;
            inner.layer = Some("Core".to_owned());
            hollow.bodies[0].cavities = vec![inner];
            let document = dutchman_skp::Document {
                parts: vec![hollow],
                root: Some(0),
                ..Default::default()
            };
            let ir = build(&document, &mut Report::default()).unwrap();
            assert_eq!(ir.geometry.bodies[0].visible, Some(visible));
            let layers = ir.model.presentation_layers.iter();
            let tags: BTreeSet<_> = layers.map(|layer| layer.name.as_str()).collect();
            assert_eq!(tags, BTreeSet::from(["Core", "Walls"]));
        }
    }

    #[test]
    fn tags_and_hidden_state_are_kept_and_what_is_lost_is_said() {
        let mut block = part(cube(0.0, 1.0));
        block.bodies[0].layer = Some("Walls".to_owned());
        block.bodies[0].hidden = true;
        let mut instance = placed(0, None, None);
        instance.layer = Some("Walls".to_owned());
        instance.hidden = true;
        let document = dutchman_skp::Document {
            parts: vec![block],
            instances: vec![instance],
            unnamed_tags: 3,
            shown_hidden_faces: 2,
            unread_tag_folders: true,
            ..Default::default()
        };
        let mut report = Report::default();
        let ir = build(&document, &mut report).unwrap();
        assert_eq!(ir.geometry.bodies[0].visible, Some(false));
        assert_eq!(ir.model.occurrences[0].visible, Some(false));
        let [layer] = ir.model.presentation_layers.as_slice() else {
            panic!("one tag expected");
        };
        assert_eq!(layer.name, "Walls");
        assert_eq!(layer.items.len(), 2);
        let codes: Vec<_> = report
            .losses()
            .iter()
            .filter_map(|loss| loss.code.as_deref())
            .collect();
        assert_eq!(
            codes,
            [
                TAGS_NOT_WRITTEN,
                TAG_UNNAMED,
                HIDDEN_FACES_SHOWN,
                TAG_FOLDERS_UNREAD
            ]
        );
        assert_eq!(
            details(&report, HIDDEN_FACES_SHOWN),
            [
                "2 hidden faces show, counted once per component: a body or a cavity can only be \
              hidden as a whole, and not all of its faces are"
            ]
        );
    }

    #[test]
    fn a_tag_that_is_lost_is_said_for_placements_and_faces() {
        let mut document = dutchman_skp::Document {
            parts: vec![part(cube(0.0, 1.0))],
            instances: vec![placed(0, None, None)],
            unnamed_placement_tags: 1,
            untagged_faces: 5,
            ..Default::default()
        };
        let mut report = Report::default();
        build(&document, &mut report).unwrap();
        assert_eq!(report.losses().len(), 2, "{:?}", report.losses());
        let [placement] = details(&report, TAG_UNNAMED).try_into().unwrap();
        assert!(
            placement.starts_with("1 placed component or group has a tag"),
            "{placement}"
        );
        let [faces] = details(&report, TAGS_NOT_WRITTEN).try_into().unwrap();
        assert!(faces.starts_with("5 tagged faces, counted"), "{faces}");

        // Beside each kind that can have such a tag, each has its own count.
        document.unnamed_tags = 2;
        document.unnamed_wires = 3;
        let mut report = Report::default();
        build(&document, &mut report).unwrap();
        let said = details(&report, TAG_UNNAMED);
        assert_eq!(said.len(), 3, "{said:?}");
        for count in ["3 drawn lines", "2 faces", "1 placed component"] {
            assert!(said.iter().any(|note| note.starts_with(count)), "{said:?}");
        }
    }

    /// A block with one face gone, so that it stays open for `reason`.
    fn open_part(name: &str, reason: dutchman_skp::OpenReason) -> dutchman_skp::Part {
        let mut faces = cube(0.0, 1.0);
        faces.pop();
        let mut open = part(faces);
        open.name = name.to_owned();
        open.bodies[0].closed = false;
        open.bodies[0].open = Some(dutchman_skp::Open {
            reason,
            many_faces: 0,
            one_face: 4,
            face_twice: 0,
            at: [25.4, 12.7, -0.01],
        });
        open
    }

    fn details(report: &Report, code: &str) -> Vec<String> {
        report
            .losses()
            .iter()
            .filter(|loss| loss.code.as_deref() == Some(code))
            .map(|loss| loss.detail.clone())
            .collect()
    }

    #[test]
    fn open_bodies_are_one_note_that_says_why_and_where() {
        use dutchman_skp::OpenReason;
        let document = dutchman_skp::Document {
            parts: vec![
                open_part("Lid", OpenReason::ManyFaces),
                open_part("Box", OpenReason::OneFace),
                open_part("Tray", OpenReason::OneFace),
            ],
            instances: (0..3).map(|at| placed(at, None, None)).collect(),
            ..Default::default()
        };
        let mut report = Report::default();
        let ir = build(&document, &mut report).unwrap();
        assert!(ir.geometry.bodies.iter().all(|b| b.kind == BodyKind::Sheet));
        assert_eq!(
            details(&report, OPEN_BODIES),
            [
                "3 bodies stay surfaces, not solids, as their faces do not close: \
              2 with an edge that has only one face, such as at a gap; \
              1 with an edge shared by three or more faces, such as at a wall inside. \
              To find the first, look in the part \"Lid\" at (25.4, 12.7, 0) mm, \
              in its own coordinates."
            ]
        );
    }

    #[test]
    fn each_reason_about_a_face_or_a_short_edge_is_said() {
        use dutchman_skp::OpenReason;
        for (reason, said) in [
            (
                OpenReason::ThinFace,
                "1 with a face too thin to have a plane.",
            ),
            (
                OpenReason::BentFace,
                "1 with a face whose corners do not lie in one plane.",
            ),
            (
                OpenReason::ShortEdge,
                "1 with an edge too short to keep its two ends apart.",
            ),
        ] {
            let document = dutchman_skp::Document {
                parts: vec![open_part("Lid", reason)],
                root: Some(0),
                ..Default::default()
            };
            let mut report = Report::default();
            build(&document, &mut report).unwrap();
            let notes = details(&report, OPEN_BODIES);
            assert_eq!(notes.len(), 1);
            assert!(notes[0].contains(said), "{notes:?}");
        }
    }

    #[test]
    fn faces_with_a_fault_are_one_note_by_kind() {
        let mut document = dutchman_skp::Document {
            parts: vec![part(cube(0.0, 1.0))],
            root: Some(0),
            thin_faces: 2,
            bent_faces: 1,
            invalid_faces: 3,
            unchecked_faces: 4,
            ..Default::default()
        };
        let mut report = Report::default();
        build(&document, &mut report).unwrap();
        assert_eq!(report.losses().len(), 1);
        assert_eq!(
            details(&report, FACE_FAULTS),
            [
                "faces with a fault in the file: 2 too thin to have a plane; \
              1 with corners out of one plane, split into triangles where that is certain; \
              3 with an outline that crosses or touches itself or another, or a hole outside it, \
              kept as drawn; \
              4 not checked for such outlines, as that would take too long"
            ]
        );
        (document.thin_faces, document.bent_faces) = (0, 0);
        document.unchecked_faces = 0;
        let mut report = Report::default();
        build(&document, &mut report).unwrap();
        assert_eq!(
            details(&report, FACE_FAULTS),
            [
                "faces with a fault in the file: 3 with an outline that crosses or touches itself \
              or another, or a hole outside it, kept as drawn"
            ]
        );
    }

    #[test]
    fn a_thin_face_is_in_one_note_only() {
        // The reader found three thin faces and kept one, which has no area.
        let mut open = open_part("Lid", dutchman_skp::OpenReason::ThinFace);
        open.bodies[0].faces.push(dutchman_skp::Face {
            outer: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.5, 0.0, 0.0]],
            ..Default::default()
        });
        // Placed at two sizes, it is in two parts.
        let mut large = placed(0, None, None);
        for at in [0, 5, 10] {
            large.transform[at] = 2.0;
        }
        let document = dutchman_skp::Document {
            parts: vec![open],
            instances: vec![placed(0, None, None), large],
            thin_faces: 3,
            ..Default::default()
        };
        let document = with_rigid_placements(&document, &dutchman_skp::Limits::default()).unwrap();
        assert_eq!(document.parts.len(), 2);
        let mut report = Report::default();
        build(&document, &mut report).unwrap();
        assert_eq!(
            details(&report, FACE_FAULTS),
            ["faces with a fault in the file: 2 too thin to have a plane"]
        );
        assert_eq!(
            details(&report, FACE_DEGENERATE),
            ["2 faces left out, counting each copy written: too thin to have a plane"]
        );
    }

    #[test]
    fn what_is_not_read_is_one_note_with_counts() {
        let document = dutchman_skp::Document {
            parts: vec![part(cube(0.0, 1.0))],
            root: Some(0),
            left_out: dutchman_skp::LeftOut {
                edges: 42,
                textures: 2,
                scenes: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut report = Report::default();
        build(&document, &mut report).unwrap();
        assert_eq!(report.losses().len(), 1);
        assert_eq!(
            details(&report, LEFT_OUT),
            [
                "not read from the file: 42 edges, 2 textures, and 1 scene; \
              the edges counted are those that no face uses, and that have no length or no usable end; \
              a textured material keeps only its color"
            ]
        );
    }

    #[test]
    fn a_file_without_faces_says_what_it_holds_and_what_to_do() {
        let left_out = dutchman_skp::LeftOut {
            edges: 42,
            unplaced_components: 1,
            ..Default::default()
        };
        let said = refusal(dutchman_skp::Error::NoFaces(left_out)).to_string();
        assert!(
            said.contains("42 edges and 1 component placed nowhere"),
            "{said}"
        );
        assert!(
            said.contains("draw the edges again or place the components in the model"),
            "{said}"
        );
    }

    #[test]
    fn faces_that_face_opposite_ways_are_one_note_with_a_count() {
        // One side of the block is turned over, and another is gone, so that it stays open.
        let mut faces = cube(0.0, 1.0);
        faces.remove(0);
        let last = faces.len() - 1;
        faces[last].outer.reverse();
        let mut open = part(faces);
        open.bodies[0].closed = false;
        let document = dutchman_skp::Document {
            parts: vec![open],
            root: Some(0),
            ..Default::default()
        };
        let mut report = Report::default();
        let mut ir = build(&document, &mut report).unwrap();
        crate::decode::check_design(&mut ir, &mut report).unwrap();
        let said = |report: &Report| {
            let same = report
                .losses()
                .iter()
                .filter(|loss| loss.detail == SAME_WAY);
            same.count()
        };
        let found = said(&report);
        assert!(
            found > 0 && found.is_multiple_of(2),
            "{:?}",
            report.losses()
        );
        sum_up_checks(&mut report);
        assert_eq!(said(&report), 0);
        let [note] = details(&report, FACES_OPPOSED).try_into().unwrap();
        assert!(note.starts_with(&(found / 2).to_string()), "{note}");
        // Without any, nothing is said.
        let before = report.losses().len();
        sum_up_checks(&mut report);
        assert_eq!(report.losses().len(), before);
    }

    #[test]
    fn each_kind_of_file_without_faces_has_its_own_refusal() {
        for (edges, unplaced_components, pictures, wanted) in [
            (0, 0, 1, sketchup_notes::NO_FACES),
            (2, 0, 0, sketchup_notes::ONLY_EDGES),
            (0, 3, 0, sketchup_notes::ONLY_UNPLACED),
            (2, 3, 0, sketchup_notes::EDGES_AND_UNPLACED),
        ] {
            let left_out = dutchman_skp::LeftOut {
                edges,
                unplaced_components,
                pictures,
                ..Default::default()
            };
            let details = format!("{wanted} Details: it holds only {left_out}");
            let Error::SketchUp(said) = refusal(dutchman_skp::Error::NoFaces(left_out)) else {
                panic!("a refusal of a SketchUp file expected");
            };
            assert_eq!(said, details);
        }
    }

    #[test]
    fn the_display_unit_is_stated_and_changes_no_geometry() {
        let mut document = dutchman_skp::Document {
            parts: vec![part(cube(0.0, 10.0))],
            instances: vec![placed(0, None, None)],
            ..Default::default()
        };
        let plain = build(&document, &mut Report::default()).unwrap();
        document.unit = Some(dutchman_skp::Unit::Foot);
        let feet = build(&document, &mut Report::default()).unwrap();
        assert!(plain.geometry.points.iter().eq(feet.geometry.points.iter()));
        let units: Vec<_> = feet
            .model
            .product_definitions
            .iter()
            .filter_map(|definition| definition.units.as_ref().map(|units| units.length))
            .collect();
        assert_eq!(units, [UnitSymbol::Ft]);
    }

    #[test]
    fn faces_the_reader_did_not_reach_make_the_result_partial() {
        let older = |read, in_file, size| {
            let mut report = Report::default();
            let faces = dutchman_skp::OlderFaces { read, in_file };
            report_older(faces, size, "Bus", &mut report);
            report
        };
        let part = older(612, 1647, LARGE);
        let said = part.incomplete_message().unwrap();
        assert!(said.contains("1035 of 1647 faces"), "{said}");
        assert!(said.contains("Bus"), "{said}");
        let [note] = details(&part, FACES_UNREAD).try_into().unwrap();
        assert!(note.starts_with("612 of about 1647 faces read"), "{note}");
        assert_eq!(part.losses().len(), 1);
        // Records that only look like faces are not in this count, so more read is no loss.
        for (read, in_file) in [(6, 6), (7, 6), (0, 0)] {
            let whole = older(read, in_file, LARGE);
            assert_eq!(whole.incomplete_message(), None);
            assert!(whole.losses().is_empty());
        }
        let large = older(6, 6, LARGE + 1);
        assert_eq!(
            details(&large, OLDER_LARGE),
            ["reading this file can take several minutes"]
        );
        assert_eq!(large.incomplete_message(), None);
    }

    #[test]
    fn a_damaged_file_says_what_to_do() {
        let mut report = Report::default();
        // The start of a packed file, cut off.
        let error = read(b"PK\x03\x04", "Box", false, &mut report).unwrap_err();
        // The SketchUp reader is our own, so no other project is named.
        assert_eq!((error.kind(), error.upstream()), ("decode", None));
        let error = error.to_string();
        assert!(error.contains("save it again"), "{error}");
    }
}
