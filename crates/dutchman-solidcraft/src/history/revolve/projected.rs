//! A revolve axis stated beside the plane of its profile.
//!
//! Fusion takes an axis that runs parallel to the profile's plane and turns the profile about
//! that axis moved straight onto the plane; the file keeps only the axis as it was picked.
//! SolidCraft needs the line in the plane. The move is not taken on trust: a line of the
//! profile leaves a cylinder or a cone, and an arc a torus, centered on the line it turned
//! about, so the round faces the source stores after the step say which line that was.

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use serde_json::{json, Value};

use super::super::sketch::{cross, dot, number, unit, v3, Mapped, V3};
use super::super::{face_profile, Context};
use super::{selected_curves, IN_PLANE};

/// How far (mm) a profile edge may lie from the round face it swept.
const NEAR: f64 = crate::tolerances::FACE_POSITION_MM;
/// How far from parallel two unit directions may be.
const ANGLE: f64 = crate::tolerances::FACE_DIRECTION;
/// The shortest profile edge (mm) that says anything about the face through it.
const SHORTEST: f64 = 0.01;

const UNPROVEN: &str = "its axis lies outside the plane of its profile, and no round face of the \
                        stored result shows which line it turned about";
const OUTSIDE: &str = "it turns about an axis outside the plane of its profile; SolidCraft turns \
                       a profile only about a line in the profile's plane";

/// A line in model space: a point on it and its unit direction.
#[derive(Clone, Copy, Debug)]
struct Line {
    origin: V3,
    direction: V3,
}

/// An axis parallel to the profile's plane but outside it.
#[derive(Debug)]
pub(super) struct Beside {
    stated: Line,
    /// The stated axis moved straight onto the plane.
    onto: Line,
}

/// The axis as [`Beside`], or `None` when it lies in the plane or is not parallel to it.
pub(super) fn beside(axis: Option<&Value>, normal: V3, plane_origin: V3) -> Option<Beside> {
    let axis = axis?;
    let origin = v3(axis.get("origin"))?;
    let direction = v3(axis.get("direction")).and_then(unit)?;
    let height = dot(sub(origin, plane_origin), normal);
    if dot(direction, normal).abs() > IN_PLANE || height.abs() <= IN_PLANE || !height.is_finite() {
        return None;
    }
    let onto = [0, 1, 2].map(|i| {
        let at = |v: V3| v.get(i).copied().unwrap_or(0.0);
        at(origin) - height * at(normal)
    });
    Some(Beside {
        stated: Line { origin, direction },
        onto: Line {
            origin: onto,
            direction,
        },
    })
}

impl Beside {
    /// The line in the profile's plane the source turned the profile about, once the round
    /// faces that `feature` added show it.
    pub(super) fn prove(
        &self,
        feature: &Value,
        sketch: &Mapped,
        sketch_id: &str,
        profiles: &Value,
        face: bool,
        ctx: &Context,
    ) -> Result<Value, String> {
        let id = feature.get("id").and_then(Value::as_str).ok_or(UNPROVEN)?;
        let runs = if face {
            face_profile::boundary_runs(ctx)
        } else {
            sketch_runs(sketch, sketch_id, profiles, ctx)
        }
        .ok_or(UNPROVEN)?;
        let source = ctx.source.ok_or(UNPROVEN)?;
        let states = ctx.states().ok_or(UNPROVEN)?;
        // Without the shape right before this step, a round face an earlier step made could
        // pass for one of this step's.
        let before = match states.records_before(id) {
            Some(records) => round_faces(&records, None),
            None if !ctx.builds => Vec::new(),
            None => return Err(UNPROVEN.to_owned()),
        };
        // Without the state right after the step, only the final shape is left. A later step
        // could have put a round face on the moved line there, so it counts only when no step
        // that can build comes after this one.
        let after = match states.records_after(id) {
            Some(records) => round_faces(&records, Some(id)),
            None if states.ends_history(id) => round_faces(&source.ir.geometry, Some(id)),
            None => return Err(UNPROVEN.to_owned()),
        };
        self.judge(&runs, &before, &after)
    }

    fn judge(&self, runs: &[[V3; 3]], before: &[Value], after: &[Value]) -> Result<Value, String> {
        let shown = |line: Line| {
            let swept = |faces: &[Value], run: &[V3; 3]| {
                faces
                    .iter()
                    .any(|face| centered(face, line) && run.iter().all(|&at| on(face, at)))
            };
            runs.iter()
                .filter(|[start, mid, _]| length(sub(*mid, *start)) >= SHORTEST / 2.0)
                .any(|run| swept(after, run) && !swept(before, run))
        };
        match (shown(self.onto), shown(self.stated)) {
            (true, false) => Ok(json!({
                "type": "line", "origin": self.onto.origin, "dir": self.onto.direction
            })),
            (false, true) => Err(OUTSIDE.to_owned()),
            _ => Err(UNPROVEN.to_owned()),
        }
    }
}

