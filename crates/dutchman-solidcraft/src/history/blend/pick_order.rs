//! The order Fusion rounds a convex and a concave edge of one narrow face in.
//!
//! Where the face between them is narrower than the two rounds need, Fusion gives the first
//! picked edge its whole round. SolidCraft's one fillet always gives it to the convex edge, so a
//! concave edge picked first needs a fillet of its own before the convex one. Straight edges of
//! planar faces are written that way. Coaxial circular edges are refused.
//!
//! Two edge sets of one fillet are already written as a fillet each, in order. Anything this
//! can't measure is left as it is.

use serde_json::Value;

use super::{add, circle_through, historical, near, scale, sub, Input, ANGLE, TOLERANCE};
use crate::history::sketch::{cross, dot, number, unit, v3, V3};
use crate::history::Context;

const UNORDERED: &str = "its face between a convex and a concave edge is narrower than their two \
    rounds, so the order they were picked in shapes it, and SolidCraft's one fillet rounds the \
    convex edge first";

/// Two picked edges, by their places in the selection, that run beside each other across a
/// face whose cross-section between them is straight.
struct Across {
    straight: bool,
    first: usize,
    second: usize,
    /// How far apart they are across the face.
    width: f64,
    /// How far the round of each reaches into the face.
    reach: [f64; 2],
    convex: [bool; 2],
}

/// `group` as the blends that round its edges in the order Fusion did: itself, unless a concave
/// edge was picked before a convex one across a face too narrow for both rounds.
pub(super) fn runs(feature: &Value, group: &Value, ctx: &Context) -> Result<Vec<Value>, String> {
    let Some((ids, inputs, across)) = measured(feature, group, ctx) else {
        return Ok(vec![group.clone()]);
    };
    let wrong = |pair: &Across| {
        pair.convex == [false, true] && pair.reach[0] + pair.reach[1] > pair.width + TOLERANCE
    };
    if across.iter().any(|pair| !pair.straight && wrong(pair)) {
        return Err(format!(
            "{UNORDERED}; its edges are curved, and they are not yet rounded apart"
        ));
    }
    // Where each run of edges that one blend can take starts.
    let mut starts = vec![0];
    for at in 1..ids.len() {
        let start = starts.last().copied().unwrap_or(0);
        if across
            .iter()
            .any(|pair| pair.second == at && pair.first >= start && wrong(pair))
        {
            starts.push(at);
        }
    }
    if starts.len() == 1 {
        return Ok(vec![group.clone()]);
    }
    let run = |edge: usize| starts.iter().filter(|start| **start <= edge).count();
    // A corner of two blends is not the corner one blend makes.
    for (at, input) in inputs.iter().enumerate() {
        let ends = [input.ends.0, input.ends.1];
        if inputs.iter().enumerate().skip(at + 1).any(|(other, next)| {
            run(at) != run(other)
                && ends
                    .iter()
                    .any(|end| near(*end, next.ends.0) || near(*end, next.ends.1))
        }) {
            return Err(format!(
                "{UNORDERED}; its picked edges meet in a corner, so they cannot be rounded apart"
            ));
        }
    }
    // A later edge has to outlast the earlier round to be picked at all.
    if across
        .iter()
        .any(|pair| run(pair.first) != run(pair.second) && pair.reach[0] + TOLERANCE >= pair.width)
    {
        return Err(format!(
            "{UNORDERED}; the earlier round takes the whole face, so the later edge cannot be \
             picked after it"
        ));
    }
    let ends = starts.iter().skip(1).copied().chain([ids.len()]);
    Ok(starts
        .iter()
        .zip(ends)
        .map(|(start, end)| {
            let mut part = group.clone();
            if let Some(list) = part.pointer_mut("/edges/value/edges") {
                *list = Value::Array(ids.get(*start..end).unwrap_or_default().to_vec());
            }
            part
        })
        .collect())
}

