//! Patterns: linear, circular and mirror layouts of the features or bodies a feature repeats.

use serde_json::{json, Value};

use super::json::{kind, literal, number, payload, xyz};
use super::ops::refuse_stated;
use crate::ir_read::{ReadView, Scope, ScopeRead, Source};
use std::collections::BTreeMap;

/// The most instances along one run the projection writes out.
const MAX_INSTANCES: u32 = 10_000;

/// Complete legacy mapper operands plus the untouched design envelope.
#[derive(Debug, Clone, PartialEq)]
pub struct Pattern {
    pub feature: Value,
    pub operation: Value,
}

/// Read one scope atomically. No converter calls this entry point.
pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(Scope<'_>) -> Vec<Pattern>,
) -> ScopeRead<Pattern, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let mut budget = 1_000_000;
        for arena in ["features", "containers", "scopes"] {
            if scope.design.rows(arena).len() > 100_000 {
                return Err("too many pattern records".into());
            }
            for row in scope.design.rows(arena) {
                super::sketch_geometry::bounded(row, 0, &mut budget)?;
            }
        }
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design {
            return Err(format!(
                "pattern timeline is not complete: {:?}",
                timeline.fallback
            ));
        }
        let mut features = BTreeMap::new();
        for feature in scope.design.rows("features") {
            let id = feature
                .get("id")
                .and_then(Value::as_str)
                .ok_or("a pattern feature id is missing")?;
            if features.insert(id, feature).is_some() {
                return Err("pattern feature identities are ambiguous".into());
            }
        }
        let mut rows = Vec::new();
        let mut earlier = BTreeMap::new();
        for id in timeline.rows.iter().flat_map(|row| &row.members) {
            let feature = *features
                .get(id.as_str())
                .ok_or("a pattern feature is missing")?;
            let operation = feature
                .pointer("/definition/operation")
                .ok_or("a history operation is missing")?;
            match kind(operation) {
                Some("pattern") => {
                    for key in ["placement", "driven_by", "unstated"] {
                        if feature.get(key).is_some() {
                            return Err(format!("pattern {key} is not supported yet"));
                        }
                    }
                    let body = payload(operation);
                    for key in ["native_options", "source_settings"] {
                        if body
                            .get(key)
                            .and_then(Value::as_object)
                            .is_some_and(|v| !v.is_empty())
                        {
                            return Err(format!("pattern {key} is not supported yet"));
                        }
                    }
                    let operation = project(body, &earlier)?;
                    if matches!(body.get("seeds").and_then(kind), Some("bodies" | "faces")) {
                        use crate::input_edges::stored_state::{self, Request};
                        let request = Request {
                            feature: id.clone(),
                            input: position(id, "before"),
                            result: position(id, "after"),
                        };
                        let states =
                            stored_state::read(view, definition, None, &[request], Vec::new);
                        if states.source != Source::Design {
                            return Err(format!(
                                "pattern state is not complete: {:?}",
                                states.fallback
                            ));
                        }
                        let state = states
                            .rows
                            .first()
                            .ok_or("a pattern input state is missing")?;
                        let seeds = operation
                            .pointer("/value/seeds")
                            .and_then(Value::as_array)
                            .ok_or("pattern seeds are missing")?;
                        for seed in seeds {
                            let arena = kind(seed).ok_or("a seed kind is missing")?;
                            for entity in seed
                                .pointer("/value/value")
                                .and_then(Value::as_array)
                                .ok_or("seed identities are missing")?
                            {
                                let id = entity.as_str().ok_or("a seed identity is missing")?;
                                if !state
                                    .input
                                    .records
                                    .get(arena)
                                    .is_some_and(|rows| rows.contains_key(id))
                                {
                                    return Err(
                                        "a pattern seed is absent from its input state".into()
                                    );
                                }
                            }
                        }
                    }
                    if operation
                        .pointer("/value/pattern/kind")
                        .and_then(Value::as_str)
                        == Some("curve_driven")
                    {
                        let sketches = super::sketch_geometry::read(view, definition, |_| vec![]);
                        let path = operation
                            .pointer("/value/pattern/path/value")
                            .and_then(Value::as_str)
                            .ok_or("a path sketch is missing")?;
                        if sketches.source != Source::Design
                            || !sketches.rows.iter().any(|row| {
                                row.sketch.get("id").and_then(Value::as_str) == Some(path)
                            })
                        {
                            return Err("its pattern path sketch is not completely readable".into());
                        }
                    }
                    rows.push(Pattern {
                        feature: feature.clone(),
                        operation,
                    });
                }
                Some("native" | "unresolved") | None => {
                    return Err("its pattern construction is not resolved".into())
                }
                _ => (),
            }
            earlier.insert(id.as_str(), feature);
        }
        Ok(rows)
    })
}

