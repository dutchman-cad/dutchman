//! Feature-local evidence for unresolved profile selections. Never borrow final faces
//! for an intermediate feature, or use total result volume as a boolean delta.
use super::{
    cap, profile,
    sketch::{cross, dot, number, unit, v3, P2, V3},
    Context,
};
use serde::Serialize;
use serde_json::Value;

const MM: f64 = crate::tolerances::CAP_PLANE_MM;
const REL_VOLUME: f64 = 0.001;

#[derive(Default, Serialize)]
pub(crate) struct Evidence {
    pub(crate) confirmed: bool,
    pub(crate) stored_result: bool,
    pub(crate) result_basis: Option<&'static str>,
    pub(crate) own_evaluation_result: bool,
    pub(crate) stored_result_bodies: usize,
    pub(crate) step: &'static str,
    pub(crate) boundary_fraction: Option<f64>,
    pub(crate) area_ratio: Option<f64>,
    pub(crate) volume_ratio: Option<f64>,
    pub(crate) axis_in_profile_plane: Option<bool>,
    pub(crate) planar_end_faces: Option<usize>,
}

pub(super) fn states(
    feature: &Value,
    ctx: &Context,
) -> dutchman_core::evaluation_states::ProfileStates {
    dutchman_core::evaluation_states::resolve_in(ctx.design, ctx.model, feature).unwrap_or_default()
}

pub(super) fn result(feature: &Value, ctx: &Context) -> Option<Value> {
    if let Some(result) = states(feature, ctx).result {
        return Some(result);
    }
    let id = feature.get("id")?;
    let mut results = ctx
        .arena("history_bodies")
        .iter()
        .filter(|nest| nest.get("produced_by") == Some(id));
    if let Some(result) = results.next() {
        if results.next().is_some() {
            return None;
        }
        return result.get("topology").cloned();
    }
    if let Some(source) = ctx.source {
        let part = super::base::final_profile_model(source, feature)?;
        return dutchman_core::ir_wire::to_value(&part.ir)
            .ok()?
            .get("geometry")
            .cloned();
    }
    // Test/planning contexts can use the arena directly only when it contains
    // exactly the unchanged result bodies; otherwise use the typed body slicer.
    let ids = dutchman_core::evaluation_states::unchanged_result_bodies(
        ctx.model,
        ctx.design,
        feature,
        ctx.geometry,
    )?;
    (ctx.arena("bodies").len() == ids.len()).then(|| ctx.geometry.clone())
}

pub(super) fn result_basis(feature: &Value, ctx: &Context) -> Option<&'static str> {
    let states = states(feature, ctx);
    if states.result.is_some() {
        return states.result_kind;
    }
    if ctx
        .arena("history_bodies")
        .iter()
        .any(|row| row.get("produced_by") == feature.get("id"))
    {
        return Some("legacy captured result");
    }
    dutchman_core::evaluation_states::unchanged_result_bodies(
        ctx.model,
        ctx.design,
        feature,
        ctx.geometry,
    )
    .map(|_| "unchanged final bodies")
}

pub(super) const NO_INTERMEDIATE_SHAPES: &str =
    "this design stores no intermediate shapes to confirm the inferred profile";

pub(super) fn no_intermediate_shapes(feature: &Value, ctx: &Context) -> bool {
    let usable = |topology: &Value| {
        ["faces", "edges"].into_iter().any(|arena| {
            topology
                .get(arena)
                .and_then(Value::as_array)
                .is_some_and(|rows| !rows.is_empty())
        })
    };
    let result = result(feature, ctx);
    if result.as_ref().is_some_and(usable) {
        return false;
    }
    let states = states(feature, ctx);
    if states.input.as_ref().is_some_and(usable) {
        return false;
    }
    // A composed state holding only body identities does not store their shape.
    if result.is_some() || states.input.is_some() {
        return true;
    }
    let evaluations = ctx.design.get("evaluations").and_then(Value::as_array);
    if evaluations.is_none_or(Vec::is_empty) {
        // A missing view is not evidence that the decoded source lacks caches.
        return ctx.source.is_none_or(|source| source.ir.design.evaluations.is_empty());
    }
    dutchman_core::evaluation_states::around_in(ctx.design, ctx.model, feature)
        .ok()
        .is_some_and(|rows| {
            !rows.is_empty() && rows.iter().all(|row| row.has_bodies == Some(false))
        })
}

