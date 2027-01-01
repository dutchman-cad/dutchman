//! Design operands projected for the existing history mapper.
use super::json::{kind, payload, text, vector, xyz};
use super::{boolean_scope, parameters::Binder, sketch::Sketches, Plan};
use serde_json::{json, Value};
use std::collections::BTreeMap;
/// A standalone path is not a solid coil: never invent a section to make one.
pub(super) fn curve(operation: &Value) -> Result<(Value, Vec<String>), String> {
    if operation
        .pointer("/definition/kind")
        .and_then(Value::as_str)
        != Some("helix")
    {
        return Err("this curve definition is not supported yet".into());
    }
    Ok((json!({"kind":"tree_node","value":{}}), Vec::new()))
}

fn validate_curve(operation: &Value, binder: &Binder<'_>) -> Result<(), String> {
    let helix = validate_place(operation, binder)?;
    let law = helix
        .pointer("/shape/value/law")
        .ok_or("its helix law values are missing")?;
    let fields = match kind(law) {
        Some("pitch_height") => ["pitch", "height"],
        Some("pitch_turns") => ["pitch", "turns"],
        Some("height_turns") => ["height", "turns"],
        _ => return Err("its helix law is not supported yet".into()),
    };
    for key in fields {
        let value = payload(law)
            .get(key)
            .ok_or_else(|| format!("its helix {key} is missing"))?;
        let read = match key {
            "turns" => binder.plain(value),
            _ => binder.number(value),
        };
        read.map_err(|e| format!("its helix {key} is unresolved: {e}"))?;
    }
    Ok(())
}

/// The helix of a curve step whose axis and start are completely read.
fn validate_place<'a>(operation: &'a Value, binder: &Binder<'_>) -> Result<&'a Value, String> {
    let definition = operation
        .get("definition")
        .ok_or("its curve definition is missing")?;
    if kind(definition) != Some("helix") {
        return Err("this curve definition is not supported yet".into());
    }
    let helix = payload(definition);
    let frame = helix
        .pointer("/placement/resolved")
        .filter(|v| !v.is_null())
        .ok_or("its helix placement.resolved is missing")?;
    for key in ["origin", "x_axis", "y_axis", "z_axis"] {
        if frame
            .get(key)
            .and_then(vector)
            .is_none_or(|v| v.iter().any(|n| !n.is_finite()))
        {
            return Err(format!(
                "its helix placement {key} is missing or not finite"
            ));
        }
    }
    start_values(helix, binder)?;
    Ok(helix)
}

/// `HelixStart::Radius` is internally tagged; its radial dimension is adjacently tagged.
fn start_values(helix: &Value, binder: &Binder<'_>) -> Result<(f64, f64), String> {
    let start = helix.get("start").ok_or("its helix start is missing")?;
    if kind(start) != Some("radius") {
        return Err("its helix start construction is not supported yet".into());
    }
    let radial = start.get("radius").ok_or("its helix radius is missing")?;
    let scale = match kind(radial) {
        Some("radius") => 1.0,
        Some("diameter") => 0.5,
        _ => return Err("its helix radial dimension is not supported yet".into()),
    };
    let radius = binder
        .number(payload(radial))
        .map_err(|e| format!("its helix radius is unresolved: {e}"))?
        * scale;
    if radius <= 0.0 {
        return Err("its helix radius must be positive".into());
    }
    let angle = binder
        .angle(
            start
                .get("angle")
                .ok_or("its helix start angle is missing")?,
        )
        .map_err(|e| format!("its helix start angle is unresolved: {e}"))?;
    Ok((radius, angle))
}

/// Recognize only a single local whole-feature path, never a partial edge pick.
pub(super) fn sweep_path<'a>(operation: &Value, plan: &'a Plan) -> Option<(&'a str, &'a Value)> {
    let path = operation.get("path")?;
    if path.pointer("/at/kind")?.as_str()? != "input" || path.get("native").is_some() {
        return None;
    }
    let picks = path.pointer("/picks/value")?.as_array()?;
    let pick = picks.first().filter(|_| picks.len() == 1)?;
    if pick.as_object()?.len() != 1 || pick.pointer("/target/kind")?.as_str()? != "feature_result" {
        return None;
    }
    let id = pick.pointer("/target/value")?.as_str()?;
    let (id, feature) = plan.features.get_key_value(id)?;
    let curve = feature.pointer("/definition/operation")?;
    (kind(curve) == Some("curve") && curve.pointer("/value/definition/kind")?.as_str()? == "helix")
        .then_some((id.as_str(), payload(curve)))
}

