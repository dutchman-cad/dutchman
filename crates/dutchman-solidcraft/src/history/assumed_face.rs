//! Proof that an extrude swept the faces the decoder assumed it picks.
//!
//! The source keeps the model right before and right after a step. Each picked face of a straight
//! blind extrude is proven by one of two things those models show:
//!
//! - The end face it left: the picked face moved by the stated length, facing along the sweep
//!   where material was added and against it where it was removed. The step itself added it, with
//!   every edge where the move puts it, and no second face of the model before lies in the
//!   picked one's place.
//! - A place on the picked face that is no longer on the model's surface, and that no other flat
//!   face of the model before could have swept over that length. A cut into a face, and a join
//!   on one, leave nothing of it, so on a model of one body a face that is still there in part
//!   did not start the sweep.
//!
//! Each proven face is one the step swept. The step picks as many faces as are proven, so they
//! are all of them. Where a face or a place can't be read, or either model is out of date, the
//! pick stays assumed.

use std::collections::BTreeSet;

use serde_json::Value;

use super::face_profile::{
    chord_error, inside, moved, outline_rings, resolved_edge, same_outline, scan_candidates,
    segment_distance, Edge,
};
use super::sketch::{cross, dot, unit, v3, P2, V3};
use super::Context;

/// Most faces of one stored model that are compared.
const FACES: usize = 10_000;
/// Most boundary edges of one compared face.
const EDGES: usize = 256;
/// Most places of one face that are tried.
const PLACES: usize = 48;
/// How far a unit direction's cosine may be from one.
const ALIGNED: f64 = 1e-9;
/// How near (mm) a place must be to a plane to lie on it.
const ON: f64 = 1e-6;
/// How near (mm) a place may be to a plane or an outline and still count as possibly on it.
const NEAR: f64 = 1e-3;

/// A flat face: its outward normal, a point on its plane, and its shape when it can be read.
struct Flat {
    id: String,
    normal: V3,
    origin: V3,
    shape: Option<Shape>,
}

/// The closed outlines of a flat face, and the same as polygons in the frame `x`, `y`.
struct Shape {
    outlines: Vec<Vec<Edge>>,
    x: V3,
    y: V3,
    rings: Vec<Vec<P2>>,
    /// How near (mm) to an outline the polygons can't tell inside from outside.
    margin: f64,
}

/// A straight blind sweep of picked faces.
struct Sweep {
    length: f64,
    /// Whether it runs against the outward normal of the face it starts from.
    reversed: bool,
    /// Whether it adds material.
    added: bool,
    /// Whether it changes the body it starts from, and starts by covering or removing that face.
    from_body: bool,
}

impl Sweep {
    fn travel(&self, face: &Flat) -> V3 {
        face.normal.map(|c| if self.reversed { -c } else { c })
    }
}

/// Whether the models stored around `feature`, a blind extrude of faces, prove every face it
/// picks.
pub(super) fn swept_faces_proven(feature: &Value, ctx: &Context) -> bool {
    proven(feature, ctx).unwrap_or(false)
}

fn proven(feature: &Value, ctx: &Context) -> Option<bool> {
    let id = feature.get("id")?.as_str()?;
    let definition = super::operation(feature);
    let sweep = blind(definition)?;
    let profile = super::profile::planar(definition.get("profile")?);
    // Known by the model before the step, under either name the selection goes by.
    if !matches!(
        profile.get("kind")?.as_str()?,
        "historical_faces" | "historical"
    ) {
        return None;
    }
    let picks = profile
        .pointer("/value/faces")?
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<Vec<_>>>()?;
    let states = ctx.states()?;
    let (before, after) = (states.current_records_before(id)?, states.after(id)?);
    if picks.is_empty()
        || picks.len() > before.faces.len()
        || before.faces.len() > FACES
        || after.faces.len() > FACES
        || before
            .bodies
            .iter()
            .chain(&after.bodies)
            .any(|body| body.transform.is_some())
    {
        return None;
    }
    let one_body = before.bodies.len() == 1;
    let before = flats(&serde_json::to_value(before.as_ref()).ok()?, ctx)?;
    let after = flats(&serde_json::to_value(after.as_ref()).ok()?, ctx)?;
    Some(picks.iter().enumerate().all(|(at, id)| {
        !picks.iter().take(at).any(|other| other == id)
            && before
                .iter()
                .find(|face| face.id == *id)
                .is_some_and(|picked| {
                    left_its_end_face(picked, &sweep, &before, &after)
                        || alone_swept_a_place(picked, &sweep, &before, &after, one_body)
                })
    }))
}

