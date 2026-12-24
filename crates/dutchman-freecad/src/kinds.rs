//! Saved steps the macro builds through [`PRELUDE`]: surfaces from lines and their thickening,
//! moved and replaced faces, corner chamfers, dogbones, bosses, boundary fills, parting drafts,
//! sheet bases and flanges, lofts with guides that leave them as they are, and sweeps that grow
//! their section.
//!
//! Each shape is worked out from the saved numbers, and the macro refuses any case where that
//! would not be exact.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::saved::{self, only, Frame, NEUTRAL};

/// Marks a row that needs [`PRELUDE`].
pub(crate) const MARK: &str = "kinds";

pub(crate) const PRELUDE: &str = include_str!("kinds.py");
/// Follows [`PRELUDE`] in a history of several bodies.
pub(crate) const BODIES: &str = include_str!("kinds_bodies.py");

fn kind_of(row: &Value) -> &str {
    row.get("type").and_then(Value::as_str).unwrap_or("unknown")
}

pub(crate) fn marked(row: &Value) -> bool {
    row.get(MARK).and_then(Value::as_bool) == Some(true)
}

/// Whether the history of `row` has to be written as named bodies.
pub(crate) fn needs_bodies(row: &Value) -> bool {
    marked(row) && matches!(kind_of(row), "boundary_fill" | "frame_member")
}

/// Whether `row` changes faces, so that a point saved later on one may be stale, and a pattern
/// of the step would not repeat it.
pub(crate) fn changes_faces(row: &Value) -> bool {
    marked(row) && !matches!(kind_of(row), "surface_extrude" | "loft" | "sweep")
}

fn set(row: &mut Value, key: &str, value: Value) {
    if let Some(fields) = row.as_object_mut() {
        fields.insert(key.to_owned(), value);
    }
}

fn given(row: &Value, key: &str) -> bool {
    row.get(key).is_some_and(|value| match value {
        Value::Null | Value::Bool(false) => false,
        Value::Array(items) => !items.is_empty(),
        _ => true,
    })
}

fn require(row: &Value, keys: &[&str]) -> Result<(), String> {
    match keys.iter().find(|key| !given(row, key)) {
        Some(key) => Err(format!("a step without its {key} is not supported yet")),
        None => Ok(()),
    }
}

/// How many items the list `key` of `row` holds.
fn count(row: &Value, key: &str) -> usize {
    row.get(key).and_then(Value::as_array).map_or(0, Vec::len)
}

fn frame(plane: &Value) -> Result<Value, String> {
    let frame = Frame::of(plane)
        .map_err(|_| "planes of this kind are not supported yet for this step".to_owned())?;
    Ok(json!({"type": "custom", "plane":
        {"origin": frame.origin, "x_dir": frame.x, "y_dir": frame.y}}))
}

/// A guide as the macro takes it: one curve of one sketch.
fn guide(value: &Value, role: &str) -> Result<Value, String> {
    only(value, &["sketch", "curves"], &[])?;
    match (
        value.get("sketch").and_then(Value::as_u64),
        value
            .get("curves")
            .and_then(Value::as_array)
            .map(Vec::as_slice),
    ) {
        (Some(sketch), Some([curve])) => {
            Ok(json!({"sketch": sketch, "curve": curve, "role": role}))
        }
        _ => Err("a guide of several curves is not supported yet".to_owned()),
    }
}

fn guided_loft(row: &mut Value) -> Result<(), String> {
    only(
        row,
        &["sections", "operation", "rails", "centerline"],
        NEUTRAL,
    )?;
    let sections = row
        .get("sections")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    if sections.len() != 2 || sections.iter().any(|s| s.get("point").is_some()) {
        return Err(
            "a guided loft between anything but two profiles is not supported yet".to_owned(),
        );
    }
    let mut guides = Vec::new();
    for rail in row
        .get("rails")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        guides.push(guide(rail, "rail")?);
    }
    if let Some(line) = row.get("centerline").filter(|line| !line.is_null()) {
        guides.push(guide(line, "centerline")?);
    }
    if let Some(fields) = row.as_object_mut() {
        fields.remove("rails");
        fields.remove("centerline");
        fields.insert("guides".to_owned(), guides.into());
    }
    Ok(())
}

