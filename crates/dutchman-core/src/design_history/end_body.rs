//! An extrusion that ends at a whole surface body.
//!
//! SolidCraft ends an extrusion on one face, not on a body. The end is rebuilt when the stored body
//! is the offset of the faces that one earlier step copies: a flat copy ends at its plane, and any
//! other copy ends at its offset from those faces. An end at a body that no offset made is rebuilt
//! when the profile lies over one flat face of it only. Every other end at a body is refused.
//!
//! The same proof names the offset steps whose surface body the writer can build.

use std::cell::OnceCell;
use std::collections::BTreeMap;

use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::topology::{BodyKind, Face, Sense};
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::json::{kind, payload, text, vector};
use super::parameters::Binder;
use super::sketch::Sketches;
use super::Plan;

mod flat_end;

/// Why an end at a body cannot be rebuilt from an offset step.
const NO_MAKER: &str =
    "it ends at a surface body that no feature before it makes, so the end cannot be rebuilt";

const FIXED_COPY: &str = "the surface body it ends at is a flat offset copy; the extrusion ends at the stored plane of that body and no longer follows the offset";
const FIXED_FACE: &str = "the profile lies over one flat face of the surface body it ends at; the extrusion ends at the stored plane of that face and no longer follows the surface";

/// Distance in millimeters below which two heights are the same.
const SAME: f64 = 1e-6;

/// A point and a unit normal.
#[derive(Debug, Clone, Copy)]
struct Flat {
    origin: [f64; 3],
    normal: [f64; 3],
    x_axis: [f64; 3],
}

/// A surface that stays in its family when it is offset.
#[derive(Debug, Clone, Copy)]
enum Surface {
    Plane(Flat),
    Cylinder {
        origin: [f64; 3],
        axis: [f64; 3],
        radius: f64,
    },
    Sphere {
        center: [f64; 3],
        radius: f64,
    },
    Torus {
        center: [f64; 3],
        axis: [f64; 3],
        major: f64,
        minor: f64,
    },
}

/// One face of a copy or of an end body: its surface, and the surface row it was read from.
#[derive(Debug, Clone)]
struct Carrier {
    surface: Surface,
    row: Value,
}

/// The faces one offset step copies, `None` for one that is not analytic, and how far it moves
/// them.
#[derive(Debug)]
struct OffsetCopy {
    faces: Vec<Option<Carrier>>,
    distance: f64,
}

/// A face of an end body.
#[derive(Debug)]
struct EndFace {
    id: String,
    carrier: Option<Carrier>,
    /// The corners in order, when one loop of straight edges bounds the face.
    corners: Option<Vec<[f64; 3]>>,
}

/// How an extrusion that ends at a surface body is rebuilt.
#[derive(Debug)]
enum End {
    /// At the plane of a flat copy.
    Plane(Flat),
    /// At the plane of the one face of the body that the profile lies over.
    Face(Flat),
    /// At `distance` from the faces the copy was made of. Each entry is a face of the end body and
    /// the surface that it is the offset of.
    Offset {
        faces: Vec<(String, Value)>,
        distance: f64,
    },
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [ax - bx, ay - by, az - bz]
}

fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(v, v).sqrt();
    (length.is_finite() && length > 0.0).then(|| v.map(|v| v / length))
}

fn carrier(row: &Value) -> Option<Carrier> {
    let row = row
        .get("value")
        .filter(|_| kind(row) == Some("solved"))
        .or_else(|| row.pointer("/value/cache"))
        .unwrap_or(row);
    let point = |key: &str| row.get(key).and_then(vector);
    let length = |key: &str| row.get(key).and_then(Value::as_f64);
    let surface = match kind(row)? {
        "plane" => Surface::Plane(Flat {
            origin: point("origin")?,
            normal: unit(point("normal")?)?,
            x_axis: point("u_axis")?,
        }),
        "cylinder" => Surface::Cylinder {
            origin: point("origin")?,
            axis: unit(point("axis")?)?,
            radius: length("radius")?.abs(),
        },
        "sphere" => Surface::Sphere {
            center: point("center")?,
            radius: length("radius")?.abs(),
        },
        "torus" => Surface::Torus {
            center: point("center")?,
            axis: unit(point("axis")?)?,
            major: length("major_radius")?,
            minor: length("minor_radius")?.abs(),
        },
        _ => return None,
    };
    Some(Carrier {
        surface,
        row: row.clone(),
    })
}