/// Read a stated input selection for this same feature. A sketch's list of regions
/// alone is not a selection. Native strings, indices guessed from IDs and rules stay opaque.
pub(super) fn declared(feature: &Value, ctx: &Context) -> Option<Value> {
    let op_kind = super::operation_kind(feature)?;
    if !matches!(op_kind, "extrude" | "revolve") {
        return None;
    }
    let operation = super::operation(feature);
    let original = if op_kind == "revolve" {
        operation.pointer("/construction/value/profile")?
    } else {
        operation.get("profile")?
    };
    let original = profile::planar(original);
    if original.get("kind")?.as_str()? != "sketch_selection" {
        return None;
    }
    let sketch = original.pointer("/value/sketch")?.as_str()?;
    let mapped = ctx.sketches.get(sketch)?;
    let rows = ctx.design.get("features")?.as_array()?;
    if rows.len() > 10_000 {
        return None;
    }
    let mut selected = rows.iter().filter(|row| row.get("id") == feature.get("id"));
    let row = selected.next()?;
    if row.get("suppressed").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    if selected.any(|other| other.get("definition") != row.get("definition")) {
        return None;
    }
    let operation = row.pointer("/definition/operation")?;
    if operation.get("kind")?.as_str()? != op_kind {
        return None;
    }
    let stated = operation.pointer("/value/profile")?;
    if stated.pointer("/at/kind")?.as_str()? != "input"
        || stated.get("at")?.as_object()?.len() != 1
        || stated.get("native").is_some()
        || stated
            .as_object()?
            .keys()
            .any(|key| !matches!(key.as_str(), "at" | "picks"))
        || stated.pointer("/picks/kind")?.as_str()? != "named"
    {
        return None;
    }
    if stated
        .get("picks")?
        .as_object()?
        .keys()
        .any(|key| !matches!(key.as_str(), "kind" | "value"))
    {
        return None;
    }
    let picks = stated.pointer("/picks/value")?.as_array()?;
    if picks.is_empty() || picks.len() > 4096 {
        return None;
    }
    let selection = if let [pick] = picks.as_slice() {
        if pick.as_object()?.len() != 1 {
            return None;
        }
        let target = pick.get("target")?;
        if target.as_object()?.len() != 2 {
            return None;
        }
        if target.get("kind")?.as_str()? == "sketch" {
            if target.get("value")?.as_str()? != sketch {
                return None;
            }
            Some(serde_json::json!({"kind":"sketch","value":sketch}))
        } else {
            None
        }
    } else {
        None
    };
    let selection = if let Some(selection) = selection {
        selection
    } else {
        let mut ids = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for pick in picks {
            if pick.as_object()?.len() != 1
                || pick.get("target")?.as_object()?.len() != 2
                || pick.pointer("/target/kind")?.as_str()? != "sketch_entity"
            {
                return None;
            }
            let id = pick.pointer("/target/value")?.as_str()?;
            if !seen.insert(id)
                || mapped.curve(id).is_none()
                || ctx.row("sketch_entities", id)?.get("sketch")?.as_str()? != sketch
            {
                return None;
            }
            ids.push(id);
        }
        serde_json::json!({"kind":"sketch_entities","value":{"sketch":sketch,"entities":ids}})
    };
    let mut candidate = feature.clone();
    let path = if op_kind == "revolve" {
        "/definition/value/value/construction/value/profile"
    } else {
        "/definition/value/value/profile"
    };
    let slot = candidate.pointer_mut(path)?;
    if slot.get("kind").and_then(Value::as_str) == Some("planar") {
        *slot.get_mut("value")? = selection;
    } else {
        *slot = selection;
    }
    Some(candidate)
}

pub(super) fn missing_states(feature: &Value, ctx: &Context) -> &'static str {
    let states = states(feature, ctx);
    if states.input.is_none() {
        "its inferred profile could not be confirmed: the input evaluation and own or attributable result evaluation are missing"
    } else if states.final_unchanged {
        "its inferred profile could not be confirmed: own and attributable result evaluations are missing; replay from the input against the final body is unavailable or differs"
    } else {
        "its inferred profile could not be confirmed: own and attributable result evaluations are missing; later geometry changes prevent using the final body"
    }
}

/// A single simple straight boundary. Curved or compound profiles remain replay candidates.
fn region(reference: &Value, ctx: &Context) -> Option<(String, Vec<P2>)> {
    let reference = profile::planar(reference);
    let value = reference.get("value")?;
    let (sketch, members) = match reference.get("kind")?.as_str()? {
        "sketch_profiles" => {
            let [index] = value.get("profiles")?.as_array()?.as_slice() else {
                return None;
            };
            let sketch = value.get("sketch")?.as_str()?;
            (
                sketch,
                profile::source_members(ctx, sketch, index).ok()?.to_vec(),
            )
        }
        "sketch" => {
            let sketch = value.as_str()?;
            let entities = profile::sketch_entities(ctx, sketch);
            let members = entities
                .iter()
                .filter(|e| e.get("construction").and_then(Value::as_bool) != Some(true))
                .map(|e| {
                    Some(serde_json::json!({"entity":e.get("id")?.as_str()?,"reversed":false}))
                })
                .collect::<Option<Vec<_>>>()?;
            (sketch, members)
        }
        "sketch_entities" => {
            let sketch = value.get("sketch")?.as_str()?;
            let members = value
                .get("entities")?
                .as_array()?
                .iter()
                .map(|id| serde_json::json!({"entity":id,"reversed":false}))
                .collect();
            (sketch, members)
        }
        _ => return None,
    };
    if members.len() > 4096 {
        return None;
    }
    let entities = profile::sketch_entities(ctx, sketch);
    let mut lines = Vec::new();
    for member in &members {
        let id = member.get("entity")?;
        let entity = entities.iter().find(|e| e.get("id") == Some(id))?;
        if entity.pointer("/geometry/kind")?.as_str()? != "line" {
            return None;
        }
        let start = super::sketch::p2(entity.pointer("/geometry/start"))?;
        let end = super::sketch::p2(entity.pointer("/geometry/end"))?;
        lines.push((start, end));
    }
    let ring = super::crossing::line_ring(&lines)?;
    if ring.iter().flatten().any(|v| !v.is_finite()) {
        return None;
    }
    Some((sketch.to_owned(), ring))
}

