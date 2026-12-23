//! Patterns, coils, lofts to a point, and turned sweeps of a saved design. The rows are checked
//! and marked here; `repeats.py` builds the marked ones.

use std::collections::HashMap;

use dutchman_solidcraft::saved::{Finished, SavedParameter};
use serde_json::{json, Value};

use crate::{generate, saved};

const PRELUDE: &str = include_str!("repeats.py");

/// Set on a row that `repeats.py` builds.
const MARK: &str = "repeat";

/// The most copies one pattern may make.
const LIMIT: u64 = 10_000;

fn marked(row: &Value) -> bool {
    row.get(MARK).and_then(Value::as_bool) == Some(true)
}

fn text<'a>(row: &'a Value, key: &str) -> Option<&'a str> {
    row.get(key).and_then(Value::as_str)
}

/// Checks a row this module builds and marks it. `false` leaves the row to the caller. A
/// setting that is not built here is refused by name.
pub(crate) fn prepare(
    row: &mut Value,
    names: &HashMap<u64, String>,
    sketches: &HashMap<u64, Value>,
) -> Result<bool, String> {
    match text(row, "type") {
        Some("pattern") => pattern(row, names, sketches)?,
        Some("coil") => coil(row)?,
        Some("loft") if pointed(row) => point_loft(row)?,
        Some("sweep") if row.get("orientation").is_some() || row.get("twist").is_some() => {
            sweep(row, sketches)?;
        }
        _ => return Ok(false),
    }
    set(row, MARK, Value::Bool(true));
    Ok(true)
}

fn set(row: &mut Value, key: &str, value: Value) {
    if let Some(fields) = row.as_object_mut() {
        fields.insert(key.to_owned(), value);
    }
}

fn pattern(
    row: &mut Value,
    names: &HashMap<u64, String>,
    sketches: &HashMap<u64, Value>,
) -> Result<(), String> {
    saved::only(
        row,
        &["features", "bodies", "pattern", "blend_copies_together"],
        saved::NEUTRAL,
    )?;
    let layout = row.get("pattern").ok_or("it has no layout")?;
    let path = match text(layout, "type") {
        Some("rectangular") => {
            rectangular(layout)?;
            None
        }
        Some("circular") => {
            circular(layout)?;
            None
        }
        Some("path") => Some(path_curve(layout, sketches)?),
        _ => return Err("this kind of pattern is not supported yet".to_owned()),
    };
    skips(layout)?;
    let listed = |key: &str| {
        row.get(key)
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty())
    };
    match (listed("features"), listed("bodies")) {
        (true, false) => {
            let seeds = row
                .get_mut("features")
                .and_then(Value::as_array_mut)
                .ok_or("it repeats nothing")?;
            for seed in seeds {
                if let Some(id) = seed.as_u64() {
                    let name = names
                        .get(&id)
                        .ok_or("it repeats a feature that was left out")?;
                    *seed = Value::from(name.as_str());
                }
            }
        }
        (false, true) => {
            if !row
                .get("bodies")
                .and_then(Value::as_array)
                .is_some_and(|bodies| bodies.iter().all(Value::is_string))
            {
                return Err("its bodies are not named".to_owned());
            }
        }
        _ => {
            return Err("patterns of anything but features or bodies are not supported yet".into())
        }
    }
    if let Some(curve) = path {
        set(row, "path_curve", curve);
    }
    Ok(())
}

/// A count as the rows hold it once evaluated.
fn count(layout: &Value, key: &str) -> Result<u64, String> {
    text(layout, key)
        .and_then(|count| count.parse::<u64>().ok())
        .filter(|count| (1..=LIMIT).contains(count))
        .ok_or_else(|| "its count is not a whole number within the macro limit".to_owned())
}

fn alignments(layout: &Value) -> Result<(), String> {
    let known = ["alignment", "alignment2"]
        .iter()
        .all(|key| matches!(text(layout, key), None | Some("right" | "left" | "center")));
    if known {
        Ok(())
    } else {
        Err("this pattern alignment is not supported yet".to_owned())
    }
}

fn rectangular(layout: &Value) -> Result<(), String> {
    saved::only(
        layout,
        &[
            "type",
            "dir1",
            "count1",
            "spacing1",
            "dir2",
            "count2",
            "spacing2",
            "alignment",
            "alignment2",
            "reversed",
            "reversed2",
            "distance1",
            "distance2",
            "extent1",
            "extent2",
            "skip",
        ],
        &[],
    )?;
    for key in ["distance1", "distance2"] {
        if !matches!(
            text(layout, key),
            None | Some("count_spacing" | "count_extent")
        ) {
            return Err("this way of spacing a pattern is not supported yet".to_owned());
        }
    }
    alignments(layout)?;
    let first = count(layout, "count1")?;
    let second = if layout.get("dir2").is_some() && layout.get("count2").is_some() {
        count(layout, "count2")?
    } else {
        1
    };
    if first.saturating_mul(second) > LIMIT {
        return Err("its count exceeds the macro limit".to_owned());
    }
    let centered = ["alignment", "alignment2"]
        .iter()
        .any(|key| text(layout, key) == Some("center"));
    if centered && first > 1 && second > 1 {
        return Err("centered patterns in two directions are not supported yet".to_owned());
    }
    Ok(())
}

