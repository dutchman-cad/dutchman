//! Whether the written geometry holds everything the source does.
//!
//! A part is incomplete when the STEP writer leaves out a surface face, or when it opens with
//! fewer faces or bodies than the source holds, or when a source solid opens as an open
//! surface or without a volume. Faces that SolidCraft merges are not missing, and neither are
//! cavities too small to make or to see, which it leaves out. A solid shows that nothing else
//! is gone by closing; a surface body can't, so the surface bodies may together open with no
//! fewer faces than merging explains. Where all their faces are flat, their area must agree too.
//! Explicit writer omissions never count as merges.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::declared_measures::{DeclaredQuantity, DeclaredTarget};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{BodyKind, Face};
use dutchman_core::{MissingBody, MissingGeometry, MissingReason, Model, Report, Severity, Stage};

use crate::{
    edge_gaps::solid_label,
    tolerances::{FACE_DIRECTION, FACE_POSITION_MM, NO_CAVITY_MM},
    verify::Opened,
    GEOMETRY,
};

pub(crate) mod flat;
pub(crate) mod writer;

/// The loss code for a part with surface bodies whose faces could not be compared.
const FACES_NOT_COMPARED: &str = "geometry/faces-not-compared";

/// The code for the note that bodies of the written design are open surfaces.
const OPEN_SURFACE: &str = "geometry/open-surface";

/// The loss code for an assembly that lacks surface faces no part lacks on its own.
const ASSEMBLY_FACES_MISSING: &str = "geometry/assembly-faces-missing";

/// The cadmpeg STEP loss for faces that the file leaves out because it can't state their surface.
const SURFACE_NOT_WRITTEN: &str = "step/geometry.unknown-surface-face-omitted";

/// The surface faces an opened assembly lacks beyond what merging explains.
#[derive(Debug)]
pub(crate) struct SurfaceShortage {
    /// The distinct parts with a surface body: the sum can't tell which one lacks faces.
    pub parts: Vec<bool>,
    /// The surface faces the assembly has fewer than its placed parts.
    pub gone: u64,
    /// How many of those merging can explain at most.
    pub merged: u64,
    /// SolidCraft shows more closed bodies than the parts have solids, or a closed one without
    /// a volume, so a surface body may be among them with its faces.
    pub closed: bool,
}

/// What the source holds of one part.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Source {
    name: String,
    source_file: Option<String>,
    faces: u64,
    /// Those and the faces of the cavities too small to make.
    all_faces: u64,
    /// The faces among `faces` that belong to surface bodies.
    sheet_faces: u64,
    /// Surface faces the STEP writer explicitly left out, before any merge allowance.
    omitted_sheet_faces: u64,
    /// Those omissions not already counted among the unread faces.
    omitted_read_sheet_faces: u64,
    /// Faces whose surface was read neither as a shape nor as a construction.
    unread_faces: u64,
    /// Of `unread_faces`, those only the reader's report names: the geometry doesn't hold them.
    unstated_faces: u64,
    /// Faces whose surface was read only as a construction (an extruded curve), which the STEP
    /// file states as such.
    constructed_faces: u64,
    /// Only the first of several features is there, rebuilt by the reader, so an unknown part of
    /// the shape is missing.
    first_feature_only: bool,
    unread_edges: u64,
    solids: u64,
    bodies: u64,
    /// The volume of its solids together, when the source states it, and how far its rounding
    /// may be from the real one.
    volume: Option<(f64, f64)>,
}

impl Source {
    pub(crate) fn of(model: &Model) -> Self {
        let geometry = &model.ir.geometry;
        // The surfaces without a solved shape, each with the construction that states it, if any.
        let unsolved_surfaces: HashMap<_, _> = geometry
            .surfaces
            .iter()
            .filter(|surface| {
                matches!(
                    surface.geometry.solved(),
                    None | Some(SolvedSurfaceGeometry::Unknown { .. })
                )
            })
            .map(|surface| (&surface.id, surface.geometry.procedural_construction()))
            .collect();
        let unread_curves: HashSet<_> = geometry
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
        let shells: HashMap<_, _> = geometry
            .shells
            .iter()
            .map(|shell| (&shell.id, &shell.region))
            .collect();
        let regions: HashMap<_, _> = geometry
            .regions
            .iter()
            .map(|region| (&region.id, &region.body))
            .collect();
        let with_faces: HashSet<_> = geometry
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
        let specks = specks(geometry);
        // Faces the reader left out of the geometry: the source holds them, and nothing opens.
        // Faces of a feature that the reader rebuilt itself are there, though it names them.
        let named = model.ir.unstated_faces();
        let any_rebuilt = named > 0 && geometry.bodies.iter().any(rebuilt);
        let unstated = if any_rebuilt { 0 } else { named };
        Self {
            name: model.name.clone(),
            source_file: model.source_file.clone(),
            faces: geometry
                .faces
                .iter()
                .filter(|face| !specks.contains(&face.shell))
                .count() as u64
                + unstated,
            all_faces: geometry.faces.len() as u64 + unstated,
            sheet_faces: sheet_faces(geometry),
            omitted_sheet_faces: 0,
            omitted_read_sheet_faces: 0,
            unread_faces: geometry
                .faces
                .iter()
                .filter(|face| matches!(unsolved_surfaces.get(&face.surface), Some(None)))
                .count() as u64
                + unstated,
            unstated_faces: unstated,
            constructed_faces: geometry
                .faces
                .iter()
                .filter(|face| matches!(unsolved_surfaces.get(&face.surface), Some(Some(_))))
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
            // A body that was read beside a rebuilt one may lack some of the faces named.
            first_feature_only: any_rebuilt
                && !(only_feature(model) && geometry.bodies.iter().all(rebuilt)),
            volume: stated_volume(model),
        }
    }

    /// The source as the STEP file states it, going by the losses in `report`. The file states a
    /// constructed surface as its construction. Where it left faces out, the loss says how many;
    /// those beyond the unread ones are constructed. Without a number, any of them may be.
    fn into_written(self, report: &Report) -> Self {
        let mut left_out = 0_u64;
        let messages: Vec<&str> = match report.step_face_losses(&self.record()) {
            Some(losses) => losses
                .iter()
                .filter(|loss| loss.code.to_string() == SURFACE_NOT_WRITTEN)
                .map(|loss| loss.message.as_str())
                .collect(),
            None => report
                .losses()
                .iter()
                .filter(|loss| loss.code.as_deref() == Some(SURFACE_NOT_WRITTEN))
                .map(|loss| loss.detail.as_str())
                .collect(),
        };
        let mut counted = HashSet::new();
        for message in messages {
            if !counted.insert(message) {
                continue;
            }
            let Some(faces) = leading_count(message) else {
                return self.without_constructions();
            };
            left_out = left_out.saturating_add(faces);
        }
        let unread = self.unread_faces.saturating_sub(self.unstated_faces);
        let constructed = left_out.saturating_sub(unread).min(self.constructed_faces);
        Self {
            unread_faces: self.unread_faces.saturating_add(constructed),
            constructed_faces: self.constructed_faces.saturating_sub(constructed),
            ..self
        }
    }

    /// The source with every constructed face counted as unread.
    fn without_constructions(self) -> Self {
        Self {
            unread_faces: self.unread_faces.saturating_add(self.constructed_faces),
            constructed_faces: 0,
            ..self
        }
    }

    /// A record of this part with nothing missing yet.
    fn record(&self) -> MissingGeometry {
        MissingGeometry {
            name: self.name.clone(),
            source_file: self.source_file.clone(),
            faces: self.faces,
            solids: self.solids,
            bodies: self.bodies,
            ..MissingGeometry::default()
        }
    }

    fn known_missing_faces(&self) -> u64 {
        self.unread_faces
            .saturating_add(self.omitted_read_sheet_faces)
            .max(self.omitted_sheet_faces)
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

/// Whether the part's history has exactly one feature that can shape it. An assembly's parts may
/// have let go of their rows, so the history is read again where it is not kept.
fn only_feature(model: &Model) -> bool {
    model
        .ir
        .history()
        .rows()
        .and_then(|rows| rows.get("features"))
        .and_then(serde_json::Value::as_array)
        .is_some_and(|rows| one_shaping_feature(rows))
}

/// How many faces the surface bodies hold. Geometry without one costs a look at its bodies.
fn sheet_faces(geometry: &Topology) -> u64 {
    let any = geometry
        .bodies
        .iter()
        .any(|body| matches!(body.kind, BodyKind::Sheet | BodyKind::General));
    if !any {
        return 0;
    }
    let shells = sheet_shells(geometry, &specks(geometry));
    geometry
        .faces
        .iter()
        .filter(|face| shells.contains(&face.shell))
        .count() as u64
}

/// The shells of the surface bodies, without the `specks`.
fn sheet_shells<'a>(geometry: &'a Topology, specks: &HashSet<&ShellId>) -> HashSet<&'a ShellId> {
    let sheets: HashSet<_> = geometry
        .bodies
        .iter()
        .filter(|body| matches!(body.kind, BodyKind::Sheet | BodyKind::General))
        .map(|body| &body.id)
        .collect();
    let regions: HashSet<_> = geometry
        .regions
        .iter()
        .filter(|region| sheets.contains(&region.body))
        .map(|region| &region.id)
        .collect();
    geometry
        .shells
        .iter()
        .filter(|shell| regions.contains(&shell.region) && !specks.contains(&shell.id))
        .map(|shell| &shell.id)
        .collect()
}

/// How many faces of the surface bodies SolidCraft can merge away: those faces less the groups
/// they form, where two faces join when they share an edge and lie on the same surface. Faces
/// that are not written (unread, or a cavity too small to make) take no part. `None` when a
/// face's surface or edges can't be followed.
#[cfg(test)]
fn mergeable_faces(geometry: &Topology) -> Option<u64> {
    mergeable_written_faces(geometry, &HashSet::new())
}

fn mergeable_written_faces(
    geometry: &Topology,
    omitted: &HashSet<cadmpeg_ir::ids::FaceId>,
) -> Option<u64> {
    let surfaces: HashMap<_, _> = geometry
        .surfaces
        .iter()
        .map(|row| (&row.id, &row.geometry))
        .collect();
    let loops: HashMap<_, _> = geometry.loops.iter().map(|row| (&row.id, row)).collect();
    let coedges: HashMap<_, _> = geometry.coedges.iter().map(|row| (&row.id, row)).collect();
    let sheet_shells = sheet_shells(geometry, &specks(geometry));
    // Each face's group, as the index of another face of it; a group's root names itself.
    let mut groups: Vec<usize> = (0..geometry.faces.len()).collect();
    // For each edge, the first face found there on each surface.
    let mut at_edge: HashMap<_, Vec<(usize, _, &SurfaceGeometry)>> = HashMap::new();
    let mut merged = 0u64;
    for (index, face) in geometry.faces.iter().enumerate() {
        if !sheet_shells.contains(&face.shell) || omitted.contains(&face.id) {
            continue;
        }
        let surface = *surfaces.get(&face.surface)?;
        if matches!(
            surface.solved(),
            None | Some(SolvedSurfaceGeometry::Unknown { .. })
        ) {
            continue;
        }
        for id in face.loops.stated() {
            for coedge in loops.get(id)?.coedges() {
                let edge = &coedges.get(coedge)?.edge;
                let there = at_edge.entry(edge).or_default();
                let beside = there
                    .iter()
                    .find(|(_, id, other)| *id == &face.surface || same_surface(surface, other));
                let Some(&(other, _, _)) = beside else {
                    there.push((index, &face.surface, surface));
                    continue;
                };
                let (one, another) = (root(&mut groups, index)?, root(&mut groups, other)?);
                if one != another {
                    *groups.get_mut(one)? = another;
                    merged = merged.saturating_add(1);
                }
            }
        }
    }
    Some(merged)
}

/// The root of the group of `index`, shortening the way there.
fn root(groups: &mut [usize], mut index: usize) -> Option<usize> {
    loop {
        let parent = *groups.get(index)?;
        let above = *groups.get(parent)?;
        if above == parent {
            return Some(parent);
        }
        *groups.get_mut(index)? = above;
        index = above;
    }
}