/// The pattern operation as the model-history `pattern` row.
fn project(operation: &Value, features: &BTreeMap<&str, &Value>) -> Result<Value, String> {
    refuse_stated(
        operation,
        &[
            "seeds",
            "layout",
            "instances",
            "native_options",
            "source_settings",
        ],
        &[],
    )?;
    let instances = operation.get("instances").unwrap_or(&Value::Null);
    if kind(instances) != Some("implicit") {
        return Err("pattern member instances are not supported yet".into());
    }
    let overrides = payload(instances)
        .as_array()
        .ok_or("pattern instances are missing")?;
    let (seeds, _) = seeds(operation.get("seeds").unwrap_or(&Value::Null), features)?;
    validate_constructions(operation)?;
    let mut layout = layout(operation.get("layout").unwrap_or(&Value::Null))?;
    let mut omitted = Vec::new();
    for item in overrides {
        if item.pointer("/change/kind").and_then(Value::as_str) != Some("skipped") {
            return Err("varied pattern instances are not supported yet".into());
        }
        let index = item
            .get("index")
            .and_then(Value::as_array)
            .ok_or("a skipped index is missing")?;
        let [index] = index.as_slice() else {
            return Err("multidimensional skipped instances are not supported yet".into());
        };
        let index = index.as_u64().ok_or("a skipped index is negative")?;
        if index >= 10_000 || omitted.contains(&json!(index)) {
            return Err("a skipped index is repeated or exceeds the instance cap".into());
        }
        omitted.push(json!(index));
    }
    if !omitted.is_empty() {
        if kind(&layout) != Some("linear") {
            return Err("skipped instances of this layout are not supported yet".into());
        }
        let count = layout
            .get("count")
            .and_then(Value::as_u64)
            .ok_or("a pattern count is missing")?;
        if omitted
            .iter()
            .any(|v| v.as_u64().is_none_or(|v| v >= count))
        {
            return Err("a skipped index exceeds its run".into());
        }
        layout.as_object_mut().ok_or("a layout is missing")?.insert(
            "omitted_instances".into(),
            json!(omitted
                .into_iter()
                .map(|v| json!([v, 0]))
                .collect::<Vec<_>>()),
        );
    }
    Ok(json!({"kind":"pattern","value":{"seeds":seeds,"pattern":layout}}))
}

/// The members of a selection read in its input state, one pick each.
fn picks<'a>(selection: &'a Value, what: &str) -> Result<&'a [Value], String> {
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input") {
        return Err(format!(
            "its {what} are read in a state other than its input"
        ));
    }
    if selection.get("native").is_some() {
        return Err(format!(
            "its {what} have a native selection, which is not projected yet"
        ));
    }
    let picks = selection.get("picks").unwrap_or(&Value::Null);
    if kind(picks) != Some("named") {
        return Err(format!("its {what} are not named picks"));
    }
    let named = payload(picks).as_array().map_or(&[][..], Vec::as_slice);
    if named.len() > 10_000 {
        return Err("too many pattern picks".into());
    }
    if named.is_empty() {
        return Err(format!("it names no {what}"));
    }
    Ok(named)
}