fn circular(layout: &Value) -> Result<(), String> {
    saved::only(
        layout,
        &[
            "type",
            "origin",
            "axis",
            "count",
            "angle",
            "alignment",
            "reversed",
            "skip",
        ],
        &[],
    )?;
    alignments(layout)?;
    count(layout, "count").map(|_| ())
}

/// Each skipped copy is saved as one step: the pattern it came from, which is this one, and its
/// place along each direction.
fn skips(layout: &Value) -> Result<(), String> {
    let Some(skip) = layout.get("skip") else {
        return Ok(());
    };
    let direct = |address: &Value| {
        matches!(address.as_array().map(Vec::as_slice), Some([step])
        if matches!(step.as_array().map(Vec::as_slice), Some([from, first, second])
            if from.as_u64() == Some(0) && first.is_u64() && second.is_u64()))
    };
    if skip.as_array().is_some_and(|skip| skip.iter().all(direct)) {
        Ok(())
    } else {
        Err("this way of skipping copies is not supported yet".to_owned())
    }
}

/// The one line or arc a path pattern follows, with the plane of its sketch.
fn path_curve(layout: &Value, sketches: &HashMap<u64, Value>) -> Result<Value, String> {
    saved::only(
        layout,
        &[
            "type",
            "path_sketch",
            "path",
            "count",
            "spacing",
            "extent",
            "flip",
            "orient",
            "follow_frame",
            "from_seed",
            "start",
            "start_fraction",
            "straight_spacing",
            "skip",
        ],
        &[],
    )?;
    count(layout, "count")?;
    let several = || "paths of anything but one line or arc are not supported yet".to_owned();
    let [curve] = layout
        .get("path")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(several)?
    else {
        return Err(several());
    };
    let row = layout
        .get("path_sketch")
        .and_then(Value::as_u64)
        .and_then(|id| sketches.get(&id))
        .ok_or("its path sketch is missing")?;
    let drawn = |key: &str| row.get("sketch")?.get(key).and_then(Value::as_array);
    let curve = drawn("curves")
        .and_then(|curves| curves.iter().find(|c| c.get("id") == Some(curve)))
        .ok_or_else(several)?;
    let kind = text(curve, "type").ok_or_else(several)?;
    let set_to = |key: &str| layout.get(key).and_then(Value::as_bool) == Some(true);
    let ends: &[&str] = match kind {
        "line" => &["a", "b"],
        "arc" if set_to("orient") && !set_to("straight_spacing") => &["a", "b", "c"],
        "arc" => {
            return Err(
                "copies along an arc that keep their direction or straight spacing are not \
                 supported yet"
                    .to_owned(),
            )
        }
        _ => return Err(several()),
    };
    let mut out = json!({"type": kind, "plane": row.get("plane")});
    for end in ends {
        let position = curve
            .get(*end)
            .and_then(Value::as_u64)
            .and_then(|index| drawn("points")?.get(usize::try_from(index).ok()?))
            .and_then(|point| point.get("pos"))
            .ok_or_else(several)?;
        set(&mut out, end, position.clone());
    }
    Ok(out)
}

fn coil(row: &Value) -> Result<(), String> {
    saved::only(
        row,
        &[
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
            "reversed",
            "operation",
        ],
        saved::NEUTRAL,
    )?;
    if !matches!(
        text(row, "section"),
        None | Some("circular" | "square" | "triangle")
    ) {
        return Err("this coil section is not supported yet".to_owned());
    }
    for key in ["diameter", "section_size", "pitch", "turns", "base"] {
        if row.get(key).is_none() {
            return Err(format!("a coil without its {key} is not supported yet"));
        }
    }
    Ok(())
}

