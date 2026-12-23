//! The corner relief of a flange on two neighboring edges, cut where Creo cuts it.
//!
//! Creo's relief is a cut in the flat sheet: it is centered where the inner bend lines cross, and
//! each wall ends inside its bend along a straight line from that crossing to the wall's own end.
//! SolidCraft's corner relief is centered further out. So the flange is built with a corner that
//! has no relief of its own (`tear`), the sheet is unfolded, one sketch cuts the relief and both
//! wall ends through the flat, and the sheet is folded back.
//!
//! A corner whose file states no relief is built the same way, and the sketch cuts only the two
//! wall ends.

use serde_json::{json, Value};

use super::super::corner_join::CornerRelief;
use super::super::helpers::clean;
use super::super::sketch::{cross, dot, number, P2, V3};
use super::super::Context;
use super::{base_edges, corner, difference, near, scale, Corner, MISSING_EDGE};

/// Set in a candidate's corner whose relief is cut in the flat. Only [`cut_candidates`] writes it.
const CUT: &str = "cut_in_flat";

/// Whether `definition` is a candidate whose corner relief is cut in the flat.
pub(super) fn is_cut(definition: &Value) -> bool {
    definition
        .get("corner")
        .and_then(|corner| corner.get(CUT))
        .and_then(Value::as_bool)
        == Some(true)
}

/// The same candidates of a flange with a corner, each with its relief cut in the flat.
pub(in crate::history) fn cut_candidates(definitions: &[Value]) -> Vec<Value> {
    definitions
        .iter()
        .cloned()
        .map(|mut definition| {
            if let Some(corner) = definition.get_mut("corner").and_then(Value::as_object_mut) {
                corner.insert(CUT.to_owned(), json!(true));
            }
            definition
        })
        .collect()
}

/// The curves cut through the flat, around the crossing of the inner bend lines. The first axis
/// runs out along the first wall, the second along the other.
#[derive(Debug, PartialEq)]
enum Outline {
    Circle(f64),
    /// Straight lines through these points, closed by the relief's arc round the origin or by
    /// one more line.
    Chain {
        points: Vec<P2>,
        arc: bool,
    },
    /// The two wall ends alone: from the origin through these points and back.
    WallEnds([P2; 3]),
}

/// The outline of a relief reaching `half` from its center, with the wall ends: each runs
/// straight from the center to `end` beside it at the far side of a bend `bend` long in the flat.
/// Without a relief, only the wall ends are cut.
fn outline(relief: Option<(CornerRelief, f64)>, bend: f64, end: f64) -> Outline {
    let walls = [[bend, end], [bend, bend], [end, bend]];
    let Some((relief, size)) = relief else {
        return Outline::WallEnds(walls);
    };
    let half = size / 2.0;
    if relief == CornerRelief::Round {
        let length = bend.hypot(end);
        // The relief covers both wall ends whole.
        if half >= length {
            return Outline::Circle(half);
        }
        let (along, beside) = (half * bend / length, half * end / length);
        let mut points = vec![[along, beside]];
        points.extend(walls);
        points.push([beside, along]);
        return Outline::Chain { points, arc: true };
    }
    let mut points = if half >= bend {
        vec![[half, half]]
    } else {
        let beside = half * end / bend;
        let mut points = vec![[half, beside]];
        points.extend(walls);
        points.push([beside, half]);
        points
    };
    points.extend([[-half, half], [-half, -half], [half, -half]]);
    Outline::Chain { points, arc: false }
}