/// Whether the step added the one end face that sweeping `picked` leaves.
fn left_its_end_face(picked: &Flat, sweep: &Sweep, before: &[Flat], after: &[Flat]) -> bool {
    let Some(shape) = &picked.shape else {
        return false;
    };
    let travel = sweep.travel(picked);
    let by = travel.map(|c| c * sweep.length);
    let outward = travel.map(|c| if sweep.added { c } else { -c });
    let target: Vec<Vec<Edge>> = shape
        .outlines
        .iter()
        .map(|outline| outline.iter().map(|edge| moved(edge, by)).collect())
        .collect();
    let has = |face: &Flat, outlines: &[Vec<Edge>]| {
        face.shape
            .as_ref()
            .is_some_and(|shape| same_outlines(&shape.outlines, outlines))
    };
    let old: BTreeSet<&str> = before.iter().map(|face| face.id.as_str()).collect();
    let ends = after
        .iter()
        .filter(|face| !old.contains(face.id.as_str()))
        .filter(|face| dot(face.normal, outward) > 1.0 - ALIGNED && has(face, &target))
        .count();
    // Two faces in one place, on touching bodies, would leave the same end face.
    let here = before
        .iter()
        .filter(|face| has(face, &shape.outlines))
        .count();
    ends == 1 && here == 1
}

/// Whether some place on `picked` is gone from the model's surface and only a sweep of `picked`
/// can have reached it.
fn alone_swept_a_place(
    picked: &Flat,
    sweep: &Sweep,
    before: &[Flat],
    after: &[Flat],
    one_body: bool,
) -> bool {
    if !sweep.from_body {
        return false;
    }
    let others: Vec<&Flat> = before.iter().filter(|face| face.id != picked.id).collect();
    let mut stays = vec![None; others.len()];
    picked.places().into_iter().any(|place| {
        !after.iter().any(|face| face.may_hold(place, picked.normal))
            && others.iter().zip(&mut stays).all(|(face, stays)| {
                !face.may_sweep(place, sweep)
                    || (one_body && *stays.get_or_insert_with(|| face.stays(after)))
            })
    })
}

impl Flat {
    /// Places well inside the face.
    fn places(&self) -> Vec<V3> {
        let Some(shape) = &self.shape else {
            return Vec::new();
        };
        scan_candidates(&shape.rings)
            .into_iter()
            .filter(|p| shape.holds(*p) && shape.clearance(*p) > shape.margin)
            .take(PLACES)
            .map(|[u, v]| {
                [0, 1, 2].map(|i| {
                    let part = |vector: V3| vector.get(i).copied().unwrap_or(0.0);
                    part(self.origin) + u * part(shape.x) + v * part(shape.y)
                })
            })
            .collect()
    }

    /// How far `place` is past the face's plane, along its outward normal.
    fn height(&self, place: V3) -> f64 {
        dot(minus(place, self.origin), self.normal)
    }

    /// Whether `place`, seen along the normal, may lie in the face.
    fn may_cover(&self, place: V3) -> bool {
        self.shape.as_ref().is_none_or(|shape| {
            let p = shape.flat(minus(place, self.origin));
            shape.holds(p) || shape.clearance(p) <= shape.margin
        })
    }

    /// Whether `place` may be on the face, with the face looking along `normal` there.
    fn may_hold(&self, place: V3, normal: V3) -> bool {
        dot(self.normal, normal) > 1.0 - NEAR
            && self.height(place).abs() <= NEAR
            && self.may_cover(place)
    }

