//! The order Fusion rounds a convex and a concave edge of one narrow face in.
//!
//! Where the face between them is narrower than the two rounds need, Fusion gives the first
//! picked edge its whole round. SolidCraft's one fillet always gives it to the convex edge, so a
//! concave edge picked first needs a fillet of its own before the convex one.

use serde_json::Value;

use super::{historical, near, sub, Input, ANGLE, TOLERANCE};
use crate::history::sketch::{cross, dot, number, unit, v3, V3};
use crate::history::Context;

const UNORDERED: &str = "its face between a convex and a concave edge is narrower than their two \
    rounds, so the order they were picked in shapes it, and SolidCraft's one fillet rounds the \
    convex edge first";

/// Two straight picked edges, by their places in the selection, that run beside each other
/// across a planar face.
struct Across {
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
    // Where each run of edges that one blend can take starts.
    let mut starts = vec![0];
    for at in 1..ids.len() {
        let start = starts.last().copied().unwrap_or(0);
        if across.iter().any(|pair| {
            pair.second == at
                && pair.first >= start
                && pair.convex == [false, true]
                && pair.reach[0] + pair.reach[1] > pair.width + TOLERANCE
        }) {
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

/// The edges of a constant-radius Fusion fillet and every pair of them across a planar face,
/// from its stored input topology.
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
    // A face's outward normal, where it is a plane through `input`.
    let normal = |face: &str, input: &Input| -> Option<V3> {
        let row = surfaces
            .iter()
            .find(|row| row.get("face").and_then(Value::as_str) == Some(face))?;
        let surface = row.get("surface")?;
        if surface.get("kind")?.as_str()? != "plane" {
            return None;
        }
        let normal = v3(surface.get("normal")).and_then(unit)?;
        let through = dot(sub(input.point, v3(surface.get("origin"))?), normal).abs() <= TOLERANCE
            && dot(input.tangent, normal).abs() <= ANGLE * dot(input.tangent, input.tangent).sqrt();
        let outward = if row.get("reversed")?.as_bool()? {
            normal.map(|part| -part)
        } else {
            normal
        };
        through.then_some(outward)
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
            let (Some(along), Some(next)) = (unit(a.tangent), unit(b.tangent)) else {
                continue;
            };
            if !a.straight
                || !b.straight
                || dot(cross(along, next), cross(along, next)).sqrt() > ANGLE
            {
                continue;
            }
            // Their spans along the edges have to overlap, so that the face lies between them.
            let span = |input: &Input| {
                let (s, e) = (dot(input.ends.0, along), dot(input.ends.1, along));
                (s.min(e), s.max(e))
            };
            let ((low, high), (from, to)) = (span(a), span(b));
            if high.min(to) - low.max(from) <= TOLERANCE {
                continue;
            }
            let apart = sub(b.point, a.point);
            let run = dot(apart, along);
            let gap = sub(apart, along.map(|part| part * run));
            let Some(toward) = unit(gap) else {
                continue;
            };
            let measure = |input: &Input, sides: &[&str; 2], toward: V3| {
                let flat = normal(face, input)?;
                let beside = sides.iter().find(|side| *side != face)?;
                let side = normal(beside, input)?;
                let (turn, rise) = (dot(flat, side), dot(side, toward));
                if 1.0 + turn <= ANGLE || rise.abs() <= ANGLE {
                    return None;
                }
                let reach = radius * ((1.0 - turn).max(0.0) / (1.0 + turn)).sqrt();
                Some((reach, rise < 0.0))
            };
            let (Some((a_reach, a_convex)), Some((b_reach, b_convex))) = (
                measure(a, a_sides, toward),
                measure(b, b_sides, toward.map(|part| -part)),
            ) else {
                continue;
            };
            across.push(Across {
                first,
                second,
                width: dot(gap, gap).sqrt(),
                reach: [a_reach, b_reach],
                convex: [a_convex, b_convex],
            });
        }
    }
    Some((ids.clone(), inputs, across))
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
        let model = model(top);
        let definition = json!({"kind": "fillet", "value": {"groups": [{
            "edges": {"kind": "historical",
                "value": {"state": "st", "edges": edges, "native": "n"}},
            "radius": {"kind": "constant", "radius": 10.0}}]}});
        let feature = json!({"id": "f3d:model:feature#1", "name": "Fillet",
            "definition": {"kind": "operation", "value": definition}, "dependencies": [],
            "source_properties": {}, "source_content": [], "outputs": [], "ordinal": 0});
        let mut ctx = Context::testing(&model);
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
