//! Patterns and mirrors: what a step repeats, where the copies go, and what happens to the
//! bodies.
//!
//! The projected row says that the design's layout was accepted and carries its resolved
//! directions, axes, and planes. Counts and spacings are read from the design itself, so each
//! one keeps the parameter behind it. A layout that cannot be stated exactly is `unread`.
//!
//! The projection refuses the layouts that SolidCraft has no form for. [`variant`] reads those from
//! the design. Each has a layout kind of its own, so a reader that only knows the plain ones takes
//! it as unread and never builds it with instances missing or misplaced.

use std::f64::consts::{PI, TAU};

use serde_json::{json, Map, Value};

use super::super::json::{kind, literal, payload, rows, text, vector};
use super::super::{ops, parameters, pattern, pick as pick_keys};
use super::geometry::{self, field3, number};
use super::{dress, faces as face_steps, loft, picks, spatial, Source};

/// The most instances of a run, and points or rows of a layout.
const MAX_INSTANCES: usize = 10_000;
/// The most stages of a composite layout.
const MAX_STAGES: usize = 100;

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
    ops::refuse_stated(selection, &["kind", "at", "picks", "native"], &[])?;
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
        ops::refuse_stated(pick, pick_keys::WITH_RESOLVED, &[])?;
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
        Some("span") => {
            let span = size("span")?;
            let count = count_of(source, body.get("count"), n)?;
            let turn = number(&span, "value").filter(|_| unit == "rad");
            // Over a full turn the last instance doesn't repeat the first.
            if turn.is_some_and(|angle| (angle - TAU).abs() <= 1e-9) {
                (json!({"kind": "full_turn"}), count)
            } else if turn.is_some_and(|angle| (angle + TAU).abs() <= 1e-9) {
                // A kind of its own: the steps count left-handed about the axis.
                (json!({"kind": "full_turn_backward"}), count)
            } else {
                (json!({"kind": "span", "span": span}), count)
            }
        }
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
    let sketch = match kind(along) {
        Some("sketch") => payload(along).as_str(),
        _ => text(payload(along), "sketch"),
    };
    spatial::refuse(source, sketch, "a path")?;
    let (along, direction) = match kind(along) {
        // A whole sketch has no order to read.
        Some("sketch") => (
            json!({"kind": "sketch", "sketch": payload(along)}),
            json!("not_stated"),
        ),
        Some("sketch_curves") => run_along(source, along)?,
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
        "path_direction": direction,
        "orientation": orientation
    }))
}

/// The curves that the copies follow, and which way they run, which a layout states beside its
/// path.
fn run_along(source: &Source<'_>, row: &Value) -> Result<(Value, Value), String> {
    let (mut along, _) = loft::path(source, "", row)?;
    let direction = along
        .as_object_mut()
        .and_then(|fields| fields.remove("path_direction"))
        .ok_or("its path is not known")?;
    Ok((along, direction))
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

/// Whether the design states the pattern in a way that the plain layouts can't say exactly.
pub(super) fn is_variant(source: &Source<'_>, raw: &Value) -> bool {
    if kind(raw) != Some("pattern") {
        return false;
    }
    let stated = payload(raw);
    let layout = stated.get("layout").unwrap_or(&Value::Null);
    let body = payload(layout);
    let skips = rows(stated.get("instances").unwrap_or(&Value::Null), "value")
        .next()
        .is_some();
    let run = |at: &str| body.pointer(at).filter(|run| !run.is_null());
    let turned = body.get("orientation").and_then(kind);
    if changes_sizes(stated, layout) {
        return true;
    }
    match kind(layout) {
        Some("composite" | "points" | "table" | "dimensions" | "scale") => true,
        Some("linear") => {
            let runs = [run("/first/run"), run("/second/run")];
            runs.iter()
                .flatten()
                .any(|run| uneven(run) || (symmetric(run) && (skips || !centered(source, run))))
                || body
                    .get("seed_only")
                    .and_then(literal)
                    .and_then(Value::as_bool)
                    == Some(true)
        }
        Some("circular") => {
            skips
                || turned == Some("fixed")
                || run("/angular").is_some_and(|run| uneven(run) || symmetric(run))
        }
        Some("path") => {
            // The projection has no row for a path in a 3D sketch either.
            in_3d_sketch(body)
                || skips
                || matches!(turned, Some("follow" | "frenet"))
                || run("/run").is_some_and(|run| uneven(run) || symmetric(run) || fitted(run))
        }
        _ => false,
    }
}

/// Whether the path of a layout is picked as curves of a 3D sketch.
fn in_3d_sketch(body: &Value) -> bool {
    body.pointer("/path/picks/value")
        .and_then(Value::as_array)
        .is_some_and(|picks| {
            picks.iter().any(|pick| {
                pick.pointer("/target/kind").and_then(Value::as_str)
                    == Some("spatial_sketch_entity")
            })
        })
}

/// The places of the runs in a layout.
fn runs_of(layout: &Value) -> &'static [&'static str] {
    match kind(layout) {
        Some("linear") => &["/value/first/run", "/value/second/run"],
        Some("circular") => &["/value/angular"],
        Some("path") => &["/value/run"],
        _ => &[],
    }
}

/// Whether some instances have other sizes than the original.
fn changes_sizes(stated: &Value, layout: &Value) -> bool {
    rows(stated.get("instances").unwrap_or(&Value::Null), "value")
        .any(|change| change.pointer("/change/kind").and_then(Value::as_str) == Some("varied"))
        || runs_of(layout).iter().any(|at| {
            layout
                .pointer(at)
                .and_then(|run| run.get("increments"))
                .is_some_and(ops::stated)
        })
}

/// Whether the original is not the first instance, or a run goes the other way as well.
fn uneven(run: &Value) -> bool {
    run.get("seed").is_some_and(|seed| !seed.is_null())
        || matches!(run.get("sides").and_then(kind), Some("against" | "reverse"))
}

fn symmetric(run: &Value) -> bool {
    run.get("sides").and_then(kind) == Some("symmetric")
}

/// Whether the instances are spread over the whole path or turn.
fn fitted(run: &Value) -> bool {
    run.get("spacing").and_then(kind) == Some("fit")
}

/// Whether a symmetric run is one the plain layout states: an odd total count at a stated pitch.
fn centered(source: &Source<'_>, run: &Value) -> bool {
    run.pointer("/sides/value/count").and_then(Value::as_str) == Some("total")
        && run.pointer("/spacing/kind").and_then(Value::as_str) == Some("pitch")
        && whole(source, run.pointer("/spacing/value/count")).is_ok_and(|n| n & 1 == 1)
}

/// The first and the last step of a coordinate, counted from the original.
type Reach = (i64, i64);

