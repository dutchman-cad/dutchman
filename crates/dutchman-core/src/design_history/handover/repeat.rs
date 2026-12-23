//! Patterns and mirrors: what a step repeats, where the copies go, and what happens to the
//! bodies.
//!
//! The projected row says that the design's layout was accepted and carries its resolved
//! directions, axes, and planes. Counts and spacings are read from the design itself, so each
//! one keeps the parameter behind it. A layout that cannot be stated exactly is `unread`.

use serde_json::{json, Map, Value};

use super::super::json::{kind, payload, rows, text, vector};
use super::super::ops;
use super::{picks, spatial, Source};

/// A pattern or a mirror. `row` is the projected pattern, `raw` the design's operation.
pub(super) fn step(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let stated = payload(raw);
    let pattern = row.get("pattern").ok_or("its layout is not stated")?;
    let layout = stated.get("layout").ok_or("its layout is not stated")?;
    let mut out = Map::new();
    let mirrored = kind(pattern) == Some("mirror");
    out.insert(
        "kind".into(),
        json!(if mirrored { "mirror" } else { "pattern" }),
    );
    repeats(source, id, row, stated, &mut out)?;
    match kind(pattern) {
        Some("mirror") => mirror(source, pattern, layout, &mut out)?,
        Some("linear" | "linear_offsets") => {
            out.insert("layout".into(), linear(source, pattern, layout)?);
            out.insert("count_includes_original".into(), json!(true));
        }
        Some("circular" | "circular_angles") => {
            out.insert("layout".into(), circular(source, pattern, layout)?);
            out.insert("count_includes_original".into(), json!(true));
        }
        Some("curve_driven") => {
            out.insert("layout".into(), path(source, pattern, layout)?);
            out.insert("count_includes_original".into(), json!(true));
        }
        Some(other) => {
            return Err(format!(
                "its {} layout has no description in dutchman.history/1 yet",
                label(other)
            ))
        }
        None => return Err("its layout is not stated".to_owned()),
    }
    Ok(Value::Object(out))
}

/// What a layout kind is called in a reason.
fn label(layout: &str) -> &str {
    match layout {
        "composite" => "multi-stage",
        "unresolved" => "unestablished",
        other => other,
    }
}

/// A direction of length 1.
pub(super) fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let [x, y, z] = v;
    let length = x.hypot(y).hypot(z);
    (length.is_finite() && length > 1e-12).then(|| [x / length, y / length, z / length])
}

fn direction_of(row: &Value, key: &str, what: &str) -> Result<[f64; 3], String> {
    row.get(key)
        .and_then(vector)
        .and_then(unit)
        .ok_or_else(|| format!("its {what} is not a usable direction"))
}

fn point_of(row: &Value, key: &str, what: &str) -> Result<[f64; 3], String> {
    row.get(key)
        .and_then(vector)
        .ok_or_else(|| format!("its {what} is not stated"))
}

/// What is repeated, how each copy is made when the design says, and what the copies do to the
/// bodies.
fn repeats(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    stated: &Value,
    out: &mut Map<String, Value>,
) -> Result<(), String> {
    let seeds = stated.get("seeds").unwrap_or(&Value::Null);
    let listed: Vec<&Value> = rows(row, "seeds").collect();
    let (repeated, result) = match kind(seeds) {
        Some("features") => {
            let steps = listed
                .iter()
                .map(|seed| {
                    (kind(seed) == Some("feature"))
                        .then(|| payload(seed).as_str())
                        .flatten()
                })
                .collect::<Option<Vec<&str>>>()
                .filter(|steps| !steps.is_empty())
                .ok_or("the steps it repeats are not stated")?;
            let copies = match seeds.get("method").and_then(kind) {
                None => "not_stated",
                Some("identical") => "plain",
                Some(_) => return Err("how each copy is built is not described yet".to_owned()),
            };
            out.insert("copies".into(), json!(copies));
            (json!({"kind": "steps", "steps": steps}), "as_seed_steps")
        }
        Some("bodies") => {
            let seed = listed
                .first()
                .map(|seed| payload(seed))
                .ok_or("the bodies it repeats are not stated")?;
            let ids = match kind(seed) {
                Some("bodies") => payload(seed).as_array(),
                Some("historical") => payload(seed).get("bodies").and_then(Value::as_array),
                _ => None,
            }
            .filter(|ids| !ids.is_empty() && ids.iter().all(Value::is_string))
            .ok_or("which bodies it repeats is not known yet")?;
            let result = match seeds.get("join") {
                None | Some(Value::Null) => "not_stated",
                Some(Value::Bool(true)) => "merged_with_seed",
                Some(Value::Bool(false)) => "new_bodies",
                Some(_) => return Err("whether the copies merge is not described yet".to_owned()),
            };
            (json!({"kind": "bodies", "bodies": ids}), result)
        }
        Some("faces") => (
            json!({"kind": "faces", "faces": faces(source, id, seeds)?}),
            "faces_repeated_on_body",
        ),
        _ => return Err("what it repeats is not stated".to_owned()),
    };
    out.insert("repeats".into(), repeated);
    out.insert("result".into(), json!(result));
    Ok(())
}