/// The sketch of `outline`. It has no constraints: its size follows from the bend.
fn drawn(outline: &Outline) -> Value {
    let point = |id: String, pos: P2, fixed: bool| json!({"id": id, "pos": pos, "fixed": fixed});
    let mut points = vec![point("origin".to_owned(), [0.0, 0.0], true)];
    let mut curves = Vec::new();
    match outline {
        Outline::Circle(radius) => curves.push(json!({
            "id": "c1", "type": "circle", "c": 0, "r": radius, "construction": false})),
        Outline::WallEnds(corners) => {
            for (at, corner) in (1..).zip(corners) {
                points.push(point(format!("p{at}"), *corner, false));
            }
            curves.extend(
                [(1, 0, 1), (2, 1, 2), (3, 2, 3), (4, 3, 0)].map(|(id, a, b)| {
                    json!({"id": format!("l{id}"), "type": "line",
                    "a": a, "b": b, "construction": false})
                }),
            );
        }
        Outline::Chain {
            points: corners,
            arc,
        } => {
            let count = corners.len();
            for (at, corner) in (1..).zip(corners) {
                points.push(point(format!("p{at}"), *corner, false));
                if at < count {
                    curves.push(json!({"id": format!("l{at}"), "type": "line",
                        "a": at, "b": at + 1, "construction": false}));
                }
            }
            curves.push(if *arc {
                // Counterclockwise from the second wall, round the base sheet, to the first.
                json!({"id": "a1", "type": "arc", "c": 0, "a": count, "b": 1,
                    "construction": false})
            } else {
                json!({"id": format!("l{count}"), "type": "line", "a": count, "b": 1,
                    "construction": false})
            });
        }
    }
    json!({"points": points, "curves": curves, "constraints": []})
}

/// How far the inner bend line lies from the picked edge, for a square bend.
fn set_in(position: Option<&str>, thickness: f64, radius: f64) -> Option<f64> {
    match position? {
        "inside" => Some(thickness + radius),
        "outside" => Some(0.0),
        "material_outside" => Some(radius),
        _ => None,
    }
}

/// Where the inner bend lines cross on the sketch face, and the outward directions of the two
/// edges.
fn crossing(
    base: &super::Base,
    (first, second): (usize, usize),
    set_in: f64,
) -> Option<(V3, V3, V3)> {
    let place = |index: usize| index.checked_rem(base.perimeter);
    let (first, second) = (place(first)?, place(second)?);
    let (a, b) = *base.edges.get(first)?;
    let (c, d) = *base.edges.get(second)?;
    let shared = [a, b]
        .into_iter()
        .find(|end| near(*end, c) || near(*end, d))?;
    let (along, beside) = (*base.outward.get(first)?, *base.outward.get(second)?);
    let inward = difference(scale(along, -set_in), scale(beside, set_in));
    Some((difference(shared, scale(inward, -1.0)), along, beside))
}