fn tapered_sweep(row: &mut Value, sketches: &HashMap<u64, Value>) -> Result<(), String> {
    only(
        row,
        &[
            "sketch",
            "profiles",
            "path_sketch",
            "path",
            "operation",
            "whole_curves",
            "rails",
            "scale",
        ],
        NEUTRAL,
    )?;
    if count(row, "path") != 1 {
        return Err("a tapered sweep along anything but one line is not supported yet".to_owned());
    }
    if given(row, "rails") {
        if given(row, "scale") {
            return Err("a sweep with both a rail and a scale is not supported yet".to_owned());
        }
        let rails = row
            .get("rails")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let [rail] = rails else {
            return Err("a sweep with several rails is not supported yet".to_owned());
        };
        let rail = guide(rail, "rail")?;
        if let Some(fields) = row.as_object_mut() {
            fields.remove("rails");
            fields.insert("guides".to_owned(), json!([rail]));
        }
    }
    saved::profiles(row, sketches)
}

/// A sheet step is built from its rule's sizes, which the reader leaves out when the rule is
/// in inches or when a flange's sheet cannot be told.
fn sheet_rule(row: &Value) -> Result<(), String> {
    if ["/sheet_rule/thickness", "/sheet_rule/bend_radius"]
        .iter()
        .all(|size| row.pointer(size).is_some_and(Value::is_string))
    {
        Ok(())
    } else {
        Err("its sheet rule's thickness and bend radius are not in the design".to_owned())
    }
}

/// Whether `row` is a fillet of a style built here.
pub(crate) fn styled(row: &Value) -> bool {
    matches!(
        row.pointer("/style/type").and_then(Value::as_str),
        Some("chord" | "two_distance")
    )
}

/// A frame member's library profile, with only the sizes the macro draws.
fn section(picked: &Value) -> Result<(), String> {
    let refused = || "this frame profile is not supported yet".to_owned();
    only(picked, &["profile", "source"], &[])?;
    if picked.get("source").and_then(Value::as_str) != Some("library") {
        return Err(refused());
    }
    let profile = picked.get("profile").ok_or_else(refused)?;
    let sizes: &[&str] = match profile.get("kind").and_then(Value::as_str) {
        Some("round_bar") => &["diameter"],
        Some("round_tube") => &["diameter", "wall"],
        Some("bar") => &["width", "height", "corner_radius"],
        Some("rect_tube") => &["width", "height", "wall", "outer_radius", "inner_radius"],
        _ => return Err(refused()),
    };
    only(profile, sizes, &["kind"])
}