/// A pattern with a layout that the projection has no row for.
pub(super) fn variant(source: &Source<'_>, id: &str, raw: &Value) -> Result<Value, String> {
    face_steps::admitted(source, id)?;
    let stated = payload(raw);
    ops::refuse_stated(
        stated,
        &[
            "seeds",
            "layout",
            "instances",
            "native_options",
            "source_settings",
        ],
        &[],
    )?;
    face_steps::all_read(stated)?;
    let layout = stated.get("layout").ok_or("its layout is not stated")?;
    // The direction of a run or an axis is turned against what is picked below, and a mirror plane
    // is the same either way. What the flag would mean for another layout isn't known.
    if pattern::reverses_a_pick(raw, id)
        && !matches!(
            kind(layout),
            Some("linear" | "circular" | "mirror" | "composite")
        )
    {
        return Err(
            "a direction of it runs against what is picked for it, which is not \
            described yet"
                .to_owned(),
        );
    }
    let (seeds, _) = pattern::seeds(stated.get("seeds"), id, source.plan)?;
    let mut out = Map::new();
    out.insert("kind".into(), json!("pattern"));
    repeats(source, id, &json!({"seeds": seeds}), stated, &mut out)?;
    let (layout, along) = sizes_along(source, layout)?;
    let (mut layout, reach) = variant_layout(source, id, &layout)?;
    if !out
        .get("repeats")
        .is_some_and(|repeats| kind(repeats) == Some("steps"))
        && stages_of(&layout).any(|stage| {
            stage.pointer("/center/kind").and_then(Value::as_str) == Some("first_step_centroid")
        })
    {
        return Err("it scales copies about the middle of a step, but repeats no steps".to_owned());
    }
    let Changes { skipped, sizes } = changes(source, stated.get("instances"), &reach)?;
    let resized =
        kind(&layout) == Some("dimension_steps") || !(along.is_empty() && sizes.is_empty());
    if resized {
        has_sizes(out.get("repeats"))?;
    }
    let scales =
        stages_of(&layout).any(|stage| matches!(kind(stage), Some("scaled" | "scaled_slices")));
    if resized || scales {
        // A size the reader left out would be missing from the copies without a word.
        face_steps::whole(source, id)?;
    }
    if !(skipped.is_empty() && sizes.is_empty())
        && stages_of(&layout).any(|stage| kind(stage) == Some("scaled_slices"))
    {
        return Err(
            "it changes single instances of a pattern that scales its copies in groups, which is \
            not described yet"
                .to_owned(),
        );
    }
    if let (false, Some(fields)) = (skipped.is_empty(), layout.as_object_mut()) {
        fields.insert("skipped".into(), json!(skipped));
    }
    if !(along.is_empty() && sizes.is_empty()) {
        // Around the layout, so a reader that doesn't know it can't build equal copies.
        layout = json!({"kind": "varied", "layout": layout, "along_runs": along,
            "instances": sizes});
    }
    out.insert("layout".into(), layout);
    out.insert("count_includes_original".into(), json!(true));
    if let Some(names) = loft::source_options(stated) {
        out.insert("source_options".into(), json!(names));
    }
    Ok(Value::Object(out))
}

/// Refuses other sizes for copies of bodies and faces, which are repeated as they are.
fn has_sizes(repeats: Option<&Value>) -> Result<(), String> {
    if repeats.and_then(kind) == Some("steps") {
        Ok(())
    } else {
        Err("it changes sizes of what it repeats, but repeats no steps that have them".to_owned())
    }
}

/// The stages of a layout, or the layout itself.
fn stages_of(layout: &Value) -> impl Iterator<Item = &Value> {
    let one = layout.get("stages").is_none().then_some(layout);
    rows(layout, "stages").chain(one)
}

/// The layout without the sizes that change along its runs, and those sizes. A size at step k of
/// the run is the original's plus k times `per_step`.
fn sizes_along(source: &Source<'_>, layout: &Value) -> Result<(Value, Vec<Value>), String> {
    let mut plain = layout.clone();
    let mut out = Vec::new();
    for (at, place) in runs_of(layout).iter().enumerate() {
        let Some(fields) = plain.pointer_mut(place).and_then(Value::as_object_mut) else {
            continue;
        };
        let Some(changes) = fields.insert("increments".into(), json!([])) else {
            continue;
        };
        for change in changes.as_array().into_iter().flatten() {
            let (parameter, value) = increment(source, change)?;
            out.push(json!({"run": at, "parameter": parameter, "per_step": value}));
        }
        if out.len() > MAX_INSTANCES {
            return Err("it changes too many sizes along its runs".to_owned());
        }
    }
    Ok((plain, out))
}

/// A size of the original that changes along a run, and how much it changes with each step.
fn increment<'a>(source: &Source<'_>, change: &'a Value) -> Result<(&'a str, Value), String> {
    ops::refuse_stated(change, &["parameter", "step"], &[])?;
    let parameter = text(change, "parameter")
        .ok_or("which of the original's sizes changes along its run is not stated")?;
    let step = change
        .get("step")
        .ok_or("how much a size changes along its run is not stated")?;
    let value = scalar(source, step)?
        .ok_or("a size that changes along its run is neither a length nor an angle")?;
    Ok((parameter, value))
}

/// A length or an angle, `None` for a value of another kind.
fn scalar(source: &Source<'_>, value: &Value) -> Result<Option<Value>, String> {
    match kind(value) {
        Some("length") => source.stated(Some(payload(value)), "mm").map(Some),
        Some("angle") => source.stated(Some(payload(value)), "rad").map(Some),
        _ => Ok(None),
    }
}

/// What the design changes about single instances.
struct Changes {
    /// The ones it leaves out, each by its signed steps from the original.
    skipped: Vec<Vec<i64>>,
    /// The ones with sizes of their own.
    sizes: Vec<Value>,
}