/// Whether `copy` lies `distance` to either side of `source`. A stored surface does not say which
/// side the source program counts as positive.
fn offset_of(copy: &Surface, source: &Surface, distance: f64) -> bool {
    let apart = |a: f64, b: f64| ((a - b).abs() - distance.abs()).abs() <= SAME;
    let along = |a: [f64; 3], b: [f64; 3]| dot(a, b).abs() >= 1.0 - 1e-9;
    let together = |a: [f64; 3], b: [f64; 3]| dot(minus(a, b), minus(a, b)).sqrt() <= SAME;
    match (copy, source) {
        (Surface::Plane(copy), Surface::Plane(source)) => {
            along(copy.normal, source.normal)
                && apart(dot(minus(copy.origin, source.origin), source.normal), 0.0)
        }
        (
            Surface::Cylinder {
                origin,
                axis,
                radius,
            },
            Surface::Cylinder {
                origin: from,
                axis: from_axis,
                radius: from_radius,
            },
        ) => {
            let between = minus(*origin, *from);
            let height = dot(between, *from_axis);
            let foot = minus(*from, from_axis.map(|part| -height * part));
            along(*axis, *from_axis) && together(*origin, foot) && apart(*radius, *from_radius)
        }
        (
            Surface::Sphere { center, radius },
            Surface::Sphere {
                center: from,
                radius: from_radius,
            },
        ) => together(*center, *from) && apart(*radius, *from_radius),
        (
            Surface::Torus {
                center,
                axis,
                major,
                minor,
            },
            Surface::Torus {
                center: from,
                axis: from_axis,
                major: from_major,
                minor: from_minor,
            },
        ) => {
            along(*axis, *from_axis)
                && together(*center, *from)
                && (major - from_major).abs() <= SAME
                && apart(*minor, *from_minor)
        }
        _ => false,
    }
}

/// The source row behind each face of the body, when `copy` makes exactly that body.
fn sources(faces: &[(&str, &Carrier)], copy: &OffsetCopy) -> Option<Vec<(String, Value)>> {
    if copy.faces.len() != faces.len() {
        return None;
    }
    let mut left = copy.faces.clone();
    faces
        .iter()
        .map(|(id, face)| {
            let at = left.iter().position(|source| {
                source
                    .as_ref()
                    .is_some_and(|source| offset_of(&face.surface, &source.surface, copy.distance))
            })?;
            let source = left.swap_remove(at)?;
            Some(((*id).to_owned(), source.row))
        })
        .collect()
}

/// How to rebuild the end at a body of `faces`, when one of `copies` makes exactly that body.
fn end_of(faces: &[EndFace], copies: &[OffsetCopy]) -> Result<End, &'static str> {
    let faces: Vec<(&str, &Carrier)> = faces
        .iter()
        .map(|face| Some((face.id.as_str(), face.carrier.as_ref()?)))
        .collect::<Option<_>>()
        .ok_or("it ends at a surface body with free-form or cone faces, which is not supported yet: SolidCraft ends an extrude on one face, and neither the offset that made the body nor the one face the profile meets can be proven")?;
    let (_, first) = faces.first().ok_or("it ends at a body without faces")?;
    let mut fits = copies
        .iter()
        .filter_map(|copy| Some((sources(&faces, copy)?, copy.distance.abs())));
    let (sources, distance) = fits.next().ok_or(NO_MAKER)?;
    if fits.next().is_some() {
        return Err("it ends at a surface body that more than one offset before it could make");
    }
    Ok(match first.surface {
        Surface::Plane(plane)
            if faces
                .iter()
                .all(|(_, face)| offset_of(&face.surface, &first.surface, 0.0)) =>
        {
            End::Plane(plane)
        }
        _ => End::Offset {
            faces: sources,
            distance,
        },
    })
}

/// The body that a limit picks as a whole.
fn picked_body(limit: &Value) -> Option<&str> {
    if kind(limit) != Some("to_geometry") || payload(limit).get("offset").is_some() {
        return None;
    }
    let picks = payload(limit).pointer("/target/picks/value")?.as_array()?;
    let [pick] = picks.as_slice() else {
        return None;
    };
    let [body] = pick.get("resolved")?.as_array()?.as_slice() else {
        return None;
    };
    (kind(body) == Some("body"))
        .then(|| payload(body).as_str())
        .flatten()
}

