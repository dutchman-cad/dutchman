//! An edge flange that stops short of the ends of its edge.
//!
//! The rows hold one pair of distances, for one edge. Any other width refuses the row, so it is
//! read once more as a flange along its whole edges, and its width then comes from the design.

use serde_json::{json, Value};

use super::super::super::json::{kind, payload, rows, text, vector};
use super::super::geometry::{along, dot, field3, number, P3};
use super::super::Source;
use super::again::{operands, own_relief, radius_assumed, reread};
use super::given;

/// How far a stated end may lie from the end of the stored edge, in mm.
const TOGETHER: f64 = 1e-4;

/// The part of one edge that a wall takes.
#[derive(Clone, Copy)]
pub(super) enum Span<'a> {
    /// It stays these distances from the ends of its edge.
    FromEnds {
        distances: [f64; 2],
        /// What the design states for the two.
        stated: [Option<&'a Value>; 2],
        /// The end the first one counts from. Without it, that is the edge's start.
        first_end: Option<P3>,
    },
    /// It lies in the middle of its edge and has this width.
    Centered { width: f64, stated: &'a Value },
}

/// The spans of a wall on each of `count` edges, as the row has them. `None` for a wall as long as
/// its edge, whichever way the design says so.
pub(super) fn of_row<'a>(
    row: &Value,
    given: &'a Value,
    count: usize,
) -> Result<Option<Vec<Span<'a>>>, String> {
    let width = row.get("width").unwrap_or(&Value::Null);
    match text(width, "kind") {
        Some("full_edge") => Ok(None),
        Some("from_ends") => {
            let short = |key: &str| {
                number(width, key)
                    .filter(|distance| *distance >= 0.0)
                    .ok_or("how far it stays from an end of its edge is not stated")
            };
            let distances = [short("start")?, short("end")?];
            if distances.iter().all(|distance| *distance == 0.0) {
                return Ok(None);
            }
            let first_end = match width.get("first_end").filter(|end| !end.is_null()) {
                None => None,
                Some(end) => Some(
                    vector(end).ok_or("the end its distances are counted from is not usable")?,
                ),
            };
            let stated = given.get("width").map(payload);
            Ok(Some(vec![
                Span::FromEnds {
                    distances,
                    stated: ["first", "second"].map(|key| stated.and_then(|s| s.get(key))),
                    first_end,
                };
                count
            ]))
        }
        _ => Err("it does not run along the whole edge".to_owned()),
    }
}

/// A flange that its row refuses for its width. `None` when the design states no width that we can
/// describe.
pub(super) fn again(source: &Source<'_>, id: &str, raw: &Value) -> Result<Option<Value>, String> {
    let Some(width) = given(raw).get("width") else {
        return Ok(None);
    };
    match kind(width) {
        Some("centered" | "centered_per_edge") => {}
        // FreeCAD counts from the ends of the edge itself, which the row does too.
        Some("from_ends") if !id.starts_with("fcstd:") => {}
        Some("per_edge") => {
            return Err(
                "it stops short of the ends of its edges by two distances for each, and we don't \
                know which end each of them counts from"
                    .to_owned(),
            )
        }
        _ => return Ok(None),
    }
    // Onshape also trims the edge beside a wall that stops short of it, as the row's reason says.
    if id.starts_with("onshape:") {
        return Ok(None);
    }
    let mut whole = raw.clone();
    let Some(fields) = operands(&mut whole) else {
        return Ok(None);
    };
    fields.insert("width".into(), json!({"kind": "full"}));
    let row = reread(source, id, &whole)?;
    // Nobody is told about an assumption of this second reading.
    let own = given(raw).pointer("/bend/radius");
    if radius_assumed(&row) && own.is_none_or(Value::is_null) {
        return Err(
            "only its rule gives its bend radius, and the file doesn't say whether that is the \
            inside radius"
                .to_owned(),
        );
    }
    let spans = |count| of_design(source, raw, width, count);
    super::flange(source, id, &row, raw, spans).map(Some)
}