/// The edges of a constant-radius Fusion fillet and every pair of them across a face, from its
/// stored input topology.
fn measured(
    feature: &Value,
    group: &Value,
    ctx: &Context,
) -> Option<(Vec<Value>, Vec<Input>, Vec<Across>)> {
    let fusion = feature.get("id")?.as_str()?.starts_with("f3d:");
    let constant = group.pointer("/radius/kind")?.as_str()? == "constant";
    let curvature = group.get("dutchman_curvature").and_then(Value::as_bool) == Some(true);
    let selection = group.get("edges")?;
    if !fusion || !constant || curvature || selection.get("kind")?.as_str()? != "historical" {
        return None;
    }
    let radius = number(group.pointer("/radius/radius")).filter(|radius| *radius > 0.0)?;
    let ids = selection.pointer("/value/edges")?.as_array()?;
    let (inputs, _) = historical(feature, selection, ctx).ok()?;
    let state_id = selection.pointer("/value/state")?.as_str()?;
    let state = ctx.whole(ctx.row("feature_input_topologies", state_id)?);
    let samples = state.get("edge_geometry")?.as_array()?;
    let surfaces = state.get("face_geometry")?.as_array()?;
    if inputs.len() != ids.len() || samples.len() > 10_000 || surfaces.len() > 10_000 {
        return None;
    }
    let sides: Vec<Option<[&str; 2]>> = ids
        .iter()
        .map(|id| {
            let sample = samples.iter().find(|row| row.get("edge") == Some(id))?;
            match sample.get("faces")?.as_array()?.as_slice() {
                [a, b] if a != b => Some([a.as_str()?, b.as_str()?]),
                _ => None,
            }
        })
        .collect();
    let surface = |face: &str| {
        surfaces
            .iter()
            .find(|row| row.get("face").and_then(Value::as_str) == Some(face))
    };
    let mut across = Vec::new();
    for (second, (b, b_sides)) in inputs.iter().zip(&sides).enumerate() {
        for (first, (a, a_sides)) in inputs.iter().zip(&sides).enumerate().take(second) {
            let (Some(a_sides), Some(b_sides)) = (a_sides, b_sides) else {
                continue;
            };
            let Some(face) = a_sides.iter().find(|face| b_sides.contains(face)) else {
                continue;
            };
            let straight = a.straight && b.straight;
            let section = if straight {
                parallel_lines(a, b)
            } else {
                coaxial_arcs(a, b)
            };
            let Some(section) = section else {
                continue;
            };
            let Some(toward) = unit(section.gap) else {
                continue;
            };
            // The reach of the round of `input` into the face, and whether its edge is convex.
            // Its normals are turned from the cross-section at `input` into the one at `a`.
            let measure = |input: &Input,
                           sides: &[&str; 2],
                           radial: Option<V3>,
                           toward: V3|
             -> Option<(f64, bool, V3)> {
                let turned = |id: &str| -> Option<V3> {
                    let normal = outward(surface(id)?, input.point, !straight)?;
                    match (section.axis, section.radial, radial) {
                        (Some(axis), Some(home), Some(own)) => {
                            (dot(normal, cross(axis, own)).abs() <= ANGLE).then(|| {
                                add(
                                    scale(home, dot(normal, own)),
                                    scale(axis, dot(normal, axis)),
                                )
                            })
                        }
                        _ => Some(normal),
                    }
                };
                let flat = turned(face)?;
                let beside = sides.iter().find(|side| *side != face)?;
                let side = turned(beside)?;
                let (turn, rise) = (dot(flat, side), dot(side, toward));
                // The face runs straight from one edge to the other.
                if dot(flat, toward).abs() > ANGLE || 1.0 + turn <= ANGLE || rise.abs() <= ANGLE {
                    return None;
                }
                let reach = radius * ((1.0 - turn).max(0.0) / (1.0 + turn)).sqrt();
                Some((reach, rise < 0.0, flat))
            };
            let (Some((a_reach, a_convex, a_flat)), Some((b_reach, b_convex, b_flat))) = (
                measure(a, a_sides, section.radial, toward),
                measure(b, b_sides, section.other, toward.map(|part| -part)),
            ) else {
                continue;
            };
            if dot(a_flat, b_flat) < 1.0 - ANGLE {
                continue;
            }
            across.push(Across {
                straight,
                first,
                second,
                width: dot(section.gap, section.gap).sqrt(),
                reach: [a_reach, b_reach],
                convex: [a_convex, b_convex],
            });
        }
    }
    Some((ids.clone(), inputs, across))
}