/// The copies that the offset steps before `position` make.
fn copies(plan: &Plan, position: usize, binder: &Binder<'_>) -> Vec<OffsetCopy> {
    plan.features
        .iter()
        .filter(|(id, _)| plan.positions.get(*id).is_some_and(|at| *at < position))
        .filter_map(|(_, feature)| feature.pointer("/definition/operation"))
        .filter(|operation| {
            kind(operation) == Some("offset")
                && payload(operation).get("result").and_then(kind) == Some("copy")
        })
        .flat_map(|operation| {
            payload(operation)
                .get("sets")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        })
        .filter_map(|set| offset_copy(set, binder))
        .collect()
}

/// The faces and the signed distance of one set of an offset step.
fn offset_copy(set: &Value, binder: &Binder<'_>) -> Option<OffsetCopy> {
    let faces = set
        .pointer("/faces/picks/value")?
        .as_array()?
        .iter()
        .map(|pick| pick.pointer("/witness/surface").and_then(carrier))
        .collect();
    Some(OffsetCopy {
        faces,
        distance: binder.number(set.get("distance")?).ok()?,
    })
}

/// The faces of the sheet body `id`.
fn sheet_faces(ir: &CadIr, id: &str) -> Option<Result<Vec<EndFace>, &'static str>> {
    let body = ir.geometry.bodies.iter().find(|b| b.id.as_str() == id)?;
    if body.kind != BodyKind::Sheet || body.transform.is_some() {
        return Some(Err("it ends at a whole body, which is not supported yet: SolidCraft ends an extrude on one face"));
    }
    let held = super::states::faces(&ir.geometry, id);
    Some(Ok(ir
        .geometry
        .faces
        .iter()
        .filter(|face| held.contains(face.id.as_str()))
        .map(|face| EndFace {
            id: face.id.as_str().to_owned(),
            carrier: ir
                .geometry
                .surfaces
                .iter()
                .find(|surface| surface.id == face.surface)
                .and_then(|surface| serde_json::to_value(&surface.geometry).ok())
                .as_ref()
                .and_then(carrier),
            corners: corners(ir, face),
        })
        .collect()))
}

/// The corners of `face` in loop order, when one loop of straight edges bounds it.
fn corners(ir: &CadIr, face: &Face) -> Option<Vec<[f64; 3]>> {
    let geometry = &ir.geometry;
    let mut loops = face.loops.boundary()?.iter();
    let (Some(only), None) = (loops.next(), loops.next()) else {
        return None;
    };
    let ring = geometry.loops.iter().find(|ring| &ring.id == only)?;
    let edges: Vec<_> = ring
        .coedges()
        .iter()
        .map(|id| {
            let coedge = geometry.coedges.iter().find(|coedge| &coedge.id == id)?;
            let edge = geometry.edges.iter().find(|edge| edge.id == coedge.edge)?;
            let curve = geometry
                .curves
                .iter()
                .find(|curve| Some(&curve.id) == edge.curve())?;
            if !matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
            ) {
                return None;
            }
            Some(match coedge.sense {
                Sense::Forward => (edge.start()?, edge.end()?),
                Sense::Reversed => (edge.end()?, edge.start()?),
            })
        })
        .collect::<Option<_>>()?;
    let closed = edges
        .iter()
        .zip(edges.iter().cycle().skip(1))
        .all(|((_, end), (start, _))| end == start);
    if edges.len() < 3 || !closed {
        return None;
    }
    edges
        .iter()
        .map(|(start, _)| {
            let vertex = geometry.vertices.iter().find(|v| &v.id == *start)?;
            let point = geometry.points.iter().find(|p| p.id == vertex.point)?;
            vector(&serde_json::to_value(point.position()).ok()?)
        })
        .collect()
}