/// The faces a pattern repeats, as faces of the shape stored just before the step.
fn faces(source: &Source<'_>, id: &str, seeds: &Value) -> Result<Vec<Value>, String> {
    // The selection sits in the seeds, or under `faces`.
    let selection = seeds
        .get("faces")
        .filter(|v| v.is_object())
        .unwrap_or(seeds);
    ops::refuse_stated(selection, &["kind", "at", "picks"], &[])?;
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input") {
        return Err("its faces are read in a state other than its input".to_owned());
    }
    let named = selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .filter(|picks| {
            !picks.is_empty()
                && selection.pointer("/picks/kind").and_then(Value::as_str) == Some("named")
        })
        .ok_or("its faces are not named picks")?;
    let state = picks::state_before(source, id)
        .ok_or("the shape before it is not stored, so its faces cannot be found")?;
    let known = state
        .get("faces")
        .and_then(Value::as_array)
        .ok_or("the shape before it holds no faces")?;
    let mut ids = Vec::with_capacity(named.len());
    for pick in named {
        ops::refuse_stated(pick, &["target", "resolved"], &[])?;
        let identity = match pick.get("resolved").and_then(Value::as_array) {
            Some(resolved) => match resolved.as_slice() {
                [only] => only,
                _ => return Err("one of its faces resolves to more than one face".to_owned()),
            },
            None => pick.get("target").ok_or("one of its faces is not named")?,
        };
        let face = payload(identity)
            .as_str()
            .filter(|face| kind(identity) == Some("face") && !face.is_empty())
            .filter(|face| known.iter().any(|known| known.as_str() == Some(*face)))
            .ok_or("one of its faces is not a face of the shape before it")?;
        ids.push(face);
    }
    let state_id = text(state, "id").ok_or("the shape before it has no id")?;
    let historical = json!({"kind": "historical", "value": {"state": state_id, "faces": ids}});
    Ok(picks::of_row(source, id, &historical, "face"))
}

/// A count of instances that keeps its parameter. `n` is the number the step uses.
fn count_of(source: &Source<'_>, stated: Option<&Value>, n: u64) -> Result<Value, String> {
    let mut count = source.stated(stated, "mm")?;
    if let Some(fields) = count.as_object_mut() {
        fields.remove("unit");
        fields.insert("value".into(), json!(n));
    }
    Ok(count)
}