/// The spans of a wall on each of `count` edges, as the design states them.
fn of_design<'a>(
    source: &Source<'_>,
    raw: &'a Value,
    width: &'a Value,
    count: usize,
) -> Result<Option<Vec<Span<'a>>>, String> {
    let value = payload(width);
    let size = |stated: &Value, what: &str| {
        let size = source.stated(Some(stated).filter(|v| !v.is_null()), "mm");
        size.ok()
            .and_then(|size| number(&size, "value"))
            .ok_or_else(|| format!("{what} is not stated"))
    };
    let centered = |stated: &'a Value| {
        let width = size(stated, "the width of one of its walls")?;
        if width <= 0.0 {
            return Err("the width of one of its walls is not a length".to_owned());
        }
        Ok(Span::Centered { width, stated })
    };
    let spans = match kind(width) {
        Some("centered") => {
            vec![centered(value.get("width").unwrap_or(&Value::Null))?; count]
        }
        Some("centered_per_edge") => value
            .as_array()
            .filter(|widths| widths.len() == count)
            .ok_or("it doesn't have one width for each of its edges")?
            .iter()
            .map(centered)
            .collect::<Result<Vec<_>, String>>()?,
        Some("from_ends") => {
            let stated = ["first", "second"].map(|key| value.get(key));
            let what = "how far it stays from an end of its edge";
            let [first, second] = stated.map(|stated| {
                size(stated.unwrap_or(&Value::Null), what).and_then(|distance| {
                    Some(distance)
                        .filter(|distance| *distance >= 0.0)
                        .ok_or_else(|| "it runs past an end of its edge".to_owned())
                })
            });
            let distances = [first?, second?];
            if distances.iter().all(|distance| *distance == 0.0) {
                return Ok(None);
            }
            // The design counts the first distance from the first end its pick names.
            let picks = given(raw)
                .pointer("/edges/picks/value")
                .and_then(Value::as_array)
                .filter(|picks| picks.len() == count)
                .ok_or("its edges are not listed")?;
            picks
                .iter()
                .map(|pick| {
                    let first_end = pick
                        .pointer("/witness/endpoints/0")
                        .and_then(vector)
                        .ok_or("the end its first distance counts from is not stated")?;
                    Ok(Span::FromEnds {
                        distances,
                        stated,
                        first_end: Some(first_end),
                    })
                })
                .collect::<Result<Vec<_>, String>>()?
        }
        _ => return Err("how much of its edge it takes is not known".to_owned()),
    };
    Ok(Some(spans))
}

fn length(from: P3, to: P3) -> f64 {
    let between = along(to, from, -1.0);
    dot(between, between).sqrt()
}

/// The part of the edge from `start` to `end` that a wall takes, as the step states it.
fn span_row(source: &Source<'_>, span: Span<'_>, start: P3, end: P3) -> Result<Value, String> {
    let whole = length(start, end);
    match span {
        Span::Centered { width, stated } => {
            if width > whole + TOGETHER {
                return Err("one of its walls is wider than its edge".to_owned());
            }
            let setback = source.dimension(((whole - width) / 2.0).max(0.0), "mm", None);
            Ok(
                json!({"width": source.dimension(width, "mm", Some(stated)), "ends": [
                {"at": start, "setback": setback}, {"at": end, "setback": setback}]}),
            )
        }
        Span::FromEnds {
            distances: [first, second],
            stated: [of_first, of_second],
            first_end,
        } => {
            let (from, to) = match first_end {
                Some(at) if length(at, end) <= TOGETHER => (end, start),
                Some(at) if length(at, start) > TOGETHER => {
                    return Err(
                        "the end its distances are counted from is not an end of its edge"
                            .to_owned(),
                    )
                }
                _ => (start, end),
            };
            if first + second >= whole {
                return Err("its distances from the ends leave nothing of its edge".to_owned());
            }
            Ok(json!({"ends": [
                {"at": from, "setback": source.dimension(first, "mm", of_first)},
                {"at": to, "setback": source.dimension(second, "mm", of_second)}]}))
        }
    }
}

/// Whether both walls of a corner reach it, so that they still meet there.
fn reached(corner: &Value, spans: &[Value]) -> bool {
    let Some(at) = field3(corner, "at") else {
        return true;
    };
    rows(corner, "edges")
        .filter_map(|n| spans.get(usize::try_from(n.as_u64()?).ok()?))
        .flat_map(|span| rows(span, "ends"))
        .filter(|end| field3(end, "at").is_some_and(|end| length(end, at) <= TOGETHER))
        .all(|end| end.pointer("/setback/value").and_then(Value::as_f64) == Some(0.0))
}