/// Whether two faces' surfaces are one surface: stated identically, or the same plane,
/// cylinder, cone, sphere, or torus stated from another place or with a turned axis.
fn same_surface(first: &SurfaceGeometry, second: &SurfaceGeometry) -> bool {
    use SolvedSurfaceGeometry::{Cone, Cylinder, Plane, Sphere, Torus};
    if first == second {
        return true;
    }
    let (Some(first), Some(second)) = (first.solved(), second.solved()) else {
        return false;
    };
    let near = |a: f64, b: f64| (a - b).abs() <= FACE_POSITION_MM;
    match (first, second) {
        (Plane(a), Plane(b)) => {
            let normal = a.frame().axis().as_raw();
            parallel(normal, b.frame().axis().as_raw())
                && along(a.origin().get(), b.origin().get(), normal).abs() <= FACE_POSITION_MM
        }
        (Cylinder(a), Cylinder(b)) => {
            let axis = a.frame().axis().as_raw();
            parallel(axis, b.frame().axis().as_raw())
                && near(a.radius().get(), b.radius().get())
                && off_axis(a.origin().get(), b.origin().get(), axis) <= FACE_POSITION_MM
        }
        (Cone(a), Cone(b)) => {
            let (axis, other) = (a.frame().axis().as_raw(), b.frame().axis().as_raw());
            if !parallel(axis, other)
                || off_axis(a.origin().get(), b.origin().get(), axis) > FACE_POSITION_MM
            {
                return false;
            }
            // How the radius grows along the first axis, by each statement.
            let slope = a.half_angle().get().tan();
            let turned = if axis.x * other.x + axis.y * other.y + axis.z * other.z < 0.0 {
                -b.half_angle().get().tan()
            } else {
                b.half_angle().get().tan()
            };
            let height = along(a.origin().get(), b.origin().get(), axis);
            let round = |ratio: f64| (ratio - 1.0).abs() <= FACE_DIRECTION;
            (slope - turned).abs() <= FACE_DIRECTION
                && near(a.radius().get() + height * slope, b.radius().get())
                && (a.ratio().get() - b.ratio().get()).abs() <= FACE_DIRECTION
                && (round(a.ratio().get())
                    || parallel(
                        a.frame().reference().as_raw(),
                        b.frame().reference().as_raw(),
                    ))
        }
        (Sphere(a), Sphere(b)) => {
            let (from, to) = (a.center().get(), b.center().get());
            near(from.x, to.x)
                && near(from.y, to.y)
                && near(from.z, to.z)
                && near(a.radius().get().abs(), b.radius().get().abs())
        }
        (Torus(a), Torus(b)) => {
            let (from, to) = (a.center().get(), b.center().get());
            let major = a.major_radius().get();
            let (tube, other) = (a.minor_radius().get(), b.minor_radius().get());
            // The sign of a tube that crosses the axis picks which part of it is meant.
            let tubes = if tube.abs() < major {
                near(tube.abs(), other.abs())
            } else {
                near(tube, other)
            };
            near(from.x, to.x)
                && near(from.y, to.y)
                && near(from.z, to.z)
                && near(major, b.major_radius().get())
                && tubes
                && parallel(a.frame().axis().as_raw(), b.frame().axis().as_raw())
        }
        _ => false,
    }
}

/// Whether two unit directions lie on one line, in either sense.
fn parallel(a: &Vector3, b: &Vector3) -> bool {
    [
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    ]
    .iter()
    .all(|part| part.abs() <= FACE_DIRECTION)
}

/// How far `to` lies from `from` along the unit `direction`.
fn along(from: Point3, to: Point3, direction: &Vector3) -> f64 {
    (to.x - from.x) * direction.x + (to.y - from.y) * direction.y + (to.z - from.z) * direction.z
}

/// How far `to` lies from the line through `from` along the unit `axis`.
fn off_axis(from: Point3, to: Point3, axis: &Vector3) -> f64 {
    let height = along(from, to, axis);
    let x = to.x - from.x - height * axis.x;
    let y = to.y - from.y - height * axis.y;
    let z = to.z - from.z - height * axis.z;
    (x * x + y * y + z * z).sqrt()
}

/// The shells smaller than [`NO_CAVITY_MM`] in a body that has a larger one: cavities SolidCraft
/// leaves out. Only a shell of flat faces and straight edges counts, because its corners bound it.
fn specks(geometry: &Topology) -> HashSet<&ShellId> {
    let loops: HashMap<_, _> = geometry.loops.iter().map(|row| (&row.id, row)).collect();
    let coedges: HashMap<_, _> = geometry.coedges.iter().map(|row| (&row.id, row)).collect();
    let edges: HashMap<_, _> = geometry.edges.iter().map(|row| (&row.id, row)).collect();
    let vertices: HashMap<_, _> = geometry.vertices.iter().map(|row| (&row.id, row)).collect();
    let points: HashMap<_, _> = geometry.points.iter().map(|row| (&row.id, row)).collect();
    let flat: HashSet<_> = geometry
        .surfaces
        .iter()
        .filter(|row| matches!(row.geometry.solved(), Some(SolvedSurfaceGeometry::Plane(_))))
        .map(|row| &row.id)
        .collect();
    let straight: HashSet<_> = geometry
        .curves
        .iter()
        .filter(|row| matches!(row.geometry.solved(), Some(SolvedCurveGeometry::Line(_))))
        .map(|row| &row.id)
        .collect();
    let corners = |face: &Face| -> Option<Vec<[f64; 3]>> {
        if !flat.contains(&face.surface) {
            return None;
        }
        let mut found = Vec::new();
        for id in face.loops.stated() {
            let ring = loops.get(id)?.coedges();
            if ring.is_empty() {
                return None;
            }
            for coedge in ring {
                let edge = edges.get(&coedges.get(coedge)?.edge)?;
                if !edge.curve().is_some_and(|curve| straight.contains(curve)) {
                    return None;
                }
                for end in [edge.start()?, edge.end()?] {
                    let at = points.get(&vertices.get(end)?.point)?.position().get();
                    found.push([at.x, at.y, at.z]);
                }
            }
        }
        (!found.is_empty()).then_some(found)
    };
    // The box around each shell's corners; none when something else bounds it.
    let mut boxes: HashMap<&ShellId, Option<[[f64; 3]; 2]>> = HashMap::new();
    for face in &geometry.faces {
        let known = boxes
            .entry(&face.shell)
            .or_insert(Some([[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]]));
        let (Some([low, high]), Some(found)) = (known.as_mut(), corners(face)) else {
            *known = None;
            continue;
        };
        for at in found {
            for ((low, high), at) in low.iter_mut().zip(high.iter_mut()).zip(at) {
                *low = low.min(at);
                *high = high.max(at);
            }
        }
    }
    let small: HashSet<_> = boxes
        .iter()
        .filter(|(_, bounds)| {
            bounds.is_some_and(|[low, high]| {
                low.iter()
                    .zip(high)
                    .all(|(low, high)| high - low < NO_CAVITY_MM)
            })
        })
        .map(|(shell, _)| *shell)
        .collect();
    let regions: HashMap<_, _> = geometry
        .regions
        .iter()
        .map(|region| (&region.id, &region.body))
        .collect();
    let bodies: HashMap<_, _> = geometry
        .shells
        .iter()
        .filter_map(|shell| Some((&shell.id, *regions.get(&shell.region)?)))
        .collect();
    let larger: HashSet<_> = boxes
        .keys()
        .filter(|shell| !small.contains(*shell))
        .filter_map(|shell| bodies.get(*shell))
        .collect();
    small
        .into_iter()
        .filter(|shell| bodies.get(shell).is_some_and(|body| larger.contains(body)))
        .collect()
}

/// The volume the source states for all its solids together, and how far its rounding may be
/// from the real one. Any other statement (of some bodies, or of an earlier state) is not
/// comparable.
fn stated_volume(model: &Model) -> Option<(f64, f64)> {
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
            let rounding = measure.precision.map_or(0.0, |precision| precision.get());
            whole.then(|| (value.get(), rounding))
        });
    let volume = volumes.next()?;
    (volumes.next().is_none() && volume.0 > 0.0).then_some(volume)
}

/// The number the text of a loss starts with.
fn leading_count(text: &str) -> Option<u64> {
    text.split_whitespace().next()?.parse().ok()
}

/// Records what is already known to be missing when the part is written: faces whose surface
/// was not read, and `open` solids written as open surfaces. SolidCraft's own measure
/// replaces this when it opens the part.
pub(crate) fn written(model: &Model, open: usize, report: &mut Report) {
    let (source, _) = written_source(model, report);
    record_written(&source, open, report);
}

/// [`written`] for a design without a STEP file, which holds no face that is only constructed.
pub(crate) fn written_without_step(model: &Model, report: &mut Report) {
    record_written(&Source::of(model).without_constructions(), 0, report);
}

fn record_written(source: &Source, open: usize, report: &mut Report) {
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
    if source.unread_faces > 0
        || source.omitted_sheet_faces > 0
        || open > 0
        || source.first_feature_only
    {
        report.record_missing_geometry(MissingGeometry {
            faces_missing: source.known_missing_faces(),
            open_solids: open as u64,
            first_feature_only: source.first_feature_only,
            ..source.record()
        });
    }
}

/// Records the part as SolidCraft opens it: what is missing, or that nothing is.
pub(crate) fn opened(model: &Model, opened: &Opened, report: &mut Report) {
    let found = found(model, opened, report);
    report.record_missing_geometry(found);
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

/// [`opened`] for a part written without its bodies `left_out`. The part is never whole then,
/// also where another body opens as several and makes up the number.
pub(crate) fn opened_without(
    model: &Model,
    opened: &Opened,
    left_out: &[MissingBody],
    report: &mut Report,
) {
    let mut found = found(model, opened, report);
    let least = left_out.len() as u64;
    if found.bodies_missing < least {
        let source = Source::of(model);
        let short = source.faces.saturating_sub(opened.faces.unwrap_or(0));
        found.bodies_missing = least;
        found.faces_missing = found.faces_missing.max(short);
    }
    let named_already = |body: &&MissingBody| !opened.refused.iter().any(|it| it.name == body.name);
    let names: Vec<MissingBody> = opened
        .refused
        .iter()
        .chain(left_out.iter().filter(named_already))
        .cloned()
        .collect();
    found.missing_bodies = named(&names, found.bodies_missing);
    report.record_missing_geometry(found);
}

/// [`opened`] for a part that a record can't tell from another part of the assembly. That it is
/// whole then withdraws nothing, since what is recorded may be the other part's.
pub(crate) fn opened_of_several(model: &Model, opened: &Opened, report: &mut Report) {
    let found = found(model, opened, report);
    if !found.is_none() {
        report.record_missing_geometry(found);
    }
}

/// What the part lacks as SolidCraft opens it.
fn found(model: &Model, opened: &Opened, report: &mut Report) -> MissingGeometry {
    let (found, not_compared) = check(model, opened, report);
    if let Some(why) = not_compared {
        report.push_coded_at(
            Stage::SolidCraft,
            Severity::Info,
            GEOMETRY,
            FACES_NOT_COMPARED,
            format!(
                "the faces of \"{}\" could not be compared with the source file, so a missing \
                 surface face may go unnoticed: {why}",
                model.name
            ),
        );
    }
    crate::preview::compare(model, opened, found)
}

/// Whether `opened` holds everything `model` does.
pub(crate) fn whole(model: &Model, opened: &Opened, report: &Report) -> bool {
    check(model, opened, report).0.is_none()
}

/// What `opened` lacks of `model`, and why the faces of its surface bodies could not be
/// compared, when they couldn't. A constructed face that the losses in `report` may count as left
/// out of the STEP file is one that was not read.
fn check(
    model: &Model,
    opened: &Opened,
    report: &Report,
) -> (MissingGeometry, Option<&'static str>) {
    let (source, omitted) = written_source(model, report);
    let (lost, not_compared) = match lost_sheet_faces(model, &source, opened, &omitted) {
        Ok(lost) => (lost, None),
        Err(why) => (omitted.count, Some(why)),
    };
    (judge(&source, opened, lost), not_compared)
}

fn written_source(model: &Model, report: &Report) -> (Source, writer::LeftOut) {
    let omitted = writer::left_out(model, report);
    let mut source = Source::of(model).into_written(report);
    source.omitted_sheet_faces = omitted.count;
    source.omitted_read_sheet_faces = omitted.read;
    (source, omitted)
}

/// The faces of the surface bodies that are gone beyond what merging explains, or why that
/// can't be told. The surface bodies are compared on their own, by the faces of the opened
/// bodies that are open surfaces: a solid shows by closing that nothing of it is gone, however
/// its faces were merged. With a body missing or a solid not whole, nothing is said here; that
/// makes the part incomplete anyway, and an open solid would count among the surfaces.
///
/// Explicit writer omissions are missing even if other mergeable faces remain separate.
fn lost_sheet_faces(
    model: &Model,
    source: &Source,
    opened: &Opened,
    omitted: &writer::LeftOut,
) -> Result<u64, &'static str> {
    let whole = opened.bodies >= source.bodies && opened.with_volume >= source.solids;
    if source.sheet_faces == 0 || !whole {
        return Ok(omitted.count);
    }
    let open = opened.open_faces.ok_or("SolidCraft didn't count them")?;
    let gone = source
        .sheet_faces
        .saturating_sub(omitted.count)
        .saturating_sub(open);
    if gone == 0 {
        return Ok(omitted.count);
    }
    // More closed bodies than the source has solids: a surface body may be among them.
    if opened.with_volume > source.solids || opened.closed_without_volume > 0 {
        return Err("SolidCraft's closed bodies can't be told apart from them");
    }
    let merged = mergeable_written_faces(&model.ir.geometry, &omitted.faces)
        .ok_or("the edges between them could not be followed")?;
    let missing = flat::missing(
        flat::written(&model.ir.geometry, &omitted.faces),
        opened.open_flat,
        source.sheet_faces.saturating_sub(omitted.count),
        merged,
        gone.saturating_sub(merged),
    );
    Ok(omitted.count.saturating_add(missing))
}