/// A run's spacing in one stated form, and its count. A count that the design derives, or does
/// not state, has no parameter.
fn spacing(
    source: &Source<'_>,
    spacing: Option<&Value>,
    unit: &str,
    n: u64,
) -> Result<(Value, Value), String> {
    let spacing = spacing.ok_or("its run states no spacing")?;
    let body = payload(spacing);
    let size = |key: &str| source.stated(body.get(key), unit);
    let plain = json!({"value": n});
    Ok(match kind(spacing) {
        Some("pitch") => (
            json!({"kind": "pitch", "pitch": size("pitch")?}),
            count_of(source, body.get("count"), n)?,
        ),
        Some("span") => (
            json!({"kind": "span", "span": size("span")?}),
            count_of(source, body.get("count"), n)?,
        ),
        Some("pitch_span") => (
            json!({"kind": "pitch_and_span", "pitch": size("pitch")?, "span": size("span")?}),
            plain,
        ),
        Some("fit") => (
            json!({"kind": "full_turn"}),
            count_of(source, body.get("count"), n)?,
        ),
        Some("list") => {
            let gaps = body
                .as_array()
                .ok_or("its neighbor spacings are malformed")?
                .iter()
                .map(|gap| source.stated(Some(gap), unit))
                .collect::<Result<Vec<_>, _>>()?;
            (json!({"kind": "gaps", "gaps": gaps}), plain)
        }
        _ => return Err("its spacing is stated in a form that is not described yet".to_owned()),
    })
}

/// One run of a linear layout. Returns the run and its count.
fn linear_run(
    source: &Source<'_>,
    stated: Option<&Value>,
    row: &Value,
    n: u64,
) -> Result<Value, String> {
    let stated = stated.ok_or("its run is not stated")?;
    let symmetric = row.get("symmetric").and_then(Value::as_bool) == Some(true);
    if symmetric && n & 1 == 0 {
        return Err(
            "a symmetric run of an even count has no instance at the original \
            position, which is not described yet"
                .to_owned(),
        );
    }
    let (spacing, count) = spacing(source, stated.pointer("/run/spacing"), "mm", n)?;
    let mut out = Map::new();
    out.insert(
        "direction".into(),
        json!(direction_of(row, "direction", "direction")?),
    );
    out.insert("count".into(), count);
    out.insert("spacing".into(), spacing);
    if symmetric {
        out.insert("symmetric".into(), json!(true));
    }
    Ok(Value::Object(out))
}

fn linear(source: &Source<'_>, pattern: &Value, layout: &Value) -> Result<Value, String> {
    let stated = payload(layout);
    let first_count = if kind(pattern) == Some("linear_offsets") {
        pattern
            .get("offsets")
            .and_then(Value::as_array)
            .and_then(|offsets| u64::try_from(offsets.len()).ok())
    } else {
        pattern.get("count").and_then(Value::as_u64)
    }
    .ok_or("its first run has no count")?;
    let mut counts = vec![first_count];
    let mut runs = vec![linear_run(
        source,
        stated.get("first"),
        pattern,
        first_count,
    )?];
    let mut symmetric = pattern.get("symmetric").is_some();
    if let Some(second) = pattern.get("second") {
        let n = second
            .get("count")
            .and_then(Value::as_u64)
            .ok_or("its second run has no count")?;
        symmetric |= second.get("symmetric").is_some();
        counts.push(n);
        runs.push(linear_run(source, stated.get("second"), second, n)?);
    }
    let mut out = Map::new();
    out.insert("kind".into(), json!("linear"));
    if runs.len() > 1 {
        // Every step of the first run, with every step of the second.
        out.insert("combine".into(), json!("every_pair"));
    }
    out.insert("runs".into(), Value::Array(runs));
    if let Some(omitted) = pattern.get("omitted_instances") {
        out.insert("skipped".into(), skipped(omitted, &counts, symmetric)?);
    }
    Ok(Value::Object(out))
}

/// The instances the design leaves out. Each is named by its step count along every run from
/// the seed, which is `[0]` or `[0, 0]`.
fn skipped(omitted: &Value, counts: &[u64], symmetric: bool) -> Result<Value, String> {
    if symmetric {
        return Err(
            "it skips instances of a symmetric run, whose numbering is not described yet"
                .to_owned(),
        );
    }
    let list = omitted
        .as_array()
        .ok_or("its skipped instances are malformed")?;
    let mut out = Vec::with_capacity(list.len());
    for index in list {
        let steps = index
            .as_array()
            .filter(|steps| steps.len() == counts.len())
            .ok_or("one of its skipped instances is not numbered along every run")?;
        let mut named = Vec::with_capacity(steps.len());
        for (step, count) in steps.iter().zip(counts) {
            let step = step
                .as_u64()
                .filter(|step| step < count)
                .ok_or("one of its skipped instances lies outside its runs")?;
            named.push(step);
        }
        out.push(named);
    }
    Ok(json!(out))
}