/// Checks a row of one of the kinds built here, puts it in the terms the macro reads, and marks
/// it. `false` for any other row, which is left alone.
pub(crate) fn prepare(row: &mut Value, sketches: &HashMap<u64, Value>) -> Result<bool, String> {
    let kind = kind_of(row).to_owned();
    let keys: &[&str] = match kind.as_str() {
        "surface_extrude" => &["sketch", "curves", "extent", "whole_curves"],
        "thicken" => &["bodies", "thickness", "symmetric", "operation"],
        "replace_face" => &["faces", "target", "body"],
        "transform_face" => &[
            "face",
            "body",
            "translate",
            "rotate_axis",
            "origin",
            "angle",
        ],
        "vertex_chamfer" => &["vertices", "distance", "distance2", "distance3", "body"],
        "dogbone" => &["edges", "faces", "diameter", "body"],
        "boss" => &[
            "position",
            "direction",
            "diameter",
            "height",
            "hole_diameter",
            "hole_depth",
            "body",
        ],
        "boundary_fill" => &["tools", "planes", "cells", "operation", "remove_tools"],
        "parting_draft" => &["plane", "angle", "method", "normal", "body"],
        "sheet_base" => &["sketch", "profiles", "rule", "flip", "sheet_rule"],
        // The K-factor and the bend allowance shape the flat pattern, not the part.
        "sheet_flange" => &[
            "edges",
            "height",
            "angle",
            "radius",
            "position",
            "flip",
            "body",
            "height_from",
            "k_factor",
            "bend_allowance",
            "sheet_rule",
        ],
        "loft" if given(row, "rails") || given(row, "centerline") => {
            guided_loft(row)?;
            set(row, MARK, Value::Bool(true));
            return Ok(true);
        }
        "delete_face" => &["faces", "grow", "body"],
        "split_face" => &["faces", "plane", "body"],
        "revolve" if given(row, "angle2") => &[
            "sketch",
            "profiles",
            "axis",
            "angle",
            "angle2",
            "operation",
            "convention",
            "join_profile_arcs",
            "join_profile_curves",
        ],
        "fillet" if styled(row) => &[
            "edges",
            "radius",
            "style",
            "tangent_chain",
            "turn",
            "overflow",
            "body",
        ],
        "frame_member" => &[
            "path_sketch",
            "lines",
            "names",
            "profile",
            "section_face_order",
        ],
        "sweep" if given(row, "rails") || given(row, "scale") => {
            if given(row, "twist") || given(row, "orientation") {
                return Ok(false);
            }
            tapered_sweep(row, sketches)?;
            set(row, MARK, Value::Bool(true));
            return Ok(true);
        }
        _ => return Ok(false),
    };
    only(row, keys, NEUTRAL)?;
    match kind.as_str() {
        "surface_extrude" => {
            require(row, &["sketch", "curves", "extent"])?;
            let extent = row.get("extent").unwrap_or(&Value::Null);
            only(
                extent,
                &[
                    "distance",
                    "distance2",
                    "direction",
                    "start_offset",
                    "convention",
                ],
                &[],
            )?;
            require(extent, &["distance"])?;
        }
        "thicken" => {
            require(row, &["thickness"])?;
            if count(row, "bodies") != 1 {
                return Err("thickening several surfaces is not supported yet".to_owned());
            }
            if row.get("operation").and_then(Value::as_str) != Some("new_body") {
                return Err("thickening into another body is not supported yet".to_owned());
            }
        }
        "replace_face" => {
            require(row, &["target"])?;
            if count(row, "faces") != 1 {
                return Err("replacing several faces is not supported yet".to_owned());
            }
            let target = frame(row.get("target").unwrap_or(&Value::Null))?;
            set(row, "target", target);
        }
        "transform_face" => require(row, &["face", "translate"])?,
        "vertex_chamfer" => require(row, &["vertices", "distance"])?,
        "dogbone" => {
            require(row, &["diameter"])?;
            if !given(row, "faces") && !given(row, "edges") {
                return Err("it names no faces or edges".to_owned());
            }
        }
        "boss" => {
            require(row, &["position", "diameter", "height"])?;
            if given(row, "hole_diameter") != given(row, "hole_depth") {
                return Err("a boss hole without both its sizes is not supported yet".to_owned());
            }
        }
        "boundary_fill" => {
            require(row, &["tools", "cells"])?;
            if row.get("operation").and_then(Value::as_str) != Some("new_body") {
                return Err("a fill into another body is not supported yet".to_owned());
            }
            if let Some(planes) = row.get("planes").and_then(Value::as_array) {
                let planes = planes.iter().map(frame).collect::<Result<Vec<_>, _>>()?;
                set(row, "planes", planes.into());
            }
        }
        "parting_draft" => {
            require(row, &["plane", "angle", "normal"])?;
            if row.get("method").and_then(Value::as_str) != Some("shrink") {
                return Err("a parting draft that enlarges is not supported yet".to_owned());
            }
            let plane = frame(row.get("plane").unwrap_or(&Value::Null))?;
            set(row, "plane", plane);
        }
        "sheet_base" => {
            require(row, &["sketch"])?;
            sheet_rule(row)?;
            saved::profiles(row, sketches)?;
        }
        "delete_face" => {
            require(row, &["faces"])?;
            if !given(row, "grow") {
                return Err(
                    "deleting faces without closing the gap is not supported yet".to_owned(),
                );
            }
        }
        "split_face" => {
            require(row, &["faces", "plane"])?;
            let plane = frame(row.get("plane").unwrap_or(&Value::Null))?;
            set(row, "plane", plane);
        }
        "revolve" => {
            require(row, &["sketch", "axis", "angle"])?;
            if row.pointer("/axis/type").and_then(Value::as_str) != Some("world")
                || row.get("operation").and_then(Value::as_str) == Some("intersect")
                || row.get("convention").and_then(Value::as_str) != Some("sketch_normal")
            {
                return Err("this two sided revolve is not supported yet".to_owned());
            }
            saved::profiles(row, sketches)?;
            set(row, "type", "two_sided_revolve".into());
        }
        "fillet" => {
            require(row, &["edges", "radius"])?;
            set(row, "type", "styled_fillet".into());
        }
        "frame_member" => {
            require(row, &["path_sketch", "lines", "profile"])?;
            section(row.get("profile").unwrap_or(&Value::Null))?;
        }
        _ => {
            require(row, &["edges", "height", "angle"])?;
            sheet_rule(row)?;
            if !matches!(
                row.get("position").and_then(Value::as_str),
                None | Some("inside")
            ) {
                return Err("this flange position is not supported yet".to_owned());
            }
            if !matches!(
                row.get("height_from").and_then(Value::as_str),
                None | Some("outer")
            ) {
                return Err("a flange height measured this way is not supported yet".to_owned());
            }
        }
    }
    set(row, MARK, Value::Bool(true));
    Ok(true)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn prepared(mut row: Value) -> Result<Value, String> {
        prepare(&mut row, &HashMap::new()).map(|_| row)
    }

    #[test]
    fn a_marked_row_carries_frames_and_single_guides() {
        let fill = prepared(
            json!({"type": "boundary_fill", "tools": ["A"], "cells": [[0, 0, 0]],
            "operation": "new_body",
            "planes": [{"type": "offset", "base": {"type": "origin", "name": "XY"},
                "distance": "4 mm"}]}),
        )
        .unwrap();
        assert!(marked(&fill) && needs_bodies(&fill));
        assert_eq!(fill["planes"][0]["plane"]["origin"], json!([0.0, 0.0, 4.0]));
        let loft = prepared(json!({"type": "loft",
            "sections": [{"sketch": 1}, {"sketch": 2}],
            "rails": [{"sketch": 3, "curves": ["l1"]}],
            "centerline": {"sketch": 4, "curves": ["l2"]}}))
        .unwrap();
        assert!(loft.get("rails").is_none() && loft.get("centerline").is_none());
        assert_eq!(loft["guides"][1]["role"], "centerline");
        assert!(!changes_faces(&loft));
    }

    #[test]
    fn styles_and_two_sided_revolves_take_their_own_row_types() {
        let chord = prepared(
            json!({"type": "fillet", "edges": [[0, 0, 0]], "radius": "4 mm",
            "style": {"type": "chord"}}),
        )
        .unwrap();
        assert_eq!(chord["type"], "styled_fillet");
        let member = json!({"type": "frame_member", "path_sketch": 1, "lines": ["l1"],
            "profile": {"source": "library",
                "profile": {"kind": "round_bar", "diameter": "10 mm"}}});
        assert!(needs_bodies(&prepared(member).unwrap()));
        let open = prepared(json!({"type": "delete_face", "faces": [[0, 0, 0]]}));
        assert!(open.unwrap_err().contains("closing the gap"));
    }

    #[test]
    fn what_would_not_be_exact_is_refused_by_name() {
        for (row, word) in [
            (
                json!({"type": "thicken", "bodies": ["A"], "thickness": "2 mm",
                    "operation": "join"}),
                "another body",
            ),
            (
                json!({"type": "replace_face", "faces": [[0, 0, 0], [1, 0, 0]],
                    "target": {"type": "origin", "name": "XY"}}),
                "several faces",
            ),
            (
                json!({"type": "boss", "position": [0, 0, 0], "diameter": "8 mm",
                    "height": "9 mm", "draft": "1 deg"}),
                "draft",
            ),
            (
                json!({"type": "sheet_base", "sketch": 1}),
                "sheet rule's thickness",
            ),
            (
                json!({"type": "sheet_flange", "edges": [[0, 0, 0]], "height": "9 mm",
                    "angle": "90 deg"}),
                "sheet rule's thickness",
            ),
            (
                json!({"type": "sheet_flange", "edges": [[0, 0, 0]], "height": "9 mm",
                    "angle": "90 deg", "position": "outside",
                    "sheet_rule": {"thickness": "1 mm", "bend_radius": "1 mm"}}),
                "position",
            ),
            (
                json!({"type": "parting_draft", "angle": "5 deg", "normal": [0, 0, 1],
                    "plane": {"type": "origin", "name": "XY"}}),
                "enlarges",
            ),
        ] {
            let why = prepared(row).unwrap_err();
            assert!(why.contains(word), "{why}");
        }
    }

    #[test]
    fn a_plain_loft_and_a_twisted_sweep_are_left_alone() {
        for row in [
            json!({"type": "loft", "sections": [{"sketch": 1}, {"sketch": 2}]}),
            json!({"type": "sweep", "path": ["l1"], "twist": "90 deg", "scale": "0.5"}),
        ] {
            assert!(!marked(&prepared(row).unwrap()));
        }
    }
}