fn sections(row: &Value) -> &[Value] {
    row.get("sections")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn pointed(row: &Value) -> bool {
    sections(row)
        .iter()
        .any(|section| section.get("point").is_some())
}

fn point_loft(row: &Value) -> Result<(), String> {
    saved::only(row, &["sections", "operation"], saved::NEUTRAL)?;
    let sections = sections(row);
    let points = sections
        .iter()
        .filter(|section| section.get("point").is_some())
        .count();
    if sections.len() != 2 || points != 1 {
        return Err(
            "lofts to a point are supported only from one profile, not supported yet otherwise"
                .to_owned(),
        );
    }
    for section in sections {
        saved::only(section, &["sketch", "profiles", "point"], &[])?;
    }
    Ok(())
}

fn sweep(row: &mut Value, sketches: &HashMap<u64, Value>) -> Result<(), String> {
    saved::only(
        row,
        &[
            "sketch",
            "profiles",
            "path_sketch",
            "path",
            "operation",
            "whole_curves",
            "orientation",
            "twist",
        ],
        saved::NEUTRAL,
    )?;
    let path = row
        .get("path")
        .and_then(Value::as_array)
        .filter(|path| !path.is_empty() && path.iter().all(Value::is_string))
        .ok_or("paths across sketches are not supported yet")?;
    if let Some(orientation) = row.get("orientation") {
        if row.get("twist").is_some() {
            return Err("a twist with a turned profile is not supported yet".to_owned());
        }
        if orientation.as_str() != Some("parallel") && orientation.get("direction").is_none() {
            return Err("this sweep orientation is not supported yet".to_owned());
        }
    } else {
        let straight = match path.as_slice() {
            [curve] => row
                .get("path_sketch")
                .and_then(Value::as_u64)
                .and_then(|id| sketches.get(&id))
                .and_then(|sketch| sketch.pointer("/sketch/curves"))
                .and_then(Value::as_array)
                .and_then(|curves| curves.iter().find(|c| c.get("id") == Some(curve)))
                .is_some_and(|curve| text(curve, "type") == Some("line")),
            _ => false,
        };
        if !straight {
            return Err(
                "twisted sweeps along anything but a line are not supported yet".to_owned(),
            );
        }
    }
    saved::profiles(row, sketches)
}

/// The settings that can follow a parameter in FreeCAD.
const FOLLOWING: &[&str] = &[
    "count",
    "count1",
    "count2",
    "spacing",
    "spacing1",
    "spacing2",
    "extent1",
    "extent2",
    "angle",
    "pitch",
    "turns",
    "diameter",
    "section_size",
    "twist",
];

/// Where a marked row's setting is one parameter by name, records its place in the parameter
/// table, so that the macro ties the FreeCAD property to it. `written` are the rows as saved.
pub(crate) fn bind(ready: &mut [Value], written: &[Value], parameters: &[SavedParameter]) {
    for row in ready.iter_mut().filter(|row| marked(row)) {
        let Some(source) = written.iter().find(|w| w.get("id") == row.get("id")) else {
            continue;
        };
        let mut found = serde_json::Map::new();
        for key in FOLLOWING {
            let held = |row: &Value| {
                let holder = row.get("pattern").unwrap_or(row);
                holder.get(*key).and_then(Value::as_str).map(str::to_owned)
            };
            let (Some(expression), Some(value)) = (held(source), held(&*row)) else {
                continue;
            };
            let expression = expression.trim();
            let (sign, name) = expression
                .strip_prefix('-')
                .map_or((1.0, expression), |rest| (-1.0, rest.trim()));
            let value = value
                .split_whitespace()
                .next()
                .and_then(|number| number.parse::<f64>().ok());
            let place = parameters.iter().position(|p| {
                p.name == name
                    && matches!(p.unit.as_str(), "" | "mm" | "deg")
                    && p.value
                        .zip(value)
                        .is_some_and(|(p, v)| (p * sign - v).abs() <= v.abs().max(1.0) * 1e-9)
            });
            if let Some(place) = place {
                found.insert((*key).to_owned(), json!([place.saturating_add(1), sign]));
            }
        }
        if !found.is_empty() {
            set(row, "bind", Value::Object(found));
        }
    }
}

/// The call that builds a marked row, or `None` for a row that is not one.
pub(crate) fn emit(row: &Value, bodies: bool) -> Option<Result<String, String>> {
    if !marked(row) {
        return None;
    }
    let data = match generate::data(row) {
        Ok(data) => data,
        Err(error) => return Some(Err(error.to_string())),
    };
    Some(Ok(if !bodies {
        format!("tip = rebuild({data}, body, objects, names, tip)\n")
    } else if row.get("bodies").is_some() {
        format!("copy_bodies({data}, states)\n")
    } else {
        format!("rebuild_bodies({data}, states, sketch_rows)\n")
    }))
}

/// Whether a pattern of bodies makes the part several bodies.
pub(crate) fn makes_bodies(rows: &[Value]) -> bool {
    rows.iter()
        .any(|row| marked(row) && row.get("bodies").is_some())
}

/// What the script needs before the rows that use it: nothing when no row is built here.
pub(crate) fn prelude(rows: &[Value], finished: Option<&Finished>) -> Result<String, String> {
    let swept = |row: &Value| matches!(text(row, "type"), Some("coil" | "sweep"));
    if !rows.iter().any(|row| marked(row) || swept(row)) {
        return Ok(String::new());
    }
    let mut script = PRELUDE.to_owned();
    if let Some(finished) = finished.filter(|_| rows.iter().any(swept)) {
        let expected = json!({
            "volume": finished.volume_mm3,
            "area": finished.area_mm2,
            "bbox": finished.bbox_mm,
            "center": finished.center_mm,
            "bodies": finished.bodies,
        });
        script.push_str("repeat_expected = ");
        script.push_str(&generate::data(&expected).map_err(|error| error.to_string())?);
        script.push('\n');
    }
    Ok(script)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn checked(mut row: Value) -> Result<Value, String> {
        let names = HashMap::from([(1, "Pin".to_owned())]);
        let sketches = HashMap::from([(
            3,
            json!({"plane": {"type": "origin", "name": "XY"}, "sketch": {
                "points": [{"pos": [0, 0]}, {"pos": [9, 0]}],
                "curves": [{"id": "l1", "type": "line", "a": 0, "b": 1}]}}),
        )]);
        prepare(&mut row, &names, &sketches).map(|_| row)
    }

    fn repeated(layout: Value) -> Value {
        json!({"id": 2, "name": "Row", "type": "pattern", "features": [1], "pattern": layout})
    }

    #[test]
    fn patterns_in_two_directions_with_skipped_copies_are_marked() {
        let row = checked(repeated(json!({"type": "rectangular", "dir1": [1, 0, 0],
            "count1": "3", "spacing1": "5 mm", "dir2": [0, 1, 0], "count2": "2",
            "spacing2": "6 mm", "skip": [[[0, 1, 1]]]})))
        .unwrap();
        assert_eq!(row["features"], json!(["Pin"]));
        assert!(marked(&row));
        let call = emit(&row, false).unwrap().unwrap();
        assert!(call.starts_with("tip = rebuild("));
    }

    #[test]
    fn a_pattern_of_bodies_makes_the_part_several_bodies() {
        let mut row = repeated(json!({"type": "circular", "origin": [0, 0, 0],
            "axis": [0, 0, 1], "count": "3", "angle": "180 deg"}));
        row["features"] = json!([]);
        row["bodies"] = json!(["Body1"]);
        let row = checked(row).unwrap();
        assert!(makes_bodies(std::slice::from_ref(&row)));
        assert!(emit(&row, true)
            .unwrap()
            .unwrap()
            .starts_with("copy_bodies("));
    }

    #[test]
    fn a_straight_path_keeps_its_line() {
        let row = checked(repeated(
            json!({"type": "path", "path_sketch": 3, "path": ["l1"],
            "count": "3", "spacing": "4 mm"}),
        ))
        .unwrap();
        assert_eq!(row["path_curve"]["b"], json!([9, 0]));
    }

    #[test]
    fn what_is_not_built_is_refused() {
        let why = |layout: Value| checked(repeated(layout)).unwrap_err();
        let row = json!({"type": "rectangular", "dir1": [1, 0, 0], "count1": "3",
            "spacing1": "5 mm"});
        for (key, value) in [
            ("skip", json!([2])),
            ("skip_members", json!([[1]])),
            ("reference1", json!({})),
            ("spacing_list1", json!(["1 mm"])),
            ("distance1", json!("spacing_extent")),
            ("count1", json!("2.5")),
            ("alignment", json!("symmetric")),
        ] {
            let mut layout = row.clone();
            layout[key] = value;
            assert!(!why(layout).is_empty(), "{key}");
        }
        let sweep = |key: &str, value: Value| {
            let mut row = json!({"type": "sweep", "sketch": 1, "path_sketch": 3, "path": ["l1"],
                "orientation": "parallel"});
            row[key] = value;
            checked(row).unwrap_err()
        };
        assert!(sweep("rails", json!([{}])).contains("rails"));
        assert!(sweep("twist", json!("5 deg")).contains("twist"));
    }

    #[test]
    fn a_setting_that_is_one_parameter_follows_it() {
        let written = [repeated(
            json!({"count1": "n", "spacing1": "-s", "angle": "n * 2"}),
        )];
        let mut ready = [repeated(
            json!({"count1": "3", "spacing1": "-4 mm", "angle": "6 deg"}),
        )];
        ready[0][MARK] = json!(true);
        let parameter = |name: &str, unit: &str, value: f64| SavedParameter {
            name: name.to_owned(),
            expression: value.to_string(),
            unit: unit.to_owned(),
            value: Some(value),
            model: false,
        };
        bind(
            &mut ready,
            &written,
            &[parameter("n", "", 3.0), parameter("s", "mm", 4.0)],
        );
        assert_eq!(
            ready[0]["bind"],
            json!({"count1": [1, 1.0], "spacing1": [2, -1.0]})
        );
    }
}
