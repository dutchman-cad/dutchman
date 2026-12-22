//! The macro for a history read from a saved design, where there is no decoded model.

use std::collections::{HashMap, HashSet};

use dutchman_core::{Check, Error, FeatureStatus, Mode, Outcome, Report, Severity};
use dutchman_solidcraft::saved::{evaluated_rows, Finished, SavedParameter};
use dutchman_solidcraft::MappedHistory;
use serde_json::{json, Value};

use crate::{bodies, generate, run, FreeCadWriter, SHOW};

const RUN: &str = "run the macro in FreeCAD; original STEP is retained for comparison and recovery";
const RUN_ALONE: &str =
    "run the macro in FreeCAD; there is no finished shape to compare the rebuild with";

impl FreeCadWriter {
    /// Writes the macro for `mapping`. With `finished`, its STEP is embedded, the rebuild is
    /// compared with it, and it stands in when the history cannot be rebuilt. Without it,
    /// every step has to be one the macro can rebuild.
    pub fn write_history(
        &self,
        name: &str,
        mapping: &MappedHistory,
        parameters: &[SavedParameter],
        finished: Option<&Finished>,
        out: &mut dyn std::io::Write,
        report: &mut Report,
    ) -> Result<(), Error> {
        if self.import_only {
            report.mark_history_not_asked();
        }
        if let Some(finished) = finished {
            crate::readable(&finished.step)?;
        }
        let mut multi = false;
        let generated = if self.import_only {
            Err("geometry only was requested".to_owned())
        } else {
            mapping
                .features
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|rows| prepared(rows, parameters))
                .and_then(|rows| {
                    multi = rows
                        .iter()
                        .filter(|row| {
                            row.get("operation").and_then(Value::as_str) == Some("new_body")
                        })
                        .count()
                        > 1;
                    if multi {
                        generate::history_bodies(&rows)
                    } else {
                        generate::history(&rows)
                    }
                })
        };
        if let (Err(reason), None) = (&generated, finished) {
            return Err(Error::Encode(format!(
                "{reason}, and there is no finished shape to bring in instead"
            )));
        }
        if multi && finished.is_none() {
            return Err(Error::Encode(
                "several bodies without a finished shape are not supported yet".to_owned(),
            ));
        }

        let mut script = generate::PRELUDE.to_owned();
        script.push_str(run::INIT);
        script.push_str("parameter_values = ");
        script.push_str(&generate::data(&json!(mapping.parameter_values))?);
        script.push('\n');
        if !parameters.is_empty() {
            let table: Vec<Value> = parameters
                .iter()
                .map(|p| {
                    json!({"name": p.name, "expression": p.expression,
                        "value": {"value": p.value}})
                })
                .collect();
            script.push_str("parameter_table(");
            script.push_str(&generate::data(&Value::Array(table))?);
            script.push_str(")\n");
        }
        if let Some(finished) = finished {
            crate::embed_original(&mut script, name, &finished.step)?;
        }
        match &generated {
            Ok(code) if multi => bodies::write(&mut script, name, code)?,
            Ok(code) if finished.is_some() => crate::compared_body(&mut script, name, code)?,
            Ok(code) => {
                crate::open_body(&mut script, name)?;
                script.push_str(code);
                script.push_str("\ndoc.recompute()\nif body.Shape.isNull() or not body.Shape.isValid():\n    raise RuntimeError('Rebuilt body has no valid shape')\n");
            }
            Err(reason) => {
                script.push_str("# Part kept as original STEP.\n");
                report.push(
                    Severity::Info,
                    name,
                    format!("FreeCAD body imported as STEP: {reason}"),
                );
            }
        }
        if finished.is_some() {
            script.push_str(&run::record(name)?);
        }
        script.push_str(SHOW);

