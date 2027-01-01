//! Coils, which wind a section given by size round a helix, and helical sweeps of a sketch.

use serde_json::{json, Map, Value};

use super::super::json::{kind, payload, text};
use super::geometry::{field3, number, P3};
use super::loft::{solid_form, source_options};
use super::{steps, Source};

/// A count of turns: a dimension without a unit.
fn turns(source: &Source<'_>, value: f64, stated: Option<&Value>) -> Value {
    let mut count = source.dimension(value, "mm", stated);
    if let Some(fields) = count.as_object_mut() {
        fields.remove("unit");
    }
    count
}

/// The winding of a helix. The design states two of pitch, height, and turns, and the third
/// follows: height is pitch times turns. `law` is the design's own statement of the two.
fn winding(
    source: &Source<'_>,
    values: (f64, f64, f64),
    stated: [&str; 2],
    law: &Value,
) -> Map<String, Value> {
    let (pitch, height, count) = values;
    let own = |key: &str| law.pointer(&format!("/value/{key}"));
    let mut out = Map::new();
    out.insert("pitch".into(), source.dimension(pitch, "mm", own("pitch")));
    out.insert(
        "height".into(),
        source.dimension(height, "mm", own("height")),
    );
    out.insert("turns".into(), turns(source, count, own("turns")));
    out.insert("stated".into(), json!(stated));
    out
}

fn positive(row: &Value, key: &str) -> Result<f64, String> {
    number(row, key)
        .filter(|n| *n > 0.0)
        .ok_or_else(|| format!("its {key} is not a positive number"))
}

/// The axis the helix winds round and advances along.
fn axis(origin: P3, direction: P3) -> Value {
    json!({"through": origin, "direction": direction})
}

pub(super) fn coil(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let raw = payload(raw);
    let built = row
        .get("construction")
        .ok_or("its construction is not stated")?;
    if number(built, "taper") != Some(0.0) {
        return Err("a coil that widens or narrows has no description in \
            dutchman.history/1 yet"
            .to_owned());
    }
    let place = built
        .get("placement")
        .ok_or("its placement is not stated")?;
    let (origin, direction, radial) = field3(place, "origin")
        .zip(field3(place, "axis"))
        .zip(field3(place, "radial"))
        .map(|((origin, direction), radial)| (origin, direction, radial))
        .ok_or("its placement is not resolved")?;
    let helix = raw.get("helix").unwrap_or(&Value::Null);
    let diameter = number(built, "diameter").ok_or("its diameter is not a number")?;
    let extent = built
        .get("extent")
        .ok_or("how far it winds is not stated")?;
    let values = match kind(extent) {
        Some("height_pitch") => {
            let (height, pitch) = (positive(extent, "height")?, positive(extent, "pitch")?);
            ((pitch, height, height / pitch), ["pitch", "height"])
        }
        Some("revolutions_pitch") => {
            let (count, pitch) = (positive(extent, "revolutions")?, positive(extent, "pitch")?);
            ((pitch, pitch * count, count), ["pitch", "turns"])
        }
        Some("revolutions_height") => {
            let (count, height) = (
                positive(extent, "revolutions")?,
                positive(extent, "height")?,
            );
            ((height / count, height, count), ["height", "turns"])
        }
        Some("spiral") => {
            return Err("a flat spiral has no description in dutchman.history/1 yet".to_owned())
        }
        _ => return Err("how far it winds is not known".to_owned()),
    };
    let shape = raw.pointer("/section/shape/value").unwrap_or(&Value::Null);
    let built_section = built.get("section").unwrap_or(&Value::Null);
    let size = |key: &str| -> Result<Value, String> {
        let value = number(built_section, key).ok_or("a size of its section is not a number")?;
        Ok(source.dimension(value, "mm", shape.get(key)))
    };
    let placed = built
        .get("section_placement")
        .and_then(Value::as_str)
        .filter(|placed| matches!(*placed, "inside" | "center" | "outside"))
        .ok_or("where its section lies is not stated")?;
    // The design states that a triangle lies in the plane of the helix axis (cadmpeg's
    // `SectionShape::Triangle`), but not for a circle. It also says no file settles which point
    // of a triangle lies on the helix when it is inside or outside (section 6.3 of its cadir-v11
    // document), so only a centered triangle can be rebuilt.
    let (section, plane) = match kind(built_section) {
        // A hollow section is its own kind: a reader of the plain circle would fill it.
        Some("circular") if built_section.get("inner_diameter").is_some() => (
            json!({"kind": "hollow_circle", "diameter": size("diameter")?,
                "inner_diameter": size("inner_diameter")?}),
            "not_stated",
        ),
        Some("circular") => (
            json!({"kind": "circle", "diameter": size("diameter")?}),
            "not_stated",
        ),
        Some("square") => {
            return Err("how a square section is turned about the helix is not stated".to_owned())
        }
        Some("internal_triangle" | "external_triangle") => {
            // The row names a missing apex like an outward one.
            let apex = match shape.get("apex").and_then(Value::as_str) {
                Some(apex @ ("inward" | "outward")) => apex,
                _ => {
                    return Err("which way the apex of its triangle points is not stated".to_owned())
                }
            };
            if placed != "center" {
                return Err(
                    "which point of its triangle lies on the helix is not stated when \
                    the triangle lies inside or outside it"
                        .to_owned(),
                );
            }
            (
                json!({"kind": "triangle", "altitude": size("size")?, "apex": apex}),
                "through_axis",
            )
        }
        _ => return Err("its section is of a form that is not known".to_owned()),
    };
    let hand = match built.get("clockwise").and_then(Value::as_bool) {
        Some(true) => "right",
        Some(false) => "left",
        None => return Err("its turning sense is not stated".to_owned()),
    };
    let result = row.get("result").ok_or("its result is not stated")?;
    let op = match kind(result) {
        Some("new_body") => "new_body",
        Some("boolean") => text(result, "operation").ok_or("its result is not stated")?,
        _ => return Err("its result is not stated".to_owned()),
    };
    let law = helix.pointer("/shape/value/law").unwrap_or(&Value::Null);
    let mut out = Map::new();
    out.insert("kind".into(), json!("coil"));
    out.insert("axis".into(), axis(origin, direction));
    out.insert("start_direction".into(), json!(radial));
    out.insert(
        "diameter".into(),
        source.dimension(diameter, "mm", helix.pointer("/start/radius/value")),
    );
    out.extend(winding(source, values.0, values.1, law));
    out.insert("hand".into(), json!(hand));
    out.insert("section".into(), section);
    out.insert("section_plane".into(), json!(plane));
    out.insert("section_placement".into(), json!(placed));
    if let Some(solid) = solid_form(raw) {
        out.insert("solid".into(), json!(solid));
    }
    if let Some(names) = source_options(raw) {
        out.insert("source_options".into(), json!(names));
    }
    out.insert(
        "effect".into(),
        steps::effect(
            source,
            id,
            Some(&json!(op)),
            raw.pointer("/output/boolean/targets"),
        ),
    );
    Ok(Value::Object(out))
}

