//! Bends of a sheet along a line, cuts that open it, and seams at its corners. They are read from
//! the design: the projection has no row for a cut or a seam, and only a partial one for a bend.

use serde_json::{json, Value};

use super::super::super::json::{kind, payload, text, vector};
use super::super::super::pick::{states_only, NAME_AND_WITNESS};
use super::super::super::{ops, sheet, sketch::Sketches};
use super::super::geometry::number;
use super::super::{faces, picks, Source};
use super::again::{plain, FREECAD_FACTOR};
use super::{all_stored, complete, given, normal, walk_settled, with_rule};

/// The most corners one seam is read with.
const MAX_CORNERS: usize = 10_000;

fn word(value: &Value, key: &str, known: &[&'static str]) -> Option<&'static str> {
    let stated = text(value, key)?;
    known.iter().copied().find(|word| *word == stated)
}

/// Refuses a step with a setting that isn't read, apart from the options in `read`.
fn settled(raw: &Value, read: &[&str]) -> Result<(), String> {
    let step = payload(raw);
    ops::refuse_stated(step, &["kind", "native_options", "source_settings"], &[])?;
    let options = step.get("native_options").and_then(Value::as_object);
    let unread = options
        .into_iter()
        .flat_map(|options| options.keys())
        .any(|name| !read.contains(&name.as_str()));
    if unread || step.get("source_settings").is_some_and(ops::stated) {
        return Err(
            "it has sheet-metal options that are not read, so it can't be rebuilt from what is stated"
                .to_owned(),
        );
    }
    Ok(())
}

/// A size the design can leave to the sheet's rule: `null` when it states none.
fn left_open(source: &Source<'_>, stated: Option<&Value>, what: &str) -> Result<Value, String> {
    match stated.filter(|stated| !stated.is_null()) {
        None => Ok(Value::Null),
        Some(stated) => source
            .stated(Some(stated), "mm")
            .map_err(|why| format!("its {what}: {why}")),
    }
}

/// An existing sheet bent along a sketch line. `row` is the projected fold, or empty when the
/// projection has refused it.
pub(super) fn fold(source: &Source<'_>, row: &Value, raw: &Value) -> Result<Value, String> {
    settled(raw, &[FREECAD_FACTOR])?;
    let given = given(raw);
    let factor = payload(raw).pointer(&format!("/native_options/{FREECAD_FACTOR}"));
    // The row marks both an option of the step and one of a rule applied before it. Only a step
    // with a radius and a K-factor of its own takes nothing from that rule.
    if factor.is_none() || given.get("radius").is_none_or(Value::is_null) {
        complete(row)?;
    }
    // A rule applied to the sheet can give the radius, which only the row says.
    let ruled = number(row, "radius");
    let missing: Vec<&str> = sheet::fold_missing(given)
        .into_iter()
        .filter(|what| ruled.is_none() || *what != sheet::FOLD_RADIUS)
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "it bends the sheet along a line, and the file doesn't state {}",
            missing.join(", ")
        ));
    }
    ops::refuse_stated(
        given,
        &[
            "line",
            "angle",
            "radius",
            "radius_side",
            "flat_length",
            "zone",
            "line_face",
            "fixed_side",
        ],
        &[],
    )?;
    let own = given.get("radius").filter(|radius| !radius.is_null());
    let (radius, radius_side) = match own {
        Some(radius) => (
            source
                .stated(Some(radius), "mm")
                .map_err(|why| format!("its bend radius: {why}"))?,
            word(given, "radius_side", &["inside", "outside"])
                .ok_or("which side of the sheet its radius is measured on is not known")?,
        ),
        // The radius of a rule is an inside radius, or the projection refuses the rule.
        None => (
            source.dimension(ruled.ok_or("its bend radius is not stated")?, "mm", None),
            "inside",
        ),
    };
    let turned = given.get("angle").filter(|angle| !angle.is_null());
    let turn = match (turned, given.get("flat_length").filter(|v| !v.is_null())) {
        (Some(angle), None) => json!({"kind": "angle", "angle": source
            .stated(Some(angle), "rad")
            .map_err(|why| format!("its angle: {why}"))?}),
        (None, Some(length)) => json!({"kind": "flat_length", "length": source
            .stated(Some(length), "mm")
            .map_err(|why| format!("the flat length it rolls up: {why}"))?}),
        _ => return Err("it states both an angle and a flat length".to_owned()),
    };
    let factor = match factor {
        Some(option) => Some(
            plain(source, option)
                .filter(|factor| (0.0..=1.0).contains(factor))
                .ok_or("its K-factor is not a number from 0 to 1")?,
        ),
        None => number(row, "neutral_factor"),
    };
    Ok(
        json!({"kind": "sheet_fold", "line": fold_line(source, given)?,
        "stays": word(given, "fixed_side", &["left", "right"])
            .ok_or("which side of the line stays is not known")?,
        "turn": turn, "radius": radius, "radius_side": radius_side,
        "zone": match text(given, "zone") {
            Some("moving_side") => "moving_side",
            Some("centered") => "centered",
            Some("fixed_side") => "staying_side",
            _ => return Err("where the bend lies against the line is not known".to_owned()),
        },
        "line_face": word(given, "line_face", &["inner", "outer"])
            .ok_or("which face of the sheet holds the line is not known")?,
        "k_factor": factor}),
    )
}