        let mut features = mapping.outcomes.clone();
        if let Err(reason) = &generated {
            for feature in &mut features {
                if feature.status == FeatureStatus::Mapped {
                    feature.status = FeatureStatus::Blocked;
                    feature.reason = Some(format!("part imported as STEP: {reason}"));
                }
            }
        }
        for feature in &features {
            if let Some(reason) = &feature.reason {
                report.push(
                    Severity::Info,
                    feature.name.as_deref().unwrap_or(&feature.kind),
                    reason,
                );
            }
        }
        let (mode, check) = match generated {
            Ok(_) if finished.is_some() => (Mode::History, Check::Unverified(RUN.to_owned())),
            Ok(_) => (Mode::History, Check::Unverified(RUN_ALONE.to_owned())),
            Err(_) if self.import_only => (
                Mode::Import,
                Check::NotApplicable("parts kept as embedded STEP geometry".to_owned()),
            ),
            Err(reason) => (
                Mode::Import,
                Check::Flattened(format!("{reason}; parts kept as embedded STEP geometry")),
            ),
        };
        report.set_outcome(Outcome {
            mode,
            check,
            features,
        });
        out.write_all(script.as_bytes())
            .map_err(|error| Error::Encode(format!("cannot write the FreeCAD macro: {error}")))
    }
}

/// The rows as the generator takes them: expressions as values, symmetric distances as totals,
/// patterned features by name, axes as lines, and offset planes as custom ones. Refuses what
/// the generator would silently get wrong.
fn prepared(rows: &[Value], parameters: &[SavedParameter]) -> Result<Vec<Value>, String> {
    let names: HashMap<u64, String> = rows
        .iter()
        .filter_map(|row| {
            Some((
                row.get("id")?.as_u64()?,
                row.get("name")?.as_str()?.to_owned(),
            ))
        })
        .collect();
    if rows.iter().all(|row| kind_of(row) == "sketch") {
        return Err("the part has no feature to rebuild".to_owned());
    }
    let mut rows = evaluated_rows(rows, parameters)?;
    let mut sketches: HashMap<u64, Value> = HashMap::new();
    for row in &mut rows {
        let name = row
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("feature")
            .to_owned();
        adapt(row, &names, &sketches).map_err(|why| format!("feature {name:?}: {why}"))?;
        if kind_of(row) == "sketch" {
            if let Some(id) = row.get("id").and_then(Value::as_u64) {
                sketches.insert(id, row.clone());
            }
        }
    }
    Ok(rows)
}

fn kind_of(row: &Value) -> &str {
    row.get("type").and_then(Value::as_str).unwrap_or("unknown")
}

/// Keys that cannot change the shape, or that the reader has already dealt with.
const NEUTRAL: &[&str] = &[
    "id",
    "name",
    "type",
    "suppressed",
    "component",
    "started_component",
    "param_names",
    "body_names",
    "requested_body_names",
    "edge_names",
    "face_names",
    "plain_face_names",
    "edge_refs",
    "name_kept_by",
    "profile_frame",
];

/// The keys the generator uses for each kind of feature it writes.
fn used(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "sketch" => &["plane", "sketch"],
        "extrude" => &["sketch", "profiles", "extent", "operation"],
        "revolve" => &[
            "sketch",
            "profiles",
            "axis",
            "angle",
            "symmetric",
            "operation",
            "convention",
            "join_profile_arcs",
            "join_profile_curves",
        ],
        "loft" => &["sections", "operation"],
        "sweep" => &[
            "sketch",
            "profiles",
            "path_sketch",
            "path",
            "operation",
            "whole_curves",
        ],
        "hole" => &[
            "points",
            "position",
            "diameter",
            "depth",
            "direction",
            "hole",
            "operation",
        ],
        "pattern" => &["features", "pattern", "blend_copies_together"],
        "sphere" => &["center", "radius", "operation"],
        "torus" => &["center", "major", "minor", "operation"],
        "coil" => &[
            "base",
            "axis",
            "diameter",
            "pitch",
            "turns",
            "section",
            "section_size",
            "position",
            "clockwise",
            "start_angle",
            "operation",
        ],
        _ => return None,
    })
}