/// Where edge `b` lies from edge `a`, square to both.
struct Section {
    gap: V3,
    /// For circular edges, their common axis and the outward radius at each.
    axis: Option<V3>,
    radial: Option<V3>,
    other: Option<V3>,
}

/// The section between two parallel lines whose spans along them overlap.
fn parallel_lines(a: &Input, b: &Input) -> Option<Section> {
    let (along, next) = (unit(a.tangent)?, unit(b.tangent)?);
    if dot(cross(along, next), cross(along, next)).sqrt() > ANGLE {
        return None;
    }
    let span = |input: &Input| {
        let (s, e) = (dot(input.ends.0, along), dot(input.ends.1, along));
        (s.min(e), s.max(e))
    };
    let ((low, high), (from, to)) = (span(a), span(b));
    if high.min(to) - low.max(from) <= TOLERANCE {
        return None;
    }
    let apart = sub(b.point, a.point);
    let run = dot(apart, along);
    Some(Section {
        gap: sub(apart, along.map(|part| part * run)),
        axis: None,
        radial: None,
        other: None,
    })
}

/// The section between two arcs or circles about one axis whose angles overlap.
fn coaxial_arcs(a: &Input, b: &Input) -> Option<Section> {
    let circle = |input: &Input| -> Option<(V3, V3, f64)> {
        if let Some((circle, _)) = &input.circle {
            return Some((circle.center, circle.normal, circle.radius));
        }
        if input.straight {
            return None;
        }
        let (center, normal) = circle_through(input.point, input.ends)?;
        let out = sub(input.point, center);
        Some((center, normal, dot(out, out).sqrt()))
    };
    let ((center, axis, radius), (next_center, next_axis, next_radius)) = (circle(a)?, circle(b)?);
    let apart = sub(next_center, center);
    let height = dot(apart, axis);
    let off = sub(apart, scale(axis, height));
    let skew = cross(axis, next_axis);
    if dot(off, off).sqrt() > TOLERANCE || dot(skew, skew).sqrt() > ANGLE {
        return None;
    }
    let radial = unit(sub(a.point, center))?;
    let other = unit(sub(b.point, next_center))?;
    let half = a.length / (2.0 * radius) + b.length / (2.0 * next_radius);
    if dot(radial, other).clamp(-1.0, 1.0).acos() + ANGLE >= half {
        return None;
    }
    Some(Section {
        gap: add(scale(radial, next_radius - radius), scale(axis, height)),
        axis: Some(axis),
        radial: Some(radial),
        other: Some(other),
    })
}