/// Writes the mapped `flange` of a cut candidate as its group of steps: the flange, the unfolded
/// sheet, the sketch and the cut go to the helper steps, and the step that folds the sheet back
/// is returned. Any other flange is returned as it is.
pub(in crate::history) fn cut_relief(
    definition: &Value,
    ctx: &mut Context,
    preceding: &[Value],
    flange: Value,
) -> Result<Value, String> {
    const MALFORMED: &str = "its flange construction is malformed";
    if !is_cut(definition) {
        return Ok(flange);
    }
    let Corner { gap, relief } = corner(definition)?.ok_or(MALFORMED)?;
    let angle = number(definition.get("angle")).ok_or(MALFORMED)?;
    let radius = number(definition.get("bend_radius")).ok_or(MALFORMED)?;
    if (angle - std::f64::consts::FRAC_PI_2).abs() > 1e-9 {
        return Err(
            "a corner cut in the flat at a bend that is not 90 degrees is not supported yet"
                .to_owned(),
        );
    }
    let base = base_edges(ctx, preceding, false)?;
    let bend = angle * (radius + base.k_factor * base.thickness);
    // The walls stand `radius` past the bend lines, with the gap between their inner corners.
    let end = radius - gap * std::f64::consts::FRAC_1_SQRT_2;
    if !bend.is_finite() || end < 0.0 {
        return Err("a corner gap that reaches past the bend lines is not supported yet for a corner cut in the flat".to_owned());
    }
    let pick = |path: &str| definition.pointer(path).and_then(super::edge_index);
    let first = pick("/edges/value/0").ok_or(MISSING_EDGE)?;
    let second = pick("/edges/value/1").ok_or(MISSING_EDGE)?;
    let set_in = set_in(
        flange.get("position").and_then(Value::as_str),
        base.thickness,
        radius,
    )
    .ok_or(MALFORMED)?;
    let (center, along, beside) = crossing(&base, (first, second), set_in).ok_or(MISSING_EDGE)?;
    // A point of the base sheet's own panel, on the picked face: it stays put when the sheet
    // unfolds, however tall the walls are.
    let middle = |index: usize| base.middle(index).ok_or(MISSING_EDGE);
    let opposite = base
        .next_edge(first)
        .and_then(|next| base.next_edge(next))
        .ok_or(MISSING_EDGE)?;
    let fixed = scale(
        difference(middle(first)?, scale(middle(opposite)?, -1.0)),
        0.5,
    );
    let bodies = preceding
        .iter()
        .find(|step| step.get("type").and_then(Value::as_str) == Some("sheet_base"))
        .and_then(|step| step.get("body_names"))
        .cloned();
    let title = flange
        .get("name")
        .and_then(Value::as_str)
        .ok_or(MALFORMED)?
        .to_owned();
    let direction = if dot(cross(along, beside), base.growth) > 0.0 {
        "positive"
    } else {
        "negative"
    };
    let (unfold_id, sketch_id, cut_id, refold_id) = (ctx.id(), ctx.id(), ctx.id(), ctx.id());
    let mut unfold = json!({"id": unfold_id, "name": format!("{title} (unfold)"),
        "type": "sheet_unfold", "suppressed": false, "fixed": fixed});
    let sketch = json!({"id": sketch_id, "name": format!("{title} (corner relief sketch)"),
        "type": "sketch", "suppressed": false,
        "plane": {"type": "custom", "plane": {
            "origin": center, "x_dir": along, "y_dir": beside}},
        "sketch": drawn(&outline(relief, bend, end))});
    let mut cut = json!({"id": cut_id, "name": format!("{title} (corner relief)"),
        "type": "extrude", "suppressed": false, "sketch": sketch_id,
        "profiles": {"type": "all"}, "operation": "cut",
        "extent": {"distance": format!("{} mm", clean(base.thickness)), "direction": direction}});
    let mut refold = json!({"id": refold_id, "name": format!("{title} (refold)"),
        "type": "sheet_unfold", "suppressed": false, "refold": true});
    if let Some(name) = bodies.as_ref().and_then(|names| names.get(0)) {
        for step in [&mut unfold, &mut refold] {
            if let Some(fields) = step.as_object_mut() {
                fields.insert("body".to_owned(), name.clone());
            }
        }
        if let Some(fields) = cut.as_object_mut() {
            fields.insert("targets".to_owned(), json!([name]));
        }
    }
    ctx.extra.extend([flange, unfold, sketch, cut]);
    Ok(refold)
}