pub(super) fn helical_sweep(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let raw = payload(raw);
    let built = row
        .get("construction")
        .ok_or("its construction is not stated")?;
    if number(built, "cone_angle") != Some(0.0) || built.get("reversed") != Some(&json!(false)) {
        return Err(
            "a conical or reversed helix has no description in dutchman.history/1 yet".to_owned(),
        );
    }
    let (origin, direction) = field3(built, "axis_origin")
        .zip(field3(built, "axis_direction"))
        .ok_or("its axis is not resolved")?;
    let travel = built.get("travel").unwrap_or(&Value::Null);
    if kind(travel) != Some("axial") {
        return Err("how far it advances is not known".to_owned());
    }
    let (pitch, height, count) = (
        positive(built, "pitch")?,
        positive(travel, "height")?,
        positive(built, "turns")?,
    );
    let stated = match text(built, "law") {
        Some("pitch_height_angle") => ["pitch", "height"],
        Some("pitch_turns_angle") => ["pitch", "turns"],
        Some("height_turns_angle") => ["height", "turns"],
        _ => return Err("its helix parameter law is not known".to_owned()),
    };
    let hand = match built.get("left_handed").and_then(Value::as_bool) {
        Some(true) => "left",
        Some(false) => "right",
        None => return Err("its turning sense is not stated".to_owned()),
    };
    let op = text(row, "op").ok_or("its result is not stated")?;
    let law = raw
        .pointer("/helix/shape/value/law")
        .unwrap_or(&Value::Null);
    let mut out = Map::new();
    out.insert("kind".into(), json!("helical_sweep"));
    out.insert(
        "profile".into(),
        steps::profile(
            source,
            id,
            built.get("profile").ok_or("its profile is not stated")?,
        )?,
    );
    out.insert("axis".into(), axis(origin, direction));
    out.extend(winding(source, (pitch, height, count), stated, law));
    out.insert("hand".into(), json!(hand));
    if let Some(solid) = solid_form(raw) {
        out.insert("solid".into(), json!(solid));
    }
    if let Some(names) = source_options(raw) {
        out.insert("source_options".into(), json!(names));
    }
    out.insert(
        "effect".into(),
        steps::effect(
            source,
            id,
            Some(&json!(op)),
            raw.pointer("/output/boolean/targets"),
        ),
    );
    Ok(Value::Object(out))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::loft::tests::with_source;
    use super::*;

    fn literal(value: f64) -> Value {
        json!({"kind": "literal", "value": value})
    }

    fn w() -> Value {
        json!({"kind": "parameter", "value": "w"})
    }

    fn at(x: f64, y: f64, z: f64) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    fn coil_raw() -> Value {
        json!({"kind": "helical_sweep", "value": {
            "section": {"kind": "generated", "placement": "center",
                "shape": {"kind": "circle", "value": {"diameter": literal(1.0)}}},
            "helix": {"start": {"kind": "radius", "radius": {"kind": "diameter", "value": w()}},
                "shape": {"kind": "helix", "value": {"law": {"kind": "pitch_height",
                    "value": {"pitch": literal(5.0), "height": w()}}}}},
            "output": {"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}},
            "native_options": {}}})
    }

    fn coil_row() -> Value {
        json!({"construction": {
            "placement": {"kind": "explicit", "origin": at(0.0, 0.0, 1.0),
                "axis": at(0.0, 0.0, 1.0), "radial": at(1.0, 0.0, 0.0)},
            "diameter": 2.0,
            "extent": {"kind": "height_pitch", "height": 20.0, "pitch": 5.0},
            "section": {"kind": "circular", "diameter": 1.0},
            "section_placement": "center", "clockwise": true, "taper": 0.0},
            "result": {"kind": "new_body"}})
    }

    fn run_coil(row: &Value, raw: &Value) -> Result<Value, String> {
        with_source(|source| coil(source, "f1", row, raw))
    }

    #[test]
    fn a_coil_states_its_axis_start_winding_hand_and_section() {
        let out = run_coil(&coil_row(), &coil_raw()).unwrap();
        assert_eq!(out["kind"], "coil");
        assert_eq!(
            out["axis"],
            json!({"through": [0.0, 0.0, 1.0], "direction": [0.0, 0.0, 1.0]})
        );
        assert_eq!(out["start_direction"], json!([1.0, 0.0, 0.0]));
        assert_eq!(
            out["diameter"],
            json!({"value": 2.0, "unit": "mm", "parameter": "w"})
        );
        assert_eq!(out["pitch"], json!({"value": 5.0, "unit": "mm"}));
        assert_eq!(out["height"]["value"], 20.0);
        assert_eq!(out["turns"], json!({"value": 4.0}));
        assert_eq!(out["stated"], json!(["pitch", "height"]));
        assert_eq!(out["hand"], "right");
        assert_eq!(
            out["section"],
            json!({"kind": "circle", "diameter": {"value": 1.0, "unit": "mm"}})
        );
        assert_eq!(out["section_placement"], "center");
        assert_eq!(out["section_plane"], "not_stated");
        assert_eq!(out["solid"], true);
        assert_eq!(out["effect"], json!({"result": "new_body"}));
    }

    #[test]
    fn the_other_laws_derive_the_third_value_and_a_cut_names_its_effect() {
        let mut row = coil_row();
        row["construction"]["extent"] =
            json!({"kind": "revolutions_pitch", "revolutions": 3.0, "pitch": 4.0});
        row["construction"]["clockwise"] = json!(false);
        row["result"] = json!({"kind": "boolean", "operation": "cut"});
        let out = run_coil(&row, &coil_raw()).unwrap();
        assert_eq!(out["height"]["value"], 12.0);
        assert_eq!(out["turns"]["value"], 3.0);
        assert_eq!(out["stated"], json!(["pitch", "turns"]));
        assert_eq!(out["hand"], "left");
        assert_eq!(out["effect"]["result"], "cut");
        row["construction"]["extent"] =
            json!({"kind": "revolutions_height", "revolutions": 4.0, "height": 10.0});
        let out = run_coil(&row, &coil_raw()).unwrap();
        assert_eq!(out["pitch"]["value"], 2.5);
    }

    #[test]
    fn a_triangle_section_states_its_size_and_apex_and_a_square_is_refused() {
        let mut row = coil_row();
        row["construction"]["section"] = json!({"kind": "square", "size": 2.0});
        assert!(run_coil(&row, &coil_raw()).unwrap_err().contains("square"));
        row["construction"]["section"] = json!({"kind": "internal_triangle", "size": 3.0});
        row["construction"]["section_placement"] = json!("center");
        let mut raw = coil_raw();
        raw["value"]["section"]["shape"] =
            json!({"kind": "triangle", "value": {"size": literal(3.0), "apex": "inward"}});
        let out = run_coil(&row, &raw).unwrap();
        assert_eq!(
            out["section"],
            json!({"kind": "triangle", "altitude": {"value": 3.0, "unit": "mm"},
                "apex": "inward"})
        );
        assert_eq!(out["section_plane"], "through_axis");
        // Where a triangle off center lies on the helix is not stated.
        for placed in ["inside", "outside"] {
            row["construction"]["section_placement"] = json!(placed);
            assert!(run_coil(&row, &raw).unwrap_err().contains("which point"));
        }
        row["construction"]["section_placement"] = json!("center");
        // The row would call a missing apex an outward one.
        raw["value"]["section"]["shape"]["value"]
            .as_object_mut()
            .unwrap()
            .remove("apex");
        assert!(run_coil(&row, &raw).unwrap_err().contains("apex"));
    }

    #[test]
    fn a_coil_that_cannot_be_described_is_refused() {
        let refused = |change: &dyn Fn(&mut Value)| {
            let mut row = coil_row();
            change(&mut row);
            run_coil(&row, &coil_raw()).unwrap_err()
        };
        assert!(refused(&|row| row["construction"]["taper"] = json!(0.1)).contains("widens"));
        assert!(
            refused(&|row| row["construction"]["extent"] = json!({"kind": "spiral"}))
                .contains("spiral")
        );
        assert!(
            refused(&|row| row["construction"]["section"] = json!({"kind": "weird"}))
                .contains("section")
        );
        assert!(refused(&|row| row["construction"]["clockwise"] = Value::Null).contains("turning"));
        assert!(refused(&|row| row["construction"]["placement"] = json!({})).contains("placement"));
        assert!(refused(&|row| row["construction"]["extent"] =
            json!({"kind": "height_pitch", "height": 0.0, "pitch": 5.0}))
        .contains("positive"));
        assert!(refused(&|row| row["result"] = json!({})).contains("result"));
    }

    fn helix_row() -> Value {
        json!({"op": "join", "construction": {
            "profile": {"kind": "sketch", "value": "s1"},
            "axis_origin": at(0.0, 0.0, 0.0), "axis_direction": at(0.0, 0.0, 1.0),
            "law": "pitch_turns_angle", "pitch": 5.0,
            "travel": {"kind": "axial", "height": 10.0}, "turns": 2.0,
            "cone_angle": 0.0, "left_handed": true, "reversed": false}})
    }

    fn helix_raw() -> Value {
        json!({"kind": "helical_sweep", "value": {
            "helix": {"shape": {"kind": "helix", "value": {"law": {"kind": "pitch_turns",
                "value": {"pitch": literal(5.0), "turns": w()}}}}},
            "output": {"body": {"kind": "solid"},
                "boolean": {"kind": "apply", "op": {"kind": "join"}}},
            "native_options": {}, "source_settings": {"fcstd:Tolerance": literal(0.01)}}})
    }

    fn run_helix(row: &Value, raw: &Value) -> Result<Value, String> {
        with_source(|source| helical_sweep(source, "f1", row, raw))
    }

    #[test]
    fn a_helical_sweep_states_its_profile_axis_winding_and_hand() {
        let out = run_helix(&helix_row(), &helix_raw()).unwrap();
        assert_eq!(out["kind"], "helical_sweep");
        assert_eq!(out["profile"]["kind"], "boundaries");
        assert_eq!(out["profile"]["sketch"], "s1");
        assert_eq!(
            out["axis"],
            json!({"through": [0.0, 0.0, 0.0], "direction": [0.0, 0.0, 1.0]})
        );
        assert_eq!(out["pitch"], json!({"value": 5.0, "unit": "mm"}));
        assert_eq!(out["height"], json!({"value": 10.0, "unit": "mm"}));
        assert_eq!(out["turns"], json!({"value": 2.0, "parameter": "w"}));
        assert_eq!(out["stated"], json!(["pitch", "turns"]));
        assert_eq!(out["hand"], "left");
        assert_eq!(out["solid"], true);
        assert_eq!(out["source_options"], json!(["fcstd:Tolerance"]));
        assert_eq!(out["effect"]["result"], "join");
    }

    #[test]
    fn a_conical_or_unknown_helical_sweep_is_refused() {
        let mut row = helix_row();
        row["construction"]["cone_angle"] = json!(0.2);
        assert!(run_helix(&row, &helix_raw())
            .unwrap_err()
            .contains("conical"));
        let mut row = helix_row();
        row["construction"]["law"] = json!("other");
        assert!(run_helix(&row, &helix_raw()).is_err());
        let mut row = helix_row();
        row["construction"]["profile"] = json!({"kind": "sketch", "value": "missing"});
        assert!(run_helix(&row, &helix_raw()).is_err());
    }

    #[test]
    fn a_hollow_round_section_is_not_handed_over_as_a_full_one() {
        let mut row = coil_row();
        row["construction"]["section"]["inner_diameter"] = json!(0.5);
        let out = run_coil(&row, &coil_raw()).unwrap();
        assert_eq!(out["section"]["kind"], "hollow_circle");
        assert_eq!(out["section"]["inner_diameter"]["value"], 0.5);
    }
}