type SweepProjection = Option<Result<(Value, Vec<String>), String>>;

pub(super) fn sweep(
    operation: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> SweepProjection {
    let joined = joined(operation, feature, plan, binder, false)?;
    Some(joined.and_then(|joined| {
        let (mut row, mut dependencies) =
            project(&joined.operation, feature, plan, sketches, binder)?;
        if let Some(fields) = row
            .pointer_mut("/value/construction")
            .and_then(Value::as_object_mut)
        {
            fields.insert("require_axis_plane".into(), joined.start);
        }
        dependencies.push(joined.path);
        Ok((row, dependencies))
    }))
}

/// A sweep along the whole curve of an earlier helix step, as one helical sweep.
pub(super) struct Joined {
    /// The helical sweep, whose helix no longer states its start.
    pub(super) operation: Value,
    /// The step that makes the helix.
    pub(super) path: String,
    /// Where the helix starts.
    pub(super) start: Value,
}

/// [`Joined`] for a sweep whose path is a helix, `None` for every other sweep. With `spirals`, the
/// path may be a flat spiral as well, whose law the caller reads.
pub(super) fn joined(
    operation: &Value,
    feature: &str,
    plan: &Plan,
    binder: &Binder<'_>,
    spirals: bool,
) -> Option<Result<Joined, String>> {
    let (path_id, curve) = sweep_path(operation, plan)?;
    Some((|| {
        if plan
            .positions
            .get(path_id)
            .zip(plan.positions.get(feature))
            .is_none_or(|(a, b)| a >= b)
            || plan
                .features
                .get(path_id)
                .is_some_and(|row| !matches!(super::suppressed(row), Ok(None | Some(false))))
        {
            return Err("its helix path is not available at input".into());
        }
        super::ops::refuse_stated(
            operation,
            &[
                "section",
                "path",
                "output",
                "controls",
                "guides",
                "placement",
                "limits",
                "native_options",
                "source_settings",
            ],
            &[],
        )?;
        for field in ["controls", "limits", "native_options", "source_settings"] {
            if operation
                .get(field)
                .and_then(Value::as_object)
                .is_none_or(|fields| {
                    fields.keys().any(|key| {
                        field != "source_settings" || !super::json::records_dependencies(key)
                    })
                })
            {
                return Err(format!("helix sweep {field} (including twist or variable section) are not supported yet"));
            }
        }
        if operation
            .get("guides")
            .and_then(Value::as_array)
            .is_none_or(|v| !v.is_empty())
        {
            return Err("helix sweep guide curves are not supported yet".into());
        }
        if operation
            .get("placement")
            .is_some_and(|v| kind(v) != Some("in_place"))
        {
            return Err("helix sweep placement is not supported yet".into());
        }
        if spirals
            && curve
                .pointer("/definition/value/shape/kind")
                .and_then(Value::as_str)
                == Some("spiral")
        {
            validate_place(curve, binder)?;
        } else {
            validate_curve(curve, binder)?;
        }
        let mut helix = payload(
            curve
                .get("definition")
                .ok_or("its curve definition is missing")?,
        )
        .clone();
        let (radius, start) = start_values(&helix, binder)?;
        let frame = helix
            .pointer("/placement/resolved")
            .ok_or("its helix placement.resolved is missing")?;
        let origin = frame
            .get("origin")
            .and_then(vector)
            .ok_or("its helix origin is missing")?;
        let x = frame
            .get("x_axis")
            .and_then(vector)
            .ok_or("its helix x_axis is missing")?;
        let y = frame
            .get("y_axis")
            .and_then(vector)
            .ok_or("its helix y_axis is missing")?;
        let center = xyz(std::array::from_fn(|i| {
            origin.get(i).copied().unwrap_or(0.0)
                + radius
                    * (x.get(i).copied().unwrap_or(0.0) * start.cos()
                        + y.get(i).copied().unwrap_or(0.0) * start.sin())
        }));
        if let Some(fields) = helix.as_object_mut() {
            fields.remove("start");
        }
        Ok(Joined {
            operation: json!({"helix":helix,"section":operation.get("section"),"output":operation.get("output"),"native_options":{},"source_settings":{}}),
            path: path_id.to_owned(),
            start: center,
        })
    })())
}

pub(super) fn project(
    operation: &Value,
    feature: &str,
    plan: &Plan,
    sketches: &Sketches<'_>,
    binder: &Binder<'_>,
) -> Result<(Value, Vec<String>), String> {
    // A coil is a helical sweep of a section the source states by size.
    if operation.get("section").and_then(kind) == Some("generated") {
        return super::coil::project(operation, feature, plan, binder);
    }
    let sketches_rows: Vec<Value> = super::json::rows(plan.design, "sketches")
        .chain(super::json::rows(plan.design, "spatial_sketches"))
        .cloned()
        .collect();
    let _entity_rows: Vec<Value> = super::json::rows(plan.design, "sketch_entities")
        .chain(super::json::rows(plan.design, "spatial_sketch_entities"))
        .cloned()
        .collect();
    let sketch_index = sketches_rows
        .iter()
        .filter_map(|r| Some((text(r, "id")?, r)))
        .collect();
    let current = plan
        .positions
        .get(feature)
        .ok_or("a helix has no timeline position")?;
    let earlier = plan
        .features
        .iter()
        .filter(|(id, _)| plan.positions.get(*id).is_some_and(|p| p < current))
        .map(|(id, row)| (id.as_str(), *row))
        .collect();
    let section = operation
        .get("section")
        .map(|section| section.get("value").unwrap_or(section));
    let target_kind = section
        .and_then(|s| s.pointer("/picks/value/0/target"))
        .and_then(kind);
    let resolved = if matches!(target_kind, Some("sketch_region" | "sketch_entity")) {
        let section = section.ok_or("its helix section is unresolved")?;
        if section
            .pointer("/picks/value")
            .and_then(Value::as_array)
            .map(Vec::len)
            != Some(1)
        {
            return Err("its helix path/section is unresolved".into());
        }
        let (sketch, _) = super::ops::profile(Some(section), feature, plan, sketches)?;
        let (selected, _) =
            super::ops::swept_profile(Some(section), feature, plan, sketches, false)?;
        sketches
            .require_complete_profile(&selected, sketch)
            .map_err(|reason| {
                format!(
                    "its helix {} selection is not supported yet: {reason}",
                    target_kind.unwrap_or("unstated")
                )
            })?;
        Some(sketch)
    } else {
        None
    };
    let (unscoped, targets) = scoped(operation, feature, plan)?;
    let mut row = normalize(&unscoped, &sketch_index, &earlier, binder, resolved)?;
    boolean_scope::insert(&mut row, targets);
    let output = unscoped
        .get("output")
        .ok_or("its helix operation is unresolved")?;
    let op = super::ops::scoped_op(output, feature, plan)?;
    if let Some(fields) = row.as_object_mut() {
        fields.insert("op".into(), json!(op));
        if let Some(body) = super::ops::proven_target(output, feature, plan) {
            fields.insert("proven_target".into(), json!(body));
        }
    }
    if let Some(helix) = operation.get("helix").filter(|h| h.get("start").is_some()) {
        let start = start_point(helix, binder)?;
        // A spiral's later turns lie further from the axis, not further along it.
        if row
            .pointer("/construction/travel/kind")
            .and_then(Value::as_str)
            == Some("radial")
        {
            return Err("a spiral that states its start is not supported yet".into());
        }
        starts_at_profile(start, operation, &row, sketches)?;
    }
    let dependencies = super::sweep::dependencies(&row, feature, plan, sketches)?;
    Ok((json!({"kind":"helical_sweep","value":row}), dependencies))
}

/// Refuses a helix that doesn't start where the profile of `operation` lies. `row` is its
/// projected sweep.
pub(super) fn starts_at_profile(
    start: [f64; 3],
    operation: &Value,
    row: &Value,
    sketches: &Sketches<'_>,
) -> Result<(), String> {
    let sketch = row
        .pointer("/construction/profile/value")
        .and_then(Value::as_str)
        .ok_or("its helix section sketch is missing")?;
    let (placed, entities, _) = sketches.build(sketch)?;
    let mut picked = Vec::new();
    if let Some(section) = operation.get("section") {
        crate::assembly::strings(section.get("value").unwrap_or(section), &mut picked);
    }
    proven_start(start, row, &placed, &entities, &picked)
}

/// The operation without the target list its Boolean states, and that list when it names only some
/// of the input bodies. A list form that is not read stays in place for `normalize` to refuse.
fn scoped(operation: &Value, feature: &str, plan: &Plan) -> Result<(Value, Option<Value>), String> {
    let output = operation.get("output").unwrap_or(&Value::Null);
    if output.pointer("/boolean/targets").is_none() {
        return Ok((operation.clone(), None));
    }
    // The list is part of the public contract too, so it is checked before it is taken out.
    readable(operation)?;
    if let Some((_, targets)) = boolean_scope::named(output, feature, plan)? {
        return Ok((boolean_scope::unscoped_operation(operation), targets));
    }
    let every = output.pointer("/boolean/kind").and_then(Value::as_str) == Some("apply")
        && output.pointer("/boolean/targets").and_then(kind) == Some("all");
    Ok(if every {
        (boolean_scope::unscoped_operation(operation), None)
    } else {
        (operation.clone(), None)
    })
}

fn normalize(
    operation: &Value,
    sketches: &BTreeMap<&str, &Value>,
    earlier: &BTreeMap<&str, &Value>,
    binder: &Binder<'_>,
    resolved: Option<&str>,
) -> Result<Value, String> {
    readable(operation)?;
    if let Some(options) = operation.get("native_options").and_then(Value::as_object) {
        for (key, option) in options {
            // Only Inventor's end controls have an established meaning.
            let Some(local) = key.strip_prefix("inventor:") else {
                continue;
            };
            if matches!(local, "flat_start" | "flat_end") {
                if kind(option) != Some("bool")
                    || payload(option).get("kind").and_then(Value::as_str) != Some("literal")
                    || payload(option).get("value").and_then(Value::as_bool) != Some(false)
                {
                    return Err(format!(
                        "helix {key} is on or unread and is not supported yet"
                    ));
                }
            } else if matches!(
                local,
                "start_transition_angle"
                    | "start_flat_angle"
                    | "end_transition_angle"
                    | "end_flat_angle"
            ) && (kind(option) != Some("angle")
                || binder.angle(payload(option)) != Ok(0.0))
            {
                return Err(format!(
                    "helix {key} is non-zero or unread and is not supported yet"
                ));
            }
        }
    }
    let section = operation
        .get("section")
        .ok_or("its helix section is unresolved")?;
    if kind(section) != Some("profile") {
        return Err("its helix section is not a sketch profile yet".into());
    }
    let profile = section.get("value").unwrap_or(section);
    let selected = profile
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .filter(|picks| picks.len() == 1)
        .and_then(|picks| picks.first())
        .ok_or("its helix path/section is unresolved")?;
    if profile.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || selected.get("context").is_some()
        || profile.get("native").is_some()
    {
        return Err("its helix path/section has no local input witness".into());
    }
    let target = selected
        .get("target")
        .ok_or("its helix section target is missing")?;
    let sketch_id = match kind(target) {
        Some("sketch") => payload(target)
            .as_str()
            .ok_or("its helix section sketch is missing")?,
        Some("sketch_region" | "sketch_entity") => {
            resolved.ok_or("its helix section has no complete sketch-loop proof")?
        }
        Some(other) => {
            return Err(format!(
                "its helix {other} section selection is not supported yet"
            ))
        }
        None => return Err("its helix section target kind is missing".into()),
    };
    let sketch = sketches
        .get(sketch_id)
        .ok_or("its helix profile is not an earlier mapped sketch")?;
    let owner = text(sketch, "owner")
        .and_then(|id| earlier.get(id))
        .ok_or("its helix profile is not an earlier mapped sketch")?;
    if super::suppressed(owner)
        .map_err(|reason| format!("its helix profile cannot be used: {reason}"))?
        == Some(true)
    {
        return Err("its helix profile is suppressed".into());
    }
    let helix = operation
        .get("helix")
        .ok_or("its helical construction is not resolved")?;
    let placement = helix
        .get("placement")
        .ok_or("its helix axis origin is malformed")?;
    if placement
        .get("resolved_in")
        .and_then(Value::as_object)
        .is_none_or(|m| m.keys().any(|key| key != "fcstd:Tolerance"))
    {
        return Err("helix placement configurations are not supported yet".into());
    }
    let frame = placement
        .get("resolved")
        .ok_or("its helix axis origin is malformed")?;
    let origin = frame
        .get("origin")
        .and_then(vector)
        .ok_or("its helix axis origin is malformed")?;
    let axis = frame
        .get("z_axis")
        .and_then(vector)
        .ok_or("its helix axis direction is malformed")?;
    let shape = helix.get("shape").ok_or("its helix travel is missing")?;
    let spiral = kind(shape) == Some("spiral");
    if !matches!(kind(shape), Some("helix" | "spiral")) {
        return Err("its helix shape kind is not supported yet".into());
    }
    if let Some(taper) = payload(shape).get("taper") {
        if kind(taper) != Some("angle") {
            return Err(format!(
                "its helix taper kind {} is not supported yet; an angle is required",
                kind(taper).unwrap_or("unread")
            ));
        }
        let angle = binder
            .angle(payload(taper))
            .map_err(|reason| format!("its helix taper angle is unread: {reason}"))?;
        if angle != 0.0 {
            return Err("a non-zero helix taper angle is not supported yet: SolidCraft's sketch-profile coil has no cone angle".into());
        }
    }
    let law = payload(shape)
        .get("law")
        .ok_or("its helix parameter law is not supported yet")?;
    // A spiral law states its values beside its tag, a helix law inside `value`.
    let values = if spiral { law } else { payload(law) };
    let positive = |key: &str| -> Result<f64, String> {
        let value = values
            .get(key)
            .ok_or_else(|| format!("its helix {key} is malformed"))?;
        let n = match key {
            "turns" => binder.plain(value),
            _ => binder.number(value),
        }?;
        if n > 0.0 {
            Ok(n)
        } else if spiral && key == "pitch" && n < 0.0 {
            Err("a spiral that shrinks toward its axis is not supported yet".into())
        } else {
            Err(format!("its helix {key} is malformed"))
        }
    };
    let (label, pitch, height, turns) = match kind(law) {
        Some("pitch_height") => {
            let p = positive("pitch")?;
            let h = positive("height")?;
            ("pitch_height_angle", p, h, h / p)
        }
        Some("pitch_turns") => {
            let p = positive("pitch")?;
            let t = positive("turns")?;
            ("pitch_turns_angle", p, p * t, t)
        }
        Some("height_turns") => {
            let h = positive("height")?;
            let t = positive("turns")?;
            ("height_turns_angle", h / t, h, t)
        }
        _ => return Err("its helix parameter law is not supported yet".into()),
    };
    if ![pitch, height, turns]
        .iter()
        .all(|n| n.is_finite() && *n > 0.0)
    {
        return Err("its helix dimensions exceed the supported range".into());
    }
    let hand = helix
        .pointer("/hand/value")
        .and_then(Value::as_str)
        .ok_or("its helix left_handed flag is missing")?;
    if !matches!(hand, "left" | "right") {
        return Err("its helix hand is not supported yet".into());
    }
    let output = operation
        .get("output")
        .ok_or("its helix operation is unresolved")?;
    if output
        .get("body")
        .is_some_and(|body| kind(body) != Some("solid"))
    {
        return Err("this helix result form is not supported yet".into());
    }
    let boolean = output
        .get("boolean")
        .ok_or("its helix operation is unresolved")?;
    let op = match kind(boolean) {
        Some("new_body") => "new_body",
        Some("apply") => boolean
            .get("op")
            .and_then(kind)
            .filter(|op| matches!(*op, "join" | "cut" | "intersect"))
            .ok_or("its helix operation is unresolved")?,
        _ => return Err("its helix target bodies are not supported yet".into()),
    };
    Ok(
        json!({"op":op,"construction":{"profile":{"kind":"sketch","value":sketch_id},
        "axis_origin":xyz(origin),"axis_direction":xyz(axis),"law":label,"pitch":pitch,
        "travel":{"kind":if spiral { "radial" } else { "axial" },"height":height},"turns":turns,"cone_angle":0.0,
        "left_handed":hand == "left","reversed":false}}),
    )
}

/// How far (mm) a stated start point may lie from the profile's plane.
const START_TOLERANCE: f64 = 1e-6;

/// Where a helix states that it starts: at a point, or at a radius along the placement's x axis
/// turned about the helix axis by a stated angle (radians, by the right-hand rule, whatever the
/// hand of the helix). A start that leaves the direction open is refused, never assumed.
pub(super) fn start_point(helix: &Value, binder: &Binder<'_>) -> Result<[f64; 3], String> {
    let start = helix.get("start").unwrap_or(&Value::Null);
    match kind(start) {
        Some("point") => Some(start)
            .filter(|point| {
                point
                    .get("resolved_in")
                    .and_then(Value::as_object)
                    .is_none_or(|m| m.keys().all(|key| key == "fcstd:Tolerance"))
            })
            .and_then(|point| point.get("resolved"))
            .and_then(vector)
            .ok_or_else(|| {
                "its helix start is not a resolved point, which is not supported yet".into()
            }),
        Some("radius") => {
            let radius = start
                .get("radius")
                .ok_or("its helix start states no radius")?;
            let scale = match kind(radius) {
                Some("radius") => 1.0,
                Some("diameter") => 0.5,
                _ => return Err("its helix start radius is malformed".into()),
            };
            let radius = scale * binder.number(payload(radius))?;
            let angle = start
                .get("angle")
                .ok_or("its helix start states no start angle, so where the sweep begins is not proven")?;
            let (sin, cos) = binder.angle(angle)?.sin_cos();
            let axis = |key: &str| {
                helix
                    .pointer("/placement/resolved")
                    .and_then(|frame| frame.get(key))
                    .and_then(vector)
                    .ok_or("its helix axis origin is malformed")
            };
            let (origin, x, y) = (axis("origin")?, axis("x_axis")?, axis("y_axis")?);
            let at = |o: f64, x: f64, y: f64| o + radius * (cos * x + sin * y);
            let ([o0, o1, o2], [x0, x1, x2], [y0, y1, y2]) = (origin, x, y);
            let point = [at(o0, x0, y0), at(o1, x1, y1), at(o2, x2, y2)];
            if radius > 0.0 && point.iter().all(|n| n.is_finite()) {
                Ok(point)
            } else {
                Err("its helix start radius is malformed".into())
            }
        }
        Some("circle") => Err(
            "its helix start is a circle, which does not state the start angle, so where the sweep begins is not proven".into(),
        ),
        _ => Err("its helix start is not supported yet".into()),
    }
}

/// A coil turns its profile from where the profile lies. A helix that states its start
/// sweeps the same solid only when the profile is at that start: the point lies in the
/// profile's plane, and the profile is on the same side of the axis, within half a pitch
/// along it and nearer to the start than to the end, so neither the end of the helix nor
/// another turn. On a flat spiral the turns lie apart from the axis outward, so there the two
/// distances from the axis are compared.
fn proven_start(
    point: [f64; 3],
    row: &Value,
    placed: &Value,
    entities: &[Value],
    picked: &[&str],
) -> Result<(), String> {
    let construction = row
        .get("construction")
        .ok_or("its helical construction is not resolved")?;
    let flat = construction.pointer("/travel/kind").and_then(Value::as_str) == Some("radial");
    let read = |value: Option<&Value>| value.and_then(vector);
    let (Some(base), Some(axis), Some(pitch), Some(height)) = (
        read(construction.get("axis_origin")),
        read(construction.get("axis_direction")),
        construction.get("pitch").and_then(Value::as_f64),
        construction
            .pointer("/travel/height")
            .and_then(Value::as_f64),
    ) else {
        return Err("its helical construction is not resolved".into());
    };
    let (Some(origin), Some(u), Some(normal)) = (
        read(placed.pointer("/placement/frame/origin")),
        read(placed.pointer("/placement/frame/u_axis")),
        read(placed.pointer("/placement/frame/normal")),
    ) else {
        return Err("its helix profile plane is not resolved".into());
    };
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let unproven = "its helix start point does not lie at its profile, so where the sweep begins is not proven";
    if dot(sub(point, origin), normal).abs() > START_TOLERANCE {
        return Err(unproven.into());
    }
    // The profile's center: the mean of the points of its own curves.
    let names_entities = entities
        .iter()
        .filter_map(|entity| text(entity, "id"))
        .any(|id| picked.contains(&id));
    let mut sum = [0.0; 2];
    let mut count = 0.0;
    for entity in entities {
        if entity.get("construction").and_then(Value::as_bool) == Some(true)
            || (names_entities && text(entity, "id").is_none_or(|id| !picked.contains(&id)))
        {
            continue;
        }
        let geometry = entity.get("geometry").unwrap_or(&Value::Null);
        for key in ["center", "start", "end"] {
            let at = geometry.get(key);
            if let (Some(a), Some(b)) = (
                at.and_then(|at| at.get("u")).and_then(Value::as_f64),
                at.and_then(|at| at.get("v")).and_then(Value::as_f64),
            ) {
                sum = [sum[0] + a, sum[1] + b];
                count += 1.0;
            }
        }
    }
    if count == 0.0 {
        return Err(unproven.into());
    }
    let v = [
        normal[1] * u[2] - normal[2] * u[1],
        normal[2] * u[0] - normal[0] * u[2],
        normal[0] * u[1] - normal[1] * u[0],
    ];
    let (a, b) = (sum[0] / count, sum[1] / count);
    let center = [
        origin[0] + a * u[0] + b * v[0],
        origin[1] + a * u[1] + b * v[1],
        origin[2] + a * u[2] + b * v[2],
    ];
    let length = dot(axis, axis).sqrt();
    if length == 0.0 || !length.is_finite() {
        return Err("its helix axis direction is malformed".into());
    }
    let axis = axis.map(|n| n / length);
    let radial = |p: [f64; 3]| {
        let rel = sub(p, base);
        let along = dot(rel, axis);
        [
            rel[0] - along * axis[0],
            rel[1] - along * axis[1],
            rel[2] - along * axis[2],
        ]
    };
    let (center_out, point_out) = (radial(center), radial(point));
    let apart = if flat {
        let size = |p: [f64; 3]| dot(p, p).sqrt();
        size(center_out) - size(point_out)
    } else {
        dot(sub(center, point), axis)
    };
    if apart.abs() >= pitch.min(height) / 2.0 || dot(center_out, point_out) <= 0.0 {
        return Err(unproven.into());
    }
    Ok(())
}

/// Refuses a helical sweep that is not completely readable, or whose settings are not empty.
pub(super) fn readable(operation: &Value) -> Result<(), String> {
    // Validate the public normalized contract, including all unknown fields, before
    // reading its resolved values. Bounded before serde traverses constructions.
    let _: cadmpeg_ir::design::ops::swept::HelicalSweep = serde_json::from_value(operation.clone())
        .map_err(|e| format!("the helical construction is not completely readable: {e}"))?;
    // The source's option map is not read: the rebuilt coil is checked against the
    // source geometry afterwards, and a rebuild that differs is not kept. Only an object
    // map is accepted; the source settings still have to be empty, except FreeCAD's
    // tolerance for the helix, which only sets how finely the source approximates its curve.
    if operation
        .get("native_options")
        .and_then(Value::as_object)
        .is_none()
    {
        return Err("helix native_options are not supported yet".into());
    }
    if operation
        .get("source_settings")
        .and_then(Value::as_object)
        .is_none_or(|m| {
            m.keys()
                .any(|key| key != "fcstd:Tolerance" && !super::json::records_dependencies(key))
        })
    {
        return Err("helix source_settings are not supported yet".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