fn circular(source: &Source<'_>, pattern: &Value, layout: &Value) -> Result<Value, String> {
    let stated = payload(layout);
    let n = if kind(pattern) == Some("circular_angles") {
        pattern
            .get("angles")
            .and_then(Value::as_array)
            .and_then(|angles| u64::try_from(angles.len()).ok())
    } else {
        pattern.get("count").and_then(Value::as_u64)
    }
    .ok_or("its angular run has no count")?;
    let (spacing, count) = spacing(source, stated.pointer("/angular/spacing"), "rad", n)?;
    let orientation = match stated.get("orientation").and_then(kind) {
        Some("follow") => "turns_with_axis",
        _ => "not_stated",
    };
    Ok(json!({
        "kind": "circular",
        "axis": {"through": point_of(pattern, "axis_origin", "axis")?,
            "direction": direction_of(pattern, "axis_dir", "axis")?},
        "count": count,
        "spacing": spacing,
        "orientation": orientation
    }))
}

fn path(source: &Source<'_>, pattern: &Value, layout: &Value) -> Result<Value, String> {
    let stated = payload(layout);
    let n = pattern
        .get("count")
        .and_then(Value::as_u64)
        .ok_or("its run has no count")?;
    let (spacing, count) = spacing(source, stated.pointer("/run/spacing"), "mm", n)?;
    let along = pattern.get("path").ok_or("its path is not stated")?;
    // The curves of a path are in path order. One curve, or a whole sketch, has no order to read.
    let ordered = kind(along) == Some("sketch_curves")
        && payload(along)
            .get("curves")
            .and_then(Value::as_array)
            .is_some_and(|curves| curves.len() > 1);
    let sketch = match kind(along) {
        Some("sketch") => payload(along).as_str(),
        _ => text(payload(along), "sketch"),
    };
    spatial::refuse(source, sketch, "a path")?;
    let along = match kind(along) {
        Some("sketch") => {
            json!({"kind": "sketch", "sketch": payload(along)})
        }
        Some("sketch_curves") => {
            let value = payload(along);
            json!({"kind": "curves", "sketch": value.get("sketch"),
                "curves": value.get("curves")})
        }
        _ => return Err("its path is not a sketch or curves of one".to_owned()),
    };
    let orientation = match stated.get("orientation").and_then(kind) {
        Some("fixed") => "fixed",
        _ => "not_stated",
    };
    Ok(json!({
        "kind": "path",
        "path": along,
        "count": count,
        "spacing": spacing,
        "measured": "arc_length_from_seed",
        "path_direction": if ordered { "as_listed" } else { "not_stated" },
        "orientation": orientation
    }))
}