fn seeds(seeds: &Value, features: &BTreeMap<&str, &Value>) -> Result<(Value, Vec<String>), String> {
    match kind(seeds) {
        Some("features") => {
            if seeds.get("method").is_some() {
                return Err("it states a pattern method, which is not projected yet".to_owned());
            }
            let mut ids = Vec::new();
            let mut rows = Vec::new();
            for pick in picks(
                seeds.get("features").unwrap_or(&Value::Null),
                "seed features",
            )? {
                let target = pick.get("target").unwrap_or(&Value::Null);
                if kind(target) != Some("feature_result")
                    || pick.as_object().is_none_or(|pick| pick.len() != 1)
                {
                    return Err(
                        "a seed is not a whole feature, which is all that is projected yet"
                            .to_owned(),
                    );
                }
                let id = payload(target)
                    .as_str()
                    .ok_or("a seed feature is malformed")?;
                if !features.contains_key(id) {
                    return Err(format!("its seed {id} is not part of the history"));
                }
                ids.push(id.to_owned());
                rows.push(json!({"kind": "feature", "value": id}));
            }
            Ok((Value::Array(rows), ids))
        }
        Some("bodies") => {
            if seeds.get("join").is_some() {
                return Err("it states how seed bodies join, which is not projected yet".to_owned());
            }
            let selection = seeds.get("bodies").unwrap_or(&Value::Null);
            let mut bodies: Vec<&str> = Vec::new();
            for pick in picks(selection, "seed bodies")? {
                refuse_stated(pick, &["target", "resolved"], &[])?;
                let resolved = pick
                    .get("resolved")
                    .and_then(Value::as_array)
                    .filter(|resolved| !resolved.is_empty())
                    .ok_or("a seed body is not resolved to a body")?;
                for entity in resolved {
                    let id = (kind(entity) == Some("body"))
                        .then(|| payload(entity).as_str())
                        .flatten()
                        .ok_or("a seed body resolves to something other than a body")?;
                    if bodies.len() >= 10_000 {
                        return Err("too many pattern body seeds".into());
                    }
                    if !bodies.contains(&id) {
                        bodies.push(id);
                    }
                }
            }
            Ok((
                json!([{"kind": "bodies", "value": {"kind": "bodies", "value": bodies}}]),
                Vec::new(),
            ))
        }
        Some("faces") => {
            let mut faces = Vec::new();
            for pick in picks(payload(seeds), "seed faces")? {
                let resolved = pick
                    .get("resolved")
                    .and_then(Value::as_array)
                    .filter(|v| !v.is_empty())
                    .ok_or("a seed face is not resolved")?;
                for face in resolved {
                    if kind(face) != Some("face") {
                        return Err("a seed face resolves to another entity kind".into());
                    }
                    if faces.len() >= 10_000 {
                        return Err("too many pattern face seeds".into());
                    }
                    faces.push(
                        payload(face)
                            .as_str()
                            .ok_or("a seed face identity is missing")?,
                    );
                }
            }
            Ok((
                json!([{"kind":"faces","value":{"kind":"faces","value":faces}}]),
                Vec::new(),
            ))
        }
        _ => Err("its seeds are malformed".to_owned()),
    }
}

/// How the design reads a run: the instances and the distance or angle between them, with
/// the direction of travel turned around when the design has the run go against it.
struct Run {
    count: u32,
    step: f64,
    reversed: bool,
}

fn run(run: &Value, what: &str) -> Result<Run, String> {
    refuse_stated(
        run,
        &["spacing", "sides", "increments"],
        &[("seed", "a seed instance other than the first")],
    )?;
    if run
        .get("increments")
        .and_then(Value::as_array)
        .is_some_and(|increments| !increments.is_empty())
    {
        return Err(format!(
            "its {what} states increments, which is not projected yet"
        ));
    }
    let spacing = run.get("spacing").unwrap_or(&Value::Null);
    if kind(spacing) != Some("pitch") {
        return Err(format!(
            "its {what} is not stated by a count and a pitch, which is all that is projected yet"
        ));
    }
    let body = payload(spacing);
    let instances = u32::try_from(count(body.get("count").ok_or("the run has no count")?)?)
        .ok()
        .filter(|instances| *instances <= MAX_INSTANCES)
        .ok_or_else(|| format!("its {what} has more than {MAX_INSTANCES} instances"))?;
    let step = number(body.get("pitch").ok_or("the run has no pitch")?)?;
    if step == 0.0 {
        return Err(format!("the pitch of its {what} is zero"));
    }
    let against = match run.get("sides") {
        None => false,
        Some(sides) => match kind(sides) {
            Some("one") => false,
            Some("against") => true,
            Some(other) => return Err(format!("a {other} run is not projected yet")),
            None => return Err("its sides are malformed".to_owned()),
        },
    };
    Ok(Run {
        count: instances,
        step: step.abs(),
        reversed: against != (step < 0.0),
    })
}