pub(super) fn inspect(feature: &Value, ctx: &Context, volume: Option<f64>) -> Evidence {
    let count = ctx
        .arena("history_bodies")
        .iter()
        .filter(|nest| nest.get("produced_by") == feature.get("id"))
        .count();
    let resolved = states(feature, ctx);
    let mut evidence = Evidence {
        step: if count > 1 {
            "several stored result bodies or states"
        } else {
            "input evaluation and own or attributable result evaluation are missing"
        },
        stored_result: count > 0,
        result_basis: result_basis(feature, ctx),
        stored_result_bodies: count,
        own_evaluation_result: resolved.own_exists
            || ctx
                .arena("feature_result_topologies")
                .iter()
                .any(|result| result.get("output_of") == feature.get("id")),
        ..Evidence::default()
    };
    let Some(topology) = result(feature, ctx) else {
        if no_intermediate_shapes(feature, ctx) {
            evidence.step = NO_INTERMEDIATE_SHAPES;
        } else if resolved.own_exists {
            evidence.step = "own evaluation has no usable result bodies";
        } else if resolved.input.is_some() {
            evidence.step =
                "own and attributable result evaluations are missing; input state is available";
        } else {
            evidence.step =
                "input evaluation and own or attributable result evaluation are missing";
        }
        return evidence;
    };
    evidence.stored_result = true;
    evidence.stored_result_bodies = topology
        .get("bodies")
        .and_then(Value::as_array)
        .map_or(1, Vec::len);
    let transformed = topology
        .get("bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .chain(topology.get("body"))
        .any(|body| body.get("transform").is_some_and(|v| !v.is_null()));
    if transformed {
        evidence.step =
            "transformed stored bodies require replay; direct cap proof is not supported yet";
        return evidence;
    }
    // A history topology stores one body rather than a bodies arena. The boundary
    // reader needs only its face/loop/edge/carrier arenas.
    let local = Context::new(ctx.model).with_geometry(&topology);
    let op = super::operation(feature);
    let revolve = super::operation_kind(feature) == Some("revolve");
    let definition = if revolve {
        op.pointer("/construction/value")
    } else {
        Some(op)
    };
    let Some(definition) = definition else {
        evidence.step = "unresolved construction";
        return evidence;
    };
    let Some(reference) = definition.get("profile") else {
        evidence.step = "no profile";
        return evidence;
    };
    let Some((sketch_id, ring)) = region(reference, ctx) else {
        evidence.step = "curved or compound boundary not supported yet";
        return evidence;
    };
    let Some(sketch) = ctx.sketches.get(&sketch_id) else {
        evidence.step = "no mapped profile plane";
        return evidence;
    };
    let (area, center) = moments(&ring);
    if !area.is_finite() || area <= 0.0 {
        evidence.step = "profile area unavailable";
        return evidence;
    }
    let mut frame = cap::End {
        origin: sketch.origin,
        normal: sketch.normal,
        x: sketch.x_dir,
        y: sketch.y_dir,
        height: 0.0,
        travel: 1.0,
    };
    if revolve {
        if definition.get("solid").and_then(Value::as_bool) == Some(false) {
            evidence.step = "surface revolve not supported yet";
            return evidence;
        }
        evidence.axis_in_profile_plane = Some(
            super::revolve::axis(definition.get("axis"), sketch.normal, sketch.origin).is_ok(),
        );
        if evidence.axis_in_profile_plane != Some(true) {
            evidence.step = "axis outside profile plane";
            return evidence;
        }
        let Some(origin) = v3(definition.pointer("/axis/origin")) else {
            return evidence;
        };
        let Some(axis) = v3(definition.pointer("/axis/direction")).and_then(unit) else {
            return evidence;
        };
        let Ok((angle, symmetric)) = super::revolve::sweep(definition.get("extent")) else {
            evidence.step = "unresolved sweep angle";
            return evidence;
        };
        if (angle - std::f64::consts::TAU).abs() <= 1e-9 {
            evidence.planar_end_faces = Some(planar_count(&local, &frame));
            if op.get("op").and_then(Value::as_str) != Some("new_body") {
                evidence.step = "body delta unavailable for boolean revolve";
                return evidence;
            }
            let radial = cross(sketch.normal, axis);
            let radial_distance = |point: P2| dot(radial, sub(model_point(point, &frame), origin));
            let distances: Vec<_> = ring.iter().map(|&p| radial_distance(p)).collect();
            if distances.iter().any(|d| !d.is_finite())
                || !(distances.iter().all(|d| *d >= -MM) || distances.iter().all(|d| *d <= MM))
            {
                evidence.step = "profile crosses revolve axis";
                return evidence;
            }
            let swept = area * radial_distance(center).abs() * angle;
            evidence.volume_ratio = ratio(swept, volume);
            evidence.confirmed = evidence
                .volume_ratio
                .is_some_and(|r| (r - 1.0).abs() <= REL_VOLUME);
            evidence.step = if evidence.confirmed {
                "Pappus volume matches stored new body"
            } else if volume.is_none() {
                "stored volume unavailable"
            } else {
                "volume mismatch"
            };
            return evidence;
        }
        if symmetric {
            evidence.step = "symmetric partial revolve not supported yet";
            return evidence;
        }
        // CADIR angles rotate about the oriented source axis. The two cap planes
        // must both match; one matching face is not enough to establish a sweep.
        let mut end = cap::End {
            origin,
            normal: rotate(sketch.normal, axis, angle),
            x: rotate(sketch.x_dir, axis, angle),
            y: rotate(sketch.y_dir, axis, angle),
            height: 0.0,
            travel: 1.0,
        };
        end.origin = add(origin, rotate(sub(sketch.origin, origin), axis, angle));
        let first = boundary_fit(&local, &frame, &ring);
        let last = boundary_fit(&local, &end, &ring);
        evidence.planar_end_faces = Some(first.3 + last.3);
        evidence.boundary_fraction = first.0.zip(last.0).map(|(a, b)| a.max(b));
        evidence.area_ratio = last.1.or(first.1);
        evidence.confirmed = first.2 && last.2;
    } else {
        if definition.get("solid").and_then(Value::as_bool) == Some(false)
            || definition.get("thin").is_some_and(|v| !v.is_null())
        {
            evidence.step = "thin or surface sweep not supported yet";
            return evidence;
        }
        if !matches!(
            definition.pointer("/start/kind").and_then(Value::as_str),
            None | Some("profile_plane")
        ) {
            evidence.step = "offset or object start not supported yet";
            return evidence;
        }
        if definition.pointer("/extent/kind").and_then(Value::as_str) != Some("one_sided")
            || definition
                .pointer("/extent/side/termination/kind")
                .and_then(Value::as_str)
                != Some("blind")
            || number(definition.pointer("/extent/side/draft")).is_some_and(|v| v != 0.0)
        {
            evidence.step = "non-blind or drafted sweep not supported yet";
            return evidence;
        }
        let Some(length) =
            number(definition.pointer("/extent/side/termination/length")).filter(|v| *v > 0.0)
        else {
            return evidence;
        };
        let travel = match definition
            .pointer("/direction/kind")
            .and_then(Value::as_str)
        {
            None | Some("profile_normal") => 1.0,
            Some("reversed_profile_normal") => -1.0,
            _ => {
                evidence.step = "explicit sweep direction not supported yet";
                return evidence;
            }
        };
        frame.height = length * travel;
        let fit = boundary_fit(&local, &frame, &ring);
        evidence.boundary_fraction = fit.0;
        evidence.area_ratio = fit.1;
        evidence.volume_ratio = ratio(area * length, volume);
        evidence.planar_end_faces = Some(fit.3);
        evidence.confirmed = fit.2;
    }
    evidence.step = if evidence.confirmed {
        "stored cap boundary matches"
    } else if evidence.planar_end_faces == Some(0) {
        "cap/end face not found"
    } else {
        "boundary mismatch or unsupported cap boundary"
    };
    evidence
}

fn ratio(want: f64, got: Option<f64>) -> Option<f64> {
    got.filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| want / v)
        .filter(|v| v.is_finite())
}