/// The one straight sketch curve a sheet is bent along.
fn fold_line(source: &Source<'_>, given: &Value) -> Result<Value, String> {
    let line = given
        .get("line")
        .ok_or("the line it bends along is not stated")?;
    let picks = line
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .map(Vec::as_slice);
    let Some([pick]) = picks else {
        return Err(
            "it bends the sheet along several lines at once, which dutchman.history/1 has no \
            description for yet"
                .to_owned(),
        );
    };
    let target = pick.get("target").unwrap_or(&Value::Null);
    if kind(target) != Some("sketch_entity") {
        return Err(
            "it bends the sheet along an edge, and the file doesn't say which way the edge runs, \
            so which side stays is not known"
                .to_owned(),
        );
    }
    let curve = payload(target)
        .as_str()
        .filter(|_| states_only(pick, NAME_AND_WITNESS))
        .ok_or("the line it bends along is not stated")?;
    let row = source
        .curves
        .get(curve)
        .ok_or("the line it bends along is not in a sketch we can read")?;
    if row.pointer("/geometry/kind").and_then(Value::as_str) != Some("line") {
        return Err("it bends the sheet along a curve that is not a straight line".to_owned());
    }
    let sketch = text(row, "sketch").ok_or("the sketch of its line is not stated")?;
    Ok(json!({"sketch": sketch, "curve": curve}))
}

/// A cut that opens the sheet without bending it.
pub(super) fn rip(source: &Source<'_>, id: &str, raw: &Value) -> Result<Value, String> {
    settled(raw, &[])?;
    let given = given(raw);
    match kind(given) {
        Some("faces") => {
            ops::refuse_stated(given, &["kind", "faces"], &[])?;
            Ok(json!({"kind": "sheet_rip", "cut": {"kind": "faces",
                "faces": faces::picked(source, id, given.get("faces"), "the faces it removes")?}}))
        }
        Some("along") => {
            ops::refuse_stated(given, &["kind", "path", "width"], &[])?;
            let path = given
                .get("path")
                .ok_or("the line it cuts along is not stated")?;
            let cut = rip_path(source, id, path)?;
            let opening = opening(source, given.get("width").unwrap_or(&Value::Null))?;
            // An edge has no direction in the file, so it has no left and no right.
            if text(&cut, "kind") == Some("edges")
                && matches!(text(&opening, "side"), Some("left" | "right"))
            {
                return Err(
                    "it opens to one side of an edge, and the file doesn't say which way the edge \
                    runs"
                        .to_owned(),
                );
            }
            Ok(json!({"kind": "sheet_rip", "cut": cut, "opening": opening}))
        }
        _ => Err("what it cuts is not known".to_owned()),
    }
}

/// What a cut along a path removes.
fn opening(source: &Source<'_>, width: &Value) -> Result<Value, String> {
    match kind(width) {
        Some("tear") => Ok(json!({"kind": "tear"})),
        Some("gap") => {
            ops::refuse_stated(width, &["kind", "gap", "side"], &[])?;
            Ok(
                json!({"kind": "gap", "gap": left_open(source, width.get("gap"), "gap")?,
                "side": match width.get("side").filter(|side| !side.is_null()) {
                    None => "not_stated",
                    Some(_) => word(width, "side", &["centered", "left", "right"])
                        .ok_or("which side of its line the gap lies on is not known")?,
                }}),
            )
        }
        _ => Err("how wide it opens the sheet is not known".to_owned()),
    }
}