/// Whether the opened assembly's surfaces hold fewer faces than the surface bodies of all placed
/// parts, beyond what merging explains, or why that can't be told. `parts` are the distinct
/// parts, `placed` says how often each is written, and `opened` is the whole assembly.
///
/// Hidden bodies count, as SolidCraft opens them too. Unlike [`lost_sheet_faces`], it asks
/// nothing of the solids first: every part it marks is opened and judged by itself.
pub(crate) fn surface_shortage(
    parts: &[&Model],
    placed: &[usize],
    opened: &Opened,
    report: &Report,
) -> Result<Option<SurfaceShortage>, &'static str> {
    let faces: Vec<u64> = parts
        .iter()
        .zip(placed)
        .map(|(part, &times)| match times {
            0 => 0,
            _ => sheet_faces(&part.ir.geometry),
        })
        .collect();
    let all_placed = |each: u64, times: usize| each.saturating_mul(times as u64);
    let held = faces
        .iter()
        .zip(placed)
        .fold(0u64, |total, (&faces, &times)| {
            total.saturating_add(all_placed(faces, times))
        });
    if held == 0 {
        return Ok(None);
    }
    let omitted: Vec<_> = parts
        .iter()
        .zip(&faces)
        .map(|(part, &faces)| {
            if faces == 0 {
                writer::LeftOut::default()
            } else {
                writer::left_out(part, report)
            }
        })
        .collect();
    let left_out = omitted
        .iter()
        .zip(placed)
        .fold(0u64, |total, (omitted, &times)| {
            total.saturating_add(all_placed(omitted.count, times))
        });
    let open = opened.open_faces.ok_or("SolidCraft didn't count them")?;
    let gone = held.saturating_sub(open);
    if gone == 0 && left_out == 0 {
        return Ok(None);
    }
    let mut merged = 0u64;
    for (((part, &faces), &times), omitted) in parts.iter().zip(&faces).zip(placed).zip(&omitted) {
        if faces > 0 {
            let each = mergeable_written_faces(&part.ir.geometry, &omitted.faces)
                .ok_or("the edges between them could not be followed")?;
            merged = merged.saturating_add(all_placed(each, times));
        }
    }
    let written = parts
        .iter()
        .zip(&faces)
        .zip(placed)
        .zip(&omitted)
        .filter(|(((_, &faces), _), _)| faces > 0)
        .try_fold(
            flat::Written::NONE,
            |all, (((part, _), &times), omitted)| {
                Some(all.and(flat::written(&part.ir.geometry, &omitted.faces)?, times))
            },
        );
    let missing = flat::missing(
        written,
        opened.open_flat,
        held.saturating_sub(left_out),
        merged,
        gone.saturating_sub(left_out).saturating_sub(merged),
    );
    let unexplained = left_out.saturating_add(missing);
    if unexplained == 0 {
        return Ok(None);
    }
    let solids = parts
        .iter()
        .zip(placed)
        .fold(0u64, |total, (part, &times)| {
            total.saturating_add(all_placed(Source::of(part).solids, times))
        });
    Ok(Some(SurfaceShortage {
        parts: faces.iter().map(|&faces| faces > 0).collect(),
        gone: gone.max(left_out),
        merged: merged.min(gone.saturating_sub(unexplained)),
        closed: opened.with_volume > solids || opened.closed_without_volume > 0,
    }))
}

/// Whether the report says that the faces of `part`, by itself, were not compared.
pub(crate) fn not_compared(part: &Model, report: &Report) -> bool {
    let said = format!("the faces of \"{}\" could not", part.name);
    report.losses().iter().any(|loss| {
        loss.code.as_deref() == Some(FACES_NOT_COMPARED) && loss.detail.starts_with(&said)
    })
}

/// Records what is left of a shortage when every part with surfaces was opened by itself and
/// none lacks anything: the assembly lacks the faces, unless closed bodies may hold them.
pub(crate) fn only_in_assembly(report: &mut Report, short: &SurfaceShortage) {
    if short.closed {
        surfaces_not_compared(
            report,
            "SolidCraft's closed bodies can't be told apart from them",
        );
        return;
    }
    report.push_coded_at(
        Stage::SolidCraft,
        Severity::Degraded,
        GEOMETRY,
        ASSEMBLY_FACES_MISSING,
        format!(
            "the assembly opens with {} fewer surface face{} than its parts hold together, and \
             merging explains at most {}; each part is whole on its own, so check the assembly",
            short.gone,
            if short.gone == 1 { "" } else { "s" },
            short.merged
        ),
    );
}

/// Records, for the assembly as a whole, that the faces of surface bodies were not compared.
pub(crate) fn surfaces_not_compared(report: &mut Report, why: &str) {
    report.push_coded_at(
        Stage::SolidCraft,
        Severity::Info,
        GEOMETRY,
        FACES_NOT_COMPARED,
        format!(
            "the faces of the assembly's surface bodies could not be compared with the source \
             files, so a missing surface face may go unnoticed: {why}"
        ),
    );
}

/// A record of `model` with nothing missing.
pub(crate) fn record(model: &Model) -> MissingGeometry {
    Source::of(model).record()
}