    /// Whether sweeping the face as the step sweeps may reach `place`.
    fn may_sweep(&self, place: V3, sweep: &Sweep) -> bool {
        let along = self.height(place) * if sweep.reversed { -1.0 } else { 1.0 };
        (-NEAR..=sweep.length + NEAR).contains(&along) && self.may_cover(place)
    }

    /// Whether a place on the face is certainly on the model's surface in `after` too.
    fn stays(&self, after: &[Flat]) -> bool {
        self.places().into_iter().any(|place| {
            after.iter().any(|face| {
                dot(face.normal, self.normal) > 1.0 - ALIGNED
                    && face.height(place).abs() <= ON
                    && face.shape.as_ref().is_some_and(|shape| {
                        let p = shape.flat(minus(place, face.origin));
                        shape.holds(p) && shape.clearance(p) > shape.margin
                    })
            })
        })
    }
}

impl Shape {
    fn flat(&self, from_origin: V3) -> P2 {
        [dot(from_origin, self.x), dot(from_origin, self.y)]
    }

    fn holds(&self, p: P2) -> bool {
        self.rings.iter().filter(|ring| inside(ring, p)).count() % 2 == 1
    }

    /// How far `p` is from the nearest outline.
    fn clearance(&self, p: P2) -> f64 {
        self.rings
            .iter()
            .flat_map(|ring| ring.iter().zip(ring.iter().cycle().skip(1)))
            .map(|(a, b)| segment_distance(p, *a, *b))
            .fold(f64::INFINITY, f64::min)
    }
}

/// The straight, one-sided, blind sweep `definition` states, from the picked faces themselves.
fn blind(definition: &Value) -> Option<Sweep> {
    let reversed = match definition.pointer("/direction/kind")?.as_str()? {
        "profile_normal" => false,
        "reversed_profile_normal" => true,
        _ => return None,
    };
    let (added, from_body) = match definition.get("op")?.as_str()? {
        "new_body" => (true, false),
        "join" => (true, !reversed),
        "cut" => (false, reversed),
        _ => return None,
    };
    let side = definition.pointer("/extent/side")?;
    let straight = definition.pointer("/extent/kind")?.as_str()? == "one_sided"
        && definition.pointer("/start/kind")?.as_str()? == "profile_plane"
        && side.pointer("/termination/kind")?.as_str()? == "blind"
        && side
            .get("draft")
            .is_none_or(|draft| draft.is_null() || draft.as_f64() == Some(0.0));
    let length = side.pointer("/termination/length")?.as_f64()?;
    (straight && length.is_finite() && length > 0.0).then_some(Sweep {
        length,
        reversed,
        added,
        from_body,
    })
}

/// Every flat face of the stored model `records`. `None` when a face has no readable surface or
/// side.
fn flats(records: &Value, ctx: &Context) -> Option<Vec<Flat>> {
    let geometry = Context::new(ctx.model).with_geometry(records);
    let mut found = Vec::new();
    for face in geometry.arena("faces") {
        let surface = geometry
            .row("surfaces", face.get("surface")?.as_str()?)?
            .pointer("/geometry/value")?;
        if surface.get("kind")?.as_str()? != "plane" {
            continue;
        }
        let sign = match face.get("sense")?.as_str()? {
            "forward" => 1.0,
            "reversed" => -1.0,
            _ => return None,
        };
        let normal = v3(surface.get("normal")).and_then(unit)?.map(|c| c * sign);
        let origin = v3(surface.get("origin"))?;
        found.push(Flat {
            id: face.get("id")?.as_str()?.to_owned(),
            normal,
            origin,
            shape: shape(face, origin, normal, &geometry),
        });
    }
    Some(found)
}