/// The path of a cut, whose operands stand beside its `kind`.
fn rip_path(source: &Source<'_>, id: &str, path: &Value) -> Result<Value, String> {
    let point = |key: &str| {
        let what = "an end of the line it cuts along";
        vector(faces::resolved(path.get(key), what)?)
            .filter(|point| point.iter().all(|n| n.is_finite()))
            .ok_or_else(|| format!("{what} is not usable"))
    };
    let face = || {
        let found = faces::picked(source, id, path.get("face"), "the face it cuts")?;
        match <[Value; 1]>::try_from(found) {
            Ok([face]) => Ok(face),
            Err(_) => Err("it cuts a line in more than one face".to_owned()),
        }
    };
    match kind(path) {
        Some("ruling") => {
            ops::refuse_stated(path, &["kind", "face", "at"], &[])?;
            Ok(json!({"kind": "across_face", "face": face()?, "from": point("at")?}))
        }
        Some("line") => {
            ops::refuse_stated(path, &["kind", "face", "from", "to"], &[])?;
            Ok(
                json!({"kind": "line", "face": face()?, "from": point("from")?,
                "to": point("to")?}),
            )
        }
        Some("edges") => Ok(json!({"kind": "edges", "edges": edges(source, id, path)?})),
        Some("sketched") => {
            ops::refuse_stated(path, &["kind", "profile", "through"], &[])?;
            let selection = path
                .get("profile")
                .ok_or("the sketch lines it cuts along are not stated")?;
            let (sketch, curves) = sheet::contour_profile(selection, &Sketches::new(source.design))
                .map_err(|_| {
                    "the sketch curves it cuts along are not one chain of lines and arcs that we \
                    can read"
                })?;
            let curves: Vec<Value> = curves.into_iter().map(Value::from).collect();
            let walk = if walk_settled(source, &curves) {
                "as_listed"
            } else {
                "not_stated"
            };
            let through = match text(path, "through") {
                Some("sketch_wall") => "sketch_wall",
                Some("projected") => "along_sketch_normal",
                _ => return Err("which wall it cuts is not known".to_owned()),
            };
            Ok(json!({"kind": "sketch",
                "normal": normal(source, &json!({"kind": "sketch", "value": sketch}))?,
                "profile": {"kind": "curves", "sketch": sketch, "curves": curves},
                "walk": walk, "through": through}))
        }
        _ => Err("the line it cuts along is not known".to_owned()),
    }
}

/// The edges a selection of the design picks, all of them on the shape stored before the step.
fn edges(source: &Source<'_>, id: &str, selection: &Value) -> Result<Vec<Value>, String> {
    let (edges, spreads) = picks::blend_edges(source, id, selection);
    if spreads {
        return Err("the edges it works on are not listed".to_owned());
    }
    all_stored(edges)
}