fn changes(
    source: &Source<'_>,
    instances: Option<&Value>,
    reach: &[Reach],
) -> Result<Changes, String> {
    let mut out = Changes {
        skipped: Vec::new(),
        sizes: Vec::new(),
    };
    let Some(instances) = instances.filter(|v| !v.is_null()) else {
        return Ok(out);
    };
    if kind(instances) != Some("implicit") {
        return Err("its instances are steps of their own, which is not described yet".to_owned());
    }
    for change in rows(instances, "value") {
        let index = rows(change, "index")
            .map(Value::as_i64)
            .collect::<Option<Vec<i64>>>()
            .filter(|index| {
                index.len() == reach.len()
                    && index
                        .iter()
                        .zip(reach)
                        .all(|(step, (from, to))| from <= step && step <= to)
            });
        let what = change.get("change").unwrap_or(&Value::Null);
        match kind(what) {
            Some("skipped") => out
                .skipped
                .push(index.ok_or("one of its skipped instances lies outside its layout")?),
            Some("varied") => {
                let index =
                    index.ok_or("an instance with sizes of its own lies outside its layout")?;
                if index.iter().all(|step| *step == 0) {
                    return Err(
                        "it gives the original itself other sizes, which is not described yet"
                            .to_owned(),
                    );
                }
                let values = what
                    .get("parameters")
                    .and_then(Value::as_object)
                    .filter(|sizes| !sizes.is_empty() && sizes.len() <= MAX_INSTANCES)
                    .ok_or("the sizes of one of its instances are not stated")?
                    .iter()
                    .map(|(id, expression)| {
                        let (value, unit) = parameters::in_place_of(source.design, id, expression)?;
                        let mut size = json!({"value": value});
                        if let (Some(unit), Some(fields)) = (unit, size.as_object_mut()) {
                            fields.insert("unit".into(), json!(unit));
                        }
                        Ok(json!({"parameter": id, "value": size}))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                out.sizes.push(json!({"instance": index, "values": values}));
            }
            _ => return Err("a change of one of its instances is not known".to_owned()),
        }
    }
    Ok(out)
}

/// A layout read from the design, with the reach of each coordinate its instances are named by.
fn variant_layout(
    source: &Source<'_>,
    id: &str,
    layout: &Value,
) -> Result<(Value, Vec<Reach>), String> {
    let body = payload(layout);
    match kind(layout) {
        Some("linear") => linear_arms(source, id, body),
        Some("circular") => circular_arms(source, id, body),
        Some("path") => path_arms(source, body),
        Some("points") => points(source, body),
        Some("table") => table(source, body),
        Some("dimensions") => dimensions(source, body),
        Some("scale") => {
            let (out, last) = scaled(source, body, "scaled")?;
            Ok((out, vec![(0, last)]))
        }
        Some("mirror") => {
            ops::refuse_stated(body, &["plane", "stitch_tolerance", "native"], &[])?;
            let plane = face_steps::resolved(body.get("plane"), "its mirror plane")?;
            let mut out = Map::new();
            out.insert("kind".into(), json!("mirror"));
            let row = json!({"plane_origin": plane.get("origin"),
                "plane_normal": plane.get("normal")});
            mirror(source, &row, layout, &mut out)?;
            Ok((Value::Object(out), vec![(0, 1)]))
        }
        Some("composite") => {
            let listed = body
                .as_array()
                .filter(|stages| !stages.is_empty() && stages.len() <= MAX_STAGES)
                .ok_or("its stages are not stated")?;
            let mut stages = Vec::with_capacity(listed.len());
            let mut reach = Vec::new();
            for stage in listed {
                if kind(stage) == Some("scale") && !stages.is_empty() {
                    let (stage, last) = scaled(source, payload(stage), "scaled_slices")?;
                    in_equal_slices(&reach, last + 1)?;
                    stages.push(stage);
                    reach.push((0, last));
                    continue;
                }
                if !matches!(
                    kind(stage),
                    Some("linear" | "circular" | "mirror" | "scale")
                ) {
                    return Err(format!(
                        "one of its stages has a {} layout, which has no description in dutchman.history/1 yet",
                        kind(stage).unwrap_or("missing")
                    ));
                }
                let (stage, steps) = variant_layout(source, id, stage)?;
                stages.push(stage);
                reach.extend(steps);
            }
            Ok((json!({"kind": "stages", "stages": stages}), reach))
        }
        _ => Err("its layout is not known".to_owned()),
    }
}

/// Copies scaled about a point, and the step of the last one. The design scales instance i of
/// `count` by 1 + i (factor - 1) / (count - 1) (cadmpeg's cadir-v11 document, section 6.5).
fn scaled(source: &Source<'_>, body: &Value, name: &str) -> Result<(Value, i64), String> {
    ops::refuse_stated(body, &["factor", "count", "center"], &[])?;
    let mut factor = source
        .stated(body.get("factor"), "mm")
        .map_err(|_| "the size its scaled copies end at is not stated")?;
    if number(&factor, "value").is_none_or(|factor| factor <= 0.0) {
        return Err("the scale of its last copy is not a positive number".to_owned());
    }
    if let Some(fields) = factor.as_object_mut() {
        fields.remove("unit");
    }
    let n = whole(source, body.get("count"))
        .ok()
        .filter(|n| *n >= 2)
        .ok_or("the number of its scaled copies is not stated or is less than two")?;
    let count = u64::try_from(n).map_err(|_| "the number of its scaled copies is not usable")?;
    let center = body
        .get("center")
        .ok_or("the point its copies are scaled about is not stated")?;
    let center = match kind(center) {
        // The design means the solid that the first repeated step adds or takes away.
        Some("centroid") => json!({"kind": "first_step_centroid"}),
        Some("point") => {
            let what = "the point its copies are scaled about";
            let point = vector(face_steps::resolved(Some(center), what)?)
                .ok_or_else(|| format!("{what} is not usable"))?;
            json!({"kind": "point", "at": point})
        }
        _ => return Err("the point its copies are scaled about is not known".to_owned()),
    };
    Ok((
        json!({"kind": name, "factor": factor,
            "count": count_of(source, body.get("count"), count)?, "center": center}),
        n - 1,
    ))
}

/// Refuses a later scale stage unless the instances before it have one certain order and split
/// into `slices` groups of equal size.
fn in_equal_slices(reach: &[Reach], slices: i64) -> Result<(), String> {
    let [(0, last)] = reach else {
        return Err(
            "it scales copies in groups, and the order of the copies made before that is not \
            stated"
                .to_owned(),
        );
    };
    if (last + 1) % slices == 0 {
        Ok(())
    } else {
        Err("it scales copies in groups that do not come out equal".to_owned())
    }
}

/// A whole number the design states.
fn whole(source: &Source<'_>, stated: Option<&Value>) -> Result<i64, String> {
    source
        .stated(stated, "mm")
        .ok()
        .and_then(|stated| number(&stated, "value"))
        .filter(|n| *n >= 0.0 && *n <= MAX_INSTANCES as f64 && (n - n.round()).abs() <= 1e-9)
        .map(|n| n.round() as i64)
        .ok_or_else(|| "a count of its run is not stated or is out of range".to_owned())
}

/// The number of instances a spacing states, the original included.
fn instances(source: &Source<'_>, spacing: &Value, unit: &str) -> Result<i64, String> {
    let body = payload(spacing);
    let size = |key: &str| {
        source
            .stated(body.get(key), unit)
            .ok()
            .and_then(|size| number(&size, "value"))
    };
    let count = match kind(spacing) {
        Some("pitch" | "span") => whole(source, body.get("count"))?,
        // Only a circle has a turn to fill. Whether a path is closed isn't stated here.
        Some("fit") if unit == "rad" => whole(source, body.get("count"))?,
        Some("fit") => {
            return Err("its run is fitted over the whole path, which is not described yet".into())
        }
        Some("pitch_span") => size("span")
            .zip(size("pitch"))
            .map(|(span, pitch)| span / pitch + 1.0)
            .filter(|n| *n >= 1.0 && *n <= MAX_INSTANCES as f64 && (n - n.round()).abs() <= 1e-9)
            .map(|n| n.round() as i64)
            .ok_or("its span is not a whole number of spacings")?,
        Some("list") => body
            .as_array()
            .filter(|gaps| gaps.len() < MAX_INSTANCES)
            .and_then(|gaps| i64::try_from(gaps.len()).ok())
            .map(|gaps| gaps + 1)
            .ok_or("its neighbor spacings are malformed")?,
        _ => return Err("its spacing is stated in a form that is not described yet".to_owned()),
    };
    if count < 1 || (count < 2 && kind(spacing) == Some("span")) {
        return Err("its run has too few instances for its spacing".to_owned());
    }
    Ok(count)
}

/// One arm of a run: its instances stand at the whole steps `reach` from the original.
fn arm(
    source: &Source<'_>,
    stated: &Value,
    unit: &str,
    reach: Reach,
) -> Result<Map<String, Value>, String> {
    let (from, to) = reach;
    let n = u64::try_from(to - from + 1).map_err(|_| "its run has no instances")?;
    let (spacing, count) = spacing(source, Some(stated), unit, n)?;
    let mut out = Map::new();
    out.insert("from".into(), json!(from));
    out.insert("to".into(), json!(to));
    out.insert("count".into(), count);
    out.insert("spacing".into(), spacing);
    Ok(out)
}

/// The arms of a run, and how far they reach together.
fn arms(source: &Source<'_>, run: Option<&Value>, unit: &str) -> Result<(Value, Reach), String> {
    let run = run.ok_or("its run is not stated")?;
    ops::refuse_stated(
        run,
        &["spacing", "sides", "seed", "native"],
        &[("increments", "changes of the original's sizes along a run")],
    )?;
    let spacing = run.get("spacing").ok_or("its run states no spacing")?;
    let last = instances(source, spacing, unit)? - 1;
    let seed = match run.get("seed").filter(|seed| !seed.is_null()) {
        None => None,
        Some(seed) => Some(whole(source, Some(seed))?),
    };
    if seed.is_some_and(|seed| seed > last) {
        return Err("its original lies outside its run".to_owned());
    }
    let sides = run.get("sides").filter(|sides| !sides.is_null());
    let listed = kind(spacing) == Some("list");
    let side = match sides {
        None => "one",
        Some(sides) => kind(sides).unwrap_or_default(),
    };
    // A list is in order along the run. The order on the other side isn't stated.
    if listed && side != "one" {
        return Err("its run lists the spacing of a second side, whose order is not stated".into());
    }
    if seed.is_some() && matches!(side, "symmetric" | "reverse") {
        return Err("its run goes both ways and also moves the original along it".to_owned());
    }
    let at = seed.unwrap_or(0);
    match side {
        "one" | "against" => {
            let reach = if side == "one" {
                (-at, last - at)
            } else {
                (at - last, at)
            };
            Ok((json!([arm(source, spacing, unit, reach)?]), reach))
        }
        "symmetric" => {
            let (arm, reach) = both_ways(source, spacing, unit, sides, last)?;
            Ok((json!([arm]), reach))
        }
        "reverse" => {
            let other = sides.map(payload).ok_or("its second arm is not stated")?;
            if matches!(kind(other), Some("list" | "fit")) || kind(spacing) == Some("fit") {
                return Err("the spacing of its second arm is not described yet".to_owned());
            }
            let back = instances(source, other, unit)? - 1;
            Ok((
                json!([
                    arm(source, spacing, unit, (0, last))?,
                    arm(source, other, unit, (-back, 0))?
                ]),
                (-back, last),
            ))
        }
        _ => Err("where its run places its instances is not known".to_owned()),
    }
}

/// A run mirrored onto its other side. `last` is one less than the count the spacing states.
fn both_ways(
    source: &Source<'_>,
    stated: &Value,
    unit: &str,
    sides: Option<&Value>,
    last: i64,
) -> Result<(Map<String, Value>, Reach), String> {
    let measure = |key: &str| {
        sides
            .map(payload)
            .and_then(|sides| sides.get(key))
            .and_then(Value::as_str)
    };
    let form = kind(stated);
    let distance = matches!(form, Some("span" | "pitch_span"));
    let per_side = if form == Some("pitch_span") {
        // The count follows from the distance, so it is per side when the distance is.
        measure("extent")
    } else {
        measure("count")
    };
    let (from, to) =
        match per_side {
            Some("per_side") if form != Some("fit") => (-last, last),
            // The one without a partner lies along the run.
            Some("total") => (-(last / 2), last - last / 2),
            Some("per_side") => return Err("how its run fills the turn is not known".to_owned()),
            _ => return Err(
                "whether the count of its symmetric run is for one side or for both is not stated"
                    .to_owned(),
            ),
        };
    let mut out = arm(source, stated, unit, (from, to))?;
    if per_side == Some("per_side") {
        // The stated count is not the count of the arm, so its parameter isn't either.
        let total = out.insert("count".into(), json!({"value": to - from + 1}));
        if let (Some(mut each), true) = (total, form != Some("pitch_span")) {
            if let Some(fields) = each.as_object_mut() {
                fields.insert("value".into(), json!(last + 1));
            }
            out.insert("count_per_side".into(), each);
        }
    }
    if distance {
        match measure("extent") {
            Some("total") => {}
            Some("per_side") => {
                if from != -to {
                    return Err("the distance of its symmetric run is for one side, and the sides differ".into());
                }
                let body = payload(stated);
                let span = source.stated(body.get("span"), unit)?;
                if unit == "rad" && number(&span, "value").is_none_or(|a| a.abs() >= PI - 1e-9) {
                    return Err("the two sides of its run meet around the axis, which is not described yet".into());
                }
                let mut each = json!({"kind": "span_per_side", "span": span});
                if let (Some("pitch_span"), Some(fields)) = (form, each.as_object_mut()) {
                    fields.insert("pitch".into(), source.stated(body.get("pitch"), unit)?);
                }
                out.insert("spacing".into(), each);
            }
            _ => {
                return Err(
                    "whether the distance of its symmetric run is for one side or for both is not stated"
                        .to_owned(),
                )
            }
        }
    }
    Ok((out, (from, to)))
}

fn linear_arms(source: &Source<'_>, id: &str, body: &Value) -> Result<(Value, Vec<Reach>), String> {
    ops::refuse_stated(body, &["first", "second", "seed_only", "native"], &[])?;
    let mut runs = Vec::new();
    let mut reach = Vec::new();
    for key in ["first", "second"] {
        let Some(run) = body.get(key).filter(|run| !run.is_null()) else {
            continue;
        };
        ops::refuse_stated(run, &["direction", "run", "native"], &[])?;
        let stated = run.get("direction");
        let direction = if stated.is_some_and(|d| d.get("resolved").is_none()) {
            stated.and_then(pattern::stated_direction)
        } else {
            vector(face_steps::resolved(stated, "the direction of its run")?)
                .map(|stored| pattern::turned(stated, stored, id, source.plan))
                .transpose()?
        }
        .and_then(unit)
        .ok_or("the direction of its run is not resolved")?;
        let (arms, steps) = arms(source, run.get("run"), "mm")?;
        runs.push(json!({"direction": direction, "arms": arms}));
        reach.push(steps);
    }
    if runs.is_empty() {
        return Err("its first run is not stated".to_owned());
    }
    let only = match body.get("seed_only").filter(|flag| !flag.is_null()) {
        None => false,
        Some(flag) => literal(flag)
            .and_then(Value::as_bool)
            .ok_or("whether its second run repeats only the original is bound to a parameter")?,
    };
    let mut out = json!({"kind": "linear_arms", "runs": runs});
    if let (true, Some(fields)) = (reach.len() > 1, out.as_object_mut()) {
        let combine = if only {
            "one_run_at_a_time"
        } else {
            "every_pair"
        };
        fields.insert("combine".into(), json!(combine));
    }
    Ok((out, reach))
}

fn circular_arms(
    source: &Source<'_>,
    id: &str,
    body: &Value,
) -> Result<(Value, Vec<Reach>), String> {
    ops::refuse_stated(
        body,
        &["axis", "angular", "orientation", "native"],
        &[("radial", "a radial run")],
    )?;
    let axis = face_steps::resolved(body.get("axis"), "its axis")?;
    let direction = pattern::turned(
        body.get("axis"),
        direction_of(axis, "direction", "axis")?,
        id,
        source.plan,
    )?;
    let (arms, reach) = arms(source, body.get("angular"), "rad")?;
    let mut out = json!({"kind": "circular_arms",
    "axis": {"through": point_of(axis, "origin", "axis")?, "direction": direction},
    "arms": arms,
    "orientation": match body.get("orientation").filter(|v| !v.is_null()).map(kind) {
        None => "not_stated",
        Some(Some("follow")) => "turns_with_axis",
        Some(Some("fixed")) => "fixed",
        Some(_) => return Err("how its copies are turned is not known".to_owned()),
    }});
    let fixed = text(&out, "orientation") == Some("fixed");
    if let (true, Some(fields)) = (fixed, out.as_object_mut()) {
        // How far a copy is shifted depends on which point of the original goes around.
        fields.insert("carried_point".into(), json!("not_stated"));
    }
    Ok((out, vec![reach]))
}

fn path_arms(source: &Source<'_>, body: &Value) -> Result<(Value, Vec<Reach>), String> {
    ops::refuse_stated(body, &["path", "run", "orientation", "native"], &[])?;
    let selection = body.get("path").ok_or("its path is not stated")?;
    ops::refuse_stated(selection, &["at", "picks"], &[])?;
    let picks = selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .filter(|picks| {
            !picks.is_empty()
                && picks.len() <= MAX_INSTANCES
                && selection.pointer("/picks/kind").and_then(Value::as_str) == Some("named")
        })
        .ok_or("its path is not listed")?;
    let mut sketch = None;
    let mut curves = Vec::new();
    let mut whole_sketch = false;
    let space = in_3d_sketch(body);
    for pick in picks {
        let refusal = "its path is not a sketch or curves of one";
        ops::refuse_stated(pick, &["target"], &[]).map_err(|_| refusal)?;
        let target = pick.get("target").ok_or(refusal)?;
        let named = payload(target).as_str().ok_or(refusal)?;
        let owner = match kind(target) {
            Some("sketch") if picks.len() == 1 => {
                whole_sketch = true;
                named
            }
            Some("sketch_entity") if !space => {
                curves.push(named);
                source
                    .curves
                    .get(named)
                    .and_then(|curve| text(curve, "sketch"))
                    .ok_or("a curve of its path is missing")?
            }
            Some("spatial_sketch_entity") => {
                curves.push(named);
                source
                    .space
                    .curves
                    .get(named)
                    .and_then(|curve| text(curve, "sketch"))
                    .ok_or("a curve of its path is missing")?
            }
            _ => return Err(refusal.to_owned()),
        };
        if sketch.is_some_and(|sketch| sketch != owner) {
            return Err("its path runs through more than one sketch".to_owned());
        }
        sketch = Some(owner);
    }
    let (along, direction) = if whole_sketch {
        spatial::refuse(source, sketch, "a path")?;
        (
            json!({"kind": "sketch", "sketch": sketch}),
            json!("not_stated"),
        )
    } else {
        let named = if space {
            "spatial_sketch_curves"
        } else {
            "sketch_curves"
        };
        run_along(
            source,
            &json!({"kind": named, "value": {"sketch": sketch, "curves": curves}}),
        )?
    };
    let (arms, reach) = match body.get("run").filter(|run| fitted(run)) {
        Some(run) => over_path(source, run, &curves)?,
        None => arms(source, body.get("run"), "mm")?,
    };
    let out = json!({"kind": "path_arms", "path": along, "arms": arms,
    "measured": "arc_length_from_seed",
    "path_direction": direction,
    "orientation": match body.get("orientation").filter(|v| !v.is_null()).map(kind) {
        None => "not_stated",
        Some(Some("fixed")) => "fixed",
        Some(Some("follow")) => "turns_with_path",
        Some(Some("frenet")) => "frenet",
        Some(_) => return Err("how its copies are turned is not described yet".to_owned()),
    }});
    Ok((out, vec![reach]))
}

/// The one arm of a run that is spread over its whole path. The ends of an open path have an
/// instance each. On a closed one, whether the last repeats the first isn't stated.
fn over_path(source: &Source<'_>, run: &Value, curves: &[&str]) -> Result<(Value, Reach), String> {
    ops::refuse_stated(
        run,
        &["spacing", "sides", "seed", "native"],
        &[("increments", "changes of the original's sizes along a run")],
    )?;
    let one_way = run
        .get("sides")
        .filter(|sides| !sides.is_null())
        .is_none_or(|sides| kind(sides) == Some("one"));
    if !one_way || run.get("seed").is_some_and(|seed| !seed.is_null()) {
        return Err(
            "its run fills a whole path that does not start at the original, which is not \
            described yet"
                .to_owned(),
        );
    }
    let listed: Vec<Value> = curves.iter().map(|curve| json!(curve)).collect();
    if !dress::open_walk(source, &listed, true) {
        return Err(
            "its run fills a whole path that is not listed as one open chain of lines and arcs"
                .to_owned(),
        );
    }
    let stated = run.pointer("/spacing/value/count");
    let n = whole(source, stated)?;
    if n < 2 {
        return Err("its run has too few instances to fill a path".to_owned());
    }
    let count = u64::try_from(n).map_err(|_| "its run has no instances")?;
    let last = n - 1;
    let arm = json!({"from": 0, "to": last, "count": count_of(source, stated, count)?,
        "spacing": {"kind": "whole_path"}});
    Ok((json!([arm]), (0, last)))
}

/// One copy at each picked point.
fn points(source: &Source<'_>, body: &Value) -> Result<(Value, Vec<Reach>), String> {
    ops::refuse_stated(body, &["points", "reference"], &[])?;
    let selection = body.get("points").ok_or("its points are not stated")?;
    let picks = selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .filter(|picks| {
            !picks.is_empty()
                && picks.len() <= MAX_INSTANCES
                && selection.pointer("/picks/kind").and_then(Value::as_str) == Some("named")
        })
        .ok_or("its points are not listed")?;
    let at = picks
        .iter()
        .map(|pick| point_at(source, pick).ok_or("where one of its points lies is not known"))
        .collect::<Result<Vec<_>, _>>()?;
    let reference = match body.get("reference").filter(|v| !v.is_null()) {
        None => json!({"kind": "not_stated"}),
        Some(locus) => match kind(locus) {
            Some("centroid") => json!({"kind": "centroid"}),
            Some("point") => {
                let point = face_steps::resolved(
                    Some(locus),
                    "the point of the original that its points are for",
                )?;
                json!({"kind": "point", "at": vector(point)
                    .ok_or("the point of the original that its points are for is not usable")?})
            }
            _ => return Err("what its points are counted from is not known".to_owned()),
        },
    };
    let last = i64::try_from(at.len()).map_err(|_| "it has too many points")?;
    Ok((
        json!({"kind": "points", "at": at, "reference": reference}),
        vec![(1, last)],
    ))
}

/// Where a picked point lies: a point of a flat sketch, or what the pick itself says.
fn point_at(source: &Source<'_>, pick: &Value) -> Option<[f64; 3]> {
    let target = pick.get("target")?;
    if kind(target) == Some("sketch_entity") {
        let curve = source.curves.get(payload(target).as_str()?)?;
        let frame = source
            .sketches
            .get(text(curve, "sketch")?)?
            .pointer("/placement/frame")?;
        let [u, v] = geometry::point2(curve.pointer("/geometry/position")?)?;
        let x = field3(frame, "u_axis")?;
        let y = geometry::cross(field3(frame, "normal")?, x);
        let origin = field3(frame, "origin")?;
        return Some(geometry::along(geometry::along(origin, x, u), y, v));
    }
    field3(pick.get("witness")?, "point")
}

/// Runs without a direction: each step changes sizes of the original, and those place the copies.
fn dimensions(source: &Source<'_>, body: &Value) -> Result<(Value, Vec<Reach>), String> {
    let listed = body
        .as_array()
        .filter(|runs| !runs.is_empty() && runs.len() <= MAX_STAGES)
        .ok_or("the runs of its changing sizes are not stated")?;
    let mut runs = Vec::with_capacity(listed.len());
    let mut reach = Vec::with_capacity(listed.len());
    for run in listed {
        ops::refuse_stated(run, &["count", "increments"], &[])?;
        let n = whole(source, run.get("count"))?;
        let count = u64::try_from(n)
            .ok()
            .filter(|count| *count >= 1)
            .ok_or("a run of its changing sizes has no instances")?;
        if rows(run, "increments").count() > MAX_INSTANCES {
            return Err("it changes too many sizes along its runs".to_owned());
        }
        let sizes = rows(run, "increments")
            .map(|change| {
                let (parameter, value) = increment(source, change)?;
                Ok(json!({"parameter": parameter, "per_step": value}))
            })
            .collect::<Result<Vec<_>, String>>()?;
        if sizes.is_empty() {
            return Err("the sizes that change along one of its runs are not stated".to_owned());
        }
        runs.push(json!({"count": count_of(source, run.get("count"), count)?, "sizes": sizes}));
        reach.push((0, n - 1));
    }
    Ok((json!({"kind": "dimension_steps", "runs": runs}), reach))
}

/// One copy per row, each with its own values for sizes of the original.
fn table(source: &Source<'_>, body: &Value) -> Result<(Value, Vec<Reach>), String> {
    ops::refuse_stated(body, &["parameters", "rows"], &[])?;
    let parameters: Vec<&str> = rows(body, "parameters").filter_map(Value::as_str).collect();
    let stated = body
        .get("rows")
        .and_then(Value::as_array)
        .filter(|rows| !rows.is_empty() && rows.len() <= MAX_INSTANCES)
        .ok_or("the rows of its table are not stated")?;
    if parameters.is_empty() || parameters.len() > MAX_INSTANCES {
        return Err("the sizes its table changes are not stated".to_owned());
    }
    let mut out = Vec::with_capacity(stated.len());
    let mut reach: Option<Reach> = None;
    for row in stated {
        let instance = row
            .get("instance")
            .and_then(Value::as_i64)
            .ok_or("a row of its table has no number")?;
        let values = rows(row, "values")
            .map(|value| {
                if value.is_null() {
                    return Ok(Value::Null);
                }
                scalar(source, value)?.ok_or_else(|| {
                    "a value of its table is neither a length nor an angle".to_owned()
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if values.len() != parameters.len() {
            return Err("a row of its table doesn't have one value for each size".to_owned());
        }
        reach = Some(reach.map_or((instance, instance), |(from, to)| {
            (from.min(instance), to.max(instance))
        }));
        out.push(json!({"instance": instance, "values": values}));
    }
    Ok((
        json!({"kind": "table", "parameters": parameters, "rows": out}),
        reach.into_iter().collect(),
    ))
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
        described_step(feature(2, "Pattern", operation))
    }

    fn described_step(step: Value) -> Value {
        let ir = design_with_parameters(
            vec![
                feature(1, "Block", extrude(1, Some(blind(5.0)), new_body())),
                step,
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
    fn a_symmetric_run_is_centered_and_an_even_one_has_its_steps() {
        let symmetric = |count| {
            let mut first = linear_run([1.0, 0.0, 0.0], pitch(whole(count), lit(10.0)));
            first["run"]["sides"] = json!({"kind": "symmetric", "value": {"count": "total"}});
            of(json!({"kind": "linear", "value": {"first": first}}))
        };
        assert_eq!(symmetric(5)["layout"]["runs"][0]["symmetric"], true);
        let even = symmetric(4);
        assert_eq!(even["layout"]["kind"], "linear_arms");
        // The one without a partner lies along the run.
        let arm = &even["layout"]["runs"][0]["arms"][0];
        assert_eq!((&arm["from"], &arm["to"]), (&json!(-1), &json!(2)));
        assert_eq!(arm["count"], json!({"value": 4}));
    }

    /// The one arm of a linear run with these sides and this spacing, or why it is unread.
    fn one_arm(sides: Value, seed: Value, spacing: Value) -> Result<Value, String> {
        let mut first = linear_run([1.0, 0.0, 0.0], spacing);
        if !sides.is_null() {
            first["run"]["sides"] = sides;
        }
        if !seed.is_null() {
            first["run"]["seed"] = seed;
        }
        let step = of(json!({"kind": "linear", "value": {"first": first}}));
        match step["kind"].as_str() {
            Some("pattern") => Ok(step["layout"]["runs"][0]["arms"].clone()),
            _ => Err(step["reason"].as_str().unwrap().to_owned()),
        }
    }

    #[test]
    fn a_symmetric_run_says_what_its_count_and_distance_are_for() {
        let sides = |count: &str, extent: Value| {
            let mut value = json!({"count": count});
            if !extent.is_null() {
                value["extent"] = extent;
            }
            json!({"kind": "symmetric", "value": value})
        };
        let span =
            |count| json!({"kind": "span", "value": {"count": whole(count), "span": lit(20.0)}});
        let arms = one_arm(
            sides("per_side", Value::Null),
            Value::Null,
            pitch(whole(3), lit(5.0)),
        );
        let arm = &arms.unwrap()[0];
        assert_eq!((&arm["from"], &arm["to"]), (&json!(-2), &json!(2)));
        assert_eq!(arm["count"], json!({"value": 5}));
        assert_eq!(arm["count_per_side"], json!({"value": 3}));
        let arms = one_arm(sides("total", json!("per_side")), Value::Null, span(5)).unwrap();
        assert_eq!(arms[0]["to"], 2);
        assert_eq!(
            arms[0]["spacing"],
            json!({"kind": "span_per_side", "span": {"value": 20.0, "unit": "mm"}})
        );
        let arms = one_arm(sides("total", json!("total")), Value::Null, span(4)).unwrap();
        assert_eq!(arms[0]["spacing"]["kind"], "span");
        assert_eq!((&arms[0]["from"], &arms[0]["to"]), (&json!(-1), &json!(2)));
        for (sides, spacing, reason) in [
            (sides("total", Value::Null), span(5), "distance"),
            (sides("total", json!("per_side")), span(4), "sides differ"),
            (
                json!({"kind": "symmetric", "value": {}}),
                pitch(whole(3), lit(5.0)),
                "count of its symmetric run",
            ),
        ] {
            let why = one_arm(sides, Value::Null, spacing).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
    }

    #[test]
    fn a_run_with_a_second_arm_a_moved_original_or_the_other_way_states_its_steps() {
        let forward = pitch(whole(3), lit(5.0));
        let reverse = json!({"kind": "reverse", "value": pitch(whole(2), lit(8.0))});
        let arms = one_arm(reverse, Value::Null, forward.clone()).unwrap();
        assert_eq!((&arms[0]["from"], &arms[0]["to"]), (&json!(0), &json!(2)));
        assert_eq!((&arms[1]["from"], &arms[1]["to"]), (&json!(-1), &json!(0)));
        assert_eq!(arms[1]["count"], json!({"value": 2}));
        assert_eq!(arms[1]["spacing"]["pitch"]["value"], 8.0);
        let arms = one_arm(Value::Null, whole(1), forward.clone()).unwrap();
        assert_eq!((&arms[0]["from"], &arms[0]["to"]), (&json!(-1), &json!(1)));
        let against = json!({"kind": "against"});
        let arms = one_arm(against.clone(), Value::Null, forward.clone()).unwrap();
        assert_eq!((&arms[0]["from"], &arms[0]["to"]), (&json!(-2), &json!(0)));
        let list = json!({"kind": "list", "value": [lit(4.0), lit(6.0)]});
        for (sides, seed, spacing, reason) in [
            (Value::Null, whole(3), forward, "outside its run"),
            (against, Value::Null, list, "order is not stated"),
        ] {
            let why = one_arm(sides, seed, spacing).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
    }

    #[test]
    fn skipped_instances_of_arms_keep_their_signed_steps() {
        let mut first = linear_run([1.0, 0.0, 0.0], pitch(whole(5), lit(5.0)));
        first["run"]["sides"] = json!({"kind": "symmetric", "value": {"count": "total"}});
        let layout = json!({"kind": "linear", "value": {"first": first}});
        let mut operation = pattern(seeds(&[1]), layout);
        operation["value"]["instances"]["value"] =
            json!([{"index": [-2], "change": {"kind": "skipped"}}]);
        let step = described(operation.clone());
        assert_eq!(step["layout"]["kind"], "linear_arms");
        assert_eq!(step["layout"]["skipped"], json!([[-2]]));
        operation["value"]["instances"]["value"][0]["index"] = json!([2, 0]);
        assert_eq!(described(operation)["kind"], "unread");
    }

    #[test]
    fn a_second_run_of_the_original_only_says_so() {
        let step = of(json!({"kind": "linear", "value": {
            "first": linear_run([1.0, 0.0, 0.0], pitch(whole(3), lit(20.0))),
            "second": linear_run([0.0, 1.0, 0.0], pitch(whole(2), lit(15.0))),
            "seed_only": {"kind": "literal", "value": true}}}));
        assert_eq!(step["layout"]["kind"], "linear_arms");
        assert_eq!(step["layout"]["combine"], "one_run_at_a_time");
    }

    #[test]
    fn circular_copies_that_keep_their_orientation_leave_the_carried_point_open() {
        let axis = construction(json!({"origin": xyz([0.0; 3]),
            "direction": xyz([0.0, 0.0, 1.0])}));
        let step = of(json!({"kind": "circular", "value": {"axis": axis.clone(),
            "angular": run(pitch(whole(4), lit(1.5))), "orientation": {"kind": "fixed"}}}));
        let layout = &step["layout"];
        assert_eq!(layout["kind"], "circular_arms");
        assert_eq!(layout["orientation"], "fixed");
        assert_eq!(layout["carried_point"], "not_stated");
        assert_eq!(layout["arms"][0]["to"], 3);
        // Over a full turn the last copy doesn't repeat the original.
        let turn = json!({"kind": "span", "value":
            {"count": whole(4), "span": lit(std::f64::consts::TAU)}});
        let step = of(json!({"kind": "circular", "value": {"axis": axis, "angular": run(turn)}}));
        assert_eq!(step["layout"]["kind"], "circular");
        assert_eq!(step["layout"]["spacing"], json!({"kind": "full_turn"}));
    }

    #[test]
    fn a_path_run_against_its_path_has_negative_steps() {
        let pick = |n: u32| {
            json!({"target": {"kind": "sketch_entity",
                "value": format!("test:design:sketch-entity#2{n}")}})
        };
        let path = json!({"at": {"kind": "input"}, "picks": {"kind": "named",
            "value": [pick(0), pick(1)]}});
        let mut back = run(pitch(whole(3), lit(5.0)));
        back["sides"] = json!({"kind": "against"});
        let step = of(json!({"kind": "path", "value": {"path": path, "run": back,
            "orientation": {"kind": "follow"}}}));
        let layout = &step["layout"];
        assert_eq!(layout["kind"], "path_arms");
        assert_eq!(layout["arms"][0]["from"], -2);
        assert_eq!(layout["path_direction"], "as_listed");
        assert_eq!(layout["path"]["curves"].as_array().unwrap().len(), 2);
        assert_eq!(layout["orientation"], "turns_with_path");
    }

    /// A pattern whose run fills the whole path of the named lines of a square.
    fn over_path(lines: &[u32], count: u32, change: impl Fn(&mut Value)) -> Value {
        let picks: Vec<Value> = lines
            .iter()
            .map(|n| {
                json!({"target": {"kind": "sketch_entity",
                    "value": format!("test:design:sketch-entity#2{n}")}})
            })
            .collect();
        let path = json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}});
        let mut fit = run(json!({"kind": "fit", "value": {"count": whole(count)}}));
        change(&mut fit);
        of(json!({"kind": "path", "value": {"path": path, "run": fit,
            "orientation": {"kind": "fixed"}}}))
    }

    #[test]
    fn a_run_over_a_whole_open_path_has_an_instance_at_each_end() {
        for lines in [&[0][..], &[0, 1], &[2, 1, 0]] {
            let step = over_path(lines, 4, |_| {});
            assert_eq!(step["layout"]["kind"], "path_arms", "{step}");
            assert_eq!(
                step["layout"]["arms"],
                json!([{"from": 0, "to": 3, "count": {"value": 4},
                    "spacing": {"kind": "whole_path"}}])
            );
            let listed = lines.len() > 1;
            assert_eq!(step["layout"]["path_direction"] == "as_listed", listed);
        }
    }

    #[test]
    fn a_run_over_a_path_that_is_closed_or_apart_or_that_moves_the_original_is_unread() {
        let why = |step: Value| {
            assert_eq!(step["kind"], "unread", "{step}");
            step["reason"].as_str().unwrap().to_owned()
        };
        for lines in [&[0, 1, 2, 3][..], &[0, 2]] {
            assert!(why(over_path(lines, 4, |_| {})).contains("one open chain"));
        }
        for (key, value) in [
            ("seed", whole(1)),
            ("sides", json!({"kind": "against"})),
            (
                "sides",
                json!({"kind": "symmetric", "value": {"count": "total"}}),
            ),
        ] {
            let step = over_path(&[0, 1], 4, |run| run[key] = value.clone());
            assert!(why(step).contains("start at the original"), "{key}");
        }
        assert!(why(over_path(&[0, 1], 1, |_| {})).contains("too few"));
    }

    #[test]
    fn only_copies_of_steps_have_sizes_of_their_own() {
        assert!(super::has_sizes(Some(&json!({"kind": "steps", "steps": ["a"]}))).is_ok());
        for other in ["bodies", "faces"] {
            assert!(super::has_sizes(Some(&json!({"kind": other})))
                .unwrap_err()
                .contains("no steps"));
        }
        assert!(super::has_sizes(None).is_err());
    }

    #[test]
    fn the_original_has_no_sizes_of_its_own() {
        let first = linear_run([1.0, 0.0, 0.0], pitch(whole(3), lit(20.0)));
        let mut operation = pattern(
            seeds(&[1]),
            json!({"kind": "linear", "value": {"first": first}}),
        );
        operation["value"]["instances"]["value"] = json!([{"index": [0], "change":
            {"kind": "varied", "parameters": {"test:design:parameter#1": {"kind": "neutral",
                "value": {"text": "40 mm", "refs": [], "measures": []}}}}}]);
        let step = described(operation);
        assert_eq!(step["kind"], "unread", "{step}");
        assert!(step["reason"].as_str().unwrap().contains("original itself"));
    }

    #[test]
    fn a_partly_read_pattern_does_not_state_other_sizes() {
        let marked = |layout: Value| {
            let mut step = feature(2, "Pattern", pattern(seeds(&[1]), layout));
            step["unstated"] = json!("members");
            described_step(step)
        };
        let step = marked(scale(2.0, 3, json!({"kind": "centroid"})));
        assert_eq!(step["kind"], "unread", "{step}");
        assert!(step["reason"]
            .as_str()
            .unwrap()
            .contains("more about this step"));
    }

    #[test]
    fn a_scale_in_groups_refuses_changes_of_single_instances() {
        let line = json!({"kind": "linear", "value": {
            "first": linear_run([1.0, 0.0, 0.0], pitch(whole(6), lit(20.0)))}});
        let layout = json!({"kind": "composite", "value": [line,
            scale(2.0, 3, json!({"kind": "centroid"}))]});
        let mut operation = pattern(seeds(&[1]), layout);
        operation["value"]["instances"]["value"] =
            json!([{"index": [1, 0], "change": {"kind": "skipped"}}]);
        let step = described(operation);
        assert_eq!(step["kind"], "unread", "{step}");
        assert!(step["reason"].as_str().unwrap().contains("in groups"));
    }

    #[test]
    fn stages_apply_in_order() {
        let plane = construction(json!({"origin": xyz([1.0, 0.0, 0.0]),
            "normal": xyz([1.0, 0.0, 0.0]), "x_axis": xyz([0.0, 1.0, 0.0])}));
        let line = json!({"kind": "linear", "value": {
            "first": linear_run([1.0, 0.0, 0.0], pitch(whole(3), lit(20.0)))}});
        let step = of(json!({"kind": "composite", "value": [line.clone(),
            {"kind": "mirror", "value": {"plane": plane}}]}));
        assert_eq!(step["layout"]["kind"], "stages");
        assert_eq!(step["layout"]["stages"][0]["kind"], "linear_arms");
        assert_eq!(step["layout"]["stages"][1]["kind"], "mirror");
        assert_eq!(
            step["layout"]["stages"][1]["plane"]["through"],
            json!([1.0, 0.0, 0.0])
        );
        let scaled = json!({"kind": "scale", "value": {"center": {"kind": "centroid"}}});
        let step = of(json!({"kind": "composite", "value": [line, scaled]}));
        assert_eq!(step["kind"], "unread");
        assert!(step["reason"].as_str().unwrap().contains("scale"));
    }

    fn scale(factor: f64, count: u32, center: Value) -> Value {
        json!({"kind": "scale", "value": {"factor": lit(factor), "count": whole(count),
            "center": center}})
    }

    #[test]
    fn a_scaled_pattern_states_the_last_factor_the_count_and_the_center() {
        let step = of(scale(2.0, 3, json!({"kind": "centroid"})));
        assert_eq!(
            step["layout"],
            json!({"kind": "scaled", "factor": {"value": 2.0}, "count": {"value": 3},
                "center": {"kind": "first_step_centroid"}}),
            "{step}"
        );
        let mut center = construction(xyz([1.0, 2.0, 3.0]));
        center["kind"] = json!("point");
        let step = of(scale(0.5, 2, center));
        assert_eq!(
            step["layout"]["center"],
            json!({"kind": "point", "at": [1.0, 2.0, 3.0]})
        );
        let step = of(scale(2.0, 1, json!({"kind": "centroid"})));
        assert_eq!(step["kind"], "unread");
        assert!(step["reason"].as_str().unwrap().contains("less than two"));
    }

    #[test]
    fn a_later_scale_stage_scales_equal_slices_of_one_run() {
        let line = |count: u32| {
            json!({"kind": "linear", "value": {
                "first": linear_run([1.0, 0.0, 0.0], pitch(whole(count), lit(20.0)))}})
        };
        let centroid = json!({"kind": "centroid"});
        let stages = |stages: Vec<Value>| of(json!({"kind": "composite", "value": stages}));
        let step = stages(vec![line(6), scale(2.0, 3, centroid.clone())]);
        assert_eq!(step["layout"]["stages"][1]["kind"], "scaled_slices");
        assert_eq!(step["layout"]["stages"][1]["count"], json!({"value": 3}));
        // As the first stage it makes copies.
        let step = stages(vec![scale(2.0, 3, centroid.clone()), line(2)]);
        assert_eq!(step["layout"]["stages"][0]["kind"], "scaled");
        let mut both = line(6);
        both["value"]["first"]["run"]["sides"] =
            json!({"kind": "symmetric", "value": {"count": "total"}});
        for (first, reason) in [(line(5), "equal"), (both, "order")] {
            let step = stages(vec![first, scale(2.0, 3, centroid.clone())]);
            assert_eq!(step["kind"], "unread", "{step}");
            assert!(step["reason"].as_str().unwrap().contains(reason), "{step}");
        }
    }

    #[test]
    fn a_full_turn_backward_has_a_spacing_kind_of_its_own() {
        let axis = construction(json!({"origin": xyz([0.0; 3]),
            "direction": xyz([0.0, 0.0, 1.0])}));
        let turn = json!({"kind": "span", "value":
            {"count": whole(4), "span": lit(-std::f64::consts::TAU)}});
        let layout = json!({"kind": "circular", "value": {"axis": axis, "angular": run(turn)}});
        let step = of(layout.clone());
        assert_eq!(step["layout"]["kind"], "circular", "{step}");
        assert_eq!(
            step["layout"]["spacing"],
            json!({"kind": "full_turn_backward"})
        );
        assert_eq!(step["layout"]["count"], json!({"value": 4}));
        let mut operation = pattern(seeds(&[1]), layout);
        operation["value"]["instances"]["value"] =
            json!([{"index": [1], "change": {"kind": "skipped"}}]);
        let step = described(operation);
        assert_eq!(
            step["layout"]["arms"][0]["spacing"],
            json!({"kind": "full_turn_backward"})
        );
        assert_eq!(step["layout"]["skipped"], json!([[1]]));
    }

    #[test]
    fn instances_with_sizes_of_their_own_are_a_varied_layout() {
        let expression = |text: &str, refs: Value| {
            json!({"kind": "neutral",
            "value": {"text": text, "refs": refs, "measures": []}})
        };
        let varied = |value: Value| {
            let mut first = linear_run([1.0, 0.0, 0.0], pitch(whole(3), lit(20.0)));
            first["run"]["increments"] = json!([{"parameter": "test:design:parameter#1",
                "step": {"kind": "length", "value": lit(1.5)}}]);
            let mut operation = pattern(
                seeds(&[1]),
                json!({"kind": "linear", "value": {"first": first}}),
            );
            operation["value"]["instances"]["value"] = json!([{"index": [2], "change":
                {"kind": "varied", "parameters": {"test:design:parameter#1": value}}}]);
            described(operation)
        };
        let layout = &varied(expression("40 mm", json!([])))["layout"];
        assert_eq!(layout["kind"], "varied", "{layout}");
        assert_eq!(layout["layout"]["kind"], "linear_arms");
        assert_eq!(
            layout["along_runs"],
            json!([{"run": 0, "parameter": "test:design:parameter#1",
                "per_step": {"value": 1.5, "unit": "mm"}}])
        );
        assert_eq!(
            layout["instances"],
            json!([{"instance": [2], "values": [{"parameter": "test:design:parameter#1",
                "value": {"value": 40.0, "unit": "mm"}}]}])
        );
        let unread = varied(
            json!({"kind": "source", "value": {"dialect": {"kind": "creo"},
            "tokens": [{"kind": "text", "value": "d1*2"}], "unplaced": []}}),
        );
        assert_eq!(unread["kind"], "unread", "{unread}");
        assert!(unread["reason"].as_str().unwrap().contains("plain number"));
    }

    #[test]
    fn a_point_pattern_lists_where_the_copies_land() {
        let mut reference = construction(xyz([1.0, 0.0, 0.0]));
        reference["kind"] = json!("point");
        let points = |witness: Value| {
            json!({"kind": "points", "value": {"points": {"at": {"kind": "input"},
                "picks": {"kind": "named", "value": [
                    {"target": {"kind": "native"}, "witness": witness}]}},
                "reference": reference.clone()}})
        };
        let step = of(points(json!({"curves": [], "point": xyz([4.0, 5.0, 6.0])})));
        assert_eq!(
            step["layout"],
            json!({"kind": "points", "at": [[4.0, 5.0, 6.0]],
                "reference": {"kind": "point", "at": [1.0, 0.0, 0.0]}})
        );
        let step = of(points(
            json!({"curves": [], "direction": xyz([0.0, 0.0, 1.0])}),
        ));
        assert_eq!(step["kind"], "unread");
        assert!(step["reason"].as_str().unwrap().contains("points"));
    }

    #[test]
    fn a_table_pattern_has_a_row_per_copy() {
        let table = |values: Value| {
            json!({"kind": "table", "value": {
                "parameters": ["test:design:parameter#1"],
                "rows": [{"instance": 1, "values": values}]}})
        };
        let step = of(table(json!([{"kind": "length", "value": lit(30.0)}])));
        assert_eq!(
            step["layout"],
            json!({"kind": "table", "parameters": ["test:design:parameter#1"],
                "rows": [{"instance": 1, "values": [{"value": 30.0, "unit": "mm"}]}]})
        );
        let step = of(table(json!([null])));
        assert_eq!(step["layout"]["rows"][0]["values"], json!([null]));
        assert_eq!(of(table(json!([])))["kind"], "unread");
    }

    #[test]
    fn a_pattern_by_changing_sizes_states_the_change_with_each_step() {
        let gap = |step: Value| json!({"parameter": "test:design:parameter#1", "step": step});
        let layout = |increments: Value| {
            json!({"kind": "dimensions",
                "value": [{"count": whole(4), "increments": increments}]})
        };
        let stated = layout(json!([gap(json!({"kind": "length", "value": lit(-7.5)}))]));
        let mut operation = pattern(seeds(&[1]), stated.clone());
        operation["value"]["instances"]["value"] =
            json!([{"index": [2], "change": {"kind": "skipped"}}]);
        let step = described(operation);
        assert_eq!(
            step["layout"],
            json!({"kind": "dimension_steps", "runs": [{"count": {"value": 4},
                "sizes": [{"parameter": "test:design:parameter#1",
                    "per_step": {"value": -7.5, "unit": "mm"}}]}], "skipped": [[2]]}),
            "{step}"
        );
        assert_eq!(of(layout(json!([])))["kind"], "unread");
        let ratio = of(layout(json!([gap(
            json!({"kind": "ratio", "value": lit(0.5)})
        )])));
        assert_eq!(ratio["kind"], "unread");
        assert!(ratio["reason"]
            .as_str()
            .unwrap()
            .contains("neither a length"));
    }

    #[test]
    fn a_variant_with_a_setting_that_is_not_read_stays_unread() {
        let layout = json!({"kind": "composite", "value": [{"kind": "linear", "value": {
            "first": linear_run([1.0, 0.0, 0.0], pitch(whole(3), lit(20.0)))}}]});
        let mut operation = pattern(seeds(&[1]), layout);
        operation["value"]["native_options"] =
            json!({"test:mode": {"kind": "bool", "value": {"kind": "literal", "value": true}}});
        let step = described(operation);
        assert_eq!(step["kind"], "unread");
        assert!(step["reason"].as_str().unwrap().contains("test:mode"));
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

    #[test]
    fn an_onshape_direction_is_turned_against_what_is_picked_or_stays_unread() {
        let step = "onshape:model:feature#2";
        let layout = |picked: Value, stored: [f64; 3]| {
            let plan = super::super::bare_plan();
            let design = json!({});
            let values = std::collections::BTreeMap::new();
            let unmoved = |_: &str, _: &str| false;
            let source = super::super::Source {
                space: super::super::Space::default(),
                design: &design,
                plan: &plan,
                unmoved: &unmoved,
                sketches: Default::default(),
                curves: Default::default(),
                values: &values,
            };
            let mut first = linear_run(stored, pitch(whole(3), lit(20.0)));
            first["direction"]["inputs"] = json!([{"reversed": true,
                "reference": {"kind": "picks", "value": {"at": {"kind": "input"},
                    "picks": {"kind": "named", "value": [picked]}}}}]);
            super::linear_arms(&source, step, &json!({"first": first}))
                .map(|(layout, _)| layout["runs"][0]["direction"].clone())
        };
        let top = json!({"target": {"kind": "principal", "value": {"entity": "xy_plane"}}});
        // The file can store the direction of the pick, or the one the run takes.
        for stored in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
            assert_eq!(
                layout(top.clone(), stored).unwrap(),
                json!([0.0, 0.0, -1.0])
            );
        }
        assert!(layout(top, [1.0, 0.0, 0.0])
            .unwrap_err()
            .contains("not along"));
        let lost = json!({"target": {"kind": "native", "value": "x"}});
        assert!(layout(lost, [0.0, 0.0, 1.0])
            .unwrap_err()
            .contains("against the direction picked"));
    }
}