/// The offset steps among the construction steps whose surface body the writer can build, each
/// with that body: its faces, the surface each is the offset of, the signed distance, and whether
/// the source hides it.
///
/// A step is one of them only when the design stores exactly one sheet body that the step makes
/// and no other step claims, and no copied face lies on another sheet body: a copy of a
/// construction surface has no face on the rebuilt part to pick.
pub(super) fn offset_bodies(ir: &CadIr, plan: &Plan<'_>) -> BTreeMap<String, Value> {
    let binder = Binder::new(plan.design);
    let copies: Vec<(&str, OffsetCopy)> = plan
        .constructions
        .iter()
        .filter_map(|id| {
            let operation = plan.features.get(id)?.pointer("/definition/operation")?;
            if kind(operation) != Some("offset") {
                return None;
            }
            let [set] = payload(operation).get("sets")?.as_array()?.as_slice() else {
                return None;
            };
            let copy = offset_copy(set, &binder)?;
            (copy.distance != 0.0 && !copy.faces.is_empty()).then_some((id.as_str(), copy))
        })
        .collect();
    // SolidCraft's Intersect with no named target takes a surface body too, and then fails.
    let intersects = || {
        plan.features
            .values()
            .filter_map(|feature| feature.pointer("/definition/operation"))
            .any(|operation| operation.to_string().contains("\"intersect\""))
    };
    if copies.is_empty() || intersects() {
        return BTreeMap::new();
    }
    let sheets: Vec<(&str, bool, Vec<EndFace>)> = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Sheet)
        .filter_map(|body| {
            let faces = sheet_faces(ir, body.id.as_str())?.ok()?;
            Some((body.id.as_str(), body.visible == Some(false), faces))
        })
        .collect();
    let copies: Vec<(&str, &OffsetCopy)> = copies.iter().map(|(id, copy)| (*id, copy)).collect();
    offset_rows(&copies, &sheets)
}

/// The row of each offset step of `copies` that makes exactly one of `sheets` (body, hidden,
/// faces), for [`offset_bodies`].
fn offset_rows(
    copies: &[(&str, &OffsetCopy)],
    sheets: &[(&str, bool, Vec<EndFace>)],
) -> BTreeMap<String, Value> {
    let mut built: Vec<(&str, &str, Value)> = Vec::new();
    for &(id, copy) in copies {
        let mut matches = sheets.iter().filter_map(|(body, hidden, faces)| {
            let faces: Vec<(&str, &Carrier)> = faces
                .iter()
                .map(|face| Some((face.id.as_str(), face.carrier.as_ref()?)))
                .collect::<Option<_>>()?;
            Some((*body, *hidden, sources(&faces, copy)?))
        });
        let (Some((body, hidden, faces)), None) = (matches.next(), matches.next()) else {
            continue;
        };
        let copies_a_surface =
            sheets
                .iter()
                .filter(|(other, ..)| *other != body)
                .any(|(_, _, others)| {
                    others
                        .iter()
                        .filter_map(|face| face.carrier.as_ref())
                        .any(|other| {
                            copy.faces
                                .iter()
                                .flatten()
                                .any(|source| offset_of(&other.surface, &source.surface, 0.0))
                        })
                });
        if copies_a_surface {
            continue;
        }
        let faces: Vec<Value> = faces
            .into_iter()
            .map(|(face, source)| json!({"face": face, "source": source}))
            .collect();
        built.push((
            id,
            body,
            json!({"body": body, "hidden": hidden, "distance": copy.distance, "faces": faces}),
        ));
    }
    let mut claims: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, body, _) in &built {
        *claims.entry(*body).or_default() += 1;
    }
    built
        .into_iter()
        .filter(|(_, body, _)| claims.get(body) == Some(&1))
        .map(|(id, _, row)| (id.to_owned(), row))
        .collect()
}

/// Whether the faces under the profile can settle an end that the offset steps left as `made`:
/// no step makes the body, or SolidCraft has no one face for an offset of several flat faces.
fn by_profile(faces: &[EndFace], made: &Result<End, &str>) -> bool {
    match made {
        Err(why) => *why == NO_MAKER,
        Ok(End::Offset { .. }) => faces.iter().all(|face| {
            face.carrier
                .as_ref()
                .is_some_and(|carrier| matches!(carrier.surface, Surface::Plane(_)))
        }),
        Ok(_) => false,
    }
}