/// Refuses, by name, a setting of `value` that is not among `keys` and is not its default.
fn only(value: &Value, keys: &[&str], neutral: &[&str]) -> Result<(), String> {
    let Some(fields) = value.as_object() else {
        return Ok(());
    };
    let unset = |v: &Value| match v {
        Value::Null | Value::Bool(false) => true,
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        Value::String(s) => s.is_empty(),
        _ => false,
    };
    match fields.iter().find(|(key, v)| {
        !keys.contains(&key.as_str()) && !neutral.contains(&key.as_str()) && !unset(v)
    }) {
        // What format 5 gave old features: every body, which is what they did.
        Some((key, v)) if key == "participants" && *v == json!(["*"]) => Ok(()),
        Some((key, _)) => Err(format!("its {key} setting is not supported yet")),
        None => Ok(()),
    }
}

fn adapt(
    row: &mut Value,
    names: &HashMap<u64, String>,
    sketches: &HashMap<u64, Value>,
) -> Result<(), String> {
    let kind = kind_of(row).to_owned();
    // The generator names any other kind it does not write.
    let Some(keys) = used(&kind) else {
        return Ok(());
    };
    only(row, keys, NEUTRAL)?;
    match kind.as_str() {
        "sketch" => {
            let plane = row.get_mut("plane").ok_or("it has no plane")?;
            let frame = Frame::of(plane)?;
            if plane.get("type").and_then(Value::as_str) == Some("offset") {
                *plane = json!({"type": "custom", "plane":
                    {"origin": frame.origin, "x_dir": frame.x, "y_dir": frame.y}});
            }
        }
        "extrude" => extrude(row.get_mut("extent").ok_or("it has no extent")?)?,
        "revolve" => revolve(row, sketches)?,
        "hole" => {
            if row.get("points").is_none() {
                return Err("holes placed without a sketch point are not supported yet".to_owned());
            }
            if let Some(hole) = row.get("hole") {
                only(hole, &["type", "tip_angle"], &[])?;
            }
        }
        "pattern" => {
            let layout = row.get("pattern").ok_or("it has no layout")?;
            match layout.get("type").and_then(Value::as_str) {
                Some("rectangular") => only(layout, &["type", "dir1", "count1", "spacing1"], &[])?,
                Some("circular") => {
                    only(layout, &["type", "origin", "axis", "count", "angle"], &[])?;
                }
                _ => return Err("this kind of pattern is not supported yet".to_owned()),
            }
            let seeds = row
                .get_mut("features")
                .and_then(Value::as_array_mut)
                .filter(|seeds| !seeds.is_empty())
                .ok_or("patterns of anything but features are not supported yet")?;
            for seed in seeds {
                if let Some(id) = seed.as_u64() {
                    let name = names
                        .get(&id)
                        .ok_or("it repeats a feature that was left out")?;
                    *seed = Value::from(name.as_str());
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn extrude(extent: &mut Value) -> Result<(), String> {
    only(
        extent,
        &[
            "distance",
            "distance2",
            "direction",
            "start_offset",
            "through_all",
        ],
        &[
            "convention",
            "through_all_by_direction",
            "one_sided_direction",
            "second_follows_first",
        ],
    )?;
    let negative = extent
        .get("distance")
        .and_then(Value::as_str)
        .is_some_and(|d| d.starts_with('-'));
    if extent.get("through_all").and_then(Value::as_bool) == Some(true)
        && negative
        && extent
            .get("through_all_by_direction")
            .and_then(Value::as_bool)
            != Some(true)
    {
        return Err(
            "through all with a negative distance that chooses its side is not supported yet"
                .to_owned(),
        );
    }
    let per_side = extent.get("direction").and_then(Value::as_str) == Some("symmetric")
        && extent.get("convention").and_then(Value::as_str) != Some("total_distance");
    if per_side {
        if let Some(distance) = extent.get_mut("distance") {
            let each = millimeters(distance).ok_or("its symmetric distance is missing")?;
            *distance = Value::from(format!("{} mm", each * 2.0));
        }
    }
    Ok(())
}

fn millimeters(value: &Value) -> Option<f64> {
    value.as_str()?.strip_suffix(" mm")?.parse().ok()
}

type Vector = [f64; 3];

fn minus(a: Vector, b: Vector) -> Vector {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [a0 - b0, a1 - b1, a2 - b2]
}

fn along(a: Vector, x: Vector, u: f64, y: Vector, v: f64) -> Vector {
    let [a0, a1, a2] = a;
    let [x0, x1, x2] = x;
    let [y0, y1, y2] = y;
    [
        a0 + x0 * u + y0 * v,
        a1 + x1 * u + y1 * v,
        a2 + x2 * u + y2 * v,
    ]
}

fn cross(a: Vector, b: Vector) -> Vector {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [a1 * b2 - a2 * b1, a2 * b0 - a0 * b2, a0 * b1 - a1 * b0]
}

fn dot(a: Vector, b: Vector) -> f64 {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    a0 * b0 + a1 * b1 + a2 * b2
}

fn vector(value: Option<&Value>) -> Option<Vector> {
    match value?.as_array()?.as_slice() {
        [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
        _ => None,
    }
}

/// A sketch plane in model space.
struct Frame {
    origin: Vector,
    x: Vector,
    y: Vector,
}

impl Frame {
    fn of(plane: &Value) -> Result<Frame, String> {
        let unsupported = || "sketches on this kind of plane are not supported yet".to_owned();
        match plane.get("type").and_then(Value::as_str) {
            Some("origin") => {
                let (x, y) = match plane.get("name").and_then(Value::as_str) {
                    Some("XY") => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                    Some("XZ") => ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
                    Some("YZ") => ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
                    _ => return Err(unsupported()),
                };
                Ok(Frame {
                    origin: [0.0; 3],
                    x,
                    y,
                })
            }
            Some("custom") => {
                let frame = plane.get("plane").ok_or_else(unsupported)?;
                Ok(Frame {
                    origin: vector(frame.get("origin")).ok_or_else(unsupported)?,
                    x: vector(frame.get("x_dir")).ok_or_else(unsupported)?,
                    y: vector(frame.get("y_dir")).ok_or_else(unsupported)?,
                })
            }
            // Bounded by the nesting the reader accepts.
            Some("offset") => {
                let base = Frame::of(plane.get("base").ok_or_else(unsupported)?)?;
                let distance = plane
                    .get("distance")
                    .and_then(millimeters)
                    .ok_or_else(unsupported)?;
                let origin = along(base.origin, base.normal(), distance, [0.0; 3], 0.0);
                Ok(Frame { origin, ..base })
            }
            _ => Err(unsupported()),
        }
    }

    fn normal(&self) -> Vector {
        cross(self.x, self.y)
    }

    fn world(&self, u: f64, v: f64) -> Vector {
        along(self.origin, self.x, u, self.y, v)
    }
}

/// Points on the profile curves of a sketch, in its own coordinates.
fn outline(sketch: &Value, profiles: Option<&Value>) -> Vec<(f64, f64)> {
    let list = |key: &str| {
        sketch
            .get(key)
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
    };
    let points: Vec<Option<(f64, f64)>> = list("points")
        .iter()
        .map(|p| {
            let pos = p.get("pos")?;
            Some((pos.get(0)?.as_f64()?, pos.get(1)?.as_f64()?))
        })
        .collect();
    let point = |curve: &Value, key: &str| {
        let index = usize::try_from(curve.get(key)?.as_u64()?).ok()?;
        points.get(index).copied().flatten()
    };
    // Only the chosen loops, when the feature names them.
    let chosen: Option<HashSet<&str>> = profiles
        .filter(|p| p.get("type").and_then(Value::as_str) == Some("curves"))
        .and_then(|p| p.get("loops")?.as_array())
        .map(|loops| {
            loops
                .iter()
                .filter_map(Value::as_array)
                .flatten()
                .filter_map(Value::as_str)
                .collect()
        });
    let mut out = Vec::new();
    for curve in list("curves") {
        let skipped = match &chosen {
            Some(ids) => !curve
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| ids.contains(id)),
            None => curve.get("construction").and_then(Value::as_bool) == Some(true),
        };
        if skipped {
            continue;
        }
        out.extend(["a", "b"].into_iter().filter_map(|key| point(curve, key)));
        let center = point(curve, "c");
        let kind = curve.get("type").and_then(Value::as_str);
        if matches!(kind, Some("circle" | "ellipse")) {
            out.extend(center);
        }
        // The middle of an arc, which may reach away from an axis its ends lie on.
        if let (Some("arc"), Some((cx, cy)), Some((ax, ay)), Some((bx, by))) =
            (kind, center, point(curve, "a"), point(curve, "b"))
        {
            let start = (ay - cy).atan2(ax - cx);
            let mut end = (by - cy).atan2(bx - cx);
            while end <= start {
                end += std::f64::consts::TAU;
            }
            let (sin, cos) = ((start + end) / 2.0).sin_cos();
            let radius = (ax - cx).hypot(ay - cy);
            out.push((cx + radius * cos, cy + radius * sin));
        }
        if let Some(poles) = curve.get("pts").and_then(Value::as_array) {
            out.extend(poles.iter().filter_map(|i| {
                let index = usize::try_from(i.as_u64()?).ok()?;
                points.get(index).copied().flatten()
            }));
        }
    }
    out
}

/// Turns the axis into a line whose right-hand rotation is the way SolidCraft turns: a positive
/// angle goes toward the sketch normal, whatever the sign of the axis.
fn revolve(row: &mut Value, sketches: &HashMap<u64, Value>) -> Result<(), String> {
    let unsupported = || "revolves about this kind of axis are not supported yet".to_owned();
    let sketch = |id: Option<&Value>| {
        id.and_then(Value::as_u64)
            .and_then(|id| sketches.get(&id))
            .ok_or_else(|| "its sketch is missing".to_owned())
    };
    let profile = sketch(row.get("sketch"))?;
    let frame = Frame::of(profile.get("plane").ok_or_else(unsupported)?)?;
    let axis = row.get("axis").ok_or_else(unsupported)?;
    let named = |key: &str| {
        axis.get(key)
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase)
    };
    let (origin, mut dir) = match axis.get("type").and_then(Value::as_str) {
        Some("line") => (
            vector(axis.get("origin")).ok_or_else(unsupported)?,
            vector(axis.get("dir")).ok_or_else(unsupported)?,
        ),
        Some("world") => (
            [0.0; 3],
            match named("axis").as_deref() {
                Some("x") => [1.0, 0.0, 0.0],
                Some("y") => [0.0, 1.0, 0.0],
                Some("z") => [0.0, 0.0, 1.0],
                _ => return Err(unsupported()),
            },
        ),
        Some("sketch_axis") => (
            frame.origin,
            match named("axis").as_deref() {
                Some("x") => frame.x,
                Some("y") => frame.y,
                _ => return Err(unsupported()),
            },
        ),
        Some("sketch_line") => {
            let owner = match axis.get("sketch") {
                Some(id) if !id.is_null() => sketch(Some(id))?,
                _ => profile,
            };
            let plane = Frame::of(owner.get("plane").ok_or_else(unsupported)?)?;
            let data = owner.get("sketch").ok_or_else(unsupported)?;
            let line = data
                .get("curves")
                .and_then(Value::as_array)
                .and_then(|curves| curves.iter().find(|c| c.get("id") == axis.get("curve")))
                .filter(|c| c.get("type").and_then(Value::as_str) == Some("line"))
                .ok_or_else(unsupported)?;
            let end = |key: &str| {
                let index = usize::try_from(line.get(key)?.as_u64()?).ok()?;
                let pos = data.get("points")?.get(index)?.get("pos")?;
                Some(plane.world(pos.get(0)?.as_f64()?, pos.get(1)?.as_f64()?))
            };
            let start = end("a").ok_or_else(unsupported)?;
            (start, minus(end("b").ok_or_else(unsupported)?, start))
        }
        _ => return Err(unsupported()),
    };
    let data = profile.get("sketch").ok_or_else(unsupported)?;
    let normal = frame.normal();
    let length = dot(dir, dir).sqrt();
    if length < 1e-9 {
        return Err(unsupported());
    }
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    for (u, v) in outline(data, row.get("profiles")) {
        let side = dot(cross(dir, minus(frame.world(u, v), origin)), normal) / length;
        low = low.min(side);
        high = high.max(side);
    }
    let mut flip = match (low < -1e-6, high > 1e-6) {
        (false, true) => false,
        (true, false) => true,
        _ => return Err("its profile does not lie on one side of the axis".to_owned()),
    };
    // A negative angle turns the other way; FreeCAD takes the size alone.
    let angle = row
        .get("angle")
        .and_then(Value::as_str)
        .and_then(|a| a.strip_suffix(" deg"))
        .and_then(|a| a.parse::<f64>().ok())
        .ok_or("it has no angle")?;
    flip ^= angle < 0.0;
    if flip {
        dir = minus([0.0; 3], dir);
    }
    if let Some(fields) = row.as_object_mut() {
        fields.insert(
            "axis".into(),
            json!({"type": "line", "origin": origin, "dir": dir}),
        );
        fields.insert("angle".into(), Value::from(format!("{} deg", angle.abs())));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use dutchman_solidcraft::saved;

    use super::*;

    fn read(features: Value) -> saved::SavedDesign {
        let design = json!({"format": "solidcraft/98", "name": "Block", "units": "mm",
            "params": [], "features": features});
        saved::read(&serde_json::to_vec(&design).unwrap()).unwrap()
    }

    fn written(features: Value, finished: Option<&Finished>) -> (Result<String, Error>, Report) {
        let design = read(features);
        let part = &design.parts[0];
        let mut out = Vec::new();
        let mut report = Report::default();
        let result = FreeCadWriter::new()
            .write_history(
                "Block",
                &part.mapping,
                &part.parameters,
                finished,
                &mut out,
                &mut report,
            )
            .map(|()| String::from_utf8_lossy(&out).into_owned());
        (result, report)
    }

    #[test]
    fn a_step_it_cannot_rebuild_needs_the_finished_shape() {
        let rows = json!([{"id": 1, "name": "Round", "type": "fillet", "radius": "1 mm"}]);
        assert!(written(rows.clone(), None).0.is_err());
        let finished = Finished {
            step: "ISO-10303-21;".to_owned(),
            volume_mm3: 1.0,
            area_mm2: 6.0,
            bbox_mm: [[0.0; 3], [1.0; 3]],
            center_mm: [0.0; 3],
            bodies: 1,
            faces: 6,
            steps: Vec::new(),
        };
        let (script, report) = written(rows, Some(&finished));
        assert!(script.unwrap().contains("original = original_step("));
        assert_eq!(report.outcome().unwrap().mode, Mode::Import);
    }

    #[test]
    fn symmetric_distances_become_totals_and_seeds_become_names() {
        let rows = [
            json!({"id": 1, "name": "Pad", "type": "extrude",
                "extent": {"distance": "2 mm", "direction": "symmetric"}}),
            json!({"id": 2, "name": "Row", "type": "pattern", "features": [1], "pattern":
                {"type": "rectangular", "dir1": [1, 0, 0], "count1": "2", "spacing1": "5 mm"}}),
        ];
        let rows = prepared(&rows, &[]).unwrap();
        assert_eq!(rows[0]["extent"]["distance"], "4 mm");
        assert_eq!(rows[1]["features"], json!(["Pad"]));
    }

    /// A profile 5 to 10 mm along the sketch's x, on the XZ plane (normal +Y).
    fn turned(axis: Value, angle: &str) -> [Value; 2] {
        [
            json!({"id": 1, "name": "S", "type": "sketch",
                "plane": {"type": "origin", "name": "XZ"},
                "sketch": {"points": [{"pos": [5, 0]}, {"pos": [10, -4]}],
                    "curves": [{"id": "l1", "type": "line", "a": 0, "b": 1}]}}),
            json!({"id": 2, "name": "R", "type": "revolve", "sketch": 1, "axis": axis,
                "angle": angle}),
        ]
    }

    #[test]
    fn a_positive_angle_turns_toward_the_sketch_normal() {
        // Z cross X is +Y, the normal: right-handed already.
        let world = json!({"type": "world", "axis": "Z"});
        let rows = prepared(&turned(world.clone(), "90 deg"), &[]).unwrap();
        assert_eq!(rows[1]["axis"]["dir"], json!([0.0, 0.0, 1.0]));
        assert_eq!(rows[1]["axis"]["type"], "line");
        let down = json!({"type": "line", "origin": [0, 0, 0], "dir": [0, 0, -1]});
        let rows = prepared(&turned(down, "90 deg"), &[]).unwrap();
        assert_eq!(rows[1]["axis"]["dir"], json!([0.0, 0.0, 1.0]));
        let rows = prepared(&turned(world, "-90 deg"), &[]).unwrap();
        assert_eq!(rows[1]["axis"]["dir"], json!([0.0, 0.0, -1.0]));
        assert_eq!(rows[1]["angle"], "90 deg");
    }

    #[test]
    fn offset_planes_become_custom_planes() {
        let rows = [
            json!({"id": 1, "name": "S", "type": "sketch", "plane": {"type": "offset",
                "base": {"type": "origin", "name": "XZ"}, "distance": "8"}}),
            json!({"id": 2, "name": "Ball", "type": "sphere", "radius": "1 mm"}),
        ];
        let rows = prepared(&rows, &[]).unwrap();
        assert_eq!(rows[0]["plane"]["type"], "custom");
        assert_eq!(rows[0]["plane"]["plane"]["origin"], json!([0.0, 8.0, 0.0]));
    }

    #[test]
    fn settings_the_generator_ignores_are_refused_by_name() {
        let refused = |row: Value| prepared(&[row], &[]).unwrap_err();
        let pattern = |key: &str, value: Value| {
            let mut layout = json!({"type": "rectangular", "dir1": [1, 0, 0], "count1": "2",
                "spacing1": "5 mm"});
            layout[key] = value;
            json!({"id": 1, "name": "P", "type": "pattern", "features": [1], "pattern": layout})
        };
        for (key, value) in [
            ("skip", json!([[1]])),
            ("skip_members", json!([[1]])),
            ("reversed", json!(true)),
            ("reversed2", json!(true)),
            ("alignment", json!("symmetric")),
            ("distance1", json!("extent")),
            ("extent1", json!("9 mm")),
            ("from_the_future", json!(1)),
        ] {
            assert!(refused(pattern(key, value)).contains(key), "{key}");
        }
        let extrude = |extent: Value| json!({"name": "E", "type": "extrude", "extent": extent});
        for key in ["to_next", "to2", "through_all2", "symmetric_offset"] {
            let mut extent = json!({"distance": "1 mm", "direction": "positive"});
            extent[key] = json!(true);
            assert!(refused(extrude(extent)).contains(key), "{key}");
        }
        let through = json!({"distance": "-1 mm", "direction": "positive", "through_all": true});
        assert!(refused(extrude(through)).contains("negative distance"));
        for key in ["angle2", "to", "to_ref"] {
            let mut row = json!({"name": "R", "type": "revolve"});
            row[key] = json!("45 deg");
            assert!(refused(row).contains(key), "{key}");
        }
    }
}