fn direction_row(direction: Option<[f64; 3]>, run: &Run) -> Option<Value> {
    direction.map(|direction| {
        xyz(if run.reversed {
            reversed(direction)
        } else {
            direction
        })
    })
}

fn linear_run(linear: &Value, what: &str) -> Result<(Option<Value>, f64, u32), String> {
    let run = run(linear.get("run").unwrap_or(&Value::Null), what)?;
    refuse_stated(linear, &["direction", "run"], &[])?;
    let direction = direction_row(linear.get("direction").and_then(resolved_vector), &run);
    Ok((direction, run.step, run.count))
}

fn layout(layout: &Value) -> Result<Value, String> {
    let body = payload(layout);
    match kind(layout) {
        Some("linear") => {
            refuse_stated(body, &["kind", "first", "second", "seed_only"], &[])?;
            if let Some(only) = body.get("seed_only") {
                if literal(only).and_then(Value::as_bool) != Some(false) {
                    return Err("it keeps only the seed, which is not projected yet".to_owned());
                }
            }
            let (direction, spacing, instances) =
                linear_run(body.get("first").ok_or("it has no first run")?, "first run")?;
            let mut row = json!({
                "kind": "linear",
                "spacing": spacing,
                "count": instances,
                "omitted_instances": [],
                "symmetric": false,
            });
            let first_count = instances;
            let fields = row.as_object_mut().ok_or("the layout is malformed")?;
            if let Some(direction) = direction {
                fields.insert("direction".to_owned(), direction);
            }
            if let Some(second) = body.get("second") {
                let (direction, spacing, instances) = linear_run(second, "second run")?;
                // The row's second direction has no unresolved state of its own.
                let direction = direction.ok_or("its second run has no resolved direction")?;
                if u64::from(instances)
                    .checked_mul(u64::from(first_count))
                    .is_none_or(|count| count > 10_000)
                {
                    return Err(
                        "patterns with more than 10000 instances are not supported yet".into(),
                    );
                }
                fields.insert(
                    "second".to_owned(),
                    json!({"direction": direction, "spacing": spacing, "count": instances,
                        "symmetric": false}),
                );
            }
            Ok(row)
        }
        Some("path") => {
            refuse_stated(
                body,
                &["path", "run"],
                &[("orientation", "a path orientation")],
            )?;
            let run = run(body.get("run").ok_or("a path run is missing")?, "path run")?;
            if run.reversed {
                return Err("reversed path patterns are not supported yet".into());
            }
            let selected = picks(body.get("path").ok_or("a path is missing")?, "pattern path")?;
            let [pick] = selected else {
                return Err("multiple path picks are not supported yet".into());
            };
            let target = pick.get("target").ok_or("a path target is missing")?;
            if kind(target) != Some("sketch") || pick.as_object().is_none_or(|v| v.len() != 1) {
                return Err("this pattern path is not supported yet".into());
            }
            Ok(
                json!({"kind":"curve_driven","path":{"kind":"sketch","value":payload(target)},"count":run.count,"spacing":run.step}),
            )
        }
        Some("circular") => {
            refuse_stated(
                body,
                &["kind", "axis", "angular"],
                &[
                    ("radial", "a radial run"),
                    ("orientation", "an instance orientation"),
                ],
            )?;
            let run = run(body.get("angular").unwrap_or(&Value::Null), "angular run")?;
            let axis = body.get("axis").and_then(|axis| axis.get("resolved"));
            let origin = axis.and_then(|axis| axis.get("origin"));
            let direction = axis.and_then(|axis| axis.get("direction"));
            let (Some(origin), Some(direction)) = (origin, direction) else {
                return Err("it states no resolved axis".to_owned());
            };
            let direction = super::json::vector(direction).ok_or("its axis is malformed")?;
            let direction = if run.reversed {
                reversed(direction)
            } else {
                direction
            };
            let angles: Vec<f64> = (0..run.count).map(|k| run.step * f64::from(k)).collect();
            Ok(json!({
                "kind": "circular_angles",
                "axis_origin": origin,
                "axis_dir": xyz(direction),
                "angles": angles,
            }))
        }
        Some("mirror") => {
            refuse_stated(
                body,
                &["kind", "plane"],
                &[("stitch_tolerance", "a stitch tolerance")],
            )?;
            let plane = body.get("plane").and_then(|plane| plane.get("resolved"));
            let origin = plane.and_then(|plane| plane.get("origin"));
            let normal = plane.and_then(|plane| plane.get("normal"));
            let (Some(origin), Some(normal)) = (origin, normal) else {
                return Err("it states no resolved mirror plane".to_owned());
            };
            Ok(json!({"kind": "mirror", "plane_origin": origin, "plane_normal": normal}))
        }
        Some(other) => Err(format!("a {other} layout is not projected yet")),
        None => Err("its layout is malformed".to_owned()),
    }
}