/// The outlines of a flat face, when each of its loops is made of lines, arcs and circles.
fn shape(face: &Value, origin: V3, normal: V3, geometry: &Context) -> Option<Shape> {
    let mut left = EDGES;
    let outlines = super::cap::face_loops(face)
        .into_iter()
        .map(|id| {
            let coedges = geometry
                .row("loops", id)?
                .pointer("/boundary/coedges")?
                .as_array()?;
            left = left.checked_sub(coedges.len())?;
            coedges
                .iter()
                .map(|coedge| {
                    let edge = geometry.row("coedges", coedge.as_str()?)?.get("edge")?;
                    resolved_edge(geometry.row("edges", edge.as_str()?)?, geometry).ok()
                })
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()?;
    let helper = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .into_iter()
        .min_by(|a, b| dot(*a, normal).abs().total_cmp(&dot(*b, normal).abs()))?;
    let x = unit(cross(helper, normal))?;
    let y = unit(cross(normal, x))?;
    let mut rings = Vec::new();
    let mut margin = NEAR;
    for outline in &outlines {
        margin = margin.max(NEAR + chord_error(outline));
        rings.extend(outline_rings(outline.clone(), origin, normal, x, y).ok()?);
    }
    (!rings.is_empty()).then_some(Shape {
        outlines,
        x,
        y,
        rings,
        margin,
    })
}

fn minus(a: V3, b: V3) -> V3 {
    let ([a0, a1, a2], [b0, b1, b2]) = (a, b);
    [a0 - b0, a1 - b1, a2 - b2]
}

/// Whether two faces have the same outlines, in any order.
fn same_outlines(a: &[Vec<Edge>], b: &[Vec<Edge>]) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|one| b.iter().filter(|other| same_outline(one, other)).count() == 1)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::testing::{cube, design_feature, designed, native_operation};
    use serde_json::json;

    /// The records of the cube with its top moved by `by`, every id renamed to start with
    /// `prefix`.
    fn stretched(records: &Value, by: f64, prefix: &str) -> Value {
        let mut records = records.clone();
        let height = |point: &Value| point["position"]["z"].as_f64().unwrap();
        let points = records["points"].as_array_mut().unwrap();
        let top = points.iter().map(height).fold(f64::MIN, f64::max);
        for point in points {
            if (height(point) - top).abs() < 1e-9 {
                point["position"]["z"] = json!(top + by);
            }
        }
        let text = records.to_string().replace("synthetic:cube:", prefix);
        serde_json::from_str(&text).unwrap()
    }

    /// The id of the face of `records` that looks up, or down.
    fn facing(records: &Value, up: bool) -> String {
        flats(records, &Context::testing(records))
            .unwrap()
            .into_iter()
            .find(|face| face.normal[2] * if up { 1.0 } else { -1.0 } > 0.5)
            .unwrap()
            .id
    }

    /// Whether the models stored around an extrude prove its pick: the cube's top (`up`) or
    /// bottom face, extruded as `op` over `length` against its normal when `reversed`. The step
    /// leaves the cube with its top moved by `by`, and `twin` puts a second body in the cube's
    /// place before it. Both lengths are shares of the cube's height.
    fn case(op: &str, up: bool, reversed: bool, length: f64, by: f64, twin: bool) -> bool {
        case_with(op, up, reversed, length, by, twin, "current")
    }

    /// [`case`], with `status` stated for the model before the step.
    fn case_with(
        op: &str,
        up: bool,
        reversed: bool,
        length: f64,
        by: f64,
        twin: bool,
        status: &str,
    ) -> bool {
        let mut source = designed(
            cube(),
            vec![
                design_feature(1, "Block", native_operation()),
                design_feature(2, "Face extrude", native_operation()),
            ],
            vec![],
            vec![],
        );
        let mut wire = dutchman_core::ir_wire::to_value(&source.ir).unwrap();
        let scope = wire["design"]["scopes"][0]["definition"].clone();
        let mut before = wire["geometry"].clone();
        let pick = facing(&before, up);
        let heights = || {
            let points = before["points"].as_array().unwrap().iter();
            points.map(|point| point["position"]["z"].as_f64().unwrap())
        };
        let height = heights().fold(f64::MIN, f64::max) - heights().fold(f64::MAX, f64::min);
        let (length, by) = (length * height, by * height);
        let after = stretched(&before, by, "synthetic:result:");
        if twin {
            let other = stretched(&before, 0.0, "synthetic:twin:");
            for (arena, rows) in other.as_object().unwrap() {
                if let (Some(rows), Some(held)) = (rows.as_array(), before[arena].as_array_mut()) {
                    held.extend(rows.iter().cloned());
                }
            }
        }
        wire["design"]["evaluations"] =
            json!([(1, before), (2, after)].map(|(n, records)| json!({
                "id": format!("test:design:evaluation#{n}"), "scope": scope, "status": "current",
                "of": {"kind": "state", "value": {"kind": "after", "value": {
                    "kind": "feature", "value": format!("test:design:feature#{n}")}}},
                "content": {"base": {"kind": "empty"}, "delta": {"records": records, "removed": [],
                    "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}
            })));
        wire["design"]["evaluations"][0]["status"] = json!(status);
        *source.ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
        let direction = if reversed {
            "reversed_profile_normal"
        } else {
            "profile_normal"
        };
        let feature = json!({"id": "test:design:feature#2", "definition": {
            "kind": "operation", "value": {"kind": "extrude", "value": {
                "op": op, "direction": {"kind": direction}, "start": {"kind": "profile_plane"},
                "extent": {"kind": "one_sided", "side": {"termination": {
                    "kind": "blind", "length": length}}},
                "profile": {"kind": "planar", "value": {"kind": "historical_faces",
                    "value": {"state": "synthetic:input", "faces": [pick]}}}}}}});
        let model = json!({});
        let mut ctx = Context::testing(&model);
        ctx.set_source(&source);
        swept_faces_proven(&feature, &ctx)
    }

    #[test]
    fn the_end_face_an_extrude_left_proves_the_face_it_swept() {
        // A new body leaves the picked face in place, so only its end face can show it.
        assert!(case("new_body", true, false, 0.25, 0.25, false));
        assert!(!case("new_body", true, false, 0.25, 0.2, false));
        assert!(case("join", true, false, 0.25, 0.25, false));
        assert!(case("cut", true, true, 0.25, -0.25, false));
    }

    #[test]
    fn a_face_that_is_gone_proves_itself_when_no_other_could_sweep_there() {
        // The end face is not where the stated length puts it, as when it merged with another
        // face. The top is gone, and no other face reaches its middle.
        assert!(case("cut", true, true, 0.3, -0.25, false));
        assert!(case("join", true, false, 0.3, 0.25, false));
        // Over this length the bottom would reach the top too, but the bottom is still there.
        assert!(case("cut", true, true, 1.5, -0.25, false));
        assert!(!case("cut", false, true, 1.5, -0.25, false));
    }

    #[test]
    fn a_face_that_is_still_there_was_not_swept() {
        assert!(!case("join", true, false, 0.25, 0.0, false));
        assert!(!case("cut", true, true, 0.25, 0.0, false));
        // A join into the body, and a cut away from it, change nothing where they start.
        assert!(!case("join", true, true, 0.25, 0.25, false));
        assert!(!case("cut", true, false, 0.25, -0.25, false));
    }

    #[test]
    fn a_face_across_the_body_is_told_from_the_swept_one() {
        // A cut halfway into the cube from its top leaves a floor where one from its bottom
        // would leave a ceiling.
        assert!(case("cut", true, true, 0.5, -0.5, false));
        assert!(!case("cut", false, true, 0.5, -0.5, false));
    }

    #[test]
    fn an_outdated_model_before_the_step_proves_nothing() {
        // A face that such a model lacks, or holds elsewhere, would look gone or moved.
        for status in ["stale", "failed"] {
            assert!(!case_with("join", true, false, 0.25, 0.25, false, status));
            assert!(!case_with("cut", true, true, 0.3, -0.25, false, status));
        }
    }

    #[test]
    fn two_faces_in_one_place_leave_the_pick_assumed() {
        assert!(!case("join", true, false, 0.25, 0.25, true));
        assert!(!case("cut", true, true, 0.25, -0.25, true));
    }
}