/// The cylinders, cones, and tori that faces of `records` lie on. With `of`, only those of the
/// file that states that feature: an assembly keeps the shapes of all its parts together, each
/// in its own coordinates.
fn round_faces(records: &Topology, of: Option<&str>) -> Vec<Value> {
    let used: std::collections::BTreeSet<&str> = records
        .faces
        .iter()
        .map(|face| face.surface.as_str())
        .collect();
    records
        .surfaces
        .iter()
        .filter(|surface| used.contains(surface.id.as_str()))
        .filter(|surface| of.is_none_or(|of| member(of) == member(surface.id.as_str())))
        .filter_map(|surface| surface.geometry.solved())
        .filter(|geometry| {
            matches!(
                geometry,
                SolvedSurfaceGeometry::Cylinder(_)
                    | SolvedSurfaceGeometry::Cone(_)
                    | SolvedSurfaceGeometry::Torus(_)
            )
        })
        .filter_map(|geometry| serde_json::to_value(geometry).ok())
        .collect()
}

/// The archive member an id was read from: `f3d:<member>@model:…` or `f3d:<member>@brep:…`.
fn member(id: &str) -> Option<&str> {
    id.split_once("@model:")
        .or_else(|| id.split_once("@brep:"))
        .map(|(member, _)| member)
}

/// The start, middle, and end of each selected line and arc of the profile's sketch. `None`
/// for a trimmed region: which curves bound it is not known here.
fn sketch_runs(
    sketch: &Mapped,
    sketch_id: &str,
    profiles: &Value,
    ctx: &Context,
) -> Option<Vec<[V3; 3]>> {
    let kind = profiles.get("type").and_then(Value::as_str);
    if kind == Some("points") {
        return None;
    }
    let mut selected = std::collections::BTreeSet::new();
    selected_curves(profiles, &mut selected);
    let mut runs = Vec::new();
    for entity in ctx
        .arena("sketch_entities")
        .iter()
        .filter(|entity| entity.get("sketch").and_then(Value::as_str) == Some(sketch_id))
    {
        let taken = if kind == Some("all") {
            entity.get("construction").and_then(Value::as_bool) != Some(true)
        } else {
            entity
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| sketch.curve(id))
                .is_some_and(|curve| selected.contains(curve.id.as_str()))
        };
        if !taken {
            continue;
        }
        let Some(geometry) = entity.get("geometry") else {
            continue;
        };
        let point = |key: &str| super::p2(geometry.get(key));
        let run = match geometry.get("kind").and_then(Value::as_str) {
            Some("line") => point("start").zip(point("end")).map(|(start, end)| {
                let middle = [(start[0] + end[0]) / 2.0, (start[1] + end[1]) / 2.0];
                [start, middle, end]
            }),
            Some(kind @ ("arc" | "circle")) => {
                let angles = if kind == "circle" {
                    Some((0.0, std::f64::consts::PI))
                } else {
                    number(geometry.get("start_angle")).zip(number(geometry.get("end_angle")))
                };
                point("center")
                    .zip(number(geometry.get("radius")))
                    .zip(angles)
                    .map(|((center, radius), (from, to))| {
                        [from, (from + to) / 2.0, to].map(|angle| {
                            [
                                center[0] + radius * angle.cos(),
                                center[1] + radius * angle.sin(),
                            ]
                        })
                    })
            }
            _ => None,
        };
        runs.extend(run.map(|run| run.map(|at| sketch.world(at))));
    }
    Some(runs)
}

/// Whether the round surface `face` is centered on `line`.
fn centered(face: &Value, line: Line) -> bool {
    let Some((center, axis)) = center_line(face) else {
        return false;
    };
    let away = cross(sub(center, line.origin), line.direction);
    length(cross(axis, line.direction)) <= ANGLE && length(away) <= NEAR
}

/// A point on the center line of a cylinder, cone, or torus, and that line's unit direction.
fn center_line(face: &Value) -> Option<(V3, V3)> {
    let center = v3(face.get("origin").or_else(|| face.get("center")))?;
    Some((center, v3(face.get("axis")).and_then(unit)?))
}

/// Whether the point `at` lies on the round surface `face`.
fn on(face: &Value, at: V3) -> bool {
    let distance = || {
        let (center, axis) = center_line(face)?;
        let from = sub(at, center);
        let height = dot(from, axis);
        let radial = length(cross(from, axis));
        let value = |key: &str| number(face.get(key));
        match face.get("kind").and_then(Value::as_str)? {
            "cylinder" => Some(radial - value("radius")?),
            "cone" if (value("ratio")? - 1.0).abs() <= ANGLE => {
                let half = value("half_angle")?;
                // Measured square to the cone, not across it.
                Some((radial - (value("radius")? + height * half.tan()).abs()) * half.cos())
            }
            "torus" => {
                let tube = (radial - value("major_radius")?).hypot(height);
                Some(tube - value("minor_radius")?.abs())
            }
            _ => None,
        }
    };
    distance().is_some_and(|distance| distance.abs() <= NEAR)
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn length(v: V3) -> f64 {
    dot(v, v).sqrt()
}

#[cfg(test)]
mod tests;