fn planar_count(ctx: &Context, frame: &cap::End) -> usize {
    ctx.arena("faces")
        .iter()
        .filter(|face| on_plane(ctx, face, frame).is_some())
        .count()
}

fn on_plane(ctx: &Context, face: &Value, frame: &cap::End) -> Option<()> {
    let surface = ctx.row("surfaces", face.get("surface")?.as_str()?)?;
    let g = surface.pointer("/geometry/value")?;
    if g.get("kind")?.as_str()? != "plane" {
        return None;
    }
    let normal = v3(g.get("normal")).and_then(unit)?;
    let origin = v3(g.get("origin"))?;
    (dot(normal, frame.normal).abs() >= 1.0 - 1e-6
        && (dot(sub(origin, frame.origin), frame.normal) - frame.height).abs() <= MM)
        .then_some(())
}

fn face_ring(ctx: &Context, face: &Value, frame: &cap::End) -> Option<Vec<P2>> {
    on_plane(ctx, face, frame)?;
    let loops = cap::face_loops(face);
    let [id] = loops.as_slice() else { return None };
    let lp = ctx.row("loops", id)?;
    for id in lp
        .pointer("/boundary/coedges")?
        .as_array()?
        .iter()
        .take(4097)
    {
        let coedge = ctx.row("coedges", id.as_str()?)?;
        let edge = ctx.row("edges", coedge.get("edge")?.as_str()?)?;
        let curve = ctx.row("curves", edge.pointer("/carrier/curve")?.as_str()?)?;
        if curve.pointer("/geometry/value/kind")?.as_str()? != "line" {
            return None;
        }
    }
    if lp.pointer("/boundary/coedges")?.as_array()?.len() > 4096 {
        return None;
    }
    cap::loop_ring(ctx, lp, frame)
}