/// Corners where two walls meet, closed to a seam.
pub(super) fn seam(source: &Source<'_>, id: &str, raw: &Value) -> Result<Value, String> {
    settled(raw, &[])?;
    let given = given(raw);
    ops::refuse_stated(given, &["corners", "seam", "relief", "rule"], &[])?;
    let corners = given
        .get("corners")
        .and_then(Value::as_array)
        .filter(|corners| !corners.is_empty() && corners.len() <= MAX_CORNERS)
        .ok_or("the corners it closes are not stated")?
        .iter()
        .map(|corner| {
            let [one, other] = corner.as_array().map_or(&[][..], Vec::as_slice) else {
                return Err("a corner it closes doesn't have two edges".to_owned());
            };
            let one_edge =
                |selection: &Value| match <[Value; 1]>::try_from(edges(source, id, selection)?) {
                    Ok([edge]) => Ok(edge),
                    Err(_) => Err("a wall at a corner it closes has more than one edge".to_owned()),
                };
            let (one, other) = (one_edge(one)?, one_edge(other)?);
            if one == other {
                return Err("a corner it closes names one edge twice".to_owned());
            }
            Ok(json!({"edges": [one, other]}))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let form = given.get("seam").unwrap_or(&Value::Null);
    let value = payload(form);
    let form = match kind(form) {
        Some("butt") => {
            ops::refuse_stated(value, &["gap"], &[])?;
            json!({"kind": "butt", "gap": left_open(source, value.get("gap"), "seam gap")?})
        }
        Some("overlap") => {
            ops::refuse_stated(value, &["gap", "over"], &[])?;
            json!({"kind": "overlap", "gap": left_open(source, value.get("gap"), "seam gap")?,
            "over": match value.get("over").filter(|over| !over.is_null()) {
                None => "not_stated",
                Some(_) => word(value, "over", &["first", "second"])
                    .ok_or("which wall overlaps the other is not known")?,
            }})
        }
        _ => return Err("how the walls meet at its seam is not known".to_owned()),
    };
    let relief = match given.get("relief").filter(|relief| !relief.is_null()) {
        None => Value::Null,
        Some(relief) => {
            let value = payload(relief);
            match kind(relief) {
                Some("absent") => json!({"kind": "none"}),
                Some("round") => {
                    json!({"kind": "round", "diameter":
                        left_open(source, value.get("diameter"), "relief diameter")?})
                }
                Some("square") => {
                    json!({"kind": "square", "width":
                        left_open(source, value.get("width"), "relief width")?})
                }
                Some("tear") => json!({"kind": "tear"}),
                Some("trim_to_bend") => json!({"kind": "trim_to_bend"}),
                _ => return Err("the relief at its corners is not known".to_owned()),
            }
        }
    };
    Ok(with_rule(
        json!({"kind": "sheet_corner_seam", "corners": corners, "seam": form, "relief": relief}),
        given,
    ))
}

/// Whether a selection names its faces. A reader that only has the source's own numbers for them
/// keeps those as `native` picks. Such a pick can't be found on a shape, unless the design has
/// resolved it.
fn identified(selection: &Value) -> bool {
    selection.pointer("/picks/kind").and_then(Value::as_str) == Some("named")
        && selection
            .pointer("/picks/value")
            .and_then(Value::as_array)
            .is_some_and(|picks| {
                !picks.is_empty()
                    && picks.iter().all(|pick| {
                        let target = pick.get("target").and_then(kind);
                        target.is_some_and(|target| target != "native")
                            || pick.get("resolved").is_some_and(ops::stated)
                    })
            })
}

/// Why a step that the design layer has no readable form for stays unread, in words of its own.
pub(super) fn why_unread(raw: &Value) -> Option<String> {
    let given = given(raw);
    let fixed = given.get("fixed").is_some_and(identified);
    let bends = given
        .get("bends")
        .is_some_and(|bends| kind(bends) == Some("all") || identified(bends));
    let undescribed = "which dutchman.history/1 has no description for yet";
    Some(match super::sheet_kind(raw)? {
        "unfold" if fixed && bends => {
            format!("it lays bends of the sheet flat so that later steps work on it unfolded, {undescribed}")
        }
        "unfold" => "it lays bends of the sheet flat so that later steps work on it unfolded, and \
            the file doesn't say in a form we can read which bends, or which face stays in place"
            .to_owned(),
        "refold" if bends => {
            format!("it bends the sheet back after an unfold, {undescribed}")
        }
        "refold" => "it bends the sheet back after an unfold, and the file doesn't say in a form \
            we can read which bends"
            .to_owned(),
        "flat_pattern" => "it is the finished sheet laid flat, and the file has no flat shape or \
            bend lines for it in a form we can read"
            .to_owned(),
        "native" if given.as_str() == Some("inventor:SheetMetalCornerSeam") => {
            "it closes the seam at a corner, and we don't know yet what the settings of its gap, \
            overlap, and relief mean"
                .to_owned()
        }
        _ => return None,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::super::super::tests::{feature_id, sketch_id};
    use super::super::again::tests::{curve, described, named, step};
    use super::super::tests::lit;
    use super::*;

    fn fold_step() -> Value {
        step(
            "bend",
            json!({"line": named(vec![curve(0)]), "angle": lit(1.0), "radius": lit(2.0),
                "radius_side": "outside", "zone": "fixed_side", "line_face": "inner",
                "fixed_side": "left"}),
        )
    }

    fn run(sheet_step: &Value) -> Result<Value, String> {
        described(sheet_step, vec![before()], |_| {})
    }

    /// The shape before the step: a wall of 10 by 30, and two of its edges.
    fn before() -> Value {
        let at = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
        let edge = |id: &str, end: Value, middle: Value, tangent: Value| {
            json!({"edge": id, "curve_kind": "line", "start": at(0.0, 0.0, 0.0), "end": end,
                "interior": middle, "tangent": tangent, "faces": ["face"]})
        };
        json!({"id": "before", "input_of": feature_id(2), "edges": ["e", "f"],
            "faces": ["face"], "bodies": ["body"],
            "face_geometry": [{"face": "face", "reversed": false, "surface": {"kind": "plane",
                "origin": at(0.0, 0.0, 0.0), "normal": at(0.0, 1.0, 0.0)}}],
            "face_owners": [{"face": "face", "body": "body"}],
            "edge_geometry": [
                edge("e", at(0.0, 0.0, 30.0), at(0.0, 0.0, 15.0), at(0.0, 0.0, 1.0)),
                edge("f", at(10.0, 0.0, 0.0), at(5.0, 0.0, 0.0), at(1.0, 0.0, 0.0))]})
    }

    fn picked(of: &str, id: &str) -> Value {
        named(vec![json!({"kind": of, "value": id})])
    }

    /// The wall, as the result of the step that built it.
    fn one_face() -> Value {
        let mut face = named(vec![
            json!({"kind": "feature_result", "value": feature_id(1)}),
        ]);
        face["picks"]["value"][0]["resolved"] = json!([{"kind": "face", "value": "face"}]);
        face
    }

    #[test]
    fn a_bend_along_a_line_states_its_line_side_angle_radius_and_place() {
        let line = json!({"sketch": sketch_id(1), "curve": "test:design:sketch-entity#10"});
        let plain = run(&fold_step()).unwrap();
        assert_eq!(
            plain,
            json!({"kind": "sheet_fold", "line": line, "stays": "left",
                "turn": {"kind": "angle", "angle": {"value": 1.0, "unit": "rad"}},
                "radius": {"value": 2.0, "unit": "mm"}, "radius_side": "outside",
                "zone": "staying_side", "line_face": "inner", "k_factor": null})
        );
        // FreeCAD keeps the K-factor as an option, which the projection refuses.
        let mut with_factor = fold_step();
        with_factor["native_options"] =
            json!({"fcstd:kfactor": {"kind": "real", "value": lit(0.44)}});
        let mut out = run(&with_factor).unwrap();
        assert_eq!(out["k_factor"], 0.44);
        out["k_factor"] = Value::Null;
        assert_eq!(out, plain);
    }

    #[test]
    fn a_rolled_bend_states_the_flat_length_it_takes() {
        let mut rolled = fold_step();
        let fields = rolled["kind"]["value"].as_object_mut().unwrap();
        fields.remove("angle");
        fields.insert("flat_length".into(), lit(25.0));
        assert_eq!(
            run(&rolled).unwrap()["turn"],
            json!({"kind": "flat_length", "length": {"value": 25.0, "unit": "mm"}})
        );
    }

    #[test]
    fn a_bend_along_a_line_that_leaves_something_out_is_refused() {
        for (key, reason) in [
            ("angle", "its angle"),
            ("radius", "its radius"),
            ("radius_side", "which side of the sheet its radius"),
            ("zone", "where the bend lies"),
            ("line_face", "which face of the sheet"),
            ("fixed_side", "which side of the line stays put"),
        ] {
            let mut open = fold_step();
            open["kind"]["value"].as_object_mut().unwrap().remove(key);
            let why = run(&open).unwrap_err();
            assert!(why.contains("the file doesn't state"), "{why}");
            assert!(why.contains(reason), "{why}");
        }
        for (line, reason) in [
            (picked("edge", "e"), "which way the edge runs"),
            (named(vec![curve(0), curve(2)]), "several lines"),
            (picked("sketch_entity", "gone"), "not in a sketch"),
        ] {
            let mut other = fold_step();
            other["kind"]["value"]["line"] = line;
            let why = run(&other).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
        for (name, value, reason) in [
            ("fcstd:kfactor", 1.4, "from 0 to 1"),
            ("test:other", 0.4, "options"),
        ] {
            let mut with = fold_step();
            with["native_options"][name] = json!({"kind": "real", "value": lit(value)});
            let why = run(&with).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
    }

    #[test]
    fn a_rip_states_what_it_cuts_and_how_wide_it_opens() {
        let faces = step("rip", json!({"kind": "faces", "faces": one_face()}));
        let out = run(&faces).unwrap();
        assert_eq!(out["kind"], "sheet_rip");
        assert_eq!(out["cut"]["kind"], "faces");
        assert_eq!(out["cut"]["faces"][0]["known"], "stored");
        assert!(out.get("opening").is_none());

        let point = |x: f64, z: f64| {
            json!({"inputs": [], "after": [], "resolved_in": {},
                "resolved": {"x": x, "y": 0.0, "z": z}})
        };
        let line = step(
            "rip",
            json!({"kind": "along",
                "path": {"kind": "line", "face": one_face(),
                    "from": point(0.0, 5.0), "to": point(10.0, 7.0)},
                "width": {"kind": "gap", "gap": lit(0.3), "side": "left"}}),
        );
        let out = run(&line).unwrap();
        assert_eq!(out["cut"]["kind"], "line");
        assert_eq!(out["cut"]["face"]["id"], "face");
        assert_eq!(out["cut"]["from"], json!([0.0, 0.0, 5.0]));
        assert_eq!(out["cut"]["to"], json!([10.0, 0.0, 7.0]));
        assert_eq!(
            out["opening"],
            json!({"kind": "gap", "gap": {"value": 0.3, "unit": "mm"}, "side": "left"})
        );

        let across = step(
            "rip",
            json!({"kind": "along", "path": {"kind": "ruling", "face": one_face(),
                "at": point(0.0, 5.0)}, "width": {"kind": "gap"}}),
        );
        let out = run(&across).unwrap();
        assert_eq!(out["cut"]["kind"], "across_face");
        assert_eq!(out["cut"]["from"], json!([0.0, 0.0, 5.0]));
        // The rule gives a gap that the step leaves open.
        assert_eq!(
            out["opening"],
            json!({"kind": "gap", "gap": null, "side": "not_stated"})
        );
    }

    #[test]
    fn a_rip_along_a_sketch_or_an_edge_names_its_curves() {
        let sketched = step(
            "rip",
            json!({"kind": "along", "path": {"kind": "sketched",
                "profile": named(vec![curve(0), curve(1)]), "through": "projected"},
                "width": {"kind": "tear"}}),
        );
        let out = run(&sketched).unwrap();
        assert_eq!(out["opening"], json!({"kind": "tear"}));
        assert_eq!(
            out["cut"],
            json!({"kind": "sketch", "normal": [0.0, 0.0, 1.0],
                "profile": {"kind": "curves", "sketch": sketch_id(1), "curves":
                    ["test:design:sketch-entity#10", "test:design:sketch-entity#11"]},
                "walk": "as_listed", "through": "along_sketch_normal"})
        );
        let mut path = picked("edge", "e");
        path["kind"] = json!("edges");
        let mut along = step(
            "rip",
            json!({"kind": "along", "path": path, "width": {"kind": "gap", "gap": lit(0.3),
                "side": "centered"}}),
        );
        let out = run(&along).unwrap();
        assert_eq!(out["cut"]["edges"][0]["id"], "e");
        along["kind"]["value"]["width"]["side"] = json!("left");
        assert!(run(&along).unwrap_err().contains("which way the edge runs"));
    }

    #[test]
    fn a_rip_that_is_not_settled_is_refused() {
        let along = |path: Value, width: Value| {
            run(&step(
                "rip",
                json!({"kind": "along", "path": path, "width": width}),
            ))
            .unwrap_err()
        };
        let sketched = json!({"kind": "sketched", "profile": named(vec![curve(0)]),
            "through": "sketch_wall"});
        let tear = json!({"kind": "tear"});
        assert!(along(sketched.clone(), json!({"kind": "native"})).contains("how wide"));
        let mut other = sketched;
        other["through"] = json!("elsewhere");
        assert!(along(other, tear.clone()).contains("which wall"));
        assert!(along(json!({"kind": "elsewhere"}), tear.clone()).contains("not known"));
        let ruling = json!({"kind": "ruling", "face": one_face()});
        assert!(along(ruling, tear.clone()).contains("is not stated"));
        let gone = json!({"kind": "edges", "at": {"kind": "input"},
            "picks": {"kind": "named", "value": [{"target": {"kind": "edge", "value": "gone"}}]}});
        assert!(along(gone, tear).contains("stores from before"));
        let mut with = step("rip", json!({"kind": "faces", "faces": one_face()}));
        with["native_options"] = json!({"test:other": {"kind": "real", "value": lit(1.0)}});
        assert!(run(&with).unwrap_err().contains("options"));
    }

    fn seam_step(form: Value, relief: Value) -> Value {
        step(
            "corner_seam",
            json!({"corners": [[picked("edge", "e"), picked("edge", "f")]], "seam": form,
                "relief": relief, "rule": "test:design:sheet-metal-rule#1"}),
        )
    }

    #[test]
    fn a_corner_seam_states_its_walls_form_and_relief() {
        let out = run(&seam_step(
            json!({"kind": "overlap", "value": {"gap": lit(0.2), "over": "second"}}),
            json!({"kind": "round", "value": {"diameter": lit(3.0)}}),
        ))
        .unwrap();
        assert_eq!(out["kind"], "sheet_corner_seam");
        assert_eq!(out["corners"][0]["edges"][0]["id"], "e");
        assert_eq!(out["corners"][0]["edges"][1]["id"], "f");
        assert_eq!(
            out["seam"],
            json!({"kind": "overlap", "gap": {"value": 0.2, "unit": "mm"}, "over": "second"})
        );
        assert_eq!(
            out["relief"],
            json!({"kind": "round", "diameter": {"value": 3.0, "unit": "mm"}})
        );
        assert_eq!(out["rule"], "test:design:sheet-metal-rule#1");
        let open = run(&seam_step(
            json!({"kind": "butt", "value": {}}),
            Value::Null,
        ))
        .unwrap();
        assert_eq!(open["seam"], json!({"kind": "butt", "gap": null}));
        assert_eq!(open["relief"], Value::Null);
        let bare = seam_step(
            json!({"kind": "butt", "value": {}}),
            json!({"kind": "absent"}),
        );
        assert_eq!(run(&bare).unwrap()["relief"], json!({"kind": "none"}));
    }

    #[test]
    fn a_corner_seam_that_is_not_settled_is_refused() {
        let butt = json!({"kind": "butt", "value": {}});
        let named_only = json!({"kind": "native", "value": "x"});
        let why = run(&seam_step(named_only.clone(), Value::Null)).unwrap_err();
        assert!(why.contains("how the walls meet"), "{why}");
        let why = run(&seam_step(butt.clone(), named_only)).unwrap_err();
        assert!(why.contains("the relief"), "{why}");
        let mut one = seam_step(butt, Value::Null);
        one["kind"]["value"]["corners"] = json!([[picked("edge", "e")]]);
        let why = run(&one).unwrap_err();
        assert!(why.contains("two edges"), "{why}");
        one["kind"]["value"]["corners"] = json!([[picked("edge", "e"), picked("edge", "e")]]);
        let why = run(&one).unwrap_err();
        assert!(why.contains("one edge twice"), "{why}");
    }

    #[test]
    fn each_step_without_a_readable_form_has_a_reason_of_its_own() {
        let mut said = Vec::new();
        for (kind, value, reason) in [
            ("unfold", json!({}), "which face stays in place"),
            ("refold", json!({}), "bends the sheet back"),
            ("flat_pattern", json!({}), "laid flat"),
            (
                "native",
                json!("inventor:SheetMetalCornerSeam"),
                "seam at a corner",
            ),
        ] {
            let why = run(&step(kind, value)).unwrap_err();
            assert!(why.contains(reason), "{why}");
            assert!(!said.contains(&why), "{why}");
            said.push(why);
        }
        // Where the design does state the bends, the reason doesn't say otherwise.
        let stated = json!({"fixed": one_face(), "bends": {"kind": "all"}});
        let why = run(&step("unfold", stated)).unwrap_err();
        assert!(why.contains("has no description for yet"), "{why}");
        // The source's own numbers for a face and for the bends are nothing we can read.
        let numbers = json!({"kind": "native", "value": {}});
        let mut chosen = named(vec![numbers.clone()]);
        chosen["kind"] = json!("selected");
        let own = json!({"fixed": named(vec![numbers]), "bends": chosen});
        let why = run(&step("unfold", own)).unwrap_err();
        assert!(why.contains("which face stays in place"), "{why}");
        // The source's number for a face that the design has found on the shape.
        let mut found = named(vec![json!({"kind": "native", "value": {}})]);
        found["picks"]["value"][0]["resolved"] = json!([{"kind": "face", "value": "face"}]);
        let stated = json!({"fixed": found, "bends": {"kind": "all"}});
        let why = run(&step("unfold", stated)).unwrap_err();
        assert!(why.contains("has no description for yet"), "{why}");
        // A kind we only know by the source's name keeps the reason of its row.
        let why = run(&step("connect", json!({}))).unwrap_err();
        assert!(why.contains("connect operands"), "{why}");
    }
}