/// Records that SolidCraft did not open the part, so what was read is all there is to go by.
pub(crate) fn unchecked(model: &Model, report: &mut Report) {
    let (source, _) = written_source(model, report);
    let record = source.record();
    let known = report
        .missing_geometry()
        .find(|known| known.same_part(&record))
        .cloned();
    if known.is_none()
        && source.unread_faces == 0
        && source.omitted_sheet_faces == 0
        && source.unread_edges == 0
        && !source.first_feature_only
    {
        return;
    }
    let known = known.unwrap_or(record);
    report.record_missing_geometry(MissingGeometry {
        faces_missing: known.faces_missing.max(source.known_missing_faces()),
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
/// the opened design has a body without a volume that is not one of its placed surface bodies,
/// or one that is no open surface either, or fewer solids than are placed, or fewer bodies than
/// its distinct `parts` hold, or a part's display mesh shows more than was read. `placed` says
/// how often each part is written.
pub(crate) fn parts_in_doubt(
    parts: &[&Model],
    placed: &[usize],
    opened: &Opened,
    report: &Report,
) -> bool {
    let bodies = parts.iter().fold(0u64, |total, part| {
        let expected = crate::expected_bodies(part);
        total.saturating_add(expected.solids.saturating_add(expected.sheets) as u64)
    });
    let held = PlacedBodies::of(parts, placed);
    report.missing_geometry().next().is_some()
        || opened.omitted
        || opened.bodies.saturating_sub(opened.with_volume) > held.sheets
        || opened.with_volume < held.solids
        || opened.without_volume.iter().any(|(_, open)| !open)
        || opened.bodies < bodies
        || parts.iter().any(|part| crate::preview::in_doubt(part))
}

/// The bodies with faces that an assembly's parts bring into it, each as often as it is placed.
/// A part whose solids are joined in the design brings one: a board's overlay or plating.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlacedBodies {
    pub solids: u64,
    pub sheets: u64,
}

impl PlacedBodies {
    pub(crate) fn of(parts: &[&Model], placed: &[usize]) -> Self {
        parts
            .iter()
            .zip(placed)
            .filter(|(_, &times)| times > 0)
            .fold(Self::default(), |held, (part, &times)| {
                let source = Source::of(part);
                let sheets = source.bodies.saturating_sub(source.solids);
                let all = |each: u64| each.saturating_mul(times as u64);
                let solids = if part.merge_bodies {
                    source.solids.min(1)
                } else {
                    source.solids
                };
                Self {
                    solids: held.solids.saturating_add(all(solids)),
                    sheets: held.sheets.saturating_add(all(sheets)),
                }
            })
    }
}

/// Whether one of the bodies that open without a volume has the name of a solid of `part`. The
/// name in the assembly can have the part's name in front.
pub(crate) fn holds_unproven_solid(part: &Model, opened: &Opened) -> bool {
    let names = part
        .ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
        .filter_map(|body| body.name.as_deref())
        .chain(std::iter::once(part.name.as_str()));
    let names: HashSet<&str> = names.filter(|name| !name.is_empty()).collect();
    opened
        .without_volume
        .iter()
        .any(|(found, _)| names.iter().any(|name| found.contains(name)))
}

/// Records the solids that the opened assembly has fewer than are placed in it, where the parts
/// opened by themselves don't account for them: each was whole there, or there was no time left
/// to open it. A closed body of the source that opens as anything else never goes unsaid.
pub(crate) fn solids_only_in_assembly(
    name: &str,
    parts: &[&Model],
    placed: &[usize],
    opened: &Opened,
    report: &mut Report,
) {
    let held = PlacedBodies::of(parts, placed);
    let said = parts
        .iter()
        .zip(placed)
        .fold(0u64, |total, (part, &times)| {
            let record = record(part);
            let lost = report
                .missing_geometry()
                .find(|known| known.same_part(&record))
                .map_or(0, |known| {
                    known
                        .open_solids
                        .saturating_add(known.no_volume)
                        .saturating_add(known.bodies_missing)
                });
            // Pieces that are joined in the assembly are one solid less there at most.
            let lost = if part.merge_bodies { lost.min(1) } else { lost };
            total.saturating_add(lost.saturating_mul(times as u64))
        });
    let named = |solid: bool| -> HashSet<&str> {
        parts
            .iter()
            .flat_map(|part| &part.ir.geometry.bodies)
            .filter(|body| (body.kind == BodyKind::Solid) == solid)
            .filter_map(|body| body.name.as_deref())
            .collect()
    };
    let (solids, surfaces) = (named(true), named(false));
    let mut suspects: Vec<&(String, bool)> = opened
        .without_volume
        .iter()
        .filter(|(found, open)| {
            // Bodies of different parts share names like "Body1".
            let found = found.as_str();
            !surfaces.contains(found) || (!open && solids.contains(found))
        })
        .collect();
    let short = held.solids.saturating_sub(opened.with_volume);
    // A body that is neither open nor has a volume is no surface of the source. The numbers can
    // hide it: a surface body that closes in SolidCraft counts as a solid there.
    let unmeasured = suspects.iter().filter(|(_, open)| !open).count() as u64;
    if unmeasured >= short {
        suspects.retain(|(_, open)| !open);
    }
    let lost = short.max(unmeasured).saturating_sub(said);
    if lost == 0 {
        return;
    }
    let missing = held
        .solids
        .saturating_add(held.sheets)
        .saturating_sub(opened.bodies)
        .min(lost);
    // As many suspects as solids are lost: they are the ones, so each is said by its name. Bodies
    // of one name are counted together, because a later record of a name replaces an earlier one.
    let named = suspects.len() as u64 == lost;
    if named {
        let mut by_name: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
        for (body, open) in suspects {
            let (solids, opens) = by_name.entry(body.as_str()).or_default();
            *solids += 1;
            *opens += u64::from(*open);
        }
        for (body, (solids, open)) in by_name {
            report.record_missing_geometry(MissingGeometry {
                name: body.to_owned(),
                solids,
                bodies: solids,
                open_solids: open,
                no_volume: solids.saturating_sub(open),
                ..MissingGeometry::default()
            });
        }
        if missing == 0 {
            return;
        }
    }
    let shown = if named {
        0
    } else {
        lost.saturating_sub(missing)
    };
    let open = shown.min(opened.open_surfaces.saturating_sub(held.sheets));
    report.record_missing_geometry(MissingGeometry {
        name: name.to_owned(),
        solids: held.solids,
        bodies: held.solids.saturating_add(held.sheets),
        bodies_missing: missing,
        open_solids: open,
        no_volume: shown.saturating_sub(open),
        ..MissingGeometry::default()
    });
}

/// `lost_sheet_faces` is what [`lost_sheet_faces`] found; a matching volume of the solids says
/// nothing of them.
fn judge(source: &Source, opened: &Opened, lost_sheet_faces: u64) -> MissingGeometry {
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
    let volume_matches = source.volume.and_then(|(stated, rounding)| {
        let apart = (opened.volume - stated).abs();
        let allowed = crate::VOLUME_TOLERANCE * stated.max(opened.volume);
        if apart <= allowed {
            Some(true)
        } else {
            // A coarsely rounded value that the difference stays within proves neither.
            (apart > allowed + rounding).then_some(false)
        }
    });
    // SolidCraft holds every face and shows fewer, because it merged some. A stated volume that
    // disagrees may be from before the last edit, so it doesn't make a face missing.
    let every_face = source.unread_faces == 0
        && !opened.omitted
        && opened
            .kernel_faces
            .is_some_and(|faces| faces == source.faces || faces == source.all_faces);
    let complete = solids_whole
        && (volume_matches == Some(true)
            // Every face was read and every solid closes: SolidCraft merged faces that share
            // a surface.
            || (volume_matches.is_none() && source.unread_faces == 0 && !opened.omitted)
            || (opened.faces.is_some() && short == 0)
            || every_face);
    // Nothing but a matching volume shows that later features changed nothing.
    let first_feature_only = source.first_feature_only && volume_matches != Some(true);
    if complete && lost_sheet_faces == 0 && !first_feature_only {
        return source.record();
    }
    MissingGeometry {
        // With nothing else wrong, only the lost surface faces are missing.
        faces_missing: if complete {
            lost_sheet_faces
        } else {
            short
                .max(source.known_missing_faces())
                .max(lost_sheet_faces)
        },
        open_solids: without_volume.saturating_sub(no_volume),
        no_volume,
        first_feature_only,
        bodies_missing,
        missing_bodies: named(&opened.refused, bodies_missing),
        ..source.record()
    }
}

/// The solids that `warning` says SolidCraft did not import, where it names them clearly.
pub(crate) fn refused_solids(warning: &str) -> Vec<MissingBody> {
    const REFUSED: &str = "': not imported: ";
    warning
        .match_indices(REFUSED)
        .filter_map(|(at, _)| {
            let name = solid_label(warning.get(..at)?)?;
            // A name with what separates notes may be two notes read as one.
            if name.trim().is_empty() || name.contains("': ") || name.contains("; ") {
                return None;
            }
            let why = warning.get(at.checked_add(REFUSED.len())?..)?;
            let mut pieces = why.split("; ");
            let first = pieces.next().unwrap_or(why);
            Some(MissingBody {
                name: name.to_owned(),
                reason: reason(first, pieces.next()),
            })
        })
        .collect()
}

/// `next` is the piece after `why`. When faces failed it can hold what is wrong with the first
/// of them; failed faces alone have other causes too, so they give no reason.
fn reason(why: &str, next: Option<&str>) -> Option<MissingReason> {
    let says = |words: &[&str]| words.iter().any(|word| why.contains(word));
    let edge_off_its_face = why.starts_with("pcurves failed on")
        && next.is_some_and(|next| {
            next.starts_with("first: ") && next.contains("off the face's surface")
        });
    if edge_off_its_face || says(&["fit together"]) {
        Some(MissingReason::FacesDoNotFit)
    } else if says(&["not closed", "do not close", "don't close"]) {
        Some(MissingReason::NotClosed)
    } else {
        None
    }
}

/// One entry per name. More names than missing bodies says that they are not the missing
/// ones alone, so none is given.
fn named(refused: &[MissingBody], missing: u64) -> Vec<MissingBody> {
    let mut found: Vec<MissingBody> = Vec::new();
    for body in refused {
        match found.iter_mut().find(|known| known.name == body.name) {
            Some(known) if known.reason != body.reason => known.reason = None,
            Some(_) => {}
            None => found.push(body.clone()),
        }
    }
    if found.len() as u64 > missing {
        found.clear();
    }
    found
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, ConeSurface, CylinderSurface, PlaneSurface};
    use cadmpeg_ir::geometry::CurveGeometry;
    use cadmpeg_ir::topology::{Coedge, EdgeCarrier};
    use serde_json::{json, Value};

    use super::*;

    fn source() -> Source {
        Source {
            name: "Cover".to_owned(),
            faces: 27,
            all_faces: 27,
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
            kernel_faces: None,
            open_faces: Some(0),
            open_flat: None,
            open_surfaces: 0,
            without_volume: Vec::new(),
            volume: 1000.0,
            size: None,
            area: None,
            omitted: false,
            empty: 0,
            solids: Vec::new(),
            refused: Vec::new(),
        }
    }

    fn message(source: &Source, opened: &Opened) -> Option<String> {
        let found = judge(source, opened, 0);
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

    /// Three bodies, of which SolidCraft opens `opens` and says `warning`.
    fn refusing(opens: u64, warning: &str) -> Option<String> {
        let source = Source {
            solids: 3,
            bodies: 3,
            ..source()
        };
        let opened = Opened {
            bodies: opens,
            with_volume: opens,
            refused: refused_solids(warning),
            ..solid(27)
        };
        message(&source, &opened)
    }

    #[test]
    fn a_missing_body_is_named_with_the_reason_solidcraft_gives() {
        let warning = "solid 'Rib': not imported: its faces don't fit together";
        assert_eq!(
            refusing(2, warning).as_deref(),
            Some(
                "1 of 3 bodies is missing from \"Cover\": \"Rib\" (its faces don't fit together)."
            )
        );
    }

    #[test]
    fn a_face_that_failed_gives_a_reason_only_when_an_edge_lies_off_it() {
        let failed = "solid 'Rib': not imported: pcurves failed on 2 of 9 faces (face #4, face #7)";
        let why = |rest: &str| {
            let found = refused_solids(&format!("{failed}{rest}"));
            assert_eq!(found.len(), 1);
            found.first().and_then(|body| body.reason)
        };
        let off = "first: face #4: SMLib pcurves: an edge lies 0.5 mm off the face's surface";
        assert_eq!(why(&format!("; {off}")), Some(MissingReason::FacesDoNotFit));
        assert_eq!(
            why(&format!("; {off}; solid 'Boss': moved")),
            Some(MissingReason::FacesDoNotFit)
        );
        assert_eq!(why(""), None);
        assert_eq!(why("; first: face #4: SMLib pcurves: no loop"), None);
        assert_eq!(
            why("; solid 'Boss': an edge lies 0.5 mm off the face's surface"),
            None
        );
    }

    #[test]
    fn several_missing_bodies_are_named_and_the_rest_counted() {
        let warning = "solid 'Rib': not imported: the outer shell is not closed; \
                       solid 'Boss': not imported: pcurves failed on 1 of 241 faces";
        assert_eq!(
            refusing(1, warning).as_deref(),
            Some(
                "2 of 3 bodies are missing from \"Cover\": \"Rib\" (it isn't closed) and \"Boss\"."
            )
        );
        assert_eq!(
            refusing(0, warning).as_deref(),
            Some("3 of 3 bodies are missing from \"Cover\": \"Rib\" (it isn't closed), \"Boss\", and 1 more.")
        );
        let record = MissingGeometry {
            bodies_missing: 5,
            bodies: 6,
            missing_bodies: ["A", "B", "C", "D"]
                .map(|name| MissingBody {
                    name: name.to_owned(),
                    reason: None,
                })
                .to_vec(),
            ..source().record()
        };
        assert_eq!(
            record.message(),
            "5 of 6 bodies are missing from \"Cover\": \"A\", \"B\", \"C\", and 2 more."
        );
    }

    #[test]
    fn a_body_name_may_hold_apostrophes_and_colons() {
        let found = refused_solids("a note; solid 'Kim's rib: left': not imported: no faces");
        assert_eq!(found.len(), 1);
        assert!(found.iter().all(|body| body.name == "Kim's rib: left"));
    }

    #[test]
    fn an_unclear_line_names_no_body() {
        for warning in [
            "solid #12: not imported: the outer shell is not closed",
            "solid 'A': moved; solid #12: not imported: x",
            "the solid 'A': not imported: x",
            "solid 'A'; B': not imported: x",
            "solid 'A': not imported: x; solid 'B': not imported: x",
        ] {
            assert_eq!(
                refusing(2, warning).as_deref(),
                Some("1 of 3 bodies is missing from \"Cover\"."),
                "{warning}"
            );
        }
    }

    #[test]
    fn a_part_recorded_again_under_its_file_stays_one_entry() {
        let part = |file: &str, faces_missing| MissingGeometry {
            faces_missing,
            open_solids: 1,
            source_file: Some(file.to_owned()),
            ..source().record()
        };
        // Written first, appended under the file's name, then measured.
        let mut own = Report::default();
        own.record_missing_geometry(part("Cover.par", 0));
        let mut report = Report::default();
        report.append_prefixed(own, "Cover.par");
        report.record_missing_geometry(part("Cover.par", 5));
        let found: Vec<_> = report.missing_geometry().collect();
        assert_eq!(found.len(), 1);
        assert!(found.iter().all(|part| part.faces_missing == 5));
        // Recorded without the prefix before the part's own report is appended.
        let mut own = Report::default();
        own.record_missing_geometry(part("Cover.par", 5));
        let mut report = Report::default();
        report.record_missing_geometry(part("Cover.par", 0));
        report.append_prefixed(own, "Cover.par");
        let found: Vec<_> = report.missing_geometry().collect();
        assert_eq!(found.len(), 1);
        assert!(found.iter().all(|part| part.faces_missing == 5));
    }

    #[test]
    fn two_parts_that_share_a_name_stay_two_entries() {
        let part = |file: &str| MissingGeometry {
            faces_missing: 2,
            source_file: Some(file.to_owned()),
            ..source().record()
        };
        let mut own = Report::default();
        own.record_missing_geometry(part("a/Cover.par"));
        let mut report = Report::default();
        report.append_prefixed(own, "a/Cover.par");
        report.record_missing_geometry(part("b/Cover.par"));
        assert_eq!(report.missing_geometry().count(), 2);
    }

    #[test]
    fn merged_faces_of_a_closed_solid_are_not_missing() {
        assert_eq!(message(&source(), &solid(20)), None);
        // Even with a face that was not read, when the volume is the one the source states.
        let stated = Source {
            unread_faces: 1,
            volume: Some((1000.0, 0.0)),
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
            volume: Some((1200.0, 0.0)),
            ..source()
        };
        assert_eq!(message(&stated, &solid(25)).as_deref(), expected);
    }

    #[test]
    fn faces_that_solidcraft_holds_and_merges_are_not_missing() {
        // The stated volume is from before the last edit, and two small cavities have 12 faces.
        let source = Source {
            all_faces: 39,
            volume: Some((800.0, 0.5)),
            ..source()
        };
        let opened = |kernel_faces| Opened {
            kernel_faces,
            ..solid(25)
        };
        for whole in [27, 39] {
            assert_eq!(message(&source, &opened(Some(whole))), None);
        }
        let missing = Some("2 of 27 faces are missing from \"Cover\".");
        for short in [None, Some(25), Some(26), Some(38)] {
            assert_eq!(message(&source, &opened(short)).as_deref(), missing);
        }
        // A face that was not read, or that SolidCraft left out, stays missing.
        let unread = Source {
            unread_faces: 2,
            ..source.clone()
        };
        assert_eq!(message(&unread, &opened(Some(27))).as_deref(), missing);
        let omitted = Opened {
            omitted: true,
            ..opened(Some(27))
        };
        assert_eq!(message(&source, &omitted).as_deref(), missing);
    }

    #[test]
    fn a_coarsely_rounded_volume_proves_neither() {
        let rounded = |volume| Source {
            volume: Some((volume, 50.0)),
            ..source()
        };
        // 1000 is within the rounding of 1040, not of 1200.
        assert_eq!(message(&rounded(1040.0), &solid(25)), None);
        let missing = Some("2 of 27 faces are missing from \"Cover\".");
        assert_eq!(message(&rounded(1200.0), &solid(25)).as_deref(), missing);
        let omitted = Opened {
            omitted: true,
            ..solid(25)
        };
        assert_eq!(message(&rounded(1040.0), &omitted).as_deref(), missing);
        let unread = Source {
            unread_faces: 2,
            ..rounded(1040.0)
        };
        assert_eq!(message(&unread, &solid(25)).as_deref(), missing);
    }

    #[test]
    fn a_part_without_a_refused_body_is_never_whole() {
        // The other body opens as two, as one of two lumps does.
        let model = crate::testing::cubes(2);
        let two = Opened {
            bodies: 2,
            with_volume: 2,
            faces: Some(6),
            ..Opened::default()
        };
        let left_out = [MissingBody {
            name: "Shim".to_owned(),
            reason: None,
        }];
        let mut report = Report::default();
        opened_without(&model, &two, &left_out, &mut report);
        let missing: Vec<_> = report.missing_geometry().collect();
        assert_eq!(missing.len(), 1);
        assert_eq!(
            (missing[0].bodies_missing, missing[0].faces_missing),
            (1, 6)
        );
        assert_eq!(missing[0].missing_bodies, left_out);
        assert!(report.incomplete_message().is_some());
    }

    /// The 10 mm cube with a cavity inside it: the same cube, `scale` times as large.
    fn hollow(scale: f64) -> Model {
        let mut model = crate::testing::cube();
        let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        let geometry = wire["geometry"].as_object_mut().unwrap();
        let shell = geometry["shells"][0]["id"].as_str().unwrap().to_owned();
        let region = geometry["regions"][0]["id"].as_str().unwrap().to_owned();
        let body = geometry["bodies"][0]["id"].as_str().unwrap().to_owned();
        for (arena, rows) in geometry.iter_mut() {
            if matches!(arena.as_str(), "bodies" | "regions") {
                continue;
            }
            let Some(rows) = rows.as_array_mut() else {
                continue;
            };
            let kept = |text: &str| text == region || text == body;
            let mut inside = rows.clone();
            for row in &mut inside {
                inner(row, scale, &kept);
            }
            rows.append(&mut inside);
        }
        geometry["regions"][0]["shells"]
            .as_array_mut()
            .unwrap()
            .push(json!(format!("{shell}99")));
        *model.ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
        model
    }

    /// Renames every record of the copy and shrinks its positions.
    fn inner(value: &mut Value, scale: f64, kept: &impl Fn(&str) -> bool) {
        match value {
            Value::String(text) if text.contains('#') && !kept(text) => text.push_str("99"),
            Value::Array(items) => items.iter_mut().for_each(|item| inner(item, scale, kept)),
            Value::Object(fields) => {
                for (key, item) in fields.iter_mut() {
                    if matches!(key.as_str(), "position" | "origin") {
                        for axis in ["x", "y", "z"] {
                            item[axis] = json!(4.0 + scale * item[axis].as_f64().unwrap());
                        }
                    } else {
                        inner(item, scale, kept);
                    }
                }
            }
            _ => {}
        }
    }

    #[test]
    fn a_cavity_too_small_to_make_is_not_missing() {
        let speck = Source::of(&hollow(1e-5));
        assert_eq!((speck.faces, speck.bodies), (6, 1));
        let omitted = |faces| Opened {
            omitted: true,
            ..solid(faces)
        };
        assert_eq!(message(&speck, &omitted(6)), None);
        // One a person can see is.
        let cavity = Source::of(&hollow(0.1));
        assert_eq!(cavity.faces, 12);
        assert!(message(&cavity, &omitted(6)).is_some_and(|found| found.contains("6 of 12 faces")));
        // So is a tiny body on its own.
        let mut alone = hollow(1e-5);
        let mut wire = dutchman_core::ir_wire::to_value(&alone.ir).unwrap();
        for point in wire["geometry"]["points"].as_array_mut().unwrap() {
            for axis in ["x", "y", "z"] {
                let at = point["position"][axis].as_f64().unwrap();
                point["position"][axis] = json!(at * 1e-5);
            }
        }
        *alone.ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
        assert_eq!(Source::of(&alone).faces, 12);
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

    /// A surface stated by its construction, with the `cache` the reader gives beside it.
    fn constructed(cache: Option<SolvedSurfaceGeometry>) -> SurfaceGeometry {
        SurfaceGeometry::Procedural {
            construction: cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:surface#extruded")
                .unwrap(),
            cache,
        }
    }

    /// A cube with one face that has no solved shape, only a construction if `procedural`.
    fn cube_with_unsolved_face(procedural: bool) -> Model {
        let mut model = Model {
            ir: cadmpeg_ir::examples::unit_cube().unwrap().into(),
            fidelity: None,
            name: "Cover".to_owned(),
            source_file: None,
            assembly: None,
            source_step: None,
            configuration_geometry: Default::default(),
            merge_bodies: false,
            openscad: None,
            preview: None,
            linked_copies: Default::default(),
        };
        let unknown = SolvedSurfaceGeometry::Unknown { record: None };
        model.ir.geometry.surfaces[0].geometry = if procedural {
            constructed(Some(unknown))
        } else {
            SurfaceGeometry::Solved(unknown)
        };
        model
    }

    #[test]
    fn a_face_stated_by_its_construction_is_read() {
        let model = cube_with_unsolved_face(true);
        let source = Source::of(&model);
        assert_eq!((source.unread_faces, source.constructed_faces), (0, 1));
        let mut report = Report::default();
        written(&model, 0, &mut report);
        assert!(report.losses().is_empty());
        assert_eq!(report.missing_geometry().count(), 0);
        // The solid closes, so nothing is missing although SolidCraft merged a face.
        let source = Source::of(&model);
        assert_eq!(message(&source, &solid(5)), None);
    }

    #[test]
    fn a_constructed_face_that_was_not_written_is_missing() {
        let model = cube_with_unsolved_face(true);
        let mut report = Report::default();
        report.push_coded_at(
            Stage::Write,
            Severity::Degraded,
            GEOMETRY,
            SURFACE_NOT_WRITTEN,
            "1 face(s) rest on an unknown surface".to_owned(),
        );
        written(&model, 0, &mut report);
        assert_eq!(report.missing_geometry().next().unwrap().faces_missing, 1);

        let mut without_step = Report::default();
        written_without_step(&model, &mut without_step);
        assert_eq!(
            without_step
                .missing_geometry()
                .next()
                .unwrap()
                .faces_missing,
            1
        );
    }

    #[test]
    fn only_the_faces_the_step_file_left_out_are_missing() {
        // Two unread faces were left out; the twelve constructed ones were written.
        let part = || Source {
            faces: 594,
            unread_faces: 2,
            unstated_faces: 0,
            constructed_faces: 12,
            ..source()
        };
        let left_out = |message: &str| {
            let mut report = Report::default();
            report.push_coded_at(
                Stage::Write,
                Severity::Degraded,
                GEOMETRY,
                SURFACE_NOT_WRITTEN,
                message.to_owned(),
            );
            report
        };
        let written = part().into_written(&left_out("2 faces rest on an unknown surface"));
        assert_eq!((written.unread_faces, written.constructed_faces), (2, 12));
        let written = part().into_written(&left_out("5 faces rest on an unknown surface"));
        assert_eq!((written.unread_faces, written.constructed_faces), (5, 9));
        // Without a number, every constructed face may be missing.
        let written = part().into_written(&left_out("Faces rest on an unknown surface"));
        assert_eq!((written.unread_faces, written.constructed_faces), (14, 0));
        // A face only the reader names is not among those the STEP file left out.
        let named = Source {
            unstated_faces: 2,
            ..part()
        };
        let written = named.into_written(&left_out("2 faces rest on an unknown surface"));
        assert_eq!((written.unread_faces, written.constructed_faces), (4, 10));
    }

    #[test]
    fn a_face_without_shape_or_construction_is_unread() {
        let model = cube_with_unsolved_face(false);
        let mut report = Report::default();
        written(&model, 0, &mut report);
        assert_eq!(report.missing_geometry().next().unwrap().faces_missing, 1);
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

    /// The cube as one surface body, or left a solid.
    fn cube_as(kind: BodyKind) -> Model {
        let mut model = crate::testing::cube();
        model.name = "Cover".to_owned();
        model.preview = None;
        model.ir.model.declared_measures.clear();
        for body in &mut model.ir.geometry.bodies {
            body.kind = kind;
        }
        model
    }

    #[test]
    fn faces_the_reader_left_out_are_missing_although_everything_stated_opens() {
        // SolidCraft opens every face that is stated.
        let opens_all = |unstated| {
            let mut model = cube_as(BodyKind::General);
            let stated = model.ir.geometry.faces.len() as u64;
            model.ir.set_unstated_faces(unstated);
            (reported(&model, &surface(Some(stated))).0, stated, model)
        };
        let (said, stated, _) = opens_all(0);
        assert_eq!(said, None);
        let (said, _, model) = opens_all(4);
        assert_eq!(
            said,
            Some(format!(
                "4 of {} faces are missing from \"Cover\".",
                stated + 4
            ))
        );
        assert!(!whole(&model, &surface(Some(stated)), &Report::default()));
        // Every face opens after all, as in a part built from its history.
        assert_eq!(reported(&model, &surface(Some(stated + 4))).0, None);
        // The number stays with a copy and with a changed document.
        let mut copy = model.clone();
        copy.ir.model.declared_measures.clear();
        assert_eq!(copy.ir.unstated_faces(), 4);
        // Without a check, the faces are missing too.
        let mut report = Report::default();
        written(&model, 0, &mut report);
        assert!(report.incomplete_message().is_some());
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("geometry/faces-not-read")));
    }

    /// The cube as the reader leaves it after it rebuilt the first feature of a Creo part itself,
    /// with `features` as its history.
    fn rebuilt_cube(features: serde_json::Value) -> Model {
        let model = crate::testing::cube();
        let wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        let body = wire["geometry"]["bodies"][0]["id"].clone();
        let wire = wire
            .to_string()
            .replace(&body.to_string(), "\"creo:feature:extrusion#7:body\"");
        let ir = dutchman_core::ir_wire::from_str(&wire).unwrap();
        let mut model = crate::testing::with(
            Model {
                ir: ir.into(),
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
        assert!(!one_shaping_feature(&[
            extrude.clone(),
            row("native", false)
        ]));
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
            volume: Some((volume, 0.0)),
            ..source.clone()
        };
        assert_eq!(message(&stated(1000.0), &solid(27)), None);
        assert!(message(&stated(900.0), &solid(27)).is_some());
    }

    #[test]
    fn a_part_rebuilt_from_its_only_feature_misses_no_face() {
        use crate::testing::{feature, native_operation};
        let mut model = rebuilt_cube(serde_json::json!([]));
        // The reader names two stored faces of the feature that it gave up.
        model.ir.set_unstated_faces(2);
        assert!(model.ir.geometry.bodies.iter().all(rebuilt));
        let source = Source::of(&model);
        assert_eq!(source.unread_faces, 0);
        assert_eq!(source.faces, model.ir.geometry.faces.len() as u64);
        // Without a history nobody knows what else there was.
        assert!(source.first_feature_only);
        let whole_part = Source {
            first_feature_only: false,
            ..source.clone()
        };
        assert_eq!(message(&whole_part, &solid(source.faces)), None);
        assert!(message(&source, &solid(source.faces)).is_some());
        // A body that was read from the stored faces still lacks them.
        let mut read = cube_as(BodyKind::Solid);
        read.ir.set_unstated_faces(2);
        assert_eq!(Source::of(&read).unread_faces, 2);
        let one = |key| feature(key, u64::from(key), "Extrude", native_operation());
        let mut single = rebuilt_cube(serde_json::json!([one(1)]));
        single.ir.set_unstated_faces(2);
        let source = Source::of(&single);
        assert!(!source.first_feature_only);
        assert_eq!(message(&source, &solid(source.faces)), None);
        let mut two = rebuilt_cube(serde_json::json!([one(1), one(2)]));
        two.ir.set_unstated_faces(2);
        assert!(Source::of(&two).first_feature_only);
        // Beside a rebuilt body, one that was read may lack the faces that the reader names.
        let mut mixed = single;
        let mut read = mixed.ir.geometry.bodies.first().unwrap().clone();
        read.id = cadmpeg_ir::ids::BodyId::mint("creo:brep:body#1").unwrap();
        mixed.ir.geometry.bodies.push(read);
        assert!(Source::of(&mixed).first_feature_only);
    }

    /// Puts a neighbor of the first face on the same plane, stated from another origin with
    /// the normal turned over.
    fn flatten_a_neighbor(model: &mut Model) {
        let geometry = &mut model.ir.geometry;
        let first = geometry.faces.first().unwrap().clone();
        let edges = |face: &Face| -> HashSet<_> {
            geometry
                .loops
                .iter()
                .filter(|ring| ring.face == face.id)
                .flat_map(|ring| ring.coedges())
                .filter_map(|id| geometry.coedges.iter().find(|row| &row.id == id))
                .map(|coedge| coedge.edge.clone())
                .collect()
        };
        let shared = edges(&first);
        let beside = geometry
            .faces
            .iter()
            .find(|face| face.id != first.id && !edges(face).is_disjoint(&shared))
            .unwrap()
            .surface
            .clone();
        let plane = geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == first.surface)
            .and_then(|surface| match surface.geometry.solved() {
                Some(SolvedSurfaceGeometry::Plane(plane)) => Some(*plane),
                _ => None,
            })
            .unwrap();
        let origin = plane.origin().get();
        let normal = *plane.frame().axis().as_raw();
        let reference = *plane.frame().reference().as_raw();
        let turned = PlaneSurface::try_new(
            Point3::new(
                origin.x + 3.0 * reference.x,
                origin.y + 3.0 * reference.y,
                origin.z + 3.0 * reference.z,
            ),
            Vector3::new(-normal.x, -normal.y, -normal.z),
            reference,
        )
        .unwrap();
        for surface in &mut geometry.surfaces {
            if surface.id == beside {
                surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(turned));
            }
        }
    }

    /// What the report says of `model` as `found`, and whether it says that faces could not
    /// be compared.
    fn reported(model: &Model, found: &Opened) -> (Option<String>, bool) {
        let mut report = Report::default();
        opened(model, found, &mut report);
        let noted = report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some(FACES_NOT_COMPARED));
        (report.missing_geometry_message(), noted)
    }

    /// One open surface body with `faces` faces.
    fn surface(faces: Option<u64>) -> Opened {
        Opened {
            with_volume: 0,
            volume: 0.0,
            faces,
            open_faces: faces,
            ..solid(0)
        }
    }

    /// A solid cube and a second cube as a surface body.
    fn mixed() -> Model {
        let mut model = cube_as(BodyKind::Solid);
        let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
        for rows in wire["geometry"].as_object_mut().unwrap().values_mut() {
            let Some(rows) = rows.as_array_mut() else {
                continue;
            };
            let mut copy = rows.clone();
            for row in &mut copy {
                inner(row, 1.0, &|_: &str| false);
            }
            rows.append(&mut copy);
        }
        *model.ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
        model.ir.geometry.bodies.last_mut().unwrap().kind = BodyKind::Sheet;
        model
    }

    /// The solid cube with `solid_faces` faces and the surface body with `sheet_faces`.
    fn both(solid_faces: u64, sheet_faces: u64) -> Opened {
        Opened {
            bodies: 2,
            open_faces: Some(sheet_faces),
            ..solid(solid_faces + sheet_faces)
        }
    }

    #[test]
    fn merged_neighbors_of_a_surface_are_not_missing() {
        let mut sheet = cube_as(BodyKind::Sheet);
        flatten_a_neighbor(&mut sheet);
        assert_eq!(reported(&sheet, &surface(Some(5))), (None, false));
        assert!(whole(&sheet, &surface(Some(5)), &Report::default()));
        // Only a part that today's verdict would pass states the lost faces alone.
        let one = Some("1 of 6 faces is missing from \"Cover\".".to_owned());
        assert_eq!(reported(&sheet, &surface(Some(4))), (one, false));
    }

    /// One open surface body with only flat faces: SolidCraft shows `shown`, and holds `held`
    /// with `area` square millimeters.
    fn flat_surface(shown: u64, held: u64, area: f64) -> Opened {
        Opened {
            open_flat: Some(flat::Opened { held, area }),
            ..surface(Some(shown))
        }
    }

    /// The cube as a surface body, `height` millimeters high: its four sides are small faces.
    fn low_cube(height: f64) -> Model {
        let mut sheet = cube_as(BodyKind::Sheet);
        let mut wire = dutchman_core::ir_wire::to_value(&sheet.ir).unwrap();
        for point in wire["geometry"]["points"].as_array_mut().unwrap() {
            let at = point["position"]["z"].as_f64().unwrap();
            point["position"]["z"] = json!(at * height);
        }
        *sheet.ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
        sheet
    }

    #[test]
    fn flat_faces_that_solidcraft_holds_and_shows_as_one_are_not_missing() {
        // Our own count finds no two faces here that may merge.
        let sheet = cube_as(BodyKind::Sheet);
        let area = flat::written(&sheet.ir.geometry, &HashSet::new())
            .unwrap()
            .area();
        let face = area / 6.0;
        assert_eq!(reported(&sheet, &flat_surface(3, 6, area)), (None, false));
        // The faces SolidCraft shows are all we have when it doesn't say more.
        let said = |n| Some(format!("{n} of 6 faces are missing from \"Cover\"."));
        assert_eq!(reported(&sheet, &surface(Some(3))), (said(3), false));
        // The kernel must hold the faces as well: the area alone doesn't do. Those it holds
        // aren't counted as missing.
        let fewer = flat_surface(3, 4, area);
        assert_eq!(reported(&sheet, &fewer), (said(2), false));
        let mut report = Report::default();
        opened(&sheet, &fewer, &mut report);
        assert!(report.incomplete_message().is_some());
        // One is really gone, and the report is incomplete.
        let one = Some("1 of 6 faces is missing from \"Cover\".".to_owned());
        let lost = flat_surface(5, 5, 5.0 * face);
        assert_eq!(reported(&sheet, &lost), (one.clone(), false));
        let mut report = Report::default();
        opened(&sheet, &lost, &mut report);
        assert!(report.incomplete_message().is_some());
        // Also where others were merged for display.
        assert_eq!(
            reported(&sheet, &flat_surface(3, 5, 5.0 * face)),
            (one, false)
        );
    }

    /// The cube as a surface body with its front bent outward, a quarter of a cylinder, and the
    /// area it then has.
    fn bent_cube() -> (Model, f64) {
        let mut sheet = cube_as(BodyKind::Sheet);
        let geometry = &mut sheet.ir.geometry;
        let at: HashMap<_, _> = geometry
            .vertices
            .iter()
            .map(|vertex| {
                let point = geometry.points.iter().find(|row| row.id == vertex.point);
                (vertex.id.clone(), point.unwrap().position().get())
            })
            .collect();
        let most = |part: fn(&Point3) -> f64| at.values().map(part).fold(f64::MIN, f64::max);
        let front = -most(|point| -point.y);
        let (right, left) = (most(|point| point.x), -most(|point| -point.x));
        let side = right - left;
        let radius = side * 0.5f64.sqrt();
        let center = |z| Point3::new(left + side * 0.5, front + side * 0.5, z);
        let across = Vector3::new(1.0, 0.0, 0.0);
        let mut bent = HashSet::new();
        for edge in &mut geometry.edges {
            let ends = edge.ends.as_ref().unwrap();
            let (from, to) = (at[&ends.start], at[&ends.end]);
            let in_front = [from, to].iter().all(|end| (end.y - front).abs() < 1e-9);
            if !in_front || (from.z - to.z).abs() > 1e-9 {
                continue;
            }
            let id = edge.curve().unwrap().clone();
            let axis = Vector3::new(0.0, 0.0, (to.x - from.x).signum());
            let circle = CircleCurve::try_new(center(from.z), axis, across, radius).unwrap();
            let curve = geometry.curves.iter_mut().find(|row| row.id == id);
            curve.unwrap().geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle));
            edge.carrier = EdgeCarrier::Curve(id);
            bent.insert(edge.id.clone());
        }
        assert_eq!(bent.len(), 2);
        // The front is the face with both of them.
        let front = geometry.faces.iter().find(|face| {
            let rings = geometry.loops.iter().filter(|ring| ring.face == face.id);
            let coedges: HashSet<_> = rings.flat_map(|ring| ring.coedges()).collect();
            let on = |row: &&Coedge| coedges.contains(&row.id) && bent.contains(&row.edge);
            geometry.coedges.iter().filter(on).count() == 2
        });
        let surface = front.unwrap().surface.clone();
        let up = Vector3::new(0.0, 0.0, 1.0);
        let cylinder = CylinderSurface::try_new(center(0.0), up, across, radius).unwrap();
        let row = geometry.surfaces.iter_mut().find(|row| row.id == surface);
        row.unwrap().geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder));
        let quarter = std::f64::consts::FRAC_PI_2;
        let area = side * (5.0 * side + radius * quarter) + side * side * 0.5 * (quarter - 1.0);
        (sheet, area)
    }

    #[test]
    fn round_faces_are_compared_by_their_area_too() {
        let (sheet, area) = bent_cube();
        let written = flat::written(&sheet.ir.geometry, &HashSet::new()).unwrap();
        assert!((written.area() - area).abs() < 1e-9 * area);
        assert_eq!(reported(&sheet, &flat_surface(3, 6, area)), (None, false));
        // One is really gone, flat or round, and the report is incomplete.
        for lost in [written.smallest(), area - 5.0 * written.smallest()] {
            let mut report = Report::default();
            opened(&sheet, &flat_surface(5, 5, area - lost), &mut report);
            assert_eq!(
                report.missing_geometry_message().as_deref(),
                Some("1 of 6 faces is missing from \"Cover\".")
            );
            assert!(report.incomplete_message().is_some());
        }
    }

    #[test]
    fn a_small_flat_face_gone_beside_mergeable_ones_is_missing() {
        let mut sheet = low_cube(0.001);
        flatten_a_neighbor(&mut sheet);
        assert_eq!(mergeable_faces(&sheet.ir.geometry), Some(1));
        let written = flat::written(&sheet.ir.geometry, &HashSet::new()).unwrap();
        let (area, smallest) = (written.area(), written.smallest());
        assert!(smallest < 0.001 * area, "{smallest} of {area}");
        // Every face but the small one: merging could explain one fewer, but not its area.
        let lost = flat_surface(5, 5, area - smallest);
        let mut report = Report::default();
        opened(&sheet, &lost, &mut report);
        assert_eq!(
            report.missing_geometry_message().as_deref(),
            Some("1 of 6 faces is missing from \"Cover\".")
        );
        assert!(report.incomplete_message().is_some());
        // Merged, with all of the area, it is whole.
        assert_eq!(reported(&sheet, &flat_surface(5, 5, area)), (None, false));
    }

    #[test]
    fn an_assembly_compares_the_area_of_its_flat_surfaces() {
        let sheet = cube_as(BodyKind::Sheet);
        let area = flat::written(&sheet.ir.geometry, &HashSet::new())
            .unwrap()
            .area();
        let opens = |open_flat| {
            let found = Opened {
                open_flat: Some(open_flat),
                ..whole_assembly(0, 2, Some(6))
            };
            surface_shortage(&[&sheet], &[2], &found, &Report::default()).unwrap()
        };
        let whole = flat::Opened {
            held: 12,
            area: 2.0 * area,
        };
        assert!(opens(whole).is_none());
        let lost = flat::Opened {
            held: 11,
            area: 2.0 * area - area / 6.0,
        };
        assert!(opens(lost).is_some());
    }

    #[test]
    fn a_boundary_face_left_out_beside_mergeable_neighbors_is_missing() {
        let mut sheet = cube_as(BodyKind::Sheet);
        flatten_a_neighbor(&mut sheet);
        sheet.ir.geometry.faces.last_mut().unwrap().loops =
            cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new());
        assert_eq!(mergeable_faces(&sheet.ir.geometry), Some(1));
        let mut report = Report::default();
        let step = crate::step::restate(&sheet, &mut report).unwrap();
        assert!(crate::step::opened_or_left_out(&step, &report));
        assert!(
            report
                .losses()
                .iter()
                .any(|loss| loss.code.as_deref() == Some("step/topology.face-no-writable-bounds")),
            "{:?}",
            report.losses()
        );
        // Both coplanar neighbors still open separately; only the unbounded face is gone.
        opened(&sheet, &surface(Some(5)), &mut report);
        assert_eq!(
            report.missing_geometry_message().as_deref(),
            Some("1 of 6 faces is missing from \"Cover\"."),
            "{:?}",
            report.losses()
        );
        assert!(report.incomplete_message().is_some());
        assert!(!whole(&sheet, &surface(Some(5)), &report));
    }

    /// The last face has no writable boundary, beside two neighbors that may merge.
    fn boundary_omission() -> Model {
        let mut sheet = cube_as(BodyKind::Sheet);
        flatten_a_neighbor(&mut sheet);
        sheet.ir.geometry.faces.last_mut().unwrap().loops =
            cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new());
        sheet
    }

    fn writer_report(model: &Model) -> Report {
        let mut report = Report::default();
        crate::step::restate(model, &mut report).unwrap();
        report
    }

    fn face_loss(code: &str, message: String) -> cadmpeg_ir::report::loss::LossNote {
        use cadmpeg_ir::report::loss::{LossNote, LossTaxonomy, NamespacedLossKind};
        let (namespace, code) = code.split_once('/').unwrap();
        LossNote::new(
            NamespacedLossKind::new_owned(
                namespace.to_owned(),
                code.to_owned(),
                LossTaxonomy::GeometryNotTransferred,
            )
            .unwrap(),
            message,
        )
    }

    #[test]
    fn writer_face_losses_count_each_face_once() {
        let sheet = boundary_omission();
        let mut report = writer_report(&sheet);
        let record = Source::of(&sheet).record();
        let mut losses = report.step_face_losses(&record).unwrap().to_vec();
        // The shell and face can each report the same omission. Repeated plans must not add
        // the same face again either.
        losses.extend(losses.clone());
        report.record_step_face_losses(record.clone(), losses.clone());
        report.record_step_face_losses(record, losses);
        assert_eq!(writer::left_out(&sheet, &report).count, 1);
        for faces in [Some(5), Some(4), None] {
            opened(&sheet, &surface(faces), &mut report);
            assert_eq!(report.missing_geometry().next().unwrap().faces_missing, 1);
        }
        // A later opening with a larger face count cannot erase an explicit omission.
        opened(&sheet, &surface(Some(6)), &mut report);
        assert_eq!(report.missing_geometry().next().unwrap().faces_missing, 1);
    }

    #[test]
    fn writer_face_losses_recognize_every_omission_code_and_deduplicate_identities() {
        let sheet = boundary_omission();
        let record = Source::of(&sheet).record();
        let id = sheet.ir.geometry.faces.last().unwrap().id.to_string();
        for code in writer::CODES {
            let loss = face_loss(code, format!("face {id} was left out"));
            let other = face_loss(
                "step/topology.face-no-writable-bounds",
                format!("face '{id}' has no writable bounds"),
            );
            let mut report = Report::default();
            report.record_step_face_losses(record.clone(), vec![loss, other]);
            assert_eq!(writer::left_out(&sheet, &report).count, 1, "{code}");
            opened(&sheet, &surface(Some(5)), &mut report);
            assert_eq!(
                report.missing_geometry().next().unwrap().faces_missing,
                1,
                "{code}"
            );
        }
    }

    #[test]
    fn writer_face_losses_do_not_merge_an_omitted_neighbor() {
        let mut sheet = boundary_omission();
        let first = sheet.ir.geometry.faces.first().unwrap().clone();
        // Put the omitted face on the first face's surface with its edge uses. It would join
        // the same merge group if the writer's omissions were not excluded.
        let last = sheet.ir.geometry.faces.last_mut().unwrap();
        last.surface = first.surface;
        last.loops = first.loops;
        let mut report = Report::default();
        report.record_step_face_losses(Source::of(&sheet).record(), Vec::new());
        // Use a real omission note with the omitted face's own identity.
        let omitted = boundary_omission();
        let notes = writer_report(&omitted);
        let losses = notes
            .step_face_losses(&Source::of(&omitted).record())
            .unwrap()
            .to_vec();
        report.record_step_face_losses(Source::of(&sheet).record(), losses);
        assert_eq!(writer::left_out(&sheet, &report).count, 1);
        opened(&sheet, &surface(Some(4)), &mut report);
        assert_eq!(report.missing_geometry().next().unwrap().faces_missing, 1);
        // Only the two written neighbors may explain a merge, not the face left out.
        assert_eq!(mergeable_faces(&sheet.ir.geometry), Some(2));
        let lost = writer::left_out(&sheet, &report);
        assert_eq!(
            mergeable_written_faces(&sheet.ir.geometry, &lost.faces),
            Some(1)
        );
    }

    #[test]
    fn writer_face_losses_already_counted_as_unread_are_not_added_twice() {
        let mut sheet = boundary_omission();
        let mut report = writer_report(&sheet);
        let id = sheet.ir.geometry.faces.last().unwrap().surface.clone();
        let row = sheet
            .ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|row| row.id == id)
            .unwrap();
        row.geometry = constructed(Some(SolvedSurfaceGeometry::Unknown { record: None }));
        let record = Source::of(&sheet).record();
        let mut losses = report.step_face_losses(&record).unwrap().to_vec();
        let unknown = face_loss(
            SURFACE_NOT_WRITTEN,
            "1 face(s) rest on an unknown surface".to_owned(),
        );
        losses.extend([unknown.clone(), unknown]);
        report.record_step_face_losses(record, losses);
        assert_eq!(Source::of(&sheet).into_written(&report).unread_faces, 1);
        opened(&sheet, &surface(Some(5)), &mut report);
        assert_eq!(report.missing_geometry().next().unwrap().faces_missing, 1);
    }

    #[test]
    fn writer_face_losses_and_other_unread_faces_are_both_missing() {
        let mut sheet = boundary_omission();
        let id = sheet.ir.geometry.faces.first().unwrap().surface.clone();
        let row = sheet
            .ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|row| row.id == id)
            .unwrap();
        row.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        let mut report = writer_report(&sheet);
        assert_eq!(report.missing_geometry().next().unwrap().faces_missing, 2);
        unchecked(&sheet, &mut report);
        assert_eq!(report.missing_geometry().next().unwrap().faces_missing, 2);
        opened(&sheet, &surface(None), &mut report);
        assert_eq!(report.missing_geometry().next().unwrap().faces_missing, 2);
    }

    #[test]
    fn writer_face_losses_are_scoped_to_each_part_through_report_appends() {
        let bad = boundary_omission();
        let mut good = cube_as(BodyKind::Sheet);
        flatten_a_neighbor(&mut good);
        good.name = "Panel".to_owned();
        // The synthetic parts deliberately reuse all the same face ids.
        for prefixed in [false, true] {
            let mut report = writer_report(&good);
            let bad_report = writer_report(&bad);
            if prefixed {
                report.append_prefixed(bad_report, "part");
            } else {
                report.append(bad_report);
            }
            assert_eq!(writer::left_out(&bad, &report).count, 1);
            assert_eq!(writer::left_out(&good, &report).count, 0);
            assert!(whole(&good, &surface(Some(5)), &report));
            assert!(!whole(&bad, &surface(Some(5)), &report));
        }
    }

    #[test]
    fn writer_face_losses_in_surface_shortage_count_every_placement() {
        let sheet = boundary_omission();
        let report = writer_report(&sheet);
        let found = whole_assembly(0, 3, Some(15));
        let short = surface_shortage(&[&sheet], &[3], &found, &report)
            .unwrap()
            .unwrap();
        assert_eq!(short.parts, [true]);
        assert_eq!((short.gone, short.merged), (3, 0));
        assert!(!short.closed);
        assert!(surface_shortage(&[&sheet], &[0], &found, &report)
            .unwrap()
            .is_none());
        let masked = whole_assembly(0, 3, Some(18));
        let short = surface_shortage(&[&sheet], &[3], &masked, &report)
            .unwrap()
            .unwrap();
        assert_eq!((short.gone, short.merged), (3, 0));
    }

    #[test]
    fn writer_boundary_losses_keep_the_solid_opening_check() {
        let mut solid_model = boundary_omission();
        solid_model.ir.geometry.bodies.first_mut().unwrap().kind = BodyKind::Solid;
        let mut report = writer_report(&solid_model);
        assert_eq!(writer::left_out(&solid_model, &report).count, 0);
        // A solid missing a boundary face opens as a surface, which already reports the loss.
        opened(&solid_model, &surface(Some(5)), &mut report);
        let found = report.missing_geometry().next().unwrap();
        assert_eq!((found.faces_missing, found.open_solids), (1, 1));
    }

    #[test]
    fn a_constructed_face_left_out_beside_merged_neighbors_is_missing() {
        for solved in [true, false] {
            let mut sheet = cube_as(BodyKind::Sheet);
            flatten_a_neighbor(&mut sheet);
            let geometry = &mut sheet.ir.geometry;
            let flat = geometry.faces.first().unwrap().surface.clone();
            // The last face lies on neither of the two planes that merge.
            let other = geometry.faces.last().unwrap().surface.clone();
            assert_ne!(flat, other);
            let row = geometry
                .surfaces
                .iter_mut()
                .find(|surface| surface.id == other)
                .unwrap();
            row.geometry =
                constructed(solved.then_some(SolvedSurfaceGeometry::Unknown { record: None }));
            let found = surface(Some(5));
            // Written with every face, the one that is gone was merged.
            assert_eq!(reported(&sheet, &found), (None, false));
            // Merging may not explain it once the STEP file left a face out.
            let mut report = Report::default();
            report.push_coded_at(
                Stage::Write,
                Severity::Degraded,
                GEOMETRY,
                SURFACE_NOT_WRITTEN,
                "1 face(s) rest on an unknown surface".to_owned(),
            );
            assert!(!whole(&sheet, &found, &report));
            opened(&sheet, &found, &mut report);
            assert_eq!(report.missing_geometry().next().unwrap().faces_missing, 1);
        }
    }

    #[test]
    fn a_surface_face_that_nothing_merges_is_missing() {
        let one = Some("1 of 6 faces is missing from \"Cover\".".to_owned());
        let sheet = cube_as(BodyKind::Sheet);
        assert_eq!(reported(&sheet, &surface(Some(5))), (one, false));
    }

    #[test]
    fn a_solid_that_closes_with_fewer_faces_is_complete() {
        let cube = cube_as(BodyKind::Solid);
        assert_eq!(reported(&cube, &solid(5)), (None, false));
        let uncounted = Opened {
            faces: None,
            open_faces: None,
            ..solid(5)
        };
        assert_eq!(reported(&cube, &uncounted), (None, false));
    }

    #[test]
    fn a_solid_beside_a_whole_surface_may_open_with_fewer_faces() {
        let model = mixed();
        let source = Source::of(&model);
        assert_eq!(
            (
                source.faces,
                source.sheet_faces,
                source.solids,
                source.bodies
            ),
            (12, 6, 1, 2)
        );
        // Nothing here explains how the solid's faces were merged, and nothing has to.
        assert_eq!(reported(&model, &both(4, 6)), (None, false));
    }

    #[test]
    fn a_surface_face_lost_beside_a_solid_is_missing() {
        let model = mixed();
        let one = Some("1 of 12 faces is missing from \"Cover\".".to_owned());
        assert_eq!(reported(&model, &both(4, 5)), (one.clone(), false));
        // The solid having the source's volume says nothing of the surface.
        let stated = Source {
            volume: Some((1000.0, 0.0)),
            ..Source::of(&model)
        };
        assert_eq!(Some(judge(&stated, &both(6, 5), 1).message()), one);
    }

    #[test]
    fn surface_faces_that_cannot_be_compared_are_said_to_be() {
        let mut sheet = cube_as(BodyKind::Sheet);
        assert_eq!(reported(&sheet, &surface(None)), (None, true));
        // A surface body that opens closed can't be told from a solid.
        let closed = Opened {
            open_faces: Some(0),
            ..solid(5)
        };
        assert_eq!(reported(&sheet, &closed), (None, true));
        sheet.ir.geometry.coedges.clear();
        assert_eq!(reported(&sheet, &surface(Some(5))), (None, true));
        assert_eq!(reported(&sheet, &surface(Some(6))), (None, false));
    }

    #[test]
    fn a_surface_stated_another_way_is_the_same_surface() {
        let solved = SurfaceGeometry::Solved;
        let z = Vector3::new(0.0, 0.0, 1.0);
        let down = Vector3::new(0.0, 0.0, -1.0);
        let x = Vector3::new(1.0, 0.0, 0.0);
        let at = |z| Point3::new(0.0, 0.0, z);
        let cylinder = |origin, axis, radius| {
            solved(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(origin, axis, x, radius).unwrap(),
            ))
        };
        let first = cylinder(at(0.0), z, 2.0);
        assert!(same_surface(&first, &cylinder(at(5.0), down, 2.0)));
        assert!(!same_surface(&first, &cylinder(at(0.0), z, 2.1)));
        assert!(!same_surface(
            &first,
            &cylinder(Point3::new(0.1, 0.0, 0.0), z, 2.0)
        ));
        let angle = std::f64::consts::FRAC_PI_4;
        let cone = |origin, axis, radius, angle| {
            solved(SolvedSurfaceGeometry::Cone(
                ConeSurface::try_new(origin, axis, x, radius, 1.0, angle).unwrap(),
            ))
        };
        let first = cone(at(0.0), z, 2.0, angle);
        assert!(same_surface(&first, &cone(at(1.0), z, 3.0, angle)));
        assert!(same_surface(&first, &cone(at(1.0), down, 3.0, -angle)));
        assert!(!same_surface(&first, &cone(at(1.0), down, 3.0, angle)));
    }

    /// An assembly that places each of `parts` as often as `times` says.
    fn assembly_of(parts: Vec<(Model, usize)>) -> dutchman_core::Assembly {
        let placements = parts
            .iter()
            .enumerate()
            .flat_map(|(part, (_, times))| vec![part; *times])
            .enumerate()
            .map(|(index, part)| dutchman_core::Placement {
                unproven: false,
                hidden: false,
                name: None,
                part,
                transform: [
                    [1.0, 0.0, 0.0, 20.0 * index as f64],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ],
            })
            .collect();
        let parts: Vec<Model> = parts.into_iter().map(|(part, _)| part).collect();
        dutchman_core::Assembly {
            own_part: None,
            parts: parts.into(),
            definitions: Vec::new(),
            identities: Vec::new(),
            placements,
            joints: Vec::new(),
            left_out: Vec::new(),
            held: Vec::new(),
            joint_notes: Vec::new(),
            stored_placements: Vec::new(),
        }
    }

    /// A SolidCraft that opens every part by itself as one surface body of `faces` faces.
    #[derive(Debug)]
    struct Alone {
        faces: u64,
        closed: bool,
        designs: std::sync::Mutex<HashSet<Vec<u8>>>,
    }

    impl crate::SolidCraftEvaluator for Alone {
        fn evaluate(
            &self,
            design: &[u8],
            _: std::time::Duration,
            _: &str,
        ) -> Result<Value, String> {
            self.designs.lock().unwrap().insert(design.to_vec());
            Ok(json!({"bodies": [{
                "name": "Body", "volume_mm3": 0.0, "area_mm2": 500.0, "closed": self.closed,
                "faces": self.faces, "bbox": {"min": [0.0, 0.0, 0.0], "max": [10.0, 10.0, 10.0]},
            }], "timeline": []}))
        }

        fn run(
            &self,
            _: &[u8],
            _: &[Value],
            _: std::time::Duration,
            _: &str,
        ) -> Result<Vec<Value>, String> {
            Err("No commands expected".to_owned())
        }
    }

    /// Checks the parts of `assembly`, opened whole as `found`, within `budget`, where a part
    /// by itself opens with five open faces: the report, how many notes say that faces were not
    /// compared, and how many parts were opened.
    fn parts_checked(
        assembly: &dutchman_core::Assembly,
        found: &Opened,
        budget: std::time::Duration,
    ) -> (Report, usize, usize) {
        parts_opening(assembly, found, budget, (5, false))
    }

    /// [`parts_checked`], where a part by itself opens with `alone`'s faces, closed or not.
    fn parts_opening(
        assembly: &dutchman_core::Assembly,
        found: &Opened,
        budget: std::time::Duration,
        alone: (u64, bool),
    ) -> (Report, usize, usize) {
        let host = std::sync::Arc::new(Alone {
            faces: alone.0,
            closed: alone.1,
            designs: Default::default(),
        });
        let cli: std::sync::Arc<dyn crate::SolidCraftEvaluator> = host.clone();
        let writer = crate::SolidCraftWriter::new()
            .import_only(true)
            .target_version(Some(crate::SolidCraftVersion::default()))
            .opening_timeout(budget);
        let mut report = Report::default();
        writer.check_parts("Machine", assembly, Some(found), &mut report, Some(&cli));
        let notes = report
            .losses()
            .iter()
            .filter(|loss| loss.code.as_deref() == Some(FACES_NOT_COMPARED))
            .count();
        let opened = host.designs.lock().unwrap().len();
        (report, notes, opened)
    }

    const MINUTE: std::time::Duration = std::time::Duration::from_secs(60);

    /// An assembly as SolidCraft opens it: `solids` closed bodies and `sheets` open ones,
    /// which hold `open_faces` faces together.
    fn whole_assembly(solids: u64, sheets: u64, open_faces: Option<u64>) -> Opened {
        Opened {
            bodies: solids + sheets,
            with_volume: solids,
            faces: open_faces.map(|faces| faces + 6 * solids),
            open_faces,
            volume: 1000.0 * solids as f64,
            ..Opened::default()
        }
    }

    #[test]
    fn the_last_opened_design_says_how_many_surfaces_are_open() {
        let surface_open = |open_surfaces| Opened {
            open_surfaces,
            ..surface(Some(6))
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
            ..surface(Some(6))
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

    #[test]
    fn a_whole_surface_part_placed_twice_is_not_opened() {
        let assembly = assembly_of(vec![(cube_as(BodyKind::Sheet), 2)]);
        let (report, notes, opened) =
            parts_checked(&assembly, &whole_assembly(0, 2, Some(12)), MINUTE);
        assert_eq!((notes, opened), (0, 0));
        assert_eq!(report.missing_geometry_message(), None);
    }

    #[test]
    fn merged_faces_of_a_placed_surface_raise_no_doubt() {
        let mut sheet = cube_as(BodyKind::Sheet);
        flatten_a_neighbor(&mut sheet);
        let assembly = assembly_of(vec![(sheet, 2)]);
        let (report, notes, opened) =
            parts_checked(&assembly, &whole_assembly(0, 2, Some(10)), MINUTE);
        assert_eq!((notes, opened), (0, 0));
        assert_eq!(report.missing_geometry_message(), None);
    }

    #[test]
    fn a_surface_part_that_lost_a_face_in_an_assembly_is_named() {
        let mut block = cube_as(BodyKind::Solid);
        block.name = "Block".to_owned();
        let assembly = assembly_of(vec![(cube_as(BodyKind::Sheet), 2), (block, 1)]);
        let found = whole_assembly(1, 2, Some(10));
        let (report, notes, opened) = parts_checked(&assembly, &found, MINUTE);
        // The solid part is not opened for it.
        assert_eq!((notes, opened), (0, 1));
        assert_eq!(
            report.missing_geometry_message().as_deref(),
            Some("1 of 6 faces is missing from \"Cover\".")
        );
        // The part says it; the assembly doesn't say it again.
        assert_eq!(assembly_losses(&report), []);
    }

    /// A SolidCraft that opens the first part by itself with five open faces, and the later
    /// ones with six; it counts them.
    #[derive(Debug, Default)]
    struct FirstLacksAFace(std::sync::Mutex<usize>);

    impl crate::SolidCraftEvaluator for FirstLacksAFace {
        fn evaluate(&self, _: &[u8], _: std::time::Duration, _: &str) -> Result<Value, String> {
            let mut calls = self.0.lock().unwrap();
            *calls += 1;
            let faces = if *calls == 1 { 5 } else { 6 };
            Ok(json!({"bodies": [{
                "name": "Body", "volume_mm3": 0.0, "area_mm2": 500.0, "closed": false,
                "faces": faces, "bbox": {"min": [0.0, 0.0, 0.0], "max": [10.0, 10.0, 10.0]},
            }], "timeline": []}))
        }

        fn run(
            &self,
            _: &[u8],
            _: &[Value],
            _: std::time::Duration,
            _: &str,
        ) -> Result<Vec<Value>, String> {
            Err("No commands expected".to_owned())
        }
    }

    #[test]
    fn a_whole_part_does_not_withdraw_what_another_of_its_name_lacks() {
        // From one file, from a file that isn't known, and from another one.
        for file in [Some("Set.par"), None, Some("Other.par")] {
            let mut first = cube_as(BodyKind::Sheet);
            first.source_file = Some("Set.par".to_owned());
            let mut second = cube_as(BodyKind::Sheet);
            second.source_file = file.map(str::to_owned);
            let assembly = assembly_of(vec![(first, 1), (second, 1)]);
            let host = std::sync::Arc::new(FirstLacksAFace::default());
            let cli: std::sync::Arc<dyn crate::SolidCraftEvaluator> = host.clone();
            let writer = crate::SolidCraftWriter::new()
                .import_only(true)
                .target_version(Some(crate::SolidCraftVersion::default()))
                .opening_timeout(MINUTE);
            let mut report = Report::default();
            let whole = whole_assembly(0, 2, Some(10));
            writer.check_parts("Machine", &assembly, Some(&whole), &mut report, Some(&cli));
            assert_eq!(*host.0.lock().unwrap(), 2, "{file:?}");
            assert_eq!(
                report.missing_geometry_message().as_deref(),
                Some("1 of 6 faces is missing from \"Cover\"."),
                "{file:?}"
            );
        }
    }

    /// What the report says the assembly alone lacks, and how severe each is.
    fn assembly_losses(report: &Report) -> Vec<(Severity, String)> {
        report
            .losses()
            .iter()
            .filter(|loss| loss.code.as_deref() == Some(ASSEMBLY_FACES_MISSING))
            .map(|loss| (loss.severity, loss.detail.clone()))
            .collect()
    }

    /// What is said of a surface body placed once beside a block placed twice, of which `solids`
    /// open with a volume. `without_volume` are the other opened bodies: the name, and whether
    /// SolidCraft calls it open. Also how many parts were opened by themselves.
    fn blocks_opening_as(
        solids: u64,
        without_volume: &[(&str, bool)],
        alone: (u64, bool),
        budget: std::time::Duration,
    ) -> (Option<String>, usize) {
        let mut block = cube_as(BodyKind::Solid);
        block.name = "Block".to_owned();
        let assembly = assembly_of(vec![(cube_as(BodyKind::Sheet), 1), (block, 2)]);
        let open = without_volume.iter().filter(|(_, open)| *open).count() as u64;
        let found = Opened {
            without_volume: without_volume
                .iter()
                .map(|(name, open)| ((*name).to_owned(), *open))
                .collect(),
            open_surfaces: open,
            ..whole_assembly(solids, without_volume.len() as u64, Some(6 * open))
        };
        let (report, _, opened) = parts_opening(&assembly, &found, budget, alone);
        assert_eq!(
            report.incomplete_message(),
            report.missing_geometry_message()
        );
        (report.missing_geometry_message(), opened)
    }

    #[test]
    fn a_whole_assembly_of_solids_and_surfaces_opens_no_part() {
        assert_eq!(
            blocks_opening_as(2, &[("Skin", true)], (6, true), MINUTE),
            (None, 0)
        );
    }

    #[test]
    fn solids_joined_in_one_body_are_not_missing() {
        // A board's overlay: two closed pieces, which the design joins in one body.
        let mut overlay = cube_as(BodyKind::Solid);
        overlay.name = "Copper".to_owned();
        let mut piece = overlay.ir.geometry.bodies[0].clone();
        piece.id = cadmpeg_ir::ids::BodyId::mint("test:model:body#piece").unwrap();
        overlay.ir.geometry.bodies.push(piece);
        let mut region = overlay.ir.geometry.regions[0].clone();
        region.id = cadmpeg_ir::ids::RegionId::mint("test:model:region#piece").unwrap();
        region.body = overlay.ir.geometry.bodies[1].id.clone();
        let mut shell = overlay.ir.geometry.shells[0].clone();
        shell.id = cadmpeg_ir::ids::ShellId::mint("test:model:shell#piece").unwrap();
        shell.region = region.id.clone();
        let mut face = overlay.ir.geometry.faces[0].clone();
        face.id = cadmpeg_ir::ids::FaceId::mint("test:model:face#piece").unwrap();
        face.shell = shell.id.clone();
        overlay.ir.geometry.regions.push(region);
        overlay.ir.geometry.shells.push(shell);
        overlay.ir.geometry.faces.push(face);
        assert_eq!(Source::of(&overlay).solids, 2);
        let mut block = cube_as(BodyKind::Solid);
        block.name = "Block".to_owned();

        let said = |joined: bool, solids: u64| {
            let mut overlay = overlay.clone();
            overlay.merge_bodies = joined;
            let mut report = Report::default();
            let found = whole_assembly(solids, 0, Some(0));
            solids_only_in_assembly("Board", &[&overlay, &block], &[1, 2], &found, &mut report);
            report.missing_geometry_message()
        };
        assert_eq!(said(true, 3), None);
        // One solid too few is still said, and so are pieces that nothing joins.
        let short = "1 of 3 bodies is missing from \"Board\".";
        assert_eq!(said(true, 2).as_deref(), Some(short));
        let short = "1 of 4 bodies is missing from \"Board\".";
        assert_eq!(said(false, 3).as_deref(), Some(short));
    }

    #[test]
    fn a_solid_that_opens_without_a_volume_is_not_taken_for_a_surface_that_is_not_there() {
        // One body without a volume, as many as there are surfaces: it is the block all the same.
        let (said, opened) = blocks_opening_as(1, &[("Block", false)], (6, true), MINUTE);
        assert!(opened > 0);
        assert_eq!(
            said.as_deref(),
            Some("SolidCraft can't measure a volume for \"Block\", so it isn't a complete solid.")
        );
        let (said, _) = blocks_opening_as(1, &[("Block", true)], (6, false), MINUTE);
        assert_eq!(
            said.as_deref(),
            Some("\"Block\" opens as an open surface, not a solid.")
        );
    }

    #[test]
    fn a_surface_that_closes_does_not_hide_a_solid_without_a_measure() {
        // Two solids open, as many as the blocks placed, but one of them is the surface body.
        let none = std::time::Duration::ZERO;
        let (said, _) = blocks_opening_as(2, &[("Block", false)], (6, true), none);
        assert_eq!(
            said.as_deref(),
            Some("SolidCraft can't measure a volume for \"Block\", so it isn't a complete solid.")
        );
    }

    #[test]
    fn a_lost_solid_is_said_when_no_time_is_left_to_open_its_part() {
        let none = std::time::Duration::ZERO;
        let (said, opened) = blocks_opening_as(1, &[("Block", true)], (6, true), none);
        assert_eq!(opened, 0);
        // The surface body isn't there at all, which hides neither.
        let said = said.unwrap_or_default();
        assert!(
            said.contains("\"Block\" opens as an open surface, not a solid."),
            "{said}"
        );
        assert!(
            said.contains("1 of 3 bodies is missing from \"Machine\"."),
            "{said}"
        );
        // Both blocks are lost, and they share their name.
        let (report, _, _) = {
            let mut block = cube_as(BodyKind::Solid);
            block.name = "Block".to_owned();
            let found = Opened {
                without_volume: vec![("Block".to_owned(), false); 2],
                ..whole_assembly(0, 2, Some(0))
            };
            parts_opening(&assembly_of(vec![(block, 2)]), &found, none, (6, true))
        };
        let lost: Vec<_> = report
            .missing_geometry()
            .map(|missing| (missing.name.as_str(), missing.solids, missing.no_volume))
            .collect();
        assert_eq!(lost, [("Block", 2, 2)]);
        // Without a name that fits, the assembly says it.
        let (said, _) =
            blocks_opening_as(1, &[("Body 1", true), ("Body 2", true)], (6, true), none);
        assert_eq!(
            said.as_deref(),
            Some("1 of 2 solids in \"Machine\" opens as an open surface.")
        );
    }

    #[test]
    fn a_loss_only_the_assembly_shows_is_reported_once() {
        let mut other = cube_as(BodyKind::Sheet);
        other.name = "Hood".to_owned();
        let assembly = assembly_of(vec![(cube_as(BodyKind::Sheet), 2), (other, 1)]);
        let found = whole_assembly(0, 3, Some(16));
        let (report, notes, opened) = parts_opening(&assembly, &found, MINUTE, (6, false));
        assert_eq!((notes, opened), (0, 2));
        assert_eq!(report.missing_geometry_message(), None);
        let said = "the assembly opens with 2 fewer surface faces than its parts hold together, \
                    and merging explains at most 0; each part is whole on its own, so check the \
                    assembly";
        assert_eq!(
            assembly_losses(&report),
            [(Severity::Degraded, said.to_owned())]
        );
    }

    #[test]
    fn a_surface_that_opens_closed_in_an_assembly_is_not_called_missing() {
        let assembly = assembly_of(vec![(cube_as(BodyKind::Sheet), 2)]);
        let found = Opened {
            closed_without_volume: 1,
            ..whole_assembly(0, 2, Some(6))
        };
        // Closed by itself too: the part says that it can't be compared.
        // Open and whole by itself: the assembly says so.
        for alone in [(6, true), (6, false)] {
            let (report, notes, opened) = parts_opening(&assembly, &found, MINUTE, alone);
            assert_eq!((notes, opened), (1, 1));
            assert_eq!(report.missing_geometry_message(), None);
            assert_eq!(assembly_losses(&report), []);
        }
    }

    #[test]
    fn solids_whose_faces_merge_are_left_alone() {
        let assembly = assembly_of(vec![(cube_as(BodyKind::Solid), 2)]);
        let merged = Opened {
            faces: Some(10),
            ..whole_assembly(2, 0, Some(0))
        };
        let uncounted = Opened {
            faces: None,
            ..whole_assembly(2, 0, None)
        };
        for found in [merged, uncounted] {
            let (report, notes, opened) = parts_checked(&assembly, &found, MINUTE);
            assert_eq!((notes, opened), (0, 0));
            assert_eq!(report.missing_geometry_message(), None);
        }
    }

    #[test]
    fn surface_faces_of_an_assembly_that_cannot_be_compared_are_said_once() {
        let mut other = cube_as(BodyKind::Sheet);
        other.name = "Hood".to_owned();
        let mut assembly = assembly_of(vec![(cube_as(BodyKind::Sheet), 2), (other, 1)]);
        let (_, notes, opened) = parts_checked(&assembly, &whole_assembly(0, 3, None), MINUTE);
        assert_eq!((notes, opened), (1, 0));
        // Short of faces, with no time left to tell which part lacks them.
        let short = whole_assembly(0, 3, Some(17));
        let (_, notes, opened) = parts_checked(&assembly, &short, std::time::Duration::ZERO);
        assert_eq!((notes, opened), (1, 0));
        // Short of faces, with no edges to tell how many may have merged.
        assembly = assembly_of(vec![(cube_as(BodyKind::Sheet), 2)]);
        for part in assembly.parts.iter_mut() {
            part.ir.geometry.coedges.clear();
        }
        let (_, notes, opened) = parts_checked(&assembly, &whole_assembly(0, 2, Some(10)), MINUTE);
        assert_eq!((notes, opened), (1, 0));
    }
}