fn boundary_fit(
    ctx: &Context,
    frame: &cap::End,
    ring: &[P2],
) -> (Option<f64>, Option<f64>, bool, usize) {
    let faces: Vec<_> = ctx
        .arena("faces")
        .iter()
        .filter(|face| on_plane(ctx, face, frame).is_some())
        .collect();
    let [face] = faces.as_slice() else {
        return (None, None, false, faces.len());
    };
    let Some(cap) = face_ring(ctx, face, frame) else {
        return (None, None, false, 1);
    };
    let size = ring
        .iter()
        .flat_map(|a| ring.iter().map(move |b| super::sketch::distance(*a, *b)))
        .fold(0.0_f64, f64::max);
    let distance = boundary_distance(ring, &cap);
    (
        Some(distance / size.max(MM)),
        ratio(moments(ring).0, Some(moments(&cap).0)),
        distance.is_finite() && boundary_equal(ring, &cap),
        1,
    )
}

/// Every source segment must be covered by collinear target intervals in both
/// directions. Testing vertices alone would accept different connectivity.
fn boundary_equal(a: &[P2], b: &[P2]) -> bool {
    if a.len() < 3
        || b.len() < 3
        || a.len() > 4096
        || b.len() > 4096
        || a.iter().chain(b).flatten().any(|v| !v.is_finite())
    {
        return false;
    }
    let covered = |a: &[P2], b: &[P2]| {
        a.iter()
            .zip(a.iter().cycle().skip(1))
            .take(a.len())
            .all(|(x, y)| {
                let d = [y[0] - x[0], y[1] - x[1]];
                let length = d[0].hypot(d[1]);
                if length <= MM {
                    return false;
                }
                let mut intervals = Vec::new();
                for (p, q) in b.iter().zip(b.iter().cycle().skip(1)).take(b.len()) {
                    let projection =
                        |v: &P2| ((v[0] - x[0]) * d[0] + (v[1] - x[1]) * d[1]) / length;
                    let height =
                        |v: &P2| ((v[0] - x[0]) * d[1] - (v[1] - x[1]) * d[0]).abs() / length;
                    if height(p) <= MM && height(q) <= MM {
                        let start = projection(p).min(projection(q)).max(0.0);
                        let end = projection(p).max(projection(q)).min(length);
                        if end >= start {
                            intervals.push((start, end));
                        }
                    }
                }
                intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut through = 0.0_f64;
                for (start, end) in intervals {
                    if start > through + MM {
                        return false;
                    }
                    through = through.max(end);
                }
                through >= length - MM
            })
    };
    covered(a, b) && covered(b, a)
}