/// What the report says of a corner relief cut in a flat whose K-factor the file does not state.
pub(in crate::history) fn unstated_k_factor(
    definition: &Value,
    ctx: &Context,
    preceding: &[Value],
) -> Option<String> {
    let stated = |value: Option<&Value>| value.is_some_and(|value| !value.is_null());
    let rule = preceding
        .iter()
        .find(|step| step.get("type").and_then(Value::as_str) == Some("sheet_base"))?
        .get("rule")?
        .as_str()?;
    let rule = ctx.sheet_rules.iter().find(|known| known.name == rule)?;
    (rule.k_factor.is_none() && !stated(definition.get("neutral_factor"))).then(|| {
        format!(
            "the file states no K-factor for its sheet; the flat its corner is cut in uses \
             SolidCraft's default, {}",
            super::DEFAULT_K_FACTOR
        )
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// A 2 mm sheet with K 0.5, an inside radius of 1 and a gap of 0.5.
    const BEND: f64 = std::f64::consts::PI;
    const END: f64 = 1.0 - 0.5 * std::f64::consts::FRAC_1_SQRT_2;

    fn chain(outline: &Outline) -> (&[P2], bool) {
        match outline {
            Outline::Chain { points, arc } => (points, *arc),
            Outline::Circle(_) | Outline::WallEnds(_) => panic!("not a relief's chain"),
        }
    }

    #[test]
    fn a_small_round_relief_ends_on_the_straight_wall_ends() {
        let cut = outline(Some((CornerRelief::Round, 4.0)), BEND, END);
        let (points, arc) = chain(&cut);
        assert!(arc);
        assert_eq!(points[1..4], [[BEND, END], [BEND, BEND], [END, BEND]]);
        for [x, y] in [points[0], points[4]] {
            assert!((x.hypot(y) - 2.0).abs() < 1e-12);
        }
        assert!((points[0][1] / points[0][0] - END / BEND).abs() < 1e-12);
        assert_eq!(points[4], [points[0][1], points[0][0]]);
        let sketch = drawn(&cut);
        assert_eq!(
            sketch["curves"][4],
            json!({"id": "a1", "type": "arc", "c": 0, "a": 5, "b": 1, "construction": false})
        );
    }

    #[test]
    fn a_small_square_relief_keeps_its_sides_along_the_bends() {
        let cut = outline(Some((CornerRelief::Rectangular, 4.0)), BEND, END);
        let (points, arc) = chain(&cut);
        assert!(!arc);
        let beside = 2.0 * END / BEND;
        assert_eq!(
            points,
            [
                [2.0, beside],
                [BEND, END],
                [BEND, BEND],
                [END, BEND],
                [beside, 2.0],
                [-2.0, 2.0],
                [-2.0, -2.0],
                [2.0, -2.0]
            ]
        );
        let sketch = drawn(&cut);
        assert_eq!(sketch["curves"].as_array().unwrap().len(), 8);
        assert_eq!(sketch["curves"][7]["b"], 1);
    }

    #[test]
    fn a_relief_past_both_wall_ends_is_the_plain_circle_or_square() {
        assert_eq!(
            outline(Some((CornerRelief::Round, 8.0)), BEND, END),
            Outline::Circle(4.0)
        );
        let cut = outline(Some((CornerRelief::Rectangular, 8.0)), BEND, END);
        assert_eq!(
            chain(&cut).0,
            [[4.0, 4.0], [-4.0, 4.0], [-4.0, -4.0], [4.0, -4.0]]
        );
    }

    #[test]
    fn without_a_relief_only_the_two_wall_ends_are_cut() {
        let cut = outline(None, BEND, END);
        assert_eq!(
            cut,
            Outline::WallEnds([[BEND, END], [BEND, BEND], [END, BEND]])
        );
        let sketch = drawn(&cut);
        assert_eq!(sketch["points"].as_array().unwrap().len(), 4);
        let ends: Vec<_> = sketch["curves"]
            .as_array()
            .unwrap()
            .iter()
            .map(|curve| (curve["a"].as_u64().unwrap(), curve["b"].as_u64().unwrap()))
            .collect();
        assert_eq!(ends, [(0, 1), (1, 2), (2, 3), (3, 0)]);
    }

    #[test]
    fn the_bend_line_follows_the_bend_position() {
        assert_eq!(set_in(Some("inside"), 2.0, 1.0), Some(3.0));
        assert_eq!(set_in(Some("outside"), 2.0, 1.0), Some(0.0));
        assert_eq!(set_in(Some("material_outside"), 2.0, 1.0), Some(1.0));
        assert_eq!(set_in(Some("middle"), 2.0, 1.0), None);
    }
}
