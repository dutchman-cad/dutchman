//! Bounded analytic proof and anonymous diagnostics for geometric sheet profiles.
use super::json::{kind, payload, text};
use serde_json::{json, Value};
const EPS: f64 = 1e-7;
type P = (f64, f64);
fn point(v: &Value) -> Option<P> {
    let p = (v.get("u")?.as_f64()?, v.get("v")?.as_f64()?);
    [p.0, p.1]
        .iter()
        .all(|x| x.is_finite() && x.abs() < 1e12)
        .then_some(p)
}
fn near(a: P, b: P) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) <= EPS
}
fn geometry(v: &Value) -> Value {
    let g = if v.get("definition").is_some() {
        let d = v.get("definition").unwrap_or(&Value::Null);
        if kind(d) == Some("free") {
            payload(d)
        } else {
            payload(d).get("solved").unwrap_or(&Value::Null)
        }
    } else {
        v.get("geometry").unwrap_or(v)
    };
    if let Some(fields) = payload(g).as_object().filter(|_| g.get("value").is_some()) {
        let mut fields = fields.clone();
        fields.insert("kind".into(), json!(kind(g)));
        Value::Object(fields)
    } else {
        g.clone()
    }
}
fn ends(g: &Value) -> Option<(P, P)> {
    match kind(g)? {
        "line" => Some((point(g.get("start")?)?, point(g.get("end")?)?)),
        "arc" => {
            let c = point(g.get("center")?)?;
            let r = g.get("radius")?.as_f64()?;
            let at = |a: f64| (c.0 + r * a.cos(), c.1 + r * a.sin());
            Some((
                at(g.get("start_angle")?.as_f64()?),
                at(g.get("end_angle")?.as_f64()?),
            ))
        }
        _ => None,
    }
}
/// Returns a parameter interval only for the same bounded line/circular carrier.
fn interval(edge: &Value, carrier: &Value) -> Option<(f64, f64)> {
    let (a, b) = ends(edge)?;
    match (kind(edge)?, kind(carrier)?) {
        ("line", "line") => {
            let (c, d) = ends(carrier)?;
            let v = (d.0 - c.0, d.1 - c.1);
            let length = v.0.hypot(v.1);
            if length <= EPS || near(a, b) {
                return None;
            }
            let parameter = |p: P| {
                let t = ((p.0 - c.0) * v.0 + (p.1 - c.1) * v.1) / (length * length);
                let q = (c.0 + t * v.0, c.1 + t * v.1);
                (near(p, q) && t >= -EPS / length && t <= 1.0 + EPS / length)
                    .then_some(t.clamp(0.0, 1.0))
            };
            Some((parameter(a)?, parameter(b)?))
        }
        ("arc", "arc" | "circle") => {
            let c = point(carrier.get("center")?)?;
            if !near(c, point(edge.get("center")?)?) {
                return None;
            }
            let r = carrier.get("radius")?.as_f64()?;
            if r <= EPS || (r - edge.get("radius")?.as_f64()?).abs() > EPS {
                return None;
            }
            let start = carrier
                .get("start_angle")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let tau = std::f64::consts::TAU;
            let span = if kind(carrier) == Some("circle") {
                tau
            } else {
                (carrier.get("end_angle")?.as_f64()? - start).rem_euclid(tau)
            };
            let t = (edge.get("start_angle")?.as_f64()? - start).rem_euclid(tau);
            let sweep = (edge.get("end_angle")?.as_f64()? - edge.get("start_angle")?.as_f64()?)
                .rem_euclid(tau);
            if ![r, start, span, t, sweep].iter().all(|v| v.is_finite())
                || sweep <= EPS / r
                || t + sweep > span + EPS / r
            {
                return None;
            }
            Some((start + t, start + t + sweep))
        }
        _ => None,
    }
}
fn on_reference(edge: &Value, curve: &Value) -> bool {
    if interval(edge, curve).is_some() {
        return true;
    }
    if kind(edge) != Some("line") || kind(curve) != Some("reference_line") {
        return false;
    }
    let Some((a, b)) = ends(edge) else {
        return false;
    };
    let Some(c) = curve.get("origin").and_then(point) else {
        return false;
    };
    let Some(d) = curve.get("direction").and_then(point) else {
        return false;
    };
    let length = d.0.hypot(d.1);
    length > EPS
        && [a, b]
            .iter()
            .all(|p| ((p.0 - c.0) * d.1 - (p.1 - c.1) * d.0).abs() / length <= EPS)
}
// Fixed schema labels only. Unrecognized keys and all scalar values stay private.
fn structure(value: &Value, depth: usize) -> Value {
    if depth == 0 {
        return json!("depth_limit");
    }
    match value {
        Value::Object(fields) => {
            let known = [
                "kind",
                "value",
                "profile",
                "sketch",
                "regions",
                "loops",
                "edges",
                "outer",
                "holes",
                "outer_boundary",
                "hole_boundaries",
                "geometry",
                "curve",
                "entity",
                "curves",
                "profiles",
            ];
            let mut out = serde_json::Map::new();
            for key in known {
                if let Some(v) = fields.get(key) {
                    out.insert(key.into(), structure(v, depth - 1));
                }
            }
            out.insert(
                "other_fields".into(),
                json!(fields
                    .keys()
                    .filter(|k| !known.contains(&k.as_str()))
                    .count()),
            );
            Value::Object(out)
        }
        Value::Array(rows) => {
            json!({"count":rows.len(),"first":rows.first().map(|v| structure(v,depth-1))})
        }
        Value::String(_) => json!("text"),
        Value::Number(_) => json!("number"),
        Value::Bool(_) => json!("boolean"),
        Value::Null => Value::Null,
    }
}
fn rows<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}
fn operand(selection: &Value) -> Option<Value> {
    let picks = selection.pointer("/picks/value")?.as_array()?;
    let [pick] = picks.as_slice() else {
        return None;
    };
    let target = pick.get("target")?;
    if selection.pointer("/picks/kind")?.as_str()? != "named"
        || kind(target) != Some("native")
        || pick.as_object()?.len() != 1
    {
        return None;
    }
    let encoded = super::json::native_pick_text(pick)?;
    if encoded.len() > 1_000_000 {
        return None;
    }
    serde_json::from_str(encoded).ok()
}
fn rings(value: &Value) -> Vec<&Value> {
    let body = payload(value);
    if !rows(body, "regions").is_empty() {
        return rows(body, "regions").iter().flat_map(rings).collect();
    }
    if let Some(outer) = body.get("outer_boundary").or_else(|| body.get("outer")) {
        return std::iter::once(outer)
            .chain(rows(body, "hole_boundaries"))
            .chain(rows(body, "holes"))
            .collect();
    }
    rows(body, "loops")
        .iter()
        .map(|r| r.get("edges").unwrap_or(r))
        .collect()
}
/// Prove explicitly sketch-local geometric loops. No plane or sketch is guessed.
pub(super) fn prove(
    selection: &Value,
    sketches: &super::sketch::Sketches<'_>,
) -> Result<Value, String> {
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || selection.get("native").is_some()
    {
        return Err("its sheet profile needs a complete input selection".into());
    }
    let value = operand(selection)
        .ok_or("its sheet profile has no decoded geometric boundary; this is not supported yet")?;
    if rows(payload(&value), "regions").len() > 1 {
        return Err("separate geometric sheet regions are not supported yet".into());
    }
    if !matches!(
        kind(&value),
        Some("sketch_regions" | "sketch_profile" | "sketch_loops")
    ) {
        return Err("its decoded sheet boundary form is not supported yet".into());
    }
    let sketch = text(payload(&value), "sketch")
        .ok_or("its sheet boundary does not name its sketch; this is not supported yet")?;
    let (_, curves, _) = sketches.build(sketch)?;
    let loops = rings(&value);
    if loops.is_empty() || loops.len() > 256 || curves.len() > 10_000 {
        return Err("its sheet boundary is missing or too large".into());
    }
    if loops
        .iter()
        .map(|r| r.as_array().map_or(0, Vec::len))
        .sum::<usize>()
        .saturating_mul(curves.len())
        > 2_000_000
    {
        return Err("its sheet carrier proof exceeds the comparison limit".into());
    }
    let mut boundaries = Vec::new();
    for ring in loops {
        let edges = ring
            .as_array()
            .filter(|r| !r.is_empty() && r.len() <= 2048)
            .ok_or("its sheet loop is missing or too large")?;
        let mut boundary = Vec::new();
        let mut first = None;
        let mut previous = None;
        for edge in edges {
            let g = geometry(edge);
            let (a, b) = ends(&g).ok_or("its sheet edge curve is not supported yet")?;
            if previous.is_some_and(|p| !near(p, a)) {
                return Err("its sheet boundary does not close within tolerance".into());
            }
            first = first.or(Some(a));
            previous = Some(b);
            let mut matches = curves
                .iter()
                .filter(|c| c.get("construction").and_then(Value::as_bool) != Some(true))
                .filter_map(|c| interval(&g, &geometry(c)).map(|range| (c, range)));
            let (curve, (a, b)) = matches.next().ok_or(
                "its sheet edge is not on a bounded curve of its sketch; this is not supported yet",
            )?;
            if matches.next().is_some() {
                return Err(
                    "its sheet edge has more than one sketch carrier; this is not supported yet"
                        .into(),
                );
            }
            boundary.push(json!({"entity":curve.get("id"),"reversed":b<a,"parameter_range":[a.min(b),a.max(b)]}));
        }
        if first.zip(previous).is_none_or(|(a, b)| !near(a, b)) {
            return Err("its sheet boundary does not close within tolerance".into());
        }
        boundaries.push(json!(boundary));
    }
    let outer = boundaries
        .first()
        .ok_or("its sheet outer boundary is missing")?;
    Ok(
        json!({"kind":"sketch_regions","value":{"sketch":sketch,"regions":[{"kind":"trimmed","outer_boundary":outer,"hole_boundaries":boundaries.iter().skip(1).collect::<Vec<_>>()}]}}),
    )
}
/// Return counts and fixed curve-kind labels only; never names, coordinates or native text.
pub fn probe(design: &Value) -> Value {
    let mut result = Vec::new();
    for feature in rows(design, "features") {
        let Some(selection) = feature.pointer("/definition/operation/value/kind/value/profile")
        else {
            continue;
        };
        if !selection
            .pointer("/picks/value")
            .and_then(Value::as_array)
            .is_some_and(|picks| {
                picks.iter().any(|p| {
                    !matches!(
                        p.pointer("/target/kind").and_then(Value::as_str),
                        Some("sketch" | "sketch_region" | "sketch_entity")
                    )
                })
            })
        {
            continue;
        }
        let value = operand(selection).unwrap_or_else(|| selection.clone());
        let sketch = text(payload(&value), "sketch");
        let candidates = rows(design, "sketches");
        let curves = rows(design, "sketch_entities");
        let loops = rings(&value);
        if curves.len() > 10_000
            || candidates.len() > 10_000
            || loops.len() > 256
            || loops
                .iter()
                .map(|r| r.as_array().map_or(0, Vec::len))
                .sum::<usize>()
                .saturating_mul(curves.len())
                > 2_000_000
        {
            return json!({"probe":"comparison_limit"});
        }
        let matching_candidates: Vec<_> = candidates
            .iter()
            .filter(|candidate| {
                let id = text(candidate, "id");
                !loops.is_empty()
                    && loops.iter().all(|ring| {
                        ring.as_array().is_some_and(|edges| {
                            !edges.is_empty()
                                && edges.iter().all(|edge| {
                                    curves
                                        .iter()
                                        .filter(|c| text(c, "sketch") == id)
                                        .any(|c| interval(&geometry(edge), &geometry(c)).is_some())
                                })
                        })
                    })
            })
            .collect();
        let candidate_count = matching_candidates.len();
        let sketch = sketch.or_else(|| {
            let [candidate] = matching_candidates.as_slice() else {
                return None;
            };
            text(candidate, "id")
        });

        let mut counts = Vec::new();
        for ring in &loops {
            let mut exact = 0;
            let mut tolerance = 0;
            let mut trimmed = 0;
            let mut other = 0;
            let mut reference = 0;
            let mut missing = 0;
            let mut kinds = std::collections::BTreeMap::<&str, usize>::new();
            for edge in ring.as_array().map_or(&[][..], Vec::as_slice) {
                let g = geometry(edge);
                let label = match kind(&g) {
                    Some("line") => "line",
                    Some("arc") => "arc",
                    Some("circle") => "circle",
                    _ => "other",
                };
                *kinds.entry(label).or_default() += 1;
                let own: Vec<_> = curves
                    .iter()
                    .filter(|c| {
                        text(c, "sketch") == sketch
                            && c.get("construction").and_then(Value::as_bool) != Some(true)
                    })
                    .collect();
                if own.iter().any(|c| geometry(c) == g) {
                    exact += 1;
                } else if own.iter().any(|c| {
                    ends(&g)
                        .zip(ends(&geometry(c)))
                        .is_some_and(|((a, b), (c, d))| near(a, c) && near(b, d))
                        && interval(&g, &geometry(c)).is_some()
                }) {
                    tolerance += 1;
                } else if own.iter().any(|c| interval(&g, &geometry(c)).is_some()) {
                    trimmed += 1;
                } else {
                    missing += 1;
                    if curves.iter().any(|c| {
                        text(c, "sketch") != sketch && interval(&g, &geometry(c)).is_some()
                    }) {
                        other += 1;
                    }
                    if curves.iter().any(|c| {
                        (c.get("construction").and_then(Value::as_bool) == Some(true)
                            || c.pointer("/definition/kind").and_then(Value::as_str)
                                == Some("defined"))
                            && on_reference(&g, &geometry(c))
                    }) {
                        reference += 1;
                    }
                }
            }
            counts.push(json!({"edges":ring.as_array().map_or(0,Vec::len),"curve_kinds":kinds,"exact":exact,"within_tolerance":tolerance,"carrier_only":trimmed,"no_whole_curve_match":missing+trimmed,"not_on_own_curves":missing,"other_sketch":other,"projected_or_reference":reference}));
        }
        let target_kinds: Vec<_> = selection
            .pointer("/picks/value")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(
                |pick| match pick.pointer("/target/kind").and_then(Value::as_str) {
                    Some("native") => "native",
                    Some("sketch") => "sketch",
                    Some("sketch_region") => "sketch_region",
                    Some("sketch_entity") => "sketch_entity",
                    _ => "other",
                },
            )
            .collect();
        result.push(json!({"boundary_structure":structure(&value,6),"target_kinds":target_kinds,"loops":loops.len(),"loop_counts":counts,"available_sketches":candidates.len(),"candidate_sketches":candidate_count,"sketch_named":sketch.is_some(),"native_boundary_decoded":operand(selection).is_some(),"proof_step":"sheet profile target-kind gate"}));
        break;
    }
    json!({"sheet_profiles":result})
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::design_history::{sketch::Sketches, tests::square_sketch};
    fn crossing() -> (Value, Value) {
        let (sketch, mut curves) = square_sketch(1, 1);
        let line = |a: [f64; 2], b: [f64; 2]| json!({"kind":"line","value":{"start":{"u":a[0],"v":a[1]},"end":{"u":b[0],"v":b[1]}}});
        // Four bounded lines extend beyond their intersections; no whole line is
        // an edge of the selected central square.
        let carriers = [
            ([-3., 0.], [13., 0.]),
            ([10., -3.], [10., 13.]),
            ([13., 10.], [-3., 10.]),
            ([0., 13.], [0., -3.]),
        ];
        let edges = [
            ([0., 0.], [10., 0.]),
            ([10., 0.], [10., 10.]),
            ([10., 10.], [0., 10.]),
            ([0., 10.], [0., 0.]),
        ];
        for (curve, (a, b)) in curves.iter_mut().zip(carriers) {
            curve["definition"] = json!({"kind":"free","value":line(a,b)});
        }
        let operand = json!({"kind":"sketch_profile","value":{"sketch":sketch["id"],"loops":[edges.into_iter().map(|(a,b)| line(a,b)).collect::<Vec<_>>()]}});
        (
            json!({"sketches":[sketch],"sketch_entities":curves}),
            operand,
        )
    }
    fn selection(value: &Value) -> Value {
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"native","value":{"codec":"test","value":{"kind":"text","value":value.to_string()}}}}]}})
    }
    #[test]
    fn crossing_lines_prove_trimmed_region_without_expanding_to_whole_sketch() {
        let (d, value) = crossing();
        let result = prove(&selection(&value), &Sketches::new(&d)).unwrap();
        let boundary = result
            .pointer("/value/regions/0/outer_boundary")
            .unwrap()
            .as_array()
            .unwrap();
        assert_eq!(boundary.len(), 4);
        assert!(boundary
            .iter()
            .all(|e| e["parameter_range"][0].as_f64().unwrap() > 0.
                && e["parameter_range"][1].as_f64().unwrap() < 1.));
        assert_eq!(
            probe(
                &json!({"sketches":d["sketches"],"sketch_entities":d["sketch_entities"],"features":[{"definition":{"operation":{"value":{"kind":{"value":{"profile":selection(&value)}}}}}}]})
            )["sheet_profiles"][0]["candidate_sketches"],
            1
        );
    }
    #[test]
    fn refuses_open_boundary_off_carrier_and_ambiguous_carriers() {
        let (mut d, mut value) = crossing();
        let original = value.clone();
        value["value"]["loops"][0][0]["value"]["start"]["u"] = json!(1.0);
        assert!(prove(&selection(&value), &Sketches::new(&d)).is_err());
        value = original.clone();
        value["value"]["loops"][0][0]["value"]["start"]["v"] = json!(0.01);
        assert!(prove(&selection(&value), &Sketches::new(&d)).is_err());
        let duplicate = d["sketch_entities"][0].clone();
        d["sketch_entities"].as_array_mut().unwrap().push(duplicate);
        assert!(prove(&selection(&original), &Sketches::new(&d)).is_err());
    }
    #[test]
    fn circular_carrier_checks_extent_and_radius() {
        let carrier = json!({"kind":"arc","center":{"u":0.,"v":0.},"radius":5.,"start_angle":0.,"end_angle":3.});
        let mut edge = carrier.clone();
        edge["start_angle"] = json!(0.4);
        edge["end_angle"] = json!(1.2);
        assert_eq!(interval(&edge, &carrier), Some((0.4, 1.2)));
        edge["radius"] = json!(6.);
        assert!(interval(&edge, &carrier).is_none());
        edge["radius"] = json!(5.);
        edge["end_angle"] = json!(3.5);
        assert!(interval(&edge, &carrier).is_none());
    }
}