/// Bidirectional segment distance accepts split collinear edges and reversed loops.
fn boundary_distance(a: &[P2], b: &[P2]) -> f64 {
    let directed = |a: &[P2], b: &[P2]| {
        a.iter()
            .map(|p| {
                b.iter()
                    .zip(b.iter().cycle().skip(1))
                    .take(b.len())
                    .map(|(x, y)| {
                        let dx = y[0] - x[0];
                        let dy = y[1] - x[1];
                        let length = dx * dx + dy * dy;
                        let t = if length > 0.0 {
                            (((p[0] - x[0]) * dx + (p[1] - x[1]) * dy) / length).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        super::sketch::distance(*p, [x[0] + t * dx, x[1] + t * dy])
                    })
                    .fold(f64::INFINITY, f64::min)
            })
            .fold(0.0_f64, f64::max)
    };
    directed(a, b).max(directed(b, a))
}

fn moments(ring: &[P2]) -> (f64, P2) {
    let (mut area, mut x, mut y) = (0.0, 0.0, 0.0);
    for (a, b) in ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .take(ring.len())
    {
        let c = a[0] * b[1] - b[0] * a[1];
        area += c;
        x += (a[0] + b[0]) * c;
        y += (a[1] + b[1]) * c;
    }
    ((area / 2.0).abs(), [x / (3.0 * area), y / (3.0 * area)])
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn model_point(p: P2, f: &cap::End) -> V3 {
    add(f.origin, add(f.x.map(|v| v * p[0]), f.y.map(|v| v * p[1])))
}
fn rotate(p: V3, axis: V3, angle: f64) -> V3 {
    let c = angle.cos();
    let s = angle.sin();
    let k = dot(p, axis) * (1.0 - c);
    let v = cross(axis, p);
    [
        p[0] * c + v[0] * s + axis[0] * k,
        p[1] * c + v[1] * s + axis[1] * k,
        p[2] * c + v[2] * s + axis[2] * k,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn xyz(p: V3) -> Value {
        json!({"x":p[0],"y":p[1],"z":p[2]})
    }

    fn fixture(angle: f64, caps: bool) -> (Value, Value) {
        let ring = [[2.0, 0.0], [4.0, 0.0], [4.0, 3.0], [2.0, 3.0]];
        let entities: Vec<_> = ring.iter().zip(ring.iter().cycle().skip(1)).take(4).enumerate()
            .map(|(i,(a,b))| json!({"id":format!("e{i}"),"sketch":"s","construction":false,
                "geometry":{"kind":"line","start":{"u":a[0],"v":a[1]},"end":{"u":b[0],"v":b[1]}},"endpoint_refs":[]})).collect();
        let members: Vec<_> = (0..4)
            .map(|i| json!({"entity":format!("e{i}"),"reversed":false}))
            .collect();
        let mut topology = json!({"faces":[],"surfaces":[],"loops":[],"coedges":[],"edges":[],"vertices":[],"curves":[],"points":[]});
        if caps {
            for (index, theta) in [0.0, angle].into_iter().enumerate() {
                let normal = rotate([0.0, 0.0, 1.0], [0.0, 1.0, 0.0], theta);
                topology["surfaces"].as_array_mut().unwrap().push(json!({"id":format!("surface{index}"),"geometry":{"value":{"kind":"plane","normal":xyz(normal),"origin":xyz([0.0;3])}}}));
                topology["faces"].as_array_mut().unwrap().push(json!({"id":format!("face{index}"),"surface":format!("surface{index}"),"loops":{"outer":format!("loop{index}")}}));
                let uses: Vec<_> = (0..4)
                    .map(|i| json!(format!("coedge{index}-{i}")))
                    .collect();
                topology["loops"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"id":format!("loop{index}"),"boundary":{"coedges":uses}}));
                for (i, (a, b)) in ring
                    .iter()
                    .zip(ring.iter().cycle().skip(1))
                    .take(4)
                    .enumerate()
                {
                    let edge = format!("edge{index}-{i}");
                    let curve = format!("curve{index}-{i}");
                    let start = format!("v{index}-{i}-start");
                    let end = format!("v{index}-{i}-end");
                    topology["coedges"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"id":format!("coedge{index}-{i}"),"edge":edge}));
                    topology["edges"].as_array_mut().unwrap().push(json!({"id":edge,"ends":{"start":start,"end":end},"carrier":{"curve":curve}}));
                    topology["curves"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"id":curve,"geometry":{"value":{"kind":"line"}}}));
                    for (vertex, p) in [(start, a), (end, b)] {
                        topology["vertices"]
                            .as_array_mut()
                            .unwrap()
                            .push(json!({"id":vertex,"point":vertex}));
                        topology["points"].as_array_mut().unwrap().push(json!({"id":vertex,"position":xyz(rotate([p[0],p[1],0.0],[0.0,1.0,0.0],theta))}));
                    }
                }
            }
        }
        let wire = json!({"features":[],"sketches":[{"id":"s","placement":{"kind":"resolved","frame":{"origin":xyz([0.0;3]),"normal":xyz([0.0,0.0,1.0]),"u_axis":xyz([1.0,0.0,0.0])}},"profiles":[members]}],"sketch_entities":entities,
            "history_bodies":[{"produced_by":"f","topology":topology}]});
        let feature = json!({"id":"f","definition":{"kind":"operation","value":{"kind":"revolve","value":{"op":"new_body","construction":{"kind":"resolved","value":{"solid":true,
            "profile":{"kind":"sketch_profiles","value":{"sketch":"s","profiles":[0]}},
            "axis":{"origin":xyz([0.0;3]),"direction":xyz([0.0,1.0,0.0])},
            "extent":{"kind":"one_sided","termination":{"kind":"angle","angle":angle}}}}}}}});
        (wire, feature)
    }

    fn evidence(wire: &Value, feature: &Value, volume: Option<f64>) -> Evidence {
        let mut ctx = Context::testing(wire);
        ctx.design = wire.get("design").unwrap_or(&Value::Null);
        super::super::sketch::map(
            &json!({"id":"sketch-feature","name":"Sketch"}),
            &json!({"sketch":{"kind":"planar","sketch":"s"}}),
            &mut ctx,
            &mut dutchman_core::Report::default(),
        )
        .unwrap();
        inspect(feature, &ctx, volume)
    }

    #[test]
    fn explicitly_named_bounding_curves_confirm_an_opaque_profile_without_shapes() {
        let (mut wire, mut feature) = fixture(std::f64::consts::FRAC_PI_2, false);
        feature["ordinal"] = serde_json::json!(1);
        feature["definition"]["value"]["value"]["construction"]["value"]["profile"] = serde_json::json!({
            "kind":"sketch_selection","value":{"sketch":"s","selections":["synthetic:opaque"]}});
        wire["history_bodies"] = serde_json::json!([]);
        wire["sketches"][0]["profiles"] = serde_json::json!([]);
        let sketch = serde_json::json!({"id":"sketch-feature","ordinal":0,"name":"Sketch","suppressed":false,
            "definition":{"kind":"operation","value":{"kind":"sketch","value":{"sketch":{"kind":"planar","sketch":"s"}}}}});
        wire["features"] = serde_json::json!([sketch, feature]);
        let picks: Vec<_> = (0..4)
            .map(|i| serde_json::json!({"target":{"kind":"sketch_entity","value":format!("e{i}")}}))
            .collect();
        wire["design"] = serde_json::json!({"features":[{"id":"f","definition":{"operation":{"kind":"revolve","value":{
            "profile":{"at":{"kind":"input"},"picks":{"kind":"named","value":picks}}
        }}}}],"evaluations":[]});
        let mut ctx = Context::testing(&wire);
        ctx.design = &wire["design"];
        let mut report = dutchman_core::Report::default();
        let mut history = super::super::History::default();
        let mapped =
            super::super::map_feature(&sketch, &mut ctx, &mut report, &mut history.features)
                .unwrap();
        if let super::super::Mapped::Feature(mapped) = mapped {
            history.features.push(mapped);
        }
        let explicit = declared(&feature, &ctx).unwrap();
        assert_eq!(
            explicit
                .pointer("/definition/value/value/construction/value/profile/kind")
                .unwrap(),
            "sketch_entities"
        );
        let mapped = super::super::infer::map(
            &feature,
            &mut ctx,
            &mut report,
            &mut history,
            &[],
            false,
            &mut super::super::infer::Unmeasured,
        );
        assert!(
            matches!(mapped, Some(Ok(super::super::Mapped::Feature(_)))),
            "{report:?}"
        );
        assert!(ctx.inferred.is_none());
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("history/profile-selection-confirmed")));
        drop(ctx);
        wire["design"]["features"][0]["definition"]["operation"]["value"]["profile"]["picks"]
            ["value"][0]["instance"] = serde_json::json!(["instance"]);
        let mut ctx = Context::testing(&wire);
        ctx.design = &wire["design"];
        super::super::sketch::map(
            &sketch,
            &serde_json::json!({"sketch":{"kind":"planar","sketch":"s"}}),
            &mut ctx,
            &mut report,
        )
        .unwrap();
        assert!(declared(&feature, &ctx).is_none());
    }

    #[test]
    fn an_unscoped_feature_in_a_single_part_timeline_confirms_its_inferred_profile() {
        let (mut wire, mut feature) = fixture(std::f64::consts::FRAC_PI_2, true);
        feature["ordinal"] = json!(1);
        feature["definition"]["value"]["value"]["construction"]["value"]["profile"] = json!({
            "kind":"sketch_selection","value":{"sketch":"s","selections":["synthetic:opaque"]}
        });
        let mut result = wire["history_bodies"][0]["topology"].clone();
        result["bodies"] = json!([{"id":"result-body"}]);
        wire["history_bodies"] = json!([]);
        let points = [[8.0, 0.0], [10.0, 0.0], [10.0, 3.0], [8.0, 3.0]];
        let mut members = Vec::new();
        for (i, (a, b)) in points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .take(4)
            .enumerate()
        {
            let id = format!("other-{i}");
            wire["sketch_entities"].as_array_mut().unwrap().push(json!({"id":id,"sketch":"s","construction":false,
                "geometry":{"kind":"line","start":{"u":a[0],"v":a[1]},"end":{"u":b[0],"v":b[1]}},"endpoint_refs":[]}));
            members.push(json!({"entity":id,"reversed":false}));
        }
        wire["sketches"][0]["profiles"]
            .as_array_mut()
            .unwrap()
            .push(json!(members));
        let sketch = json!({"id":"sketch-feature","ordinal":0,"name":"Sketch","suppressed":false,
            "definition":{"kind":"operation","value":{"kind":"sketch","value":{"sketch":{"kind":"planar","sketch":"s"}}}}});
        wire["features"] = json!([sketch, feature]);
        wire["product_definitions"] =
            json!([{"id":"part","kind":"part","sketches":["s"],"bodies":[]}]);
        let evaluation = |id: &str, after: bool, records: Value| {
            json!({"id":id,"scope":"part","status":"current",
            "of":{"kind":"state","value":{"kind":if after {"after"} else {"before"},"value":{"kind":"feature","value":"f"}}},
            "content":{"base":{"kind":"empty"},"delta":{"records":records,"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}})
        };
        wire["design"] = json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"sketch-feature"},{"kind":"feature","value":"f"}],"rollback":{"kind":"end"}}}],
            "features":[{"id":"f","definition":{"operation":{"kind":"revolve"}}}],
            "evaluations":[evaluation("input",false,json!({"bodies":[]})),evaluation("result",true,result)]});
        assert!(feature.get("product_definition").is_none() && feature.get("scope").is_none());
        let mut ctx = Context::testing(&wire);
        ctx.design = &wire["design"];
        let resolved = states(&feature, &ctx);
        assert!(resolved.input.is_some() && resolved.result.is_some());
        let mut report = dutchman_core::Report::default();
        let mut history = super::super::History::default();
        let mapped =
            super::super::map_feature(&sketch, &mut ctx, &mut report, &mut history.features)
                .unwrap();
        if let super::super::Mapped::Feature(mapped) = mapped {
            history.features.push(mapped);
        }
        let mut legacy_ctx = ctx.clone();
        let mut legacy_history = history.clone();
        let mapped = super::super::infer::map(
            &feature,
            &mut ctx,
            &mut report,
            &mut history,
            &[],
            false,
            &mut super::super::infer::Unmeasured,
        );
        struct LegacyMatch;
        impl super::super::infer::Host for LegacyMatch {
            fn fit(
                &mut self,
                _: &super::super::History,
                _: Option<&[crate::verify::StoredBody]>,
                _: bool,
                _: bool,
            ) -> super::super::infer::Fit {
                super::super::infer::Fit::Matches(super::super::infer::Measure {
                    against: dutchman_core::InferredAgainst::OriginalShape,
                    deviation: None,
                })
            }
            fn result_volume(&mut self, _: &Value, _: std::time::Duration) -> Option<f64> {
                panic!("recovery must not run before an existing confirmation");
            }
        }
        let legacy = super::super::infer::map(
            &feature,
            &mut legacy_ctx,
            &mut dutchman_core::Report::default(),
            &mut legacy_history,
            &[],
            false,
            &mut LegacyMatch,
        );
        assert!(matches!(legacy, Some(Ok(super::super::Mapped::Feature(_)))));

        assert!(
            matches!(mapped, Some(Ok(super::super::Mapped::Feature(_)))),
            "{report:?}"
        );
        assert_eq!(ctx.inferred.as_ref().unwrap().matches, 1);
        assert_eq!(
            ctx.inferred.as_ref().unwrap().against,
            dutchman_core::InferredAgainst::StoredBodies
        );
    }

    #[test]
    fn evaluated_own_and_attributable_later_caps_do_not_need_legacy_history_bodies() {
        for own in [true, false] {
            let (mut wire, mut feature) = fixture(std::f64::consts::FRAC_PI_2, true);
            feature["ordinal"] = json!(1);
            let mut geometry = wire["history_bodies"][0]["topology"].clone();
            geometry["bodies"] = json!([{"id":"body"}]);
            wire["history_bodies"] = json!([]);
            wire["features"] = json!([
                {"id":"sketch-feature","ordinal":0},feature,
                {"id":"next","ordinal":2,"suppressed":false,"definition":{"kind":"operation","value":{"kind":"native"}}}
            ]);
            wire["design"] = json!({"scopes":[{"definition":"part"}],"evaluations":[{
                "id":"result","scope":"part","status":"current",
                "of":{"kind":"state","value":{"kind":if own {"after"} else {"before"},
                    "value":{"kind":"feature","value":if own {"f"} else {"next"}}}},
                "content":{"base":{"kind":"empty"},"delta":{"records":geometry,
                    "removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}
            }]});
            let fit = evidence(&wire, &feature, None);
            assert!(fit.confirmed, "{}", fit.step);
            assert!(fit.stored_result);
            assert_eq!(fit.own_evaluation_result, own);
            wire["design"]["evaluations"] = json!([]);
            let absent = evidence(&wire, &feature, None);
            assert!(!absent.confirmed);
            assert_eq!(absent.step, NO_INTERMEDIATE_SHAPES);
        }
    }

    #[test]
    fn missing_input_and_result_states_name_both_missing_witnesses() {
        let (wire, feature) = fixture(std::f64::consts::TAU, false);
        let ctx = Context::testing(&wire);
        let reason = missing_states(&feature, &ctx);
        assert!(reason.contains("input evaluation") && reason.contains("result evaluation"));
    }

    #[test]
    fn partial_revolve_requires_both_stored_cap_boundaries() {
        let (mut wire, feature) = fixture(std::f64::consts::FRAC_PI_2, true);
        let fit = evidence(&wire, &feature, None);
        assert!(fit.confirmed, "{}", fit.step);
        assert_eq!(fit.planar_end_faces, Some(2));
        wire["history_bodies"][0]["topology"]["faces"]
            .as_array_mut()
            .unwrap()
            .pop();
        assert!(!evidence(&wire, &feature, None).confirmed);
        wire["history_bodies"] = json!([]);
        assert_eq!(evidence(&wire, &feature, None).step, NO_INTERMEDIATE_SHAPES);
    }

    #[test]
    fn full_revolve_uses_pappus_only_for_a_new_body_and_requires_measured_volume() {
        let (wire, mut feature) = fixture(std::f64::consts::TAU, false);
        let volume = 6.0 * 3.0 * std::f64::consts::TAU;
        assert!(evidence(&wire, &feature, Some(volume)).confirmed);
        assert!(!evidence(&wire, &feature, None).confirmed);
        assert!(!evidence(&wire, &feature, Some(volume * 1.1)).confirmed);
        feature["definition"]["value"]["value"]["op"] = json!("cut");
        assert!(!evidence(&wire, &feature, Some(volume)).confirmed);
        feature["definition"]["value"]["value"]["op"] = json!("new_body");
        feature["definition"]["value"]["value"]["construction"]["value"]["axis"]["origin"] =
            xyz([0.0, 0.0, 1.0]);
        assert_eq!(
            evidence(&wire, &feature, Some(volume)).axis_in_profile_plane,
            Some(false)
        );
    }

    #[test]
    fn split_edges_preserve_boundaries_but_equal_area_or_shared_vertices_do_not() {
        let square = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let split = [[0.0, 0.0], [2.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        assert!(boundary_equal(&square, &split));
        assert!(boundary_equal(&split, &square));
        assert!(!boundary_equal(
            &square,
            &[[0.0, 0.0], [4.0, 4.0], [4.0, 0.0], [0.0, 4.0]]
        ));
        assert!(!boundary_equal(
            &square,
            &[[-2.0, 1.0], [6.0, 1.0], [6.0, 3.0], [-2.0, 3.0]]
        ));
    }
}