/// Turns the row of a flange along whole edges into one that stops short of their ends. It gets a
/// kind of its own: a reader that skipped the distances would build walls that are too long.
pub(super) fn shorten(
    source: &Source<'_>,
    row: &Value,
    given: &Value,
    short: &[Span<'_>],
    out: &mut Value,
) -> Result<(), String> {
    let mut spans = Vec::new();
    for (pick, span) in rows(out, "edges").zip(short) {
        let edge = pick.get("edge").unwrap_or(&Value::Null);
        let straight = edge.pointer("/curve/kind").and_then(Value::as_str) == Some("line");
        let (start, end) = field3(edge, "start")
            .zip(field3(edge, "end"))
            .filter(|_| straight)
            .ok_or("it stops short of the ends of an edge that is not a straight edge we know")?;
        spans.push(span_row(source, *span, start, end)?);
    }
    let relief = given
        .pointer("/bend/relief")
        .filter(|relief| !relief.is_null())
        .map(|relief| {
            let mut relief = own_relief(source, relief);
            // The one shape of a FreeCAD relief whose outline is known.
            if row.pointer("/relief/shape").and_then(Value::as_str) == Some("rectangle") {
                if let Some(fields) = relief.as_object_mut() {
                    fields.insert("shape".into(), json!("rectangle"));
                }
            }
            relief
        });
    if let Some(fields) = out.as_object_mut() {
        if let Some(Value::Array(mut corners)) = fields.remove("corners") {
            corners.retain(|corner| reached(corner, &spans));
            if !corners.is_empty() {
                fields.insert("corners".into(), json!(corners));
            }
        }
        fields.insert("kind".into(), json!("sheet_partial_flange"));
        fields.insert("spans".into(), json!(spans));
        fields.insert("relief".into(), json!(relief));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::super::super::tests::feature_id;
    use super::super::again::tests::{described, step};
    use super::super::tests::{flange_row, lit, plan, raw, with_source, STEP};
    use super::*;

    /// The flange of `width` on an edge 10 mm long that starts at the origin.
    fn flange(width: Value, stated: Value) -> Result<Value, String> {
        let mut row = flange_row();
        row["width"] = width;
        if stated.pointer("/bend/relief").is_some() {
            row["relief"] = json!({"shape": "rectangle", "width": 0.8, "depth": 1.0});
        }
        with_source(&plan(true), |s| {
            super::super::edge_flange(s, STEP, &row, &raw("flange", stated))
        })
    }

    fn mm(value: f64) -> Value {
        json!({"value": value, "unit": "mm"})
    }

    #[test]
    fn a_partial_flange_states_its_distance_from_each_end() {
        let plain = flange(json!({"kind": "full_edge"}), json!({})).unwrap();
        assert_eq!(plain["kind"], "sheet_edge_flange");
        let ends = json!({"kind": "from_ends", "start": 2.0, "end": 3.0});
        let mut out = flange(ends, json!({})).unwrap();
        assert_eq!(out["kind"], "sheet_partial_flange");
        assert_eq!(
            out["spans"],
            json!([{"ends": [{"at": [0.0, 0.0, 0.0], "setback": mm(2.0)},
                {"at": [10.0, 0.0, 0.0], "setback": mm(3.0)}]}])
        );
        assert_eq!(out["relief"], Value::Null);
        // Everything else is the same as for a flange along the whole edge.
        let fields = out.as_object_mut().unwrap();
        fields.remove("spans");
        fields.remove("relief");
        fields.insert("kind".into(), json!("sheet_edge_flange"));
        assert_eq!(out, plain);
    }

    #[test]
    fn the_first_distance_counts_from_the_end_the_design_names() {
        let at = |x: f64| {
            json!({"kind": "from_ends", "start": 2.0, "end": 3.0,
                "first_end": {"x": x, "y": 0.0, "z": 0.0}})
        };
        let out = flange(at(10.0), json!({})).unwrap();
        assert_eq!(
            out["spans"][0]["ends"],
            json!([{"at": [10.0, 0.0, 0.0], "setback": mm(2.0)},
                {"at": [0.0, 0.0, 0.0], "setback": mm(3.0)}])
        );
        let why = flange(at(5.0), json!({})).unwrap_err();
        assert!(why.contains("not an end of its edge"), "{why}");
    }

    #[test]
    fn a_partial_flange_keeps_the_relief_it_states() {
        let stated = json!({"bend": {"relief": {
            "shape": {"kind": "native", "value": "fcstd:Rectangle"},
            "width": lit(0.8), "depth": lit(1.0)}}});
        let ends = json!({"kind": "from_ends", "start": 2.0, "end": 0.0});
        let out = flange(ends, stated).unwrap();
        assert_eq!(
            out["relief"],
            json!({"shape": "rectangle", "width": mm(0.8), "width_in_thicknesses": null,
                "depth": mm(1.0)})
        );
        assert_eq!(out["spans"][0]["ends"][1]["setback"], mm(0.0));
    }

    #[test]
    fn distances_of_zero_are_a_flange_along_the_whole_edge() {
        let zero = json!({"kind": "from_ends", "start": 0.0, "end": 0.0});
        assert_eq!(
            flange(zero, json!({})),
            flange(json!({"kind": "full_edge"}), json!({}))
        );
    }

    #[test]
    fn a_partial_flange_that_is_not_settled_is_refused() {
        for (width, reason) in [
            (json!({"kind": "centered"}), "along the whole edge"),
            (json!({"kind": "from_ends", "start": 2.0}), "is not stated"),
            (
                json!({"kind": "from_ends", "start": 6.0, "end": 4.0}),
                "leave nothing",
            ),
        ] {
            let why = flange(width, json!({})).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
        let mut row = flange_row();
        row["width"] = json!({"kind": "from_ends", "start": 2.0, "end": 3.0});
        row["miter_gap"] = json!(0.2);
        let why = with_source(&plan(true), |s| {
            super::super::edge_flange(s, STEP, &row, &raw("flange", json!({})))
        })
        .unwrap_err();
        assert!(why.contains("mitered"), "{why}");
    }

    /// The shape before the step: two straight edges that start at the origin, `e` of 30 mm along z
    /// and `f` of 10 mm along x.
    fn before() -> Value {
        let at = |x: f64, z: f64| json!({"x": x, "y": 0.0, "z": z});
        json!({"id": "before", "input_of": feature_id(2), "edges": ["e", "f"], "edge_geometry": [
            {"edge": "e", "curve_kind": "line", "start": at(0.0, 0.0), "end": at(0.0, 30.0),
                "interior": at(0.0, 15.0), "tangent": at(0.0, 1.0), "faces": []},
            {"edge": "f", "curve_kind": "line", "start": at(0.0, 0.0), "end": at(10.0, 0.0),
                "interior": at(5.0, 0.0), "tangent": at(1.0, 0.0), "faces": []}]})
    }

    /// A flange on `edges`, each with the ends its pick names, whose width is `width`.
    fn wide(edges: &[(&str, [[f64; 3]; 2])], width: Value) -> Value {
        let at = |[x, y, z]: [f64; 3]| json!({"x": x, "y": y, "z": z});
        let picks: Vec<Value> = edges
            .iter()
            .map(|(edge, ends)| {
                json!({"target": {"kind": "edge", "value": edge},
                    "witness": {"endpoints": ends.map(at)}})
            })
            .collect();
        step(
            "flange",
            json!({"edges": {"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}},
                "height": {"kind": "distance", "value": lit(12.0)}, "angle": lit(1.0),
                "width": width, "bend": {"radius": lit(2.0), "radius_side": "inside"},
                "height_datum": "outer_sharp", "position": "at_edge",
                "rule": "test:design:sheet-metal-rule#1"}),
        )
    }

    const E: (&str, [[f64; 3]; 2]) = ("e", [[0.0, 0.0, 0.0], [0.0, 0.0, 30.0]]);
    const F: (&str, [[f64; 3]; 2]) = ("f", [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]]);

    fn run(step: &Value) -> Result<Value, String> {
        described(step, vec![before()], |_| {})
    }

    #[test]
    fn a_centered_wall_states_its_width_and_what_that_leaves_at_each_end() {
        let width = json!({"kind": "centered", "value": {"width": lit(12.0)}});
        let out = run(&wide(&[E], width)).unwrap();
        assert_eq!(out["kind"], "sheet_partial_flange");
        assert_eq!(
            out["spans"],
            json!([{"width": mm(12.0), "ends": [
                {"at": [0.0, 0.0, 0.0], "setback": mm(9.0)},
                {"at": [0.0, 0.0, 30.0], "setback": mm(9.0)}]}])
        );
        assert_eq!(out["height"], mm(12.0));
        assert_eq!(out["bend_position"], "at_edge");
        assert_eq!(out["thickness"], mm(1.5));
        assert_eq!(out["rule"], "test:design:sheet-metal-rule#1");
        // One width for two edges of different lengths.
        let width = json!({"kind": "centered", "value": {"width": lit(6.0)}});
        let out = run(&wide(&[E, F], width)).unwrap();
        assert_eq!(out["spans"][0]["ends"][0]["setback"], mm(12.0));
        assert_eq!(out["spans"][1]["ends"][0]["setback"], mm(2.0));
        // Neither wall reaches the corner the two edges share.
        assert!(out.get("corners").is_none());
    }

    #[test]
    fn each_edge_can_have_a_centered_width_of_its_own() {
        let widths = json!({"kind": "centered_per_edge", "value": [lit(12.0), lit(4.0)]});
        let out = run(&wide(&[E, F], widths)).unwrap();
        assert_eq!(out["spans"][0]["width"], mm(12.0));
        assert_eq!(out["spans"][0]["ends"][1]["setback"], mm(9.0));
        assert_eq!(out["spans"][1]["width"], mm(4.0));
        assert_eq!(
            out["spans"][1]["ends"][1],
            json!({"at": [10.0, 0.0, 0.0], "setback": mm(3.0)})
        );
        // Two walls as wide as their edges still meet at the corner.
        let widths = json!({"kind": "centered_per_edge", "value": [lit(30.0), lit(10.0)]});
        let out = run(&wide(&[E, F], widths)).unwrap();
        assert_eq!(out["spans"][0]["ends"][0]["setback"], mm(0.0));
        assert_eq!(
            out["corners"],
            json!([{"edges": [0, 1], "at": [0.0, 0.0, 0.0], "cut": "not_stated"}])
        );
    }

    #[test]
    fn the_distances_on_several_edges_count_from_the_first_end_of_each_pick() {
        let turned = ("e", [[0.0, 0.0, 30.0], [0.0, 0.0, 0.0]]);
        let ends = json!({"kind": "from_ends", "value": {"first": lit(2.0), "second": lit(3.0)}});
        let out = run(&wide(&[turned, F], ends)).unwrap();
        assert_eq!(
            out["spans"],
            json!([{"ends": [{"at": [0.0, 0.0, 30.0], "setback": mm(2.0)},
                    {"at": [0.0, 0.0, 0.0], "setback": mm(3.0)}]},
                {"ends": [{"at": [0.0, 0.0, 0.0], "setback": mm(2.0)},
                    {"at": [10.0, 0.0, 0.0], "setback": mm(3.0)}]}])
        );
    }

    #[test]
    fn a_short_wall_keeps_a_relief_that_its_row_has_no_place_for() {
        let ends = json!({"kind": "from_ends", "value": {"first": lit(2.0), "second": lit(3.0)}});
        let mut step = wide(&[E], ends);
        step["kind"]["value"]["bend"]["relief"] =
            json!({"shape": {"kind": "obround"}, "width": lit(1.0), "depth": lit(2.5)});
        let out = run(&step).unwrap();
        assert_eq!(out["kind"], "sheet_partial_flange");
        assert_eq!(
            out["relief"],
            json!({"shape": "obround", "width": mm(1.0), "width_in_thicknesses": null,
                "depth": mm(2.5)})
        );
    }

    #[test]
    fn a_width_that_is_not_settled_is_refused() {
        let ends = json!({"kind": "from_ends", "value": {"first": lit(2.0), "second": lit(3.0)}});
        let far = ("f", [[4.0, 0.0, 0.0], [10.0, 0.0, 0.0]]);
        for (edges, width, reason) in [
            (
                vec![E],
                json!({"kind": "centered", "value": {}}),
                "is not stated",
            ),
            (
                vec![F],
                json!({"kind": "centered", "value": {"width": lit(11.0)}}),
                "wider than its edge",
            ),
            (
                vec![E, F],
                json!({"kind": "centered_per_edge", "value": [lit(4.0)]}),
                "one width for each",
            ),
            (
                vec![E],
                json!({"kind": "per_edge", "value": [[lit(2.0), lit(3.0)]]}),
                "which end each of them counts from",
            ),
            (vec![E, far], ends, "not an end of its edge"),
        ] {
            let why = run(&wide(&edges, width)).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
        // Another reason than the width comes first.
        let mut other = wide(
            &[E],
            json!({"kind": "centered", "value": {"width": lit(12.0)}}),
        );
        other["kind"]["value"]["outline"] = json!({"kind": "native"});
        let why = run(&other).unwrap_err();
        assert!(!why.contains("only part of its edge"), "{why}");
    }

    #[test]
    fn a_rule_radius_of_an_unknown_side_is_refused_with_the_width() {
        let mut step = wide(
            &[E],
            json!({"kind": "centered", "value": {"width": lit(12.0)}}),
        );
        step["kind"]["value"]["bend"] = json!({});
        let ruled = described(&step, vec![before()], |_| {}).unwrap();
        assert_eq!(ruled["bend_radius"], mm(2.0));
        let why = described(&step, vec![before()], |design| {
            design["sheet_metal_rules"][0]["bend"] = json!({"radius": lit(2.0)});
        })
        .unwrap_err();
        assert!(why.contains("inside radius"), "{why}");
    }
}