/// The limit that stands for `end`, with the note that says why when it is a fixed plane. `far` is the choice of place
/// the source states for its end at the body.
fn rebuilt(end: End, far: Option<bool>) -> Result<(Value, Option<&'static str>), &'static str> {
    let fixed = |plane: Flat| {
        let xyz = |v: [f64; 3]| json!({"x": v[0], "y": v[1], "z": v[2]});
        json!({"kind": "to_plane", "value": {"inputs": [], "after": [], "resolved_in": {},
            "resolved": {"origin": xyz(plane.origin), "normal": xyz(plane.normal),
                "x_axis": xyz(plane.x_axis)}}})
    };
    Ok(match end {
        // A plane is met at one place.
        End::Plane(plane) => (fixed(plane), Some(FIXED_COPY)),
        End::Face(plane) => (fixed(plane), Some(FIXED_FACE)),
        End::Offset { faces, distance } => {
            if far == Some(true) {
                return Err("it ends at the farthest place of a surface body that is not flat, which is not supported yet: SolidCraft is not given which place to stop at");
            }
            let faces: Vec<Value> = faces
                .into_iter()
                .map(|(face, source)| json!({"face": face, "source": source}))
                .collect();
            let mut limit = json!({"kind": "to_offset_surface",
                "value": {"faces": faces, "distance": distance}});
            if let (Some(far), Some(fields)) =
                (far, limit.get_mut("value").and_then(Value::as_object_mut))
            {
                fields.insert("far".to_owned(), json!(far));
            }
            (limit, None)
        }
    })
}

/// Replaces each extrusion end at an offset copy by the plane of the copy or by its offset from the
/// copied faces, and each end at another body by the plane of the one face the profile lies over,
/// and refuses the rest. Returns the names of the extrusions that now end at a fixed plane, each
/// with the note that says why.
pub(super) fn resolve<'a>(
    ir: &CadIr,
    plan: &mut Plan<'a>,
    rewritten: &'a OnceCell<BTreeMap<String, Value>>,
) -> Vec<(String, &'static str)> {
    let binder = Binder::new(plan.design);
    let sketches = OnceCell::new();
    let mut changes = Vec::new();
    let mut refusals = Vec::new();
    for (id, feature) in &plan.features {
        let Some(operation) = feature
            .pointer("/definition/operation")
            .filter(|operation| kind(operation) == Some("extrude"))
        else {
            continue;
        };
        let Some(position) = plan.positions.get(id) else {
            continue;
        };
        for side in ["start", "end"] {
            let Some(limit) = payload(operation).pointer(&format!("/span/{side}")) else {
                continue;
            };
            let Some(body) = picked_body(limit) else {
                continue;
            };
            let Some(faces) = sheet_faces(ir, body) else {
                continue;
            };
            let far = match super::extent::far_end(payload(limit)) {
                Ok(far) => far,
                Err(reason) => {
                    refusals.push((id.clone(), reason));
                    continue;
                }
            };
            let end = faces.map_err(str::to_owned).and_then(|faces| {
                let made = end_of(&faces, &copies(plan, *position, &binder));
                if !by_profile(&faces, &made) {
                    return made.map_err(str::to_owned);
                }
                let sketches = sketches.get_or_init(|| {
                    Sketches::with_linked_planes(plan.design, &plan.linked_planes())
                });
                let sweep = flat_end::sweep(operation, side, id, plan, sketches)?;
                flat_end::met(&faces, &sweep).map(End::Face)
            });
            match end.and_then(|end| rebuilt(end, far).map_err(str::to_owned)) {
                Ok(end) => changes.push((id.clone(), side, end)),
                Err(reason) => refusals.push((id.clone(), reason)),
            }
        }
    }
    for (id, reason) in refusals {
        plan.order.refusals.entry(id).or_insert(reason);
    }
    let mut names = Vec::new();
    let mut records = BTreeMap::new();
    for (id, side, (end_limit, note)) in changes {
        let Some(original) = plan.features.get(&id) else {
            continue;
        };
        let feature = records
            .entry(id.clone())
            .or_insert_with(|| Value::clone(original));
        let name = text(feature, "name").unwrap_or(&id).to_owned();
        let pointer = format!("/definition/operation/value/span/{side}");
        let Some(limit) = feature.pointer_mut(&pointer) else {
            continue;
        };
        if let Some(note) = note {
            names.push((name, note));
        }
        *limit = end_limit;
    }
    for (id, record) in rewritten.get_or_init(|| records) {
        plan.features.insert(id.clone(), record);
    }
    names
}

#[cfg(test)]
mod tests;