fn count(value: &Value) -> Result<u64, String> {
    literal(value)
        .and_then(Value::as_u64)
        .filter(|v| *v > 0)
        .ok_or_else(|| "its count is not a positive literal".into())
}
fn resolved_vector(value: &Value) -> Option<[f64; 3]> {
    super::json::vector(value.get("resolved")?)
}
fn reversed([x, y, z]: [f64; 3]) -> [f64; 3] {
    [-x, -y, -z]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wire() -> Value {
        json!({"design": {"scopes": [{"definition": "part", "roots": ["root"]}], "containers": [{"kind": "ordered", "value": {"id": "root", "members": [{"kind": "feature", "value": "seed"}, {"kind": "feature", "value": "p"}]}}], "features": [{"id": "seed", "definition": {"operation": {"kind": "datum"}}}, {"id": "p", "name": "Copies", "definition": {"operation": {"kind": "pattern", "value": {"seeds": {"kind": "features", "features": {"at": {"kind": "input"}, "picks": {"kind": "named", "value": [{"target": {"kind": "feature_result", "value": "seed"}}]}}}, "instances": {"kind": "implicit", "value": []}, "layout": {"kind": "linear", "value": {"first": {"direction": {"resolved": {"x": 1, "y": 0, "z": 0}}, "run": {"spacing": {"kind": "pitch", "value": {"count": {"kind": "literal", "value": 3}, "pitch": {"kind": "literal", "value": 2}}}}}}}}}}}]}})
    }
    #[test]
    fn complete_scope_retains_envelope_and_skips() {
        let mut wire = wire();
        wire["design"]["features"][1]["definition"]["operation"]["value"]["instances"]["value"] =
            json!([{"index":[1],"change":{"kind":"skipped"}}]);
        let expected = wire["design"]["features"][1].clone();
        let result = read(&ReadView::from_test_document(wire), "part", |_| {
            panic!("no fallback")
        });
        assert_eq!(result.source, Source::Design);
        assert_eq!(result.rows[0].feature, expected);
        assert_eq!(
            result.rows[0].operation["value"]["pattern"]["omitted_instances"],
            json!([[1, 0]])
        );
    }
    #[test]
    fn circular_path_mirror_and_body_face_seeds_preserve_operands() {
        let mut base = wire();
        base["design"]["sketches"] = json!([{"id":"path","owner":"seed","plane":{"kind":"placed","resolved":{"origin":[0,0,0],"x_axis":[1,0,0],"z_axis":[0,0,1]}}}]);
        let op = &mut base["design"]["features"][1]["definition"]["operation"]["value"];
        let run = op["layout"]["value"]["first"]["run"].clone();
        for (layout, expected) in [
            (
                json!({"kind":"circular","value":{"axis":{"resolved":{"origin":{"x":0,"y":0,"z":0},"direction":{"x":0,"y":0,"z":1}}},"angular":run}}),
                "circular_angles",
            ),
            (
                json!({"kind":"mirror","value":{"plane":{"resolved":{"origin":{"x":0,"y":0,"z":0},"normal":{"x":0,"y":1,"z":0}}}}}),
                "mirror",
            ),
            (
                json!({"kind":"path","value":{"path":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":"path"}}]}},"run":run}}),
                "curve_driven",
            ),
        ] {
            let mut input = base.clone();
            input["design"]["features"][1]["definition"]["operation"]["value"]["layout"] = layout;
            let result = read(&ReadView::from_test_document(input), "part", |_| {
                panic!("complete layout")
            });
            assert_eq!(result.source, Source::Design);
            assert_eq!(
                result.rows[0].operation["value"]["pattern"]["kind"],
                expected
            );
        }
        for (seed, entity) in [("bodies", "body"), ("faces", "face")] {
            let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":entity,"value":"picked"},"resolved":[{"kind":entity,"value":"picked"}]}]}});
            let mut input = base.clone();
            input["design"]["features"][1]["definition"]["operation"]["value"]["seeds"] =
                if seed == "faces" {
                    json!({"kind":seed,"value":selection})
                } else {
                    json!({"kind":seed,"bodies":selection})
                };
            let delta = json!({"records":{"bodies":[{"id":"picked"}],"faces":[{"id":"picked"}]},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
            input["design"]["evaluations"] = json!([
                {"id":"in","scope":"part","status":"current","of":position("p","before"),"content":{"base":{"kind":"empty"},"delta":delta}},
                {"id":"out","scope":"part","status":"current","of":position("p","after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":delta}}
            ]);
            let result = read(&ReadView::from_test_document(input.clone()), "part", |_| {
                panic!("complete seeds")
            });
            assert_eq!(result.rows[0].operation["value"]["seeds"][0]["kind"], seed);
            for status in ["stale", "missing"] {
                let mut incomplete = input.clone();
                if status == "missing" {
                    incomplete["design"]["evaluations"] = json!([]);
                } else {
                    incomplete["design"]["evaluations"][0]["status"] = json!(status);
                }
                let baseline = result.rows.clone();
                let fallback = read(&ReadView::from_test_document(incomplete), "part", |_| {
                    baseline.clone()
                });
                assert_eq!(fallback.source, Source::Legacy);
                assert_eq!(fallback.rows, baseline);
                assert!(fallback.fallback.is_some());
            }
        }
    }
    #[test]
    fn incomplete_scope_returns_exact_legacy_rows() {
        for case in [
            "duplicate",
            "missing",
            "unresolved",
            "count",
            "cycle",
            "depth",
            "scope",
            "prefix",
        ] {
            let mut wire = wire();
            match case {
                "prefix" => {
                    wire["design"]["features"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"id":"q","definition":{"operation":{"kind":"unresolved"}}}));
                    wire["design"]["containers"][0]["value"]["members"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"kind":"feature","value":"q"}));
                }
                "scope" => {
                    let scope = wire["design"]["scopes"][0].clone();
                    wire["design"]["scopes"].as_array_mut().unwrap().push(scope);
                }
                "depth" => {
                    let mut nested = Value::Null;
                    for _ in 0..32 {
                        nested = json!([nested]);
                    }
                    wire["design"]["features"][1]["extra"] = nested;
                }
                "duplicate" => {
                    let row = wire["design"]["features"][1].clone();
                    wire["design"]["features"].as_array_mut().unwrap().push(row);
                }
                "missing" => {
                    wire["design"]["features"][1]["definition"]["operation"]["value"]["seeds"] =
                        Value::Null
                }
                "unresolved" => {
                    wire["design"]["features"][1]["definition"]["operation"]["kind"] =
                        json!("unresolved")
                }
                "cycle" => {
                    wire["design"]["containers"][0]["value"]["members"] =
                        json!([{"kind":"container","value":"root"}])
                }
                _ => {
                    wire["design"]["features"][1]["definition"]["operation"]["value"]["layout"]
                        ["value"]["first"]["run"]["spacing"]["value"]["count"]["value"] =
                        json!(10001)
                }
            }
            let baseline = vec![Pattern {
                feature: json!("legacy"),
                operation: json!("refusal"),
            }];
            let result = read(&ReadView::from_test_document(wire), "part", |_| {
                baseline.clone()
            });
            assert_eq!(result.source, Source::Legacy, "{case}");
            assert_eq!(result.rows, baseline);
            assert!(result.fallback.is_some());
        }
    }
}

fn validate_constructions(value: &Value) -> Result<(), String> {
    if let Some(fields) = value.as_object() {
        if fields
            .get("resolved_in")
            .and_then(Value::as_object)
            .is_some_and(|v| !v.is_empty())
        {
            return Err("pattern configuration overrides are not supported yet".into());
        }
        for child in fields.values() {
            validate_constructions(child)?;
        }
    } else if let Some(values) = value.as_array() {
        for child in values {
            validate_constructions(child)?;
        }
    }
    Ok(())
}

fn position(id: &str, side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}})
}
