//! SketchUp files (`.skp`), read by the `dutchman-skp` crate.
//!
//! The crate returns planar faces, parts, and placements in millimeters. This module states them
//! as the neutral model: every body is a planar B-rep, solid when its faces close and a sheet when
//! they don't, and every component is one definition however often it is placed.

use std::collections::HashMap;
use std::path::Path;

use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::{
    derive_reference_direction, Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, IdentityKey, LoopId, OccurrenceId, PointId,
    ProductDefinitionId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Color, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::{identity_key, identity_namespace, CadIr};

use crate::{Error, Report, Severity, MAX_INPUT_BYTES};

/// Code for a face too thin to have a plane.
pub const FACE_DEGENERATE: &str = "sketchup/face-degenerate";

macro_rules! id {
    ($type:ident, $kind:literal, $key:expr) => {
        $type::compose(&identity_namespace!("skp", "model", $kind), $key)
    };
}

/// Reads the file into the neutral model, before Dutchman's own checks.
pub(crate) fn read(bytes: &[u8], report: &mut Report) -> Result<CadIr, Error> {
    let limits = dutchman_skp::Limits {
        max_bytes: MAX_INPUT_BYTES,
        ..Default::default()
    };
    let document = dutchman_skp::read(bytes, &limits)
        .and_then(|document| document.with_rigid_placements())
        .map_err(refusal)?;
    build(&document, report)
}

fn refusal(error: dutchman_skp::Error) -> Error {
    use dutchman_skp::Error as Skp;
    Error::Decode(match error {
        Skp::Unreadable(why) => format!(
            "This SketchUp file could not be read. Open it in SketchUp, save it again, and convert the new copy. Details: {why}"
        ),
        Skp::Incomplete { .. } => format!(
            "This SketchUp file is not converted, as part of the design would be missing: {error}. Save it from a newer SketchUp and convert that copy."
        ),
        other => format!("This SketchUp file is not converted: {other}."),
    })
}

fn build(document: &dutchman_skp::Document, report: &mut Report) -> Result<CadIr, Error> {
    let mut ir = CadIr::empty();
    let mut degenerate = 0_usize;
    let mut definitions = Vec::with_capacity(document.parts.len());
    for (index, part) in document.parts.iter().enumerate() {
        let mut definition = if document.root == Some(index) {
            root()
        } else {
            let mut definition = ProductDefinition::new(definition_id(index), Storage::Embedded);
            definition.source_name = Some(part.name.clone()).filter(|name| !name.is_empty());
            definition
        };
        for (at, body) in part.bodies.iter().enumerate() {
            let key = IdentityKey::from(index as u64).colon(at as u64);
            degenerate += add_body(&mut ir, &key, body)?;
            definition.bodies.push(id!(BodyId, "body", key));
        }
        definitions.push(definition);
    }
    let root_at = document.root.unwrap_or_else(|| {
        definitions.push(root());
        definitions.len() - 1
    });
    // Every copy of a part holds the same children, so the first copy states them for all.
    let mut first_copy = HashMap::new();
    for (index, instance) in document.instances.iter().enumerate() {
        first_copy.entry(instance.part).or_insert(index);
    }
    for (index, instance) in document.instances.iter().enumerate() {
        let owner = match instance.parent {
            None => root_at,
            Some(parent) => {
                let Some(above) = document.instances.get(parent) else {
                    continue;
                };
                if first_copy.get(&above.part) != Some(&parent) {
                    continue;
                }
                above.part
            }
        };
        let occurrence = id!(OccurrenceId, "occurrence", index as u64);
        let mut placed = Occurrence::new(
            occurrence.clone(),
            definition_id(instance.part),
            Some(transform(&instance.transform)?),
        );
        placed.name = instance.name.clone();
        placed.visible = Some(!instance.hidden);
        ir.model.occurrences.push(placed);
        if let Some(definition) = definitions.get_mut(owner) {
            definition.occurrences.push(occurrence);
        }
    }
    ir.model.product_definitions = definitions;
    if degenerate > 0 {
        let faces = if degenerate == 1 { "face" } else { "faces" };
        report.push_coded(
            Severity::Dropped,
            "faces",
            FACE_DEGENERATE,
            format!("{degenerate} {faces} left out: too thin to have a plane"),
        );
    }
    ir.finalize();
    Ok(ir)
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
        .ok_or_else(|| Error::Decode("a component has no usable placement".to_owned()))
}

/// The corners and edges of one body, each stated once and shared by the faces that meet there.
#[derive(Default)]
struct Shared {
    vertices: HashMap<[u64; 3], usize>,
    /// Edge number and its lower-numbered corner first, by its two corners.
    edges: HashMap<(usize, usize), usize>,
    /// The coedges around each edge, as places in the model's coedge list.
    around: Vec<Vec<usize>>,
}

/// Adds a body and returns how many faces had no plane.
fn add_body(ir: &mut CadIr, key: &IdentityKey, body: &dutchman_skp::Body) -> Result<usize, Error> {
    let shell = id!(ShellId, "shell", key.clone());
    let region = id!(RegionId, "region", key.clone());
    let body_id = id!(BodyId, "body", key.clone());
    let mut shared = Shared::default();
    let mut dropped = 0;
    for (index, face) in body.faces.iter().enumerate() {
        let face_key = key.clone().colon(index as u64);
        if !add_face(ir, key, face_key, &shell, face, &mut shared)? {
            dropped += 1;
        }
    }
    for around in &shared.around {
        let next = around.iter().cycle().skip(1);
        let ring: Vec<_> = around
            .iter()
            .zip(next)
            .filter_map(|(&at, &next)| {
                let next = ir.geometry.coedges.get(next)?.id.clone();
                Some((at, next))
            })
            .collect();
        for (at, next) in ring {
            if let Some(coedge) = ir.geometry.coedges.get_mut(at) {
                coedge.radial_next = next;
            }
        }
    }
    ir.geometry
        .shells
        .push(Shell::new(shell.clone(), region.clone()));
    ir.geometry
        .regions
        .push(Region::new(region, body_id.clone(), vec![shell]));
    ir.geometry.bodies.push(Body {
        id: body_id,
        kind: if body.closed && dropped == 0 {
            BodyKind::Solid
        } else {
            BodyKind::Sheet
        },
        transform: None,
        name: None,
        color: None,
        visible: Some(!body.hidden),
        unstated: None,
    });
    Ok(dropped)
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
    let face_id = id!(FaceId, "face", key.clone());
    let mut loops = Vec::with_capacity(face.holes.len() + 1);
    for (index, points) in std::iter::once(&face.outer).chain(&face.holes).enumerate() {
        let loop_key = key.clone().colon(index as u64);
        if let Some(added) = add_loop(ir, body, loop_key, &face_id, points, shared)? {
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
        sense: Sense::Forward,
        loops: FaceLoops::Classified {
            outer,
            inner: loops.collect(),
        },
        name: None,
        color: face.color.and_then(color),
        tolerance: None,
    });
    Ok(true)
}

fn add_loop(
    ir: &mut CadIr,
    body: &IdentityKey,
    key: IdentityKey,
    face: &FaceId,
    points: &[dutchman_skp::Point],
    shared: &mut Shared,
) -> Result<Option<LoopId>, Error> {
    let mut corners = Vec::with_capacity(points.len());
    for &at in points {
        let corner = (vertex(ir, body, at, shared)?, at);
        if corners.last().map(|last: &(usize, _)| last.0) != Some(corner.0) {
            corners.push(corner);
        }
    }
    while corners.len() > 1 && corners.first().map(|c| c.0) == corners.last().map(|c| c.0) {
        corners.pop();
    }
    if corners.len() < 3 {
        return Ok(None);
    }
    let loop_id = id!(LoopId, "loop", key.clone());
    let mut ring = Vec::with_capacity(corners.len());
    let next = corners.iter().cycle().skip(1);
    for (index, (&start, &end)) in corners.iter().zip(next).enumerate() {
        let edge = edge(ir, body, start, end, shared)?;
        let coedge = id!(CoedgeId, "coedge", key.clone().colon(index as u64));
        if let Some(around) = shared.around.get_mut(edge) {
            around.push(ir.geometry.coedges.len());
        }
        ir.geometry.coedges.push(Coedge {
            id: coedge.clone(),
            owner_loop: loop_id.clone(),
            edge: id!(EdgeId, "edge", body.clone().colon(edge as u64)),
            radial_next: coedge.clone(),
            sense: if start.0 < end.0 {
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
    // Adding zero makes the two zeros one.
    let bits = at.map(|value| (value + 0.0).to_bits());
    let index = *shared.vertices.entry(bits).or_insert(count);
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

/// The edge between two corners, running from the lower-numbered one.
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
    let count = shared.edges.len();
    let index = *shared.edges.entry((from.0, to.0)).or_insert(count);
    if index == count {
        shared.around.push(Vec::new());
        let along = minus(to.1, from.1);
        let length = along.norm();
        let unit = Vector3::new(along.x / length, along.y / length, along.z / length);
        let key = body.clone().colon(index as u64);
        let curve = id!(CurveId, "curve", key.clone());
        let line = LineCurve::try_new(point(from.1), unit).map_err(geometry)?;
        ir.geometry.curves.push(Curve {
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
            parameter_range: None,
            source_object: None,
        });
        let corner = |at: usize| id!(VertexId, "vertex", body.clone().colon(at as u64));
        ir.geometry.edges.push(Edge {
            id: id!(EdgeId, "edge", key),
            carrier: EdgeCarrier::new(Some(curve), Some([0.0, length])).map_err(geometry)?,
            ends: Some(EdgeEnds::new(corner(from.0), corner(to.0))),
            tolerance: None,
        });
    }
    Ok(index)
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
    Error::Decode(format!(
        "a face of this SketchUp file could not be stated: {why}"
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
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

    #[test]
    fn a_damaged_file_says_what_to_do() {
        let mut report = Report::default();
        let error = read(&BOX[..200], &mut report).unwrap_err().to_string();
        assert!(error.contains("save it again"), "{error}");
    }
}