fn mirror(
    source: &Source<'_>,
    pattern: &Value,
    layout: &Value,
    out: &mut Map<String, Value>,
) -> Result<(), String> {
    out.insert(
        "plane".into(),
        json!({"through": point_of(pattern, "plane_origin", "mirror plane")?,
            "normal": direction_of(pattern, "plane_normal", "mirror plane")?}),
    );
    if let Some(tolerance) = payload(layout)
        .get("stitch_tolerance")
        .filter(|tolerance| ops::stated(tolerance))
    {
        out.insert(
            "stitch_tolerance".into(),
            source.stated(Some(tolerance), "mm")?,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use serde_json::{json, Value};

    use crate::design_history::tests::{
        blind, design_with_parameters, extrude, feature, feature_id, new_body, sketch_id,
        square_sketch,
    };
    use crate::Report;

    fn lit(value: f64) -> Value {
        json!({"kind": "literal", "value": value})
    }

    fn whole(count: u32) -> Value {
        json!({"kind": "literal", "value": count})
    }

    fn xyz(v: [f64; 3]) -> Value {
        json!({"x": v[0], "y": v[1], "z": v[2]})
    }

    fn construction(resolved: Value) -> Value {
        json!({"inputs": [], "after": [], "resolved_in": {}, "resolved": resolved})
    }

    fn pitch(count: Value, pitch: Value) -> Value {
        json!({"kind": "pitch", "value": {"count": count, "pitch": pitch}})
    }

    fn run(spacing: Value) -> Value {
        json!({"spacing": spacing, "increments": []})
    }

    fn linear_run(v: [f64; 3], spacing: Value) -> Value {
        json!({"direction": construction(xyz(v)), "run": run(spacing)})
    }

    fn seeds(ids: &[u32]) -> Value {
        let picks: Vec<Value> = ids
            .iter()
            .map(|n| json!({"target": {"kind": "feature_result", "value": feature_id(*n)}}))
            .collect();
        json!({"kind": "features", "features": {"at": {"kind": "input"},
            "picks": {"kind": "named", "value": picks}}})
    }

    fn pattern(seeds: Value, layout: Value) -> Value {
        json!({"kind": "pattern", "value": {"seeds": seeds, "layout": layout,
            "instances": {"kind": "implicit", "value": []},
            "native_options": {}, "source_settings": {}}})
    }

    fn parameter() -> Value {
        json!({"id": "test:design:parameter#1", "scope": "test:design:product-definition#1",
            "name": "Gap", "kind": {"kind": "quantity",
                "value": {"length": 1, "mass": 0, "angle": 0, "time": 0}},
            "unit": [{"symbol": "mm", "power": 1}], "definition": {"kind": "driven"},
            "value": {"kind": "number", "value": 12.0},
            "native_options": {}, "source_settings": {}})
    }

    /// The operation of the pattern step (feature 2) after a block (feature 1).
    fn described(operation: Value) -> Value {
        let ir = design_with_parameters(
            vec![
                feature(1, "Block", extrude(1, Some(blind(5.0)), new_body())),
                feature(2, "Pattern", operation),
            ],
            vec![square_sketch(1, 1), square_sketch(2, 1)],
            None,
            vec![parameter()],
        );
        let history = super::super::history(&ir, "test", "test", &Report::default());
        history["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|step| step["id"] == feature_id(2))
            .unwrap()["operation"]
            .clone()
    }

    fn of(layout: Value) -> Value {
        described(pattern(seeds(&[1]), layout))
    }

    #[test]
    fn a_two_way_linear_pattern_states_both_runs() {
        let layout = json!({"kind": "linear", "value": {
            "first": linear_run([1.0, 0.0, 0.0], pitch(whole(3), lit(20.0))),
            "second": linear_run([0.0, 1.0, 0.0], pitch(whole(2), lit(15.0)))}});
        let step = of(layout);
        assert_eq!(step["kind"], "pattern");
        assert_eq!(
            step["repeats"],
            json!({"kind": "steps", "steps": [feature_id(1)]})
        );
        assert_eq!(step["copies"], "not_stated");
        assert_eq!(step["result"], "as_seed_steps");
        assert_eq!(step["count_includes_original"], true);
        let layout = &step["layout"];
        assert_eq!(layout["combine"], "every_pair");
        assert_eq!(layout["runs"][0]["direction"], json!([1.0, 0.0, 0.0]));
        assert_eq!(layout["runs"][0]["count"], json!({"value": 3}));
        assert_eq!(
            layout["runs"][0]["spacing"],
            json!({"kind": "pitch", "pitch": {"value": 20.0, "unit": "mm"}})
        );
        assert_eq!(layout["runs"][1]["direction"], json!([0.0, 1.0, 0.0]));
        assert_eq!(layout["runs"][1]["count"], json!({"value": 2}));
    }

    #[test]
    fn a_spacing_keeps_its_parameter_and_the_form_it_was_stated_in() {
        let bound = json!({"kind": "parameter", "value": "test:design:parameter#1"});
        let span = json!({"kind": "span", "value": {"count": whole(4), "span": bound}});
        let step = of(json!({"kind": "linear", "value": {
            "first": linear_run([0.0, 0.0, 1.0], span)}}));
        let layout = &step["layout"]["runs"][0];
        assert_eq!(layout["spacing"]["kind"], "span");
        assert_eq!(layout["spacing"]["span"]["value"], 12.0);
        assert_eq!(
            layout["spacing"]["span"]["parameter"],
            "test:design:parameter#1"
        );
        assert_eq!(layout["count"], json!({"value": 4}));
        assert!(step["layout"].get("combine").is_none());
        let both = json!({"kind": "pitch_span", "value": {"pitch": lit(5.0), "span": lit(20.0)}});
        let step = of(json!({"kind": "linear", "value": {
            "first": linear_run([1.0, 0.0, 0.0], both)}}));
        let run = &step["layout"]["runs"][0];
        assert_eq!(run["spacing"]["kind"], "pitch_and_span");
        assert_eq!(run["count"], json!({"value": 5}));
        let list = json!({"kind": "list", "value": [lit(4.0), lit(6.0)]});
        let step = of(json!({"kind": "linear", "value": {
            "first": linear_run([1.0, 0.0, 0.0], list)}}));
        let run = &step["layout"]["runs"][0];
        assert_eq!(run["spacing"]["kind"], "gaps");
        assert_eq!(run["spacing"]["gaps"][1]["value"], 6.0);
        assert_eq!(run["count"], json!({"value": 3}));
    }

    #[test]
    fn a_symmetric_run_is_centered_and_an_even_one_is_unread() {
        let symmetric = |count| {
            let mut first = linear_run([1.0, 0.0, 0.0], pitch(whole(count), lit(10.0)));
            first["run"]["sides"] = json!({"kind": "symmetric", "value": {"count": "total"}});
            of(json!({"kind": "linear", "value": {"first": first}}))
        };
        assert_eq!(symmetric(5)["layout"]["runs"][0]["symmetric"], true);
        let even = symmetric(4);
        assert_eq!(even["kind"], "unread");
        assert!(even["reason"].as_str().unwrap().contains("even count"));
    }

    #[test]
    fn skipped_instances_are_numbered_by_step_along_each_run() {
        let layout = json!({"kind": "linear", "value": {
            "first": linear_run([1.0, 0.0, 0.0], pitch(whole(3), lit(20.0))),
            "second": linear_run([0.0, 1.0, 0.0], pitch(whole(2), lit(15.0)))}});
        let mut operation = pattern(seeds(&[1]), layout);
        operation["value"]["instances"] = json!({"kind": "implicit", "value": [
            {"index": [1, 1], "change": {"kind": "skipped"}}]});
        assert_eq!(
            described(operation.clone())["layout"]["skipped"],
            json!([[1, 1]])
        );
        operation["value"]["instances"]["value"][0]["index"] = json!([5, 0]);
        assert_eq!(described(operation)["kind"], "unread");
    }

    #[test]
    fn a_circular_pattern_states_its_axis_and_angular_spacing() {
        let axis = construction(json!({"origin": xyz([1.0, 2.0, 0.0]),
            "direction": xyz([0.0, 0.0, 1.0])}));
        let circular = |spacing: Value| {
            json!({"kind": "circular", "value": {"axis": axis.clone(),
                "angular": run(spacing),
                "orientation": {"kind": "follow"}}})
        };
        let step = of(circular(
            json!({"kind": "fit", "value": {"count": whole(6)}}),
        ));
        let layout = &step["layout"];
        assert_eq!(layout["kind"], "circular");
        assert_eq!(layout["axis"]["through"], json!([1.0, 2.0, 0.0]));
        assert_eq!(layout["axis"]["direction"], json!([0.0, 0.0, 1.0]));
        assert_eq!(layout["count"], json!({"value": 6}));
        assert_eq!(layout["spacing"], json!({"kind": "full_turn"}));
        assert_eq!(layout["orientation"], "turns_with_axis");
        let step = of(circular(pitch(whole(4), lit(1.5))));
        assert_eq!(
            step["layout"]["spacing"],
            json!({"kind": "pitch", "pitch": {"value": 1.5, "unit": "rad"}})
        );
        assert_eq!(step["layout"]["count"], json!({"value": 4}));
    }

    #[test]
    fn a_path_pattern_names_its_path_and_the_arc_length_spacing() {
        let path = json!({"at": {"kind": "input"}, "picks": {"kind": "named",
            "value": [{"target": {"kind": "sketch", "value": sketch_id(2)}}]}});
        let step = of(json!({"kind": "path", "value": {"path": path,
            "run": run(pitch(whole(4), lit(12.0)))}}));
        let layout = &step["layout"];
        assert_eq!(layout["kind"], "path");
        assert_eq!(
            layout["path"],
            json!({"kind": "sketch", "sketch": sketch_id(2)})
        );
        assert_eq!(layout["measured"], "arc_length_from_seed");
        assert_eq!(layout["path_direction"], "not_stated");
        assert_eq!(layout["count"], json!({"value": 4}));
        assert_eq!(layout["spacing"]["pitch"]["value"], 12.0);
    }

    #[test]
    fn a_mirror_states_its_plane_and_what_it_does_to_bodies() {
        let plane = construction(json!({"origin": xyz([1.0, 2.0, 3.0]),
            "normal": xyz([1.0, 0.0, 0.0]), "x_axis": xyz([0.0, 1.0, 0.0])}));
        let step = of(json!({"kind": "mirror", "value": {"plane": plane}}));
        assert_eq!(step["kind"], "mirror");
        assert_eq!(step["plane"]["through"], json!([1.0, 2.0, 3.0]));
        assert_eq!(step["plane"]["normal"], json!([1.0, 0.0, 0.0]));
        assert!(step.get("layout").is_none());
        assert!(step.get("count_includes_original").is_none());
    }

    #[test]
    fn plain_copies_and_joined_body_copies_are_stated_when_the_design_does() {
        let plane = construction(json!({"origin": xyz([0.0; 3]),
            "normal": xyz([1.0, 0.0, 0.0]), "x_axis": xyz([0.0, 1.0, 0.0])}));
        let layout = json!({"kind": "mirror", "value": {"plane": plane}});
        let mut identical = seeds(&[1]);
        identical["method"] = json!({"kind": "identical"});
        assert_eq!(
            described(pattern(identical, layout.clone()))["copies"],
            "plain"
        );
        let mut adjust = seeds(&[1]);
        adjust["method"] = json!({"kind": "adjust", "value": {}});
        let step = described(pattern(adjust, layout.clone()));
        assert_eq!(step["kind"], "unread");
    }

    #[test]
    fn layouts_that_cannot_be_stated_exactly_stay_unread_with_a_reason() {
        let step = of(json!({"kind": "scale", "value": {"center": {"kind": "centroid"}}}));
        assert_eq!(step["kind"], "unread");
        assert!(step["reason"].as_str().unwrap().contains("scale"));
        let mut radial = json!({"kind": "circular", "value": {
            "axis": construction(json!({"origin": xyz([0.0; 3]), "direction": xyz([0.0, 0.0, 1.0])})),
            "angular": run(pitch(whole(4), lit(1.5)))}});
        radial["value"]["radial"] = run(pitch(whole(2), lit(5.0)));
        let step = of(radial);
        assert_eq!(step["kind"], "unread");
        assert!(step["reason"].as_str().unwrap().contains("radial"));
        let mut against = linear_run([1.0, 0.0, 0.0], pitch(whole(3), lit(5.0)));
        against["run"]["sides"] = json!({"kind": "against"});
        let step = of(json!({"kind": "linear", "value": {"first": against}}));
        assert_eq!(step["kind"], "unread");
    }

    #[test]
    fn a_pattern_of_unresolved_bodies_stays_unread() {
        let bodies = json!({"kind": "bodies", "bodies": {"at": {"kind": "input"},
            "picks": {"kind": "unread"}}});
        let layout = json!({"kind": "linear", "value": {
            "first": linear_run([1.0, 0.0, 0.0], pitch(whole(3), lit(20.0)))}});
        let step = described(pattern(bodies, layout));
        assert_eq!(step["kind"], "unread");
    }
}