/// The outward normal at `point` of a stored face that passes through it: a plane, or beside a
/// circular edge a circular cylinder or cone.
fn outward(row: &Value, point: V3, curved: bool) -> Option<V3> {
    let surface = row.get("surface")?;
    let origin = v3(surface.get("origin"))?;
    let from = sub(point, origin);
    let (natural, off) = match surface.get("kind")?.as_str()? {
        "plane" => {
            let normal = v3(surface.get("normal")).and_then(unit)?;
            (normal, dot(from, normal))
        }
        kind @ ("cylinder" | "cone") if curved => {
            let axis = v3(surface.get("axis")).and_then(unit)?;
            let height = dot(from, axis);
            let radial = sub(from, scale(axis, height));
            let out = unit(radial)?;
            let slope = if kind == "cone" {
                if (number(surface.get("ratio"))? - 1.0).abs() > ANGLE {
                    return None;
                }
                number(surface.get("half_angle"))?.tan()
            } else {
                0.0
            };
            let radius = number(surface.get("radius"))? + height * slope;
            (
                unit(sub(out, scale(axis, slope)))?,
                dot(radial, radial).sqrt() - radius,
            )
        }
        _ => return None,
    };
    let normal = if row.get("reversed")?.as_bool()? {
        natural.map(|part| -part)
    } else {
        natural
    };
    (off.abs() <= TOLERANCE).then_some(normal)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
mod tests {
    use serde_json::{json, Value};

    use crate::history::Context;

    fn p(c: [f64; 3]) -> Value {
        json!({"x": c[0], "y": c[1], "z": c[2]})
    }

    /// An L-shaped bar extruded 50 along Z, with a step `top - 20` high at x = 60: its convex
    /// edge "top", its concave edge "base", and "side", which meets "top" in a corner.
    fn model(top: f64) -> Value {
        let line = |edge: &str, faces: [&str; 2], a: [f64; 3], b: [f64; 3]| {
            json!({"edge": edge, "faces": faces, "start": p(a), "end": p(b),
                "interior": p([0, 1, 2].map(|i| (a[i] + b[i]) / 2.0)),
                "tangent": p([0, 1, 2].map(|i| b[i] - a[i]))})
        };
        let plane = |face: &str, origin: [f64; 3], normal: [f64; 3]| {
            json!({"face": face, "reversed": false,
                "surface": {"kind": "plane", "origin": p(origin), "normal": p(normal)}})
        };
        json!({"feature_input_topologies": [{"id": "st", "input_of": "f3d:model:feature#1",
            "edges": ["top", "base", "side"], "faces": ["wall", "roof", "floor", "cap"],
            "bodies": [], "vertices": [],
            "edge_geometry": [
                line("top", ["wall", "roof"], [60.0, top, 0.0], [60.0, top, 50.0]),
                line("base", ["wall", "floor"], [60.0, 20.0, 0.0], [60.0, 20.0, 50.0]),
                line("side", ["roof", "cap"], [0.0, top, 50.0], [60.0, top, 50.0])],
            "face_geometry": [
                plane("wall", [60.0, 20.0, 0.0], [1.0, 0.0, 0.0]),
                plane("roof", [0.0, top, 0.0], [0.0, 1.0, 0.0]),
                plane("floor", [60.0, 20.0, 0.0], [0.0, 1.0, 0.0]),
                plane("cap", [0.0, 0.0, 50.0], [0.0, 0.0, 1.0])]}]})
    }

    /// The edge points of each fillet written for `edges`, in order.
    fn written(top: f64, edges: &[&str]) -> Result<Vec<Value>, String> {
        fillets(&model(top), &[edges])
    }

    fn fillets(model: &Value, sets: &[&[&str]]) -> Result<Vec<Value>, String> {
        let groups: Vec<Value> = sets
            .iter()
            .map(|edges| {
                json!({"edges": {"kind": "historical",
                        "value": {"state": "st", "edges": edges, "native": "n"}},
                    "radius": {"kind": "constant", "radius": 10.0}})
            })
            .collect();
        let definition = json!({"kind": "fillet", "value": {"groups": groups}});
        let feature = json!({"id": "f3d:model:feature#1", "name": "Fillet",
            "definition": {"kind": "operation", "value": definition}, "dependencies": [],
            "source_properties": {}, "source_content": [], "outputs": [], "ordinal": 0});
        let mut ctx = Context::testing(model);
        let main = super::super::map(
            &feature,
            crate::history::operation(&feature),
            &mut ctx,
            &mut dutchman_core::Report::default(),
        )?;
        Ok(ctx
            .extra
            .iter()
            .chain([&main])
            .map(|fillet| fillet["edges"].clone())
            .collect())
    }

    /// The same step revolved about Y: the wall is a cylinder of radius 60, or, `flat`, a ring
    /// `top - 20` wide in the plane Y = 0 between two cylinders.
    fn turned(top: f64, flat: bool) -> Value {
        let half = 0.5_f64.sqrt();
        let arc = |edge: &str, faces: [&str; 2], radius: f64, y: f64| {
            json!({"edge": edge, "faces": faces, "start": p([radius, y, 0.0]),
                "end": p([0.0, y, radius]), "interior": p([radius * half, y, radius * half]),
                "tangent": p([-half, 0.0, half])})
        };
        let plane = |face: &str, y: f64| {
            json!({"face": face, "reversed": false,
                "surface": {"kind": "plane", "origin": p([0.0, y, 0.0]),
                    "normal": p([0.0, 1.0, 0.0])}})
        };
        let cylinder = |face: &str, radius: f64| {
            json!({"face": face, "reversed": false,
                "surface": {"kind": "cylinder", "origin": p([0.0; 3]),
                    "axis": p([0.0, 1.0, 0.0]), "radius": radius}})
        };
        let (edges, faces) = if flat {
            (
                [
                    arc("top", ["wall", "roof"], top, 0.0),
                    arc("base", ["wall", "floor"], 20.0, 0.0),
                ],
                [
                    plane("wall", 0.0),
                    cylinder("roof", top),
                    cylinder("floor", 20.0),
                ],
            )
        } else {
            (
                [
                    arc("top", ["wall", "roof"], 60.0, top),
                    arc("base", ["wall", "floor"], 60.0, 20.0),
                ],
                [
                    cylinder("wall", 60.0),
                    plane("roof", top),
                    plane("floor", 20.0),
                ],
            )
        };
        json!({"feature_input_topologies": [{"id": "st", "input_of": "f3d:model:feature#1",
            "edges": ["top", "base"], "faces": ["wall", "roof", "floor"], "bodies": [],
            "vertices": [], "edge_geometry": edges, "face_geometry": faces}]})
    }

    #[test]
    fn curved_edges_of_a_narrow_wall_are_refused_only_concave_first() {
        for flat in [false, true] {
            let narrow = turned(38.0, flat);
            let why = fillets(&narrow, &[&["base", "top"]]).unwrap_err();
            assert!(why.contains("its edges are curved"), "{why}");
            assert_eq!(fillets(&narrow, &[&["top", "base"]]).unwrap().len(), 1);
            let wide = turned(40.0, flat);
            assert_eq!(fillets(&wide, &[&["base", "top"]]).unwrap().len(), 1);
        }
    }

    #[test]
    fn two_edge_sets_are_a_fillet_each_in_order() {
        assert_eq!(
            fillets(&model(38.0), &[&["base"], &["top"]]).unwrap(),
            [json!([[60.0, 20.0, 25.0]]), json!([[60.0, 38.0, 25.0]])]
        );
    }

    #[test]
    fn a_concave_edge_picked_first_is_rounded_first() {
        assert_eq!(
            written(38.0, &["base", "top"]).unwrap(),
            [json!([[60.0, 20.0, 25.0]]), json!([[60.0, 38.0, 25.0]])]
        );
    }

    #[test]
    fn a_convex_edge_picked_first_stays_in_one_fillet() {
        assert_eq!(
            written(38.0, &["top", "base"]).unwrap(),
            [json!([[60.0, 38.0, 25.0], [60.0, 20.0, 25.0]])]
        );
    }

    #[test]
    fn a_face_wide_enough_for_both_rounds_stays_in_one_fillet() {
        assert_eq!(written(40.0, &["base", "top"]).unwrap().len(), 1);
    }

    #[test]
    fn edges_that_cannot_be_rounded_apart_are_refused() {
        let corner = written(38.0, &["base", "side", "top"]).unwrap_err();
        assert!(corner.contains("meet in a corner"), "{corner}");
        let gone = written(28.0, &["base", "top"]).unwrap_err();
        assert!(gone.contains("takes the whole face"), "{gone}");
    }
}
