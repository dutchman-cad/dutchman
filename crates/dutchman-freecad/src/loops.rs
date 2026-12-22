//! What SolidCraft reads into a saved sketch that FreeCAD does not: ends it joins, and the
//! loops its "every profile" fills.

use std::collections::{BTreeSet, HashMap};

use serde_json::{json, Value};

/// How far apart (mm) two curve ends may be and still be one corner to SolidCraft.
const JOINED: f64 = 1e-4;
/// The most loops compared with each other.
const MAX_LOOPS: usize = 1000;
/// Points taken along a whole circle or ellipse.
const AROUND: u32 = 64;

type Point = (f64, f64);

fn position(points: &[Value], index: &Value) -> Option<Point> {
    let pos = points
        .get(usize::try_from(index.as_u64()?).ok()?)?
        .get("pos")?;
    Some((pos.get(0)?.as_f64()?, pos.get(1)?.as_f64()?))
}

fn curves(sketch: &Value) -> impl Iterator<Item = &Value> {
    sketch
        .get("curves")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|curve| curve.get("construction").and_then(Value::as_bool) != Some(true))
}

/// The point indices where an open curve starts and ends.
fn ends(curve: &Value) -> Option<(&Value, &Value)> {
    match curve.get("type").and_then(Value::as_str)? {
        "line" | "arc" => Some((curve.get("a")?, curve.get("b")?)),
        "spline" => {
            let poles = curve.get("pts")?.as_array()?;
            Some((poles.first()?, poles.last()?))
        }
        _ => None,
    }
}

/// Puts curve ends that SolidCraft joins at one place, midway between them as it does, so that
/// FreeCAD's wires close.
pub(crate) fn join_ends(sketch: &mut Value) {
    let indices: BTreeSet<usize> = curves(sketch)
        .filter_map(ends)
        .flat_map(|(a, b)| [a, b])
        .filter_map(|index| usize::try_from(index.as_u64()?).ok())
        .collect();
    let Some(points) = sketch.get_mut("points").and_then(Value::as_array_mut) else {
        return;
    };
    // Each corner's first point and members, by the cell of a grid as wide as the join.
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut corners: Vec<(Point, Vec<(usize, Point)>)> = Vec::new();
    for index in indices {
        let Some((x, y)) = points
            .get(index)
            .and_then(|point| point.get("pos"))
            .and_then(|pos| Some((pos.get(0)?.as_f64()?, pos.get(1)?.as_f64()?)))
        else {
            continue;
        };
        // Saturating casts: a coordinate too large for the grid only shares its edge cell.
        let (column, line) = ((x / JOINED).floor() as i64, (y / JOINED).floor() as i64);
        let near = (-1..=1)
            .flat_map(|i| (-1..=1).map(move |j| (i, j)))
            .filter_map(|(i, j)| grid.get(&(column.saturating_add(i), line.saturating_add(j))))
            .flatten()
            .copied()
            .find(|corner| {
                corners
                    .get(*corner)
                    .is_some_and(|((u, v), _)| (x - u).hypot(y - v) <= JOINED)
            });
        match near.and_then(|corner| corners.get_mut(corner)) {
            Some((_, members)) => members.push((index, (x, y))),
            None => {
                grid.entry((column, line)).or_default().push(corners.len());
                corners.push(((x, y), vec![(index, (x, y))]));
            }
        }
    }
    for (first, members) in corners {
        if members.iter().all(|(_, at)| *at == first) {
            continue;
        }
        let (sum, count) = members
            .iter()
            .fold(((0.0_f64, 0.0_f64), 0.0_f64), |((x, y), n), (_, (u, v))| {
                ((x + u, y + v), n + 1.0)
            });
        for (index, _) in members {
            if let Some(pos) = points.get_mut(index).and_then(|point| point.get_mut("pos")) {
                *pos = json!([sum.0 / count, sum.1 / count]);
            }
        }
    }
}

/// Leaves out a tangent between two curves that meet at a corner. The macro already joins their
/// ends there, and FreeCAD's solver calls a whole-curve tangent on top of that redundant, which
/// fails the feature. The curves are saved where they solved, so the shape does not change.
pub(crate) fn drop_joined_tangents(sketch: &mut Value) {
    let ends_of: Vec<Vec<u64>> = sketch
        .get("curves")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|curve| {
            ends(curve)
                .into_iter()
                .flat_map(|(a, b)| [a, b])
                .filter_map(Value::as_u64)
                .collect()
        })
        .collect();
    let meet = |constraint: &Value| {
        let curve = |key: &str| {
            let index = usize::try_from(constraint.get(key)?.as_u64()?).ok()?;
            ends_of.get(index)
        };
        matches!((curve("a"), curve("b")), (Some(a), Some(b)) if a.iter().any(|end| b.contains(end)))
    };
    if let Some(constraints) = sketch.get_mut("constraints").and_then(Value::as_array_mut) {
        constraints.retain(|constraint| {
            constraint.get("type").and_then(Value::as_str) != Some("tangent") || !meet(constraint)
        });
    }
}

/// A closed loop of a sketch: its curves, and points along it in order.
struct Loop {
    ids: Vec<String>,
    outline: Vec<Point>,
}

/// A curve between two corners.
struct Edge {
    id: String,
    from: (u64, u64),
    to: (u64, u64),
    samples: Vec<Point>,
}

/// The outermost loops of `sketch` when it has a loop inside another, which SolidCraft's "every
/// profile" fills and FreeCAD would leave as a hole. `None` when no loop is inside another.
/// Refuses when that cannot be told.
pub(crate) fn outermost(sketch: &Value) -> Result<Option<Vec<Vec<String>>>, String> {
    let points = sketch
        .get("points")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut loops = Vec::new();
    let mut edges = Vec::new();
    for curve in curves(sketch) {
        let Some(id) = curve.get("id").and_then(Value::as_str) else {
            continue;
        };
        let kind = curve.get("type").and_then(Value::as_str);
        let at = |key: &str| curve.get(key).and_then(|index| position(points, index));
        if matches!(kind, Some("circle" | "ellipse")) {
            let radius = curve.get("r").and_then(Value::as_f64);
            let (Some((cx, cy)), Some(radius)) = (at("c"), radius) else {
                continue;
            };
            // The half axes: a circle's along x and y, an ellipse's toward its major point.
            let (u, v) = match at("m") {
                Some((mx, my)) if kind == Some("ellipse") => {
                    let (x, y) = (mx - cx, my - cy);
                    let scale = radius / x.hypot(y);
                    ((x, y), (-y * scale, x * scale))
                }
                _ => ((radius, 0.0), (0.0, radius)),
            };
            let outline = (0..AROUND)
                .map(|i| {
                    let turn = f64::from(i) / f64::from(AROUND) * std::f64::consts::TAU;
                    let (sin, cos) = turn.sin_cos();
                    (cx + u.0 * cos + v.0 * sin, cy + u.1 * cos + v.1 * sin)
                })
                .collect();
            loops.push(Loop {
                ids: vec![id.to_owned()],
                outline,
            });
            continue;
        }
        let Some((a, b)) = ends(curve) else {
            continue;
        };
        let (Some(a), Some(b)) = (position(points, a), position(points, b)) else {
            continue;
        };
        let mut samples = vec![a];
        if let (Some("arc"), Some((cx, cy))) = (kind, at("c")) {
            let start = (a.1 - cy).atan2(a.0 - cx);
            let mut end = (b.1 - cy).atan2(b.0 - cx);
            while end <= start {
                end += std::f64::consts::TAU;
            }
            let radius = (a.0 - cx).hypot(a.1 - cy);
            samples.extend((1..AROUND).map(|i| {
                let turn = start + (end - start) * f64::from(i) / f64::from(AROUND);
                let (sin, cos) = turn.sin_cos();
                (cx + radius * cos, cy + radius * sin)
            }));
        } else if let Some(poles) = curve.get("pts").and_then(Value::as_array) {
            let inner = poles.len().saturating_sub(2);
            samples.extend(
                poles
                    .iter()
                    .skip(1)
                    .take(inner)
                    .filter_map(|index| position(points, index)),
            );
        }
        samples.push(b);
        let corner = |p: Point| ((p.0 + 0.0).to_bits(), (p.1 + 0.0).to_bits());
        edges.push(Edge {
            id: id.to_owned(),
            from: corner(a),
            to: corner(b),
            samples,
        });
    }
    let branched = chain(&edges, &mut loops);
    if loops.len() > MAX_LOOPS {
        return Err("profiles of more than 1000 loops are not supported yet".to_owned());
    }
    let unclear = || {
        "every profile of a sketch with loops beside shared or crossing curves is not supported yet"
            .to_owned()
    };
    if branched && !loops.is_empty() {
        return Err(unclear());
    }
    let mut outer = Vec::new();
    for (i, one) in loops.iter().enumerate() {
        let mut nested = false;
        for (j, other) in loops.iter().enumerate() {
            if i == j {
                continue;
            }
            let within = one
                .outline
                .iter()
                .filter(|point| encloses(&other.outline, **point))
                .count();
            if within == one.outline.len() {
                nested = true;
            } else if within > 0 {
                return Err(unclear());
            }
        }
        if !nested {
            outer.push(one.ids.clone());
        }
    }
    Ok((outer.len() < loops.len()).then_some(outer))
}

/// Adds the closed chains of `edges` to `loops`. Open chains bound nothing and are left out.
/// Returns whether any corner joins more than two curves.
fn chain(edges: &[Edge], loops: &mut Vec<Loop>) -> bool {
    let mut corners: HashMap<(u64, u64), Vec<usize>> = HashMap::new();
    for (index, edge) in edges.iter().enumerate() {
        corners.entry(edge.from).or_default().push(index);
        corners.entry(edge.to).or_default().push(index);
    }
    if corners.values().any(|at| at.len() > 2) {
        return true;
    }
    let mut taken = vec![false; edges.len()];
    for (first, start) in edges.iter().enumerate() {
        let mut found = Loop {
            ids: Vec::new(),
            outline: Vec::new(),
        };
        let (mut index, mut entry) = (first, start.from);
        let closed = loop {
            let (Some(edge), Some(seen)) = (edges.get(index), taken.get_mut(index)) else {
                break false;
            };
            if std::mem::replace(seen, true) {
                break index == first && !found.ids.is_empty() && entry == start.from;
            }
            found.ids.push(edge.id.clone());
            let exit = if entry == edge.from {
                found.outline.extend(edge.samples.iter().copied());
                edge.to
            } else {
                found.outline.extend(edge.samples.iter().rev().copied());
                edge.from
            };
            let next = corners
                .get(&exit)
                .and_then(|at| at.iter().find(|other| **other != index).or(at.first()));
            let Some(&next) = next else {
                break false;
            };
            // An open chain has a corner with this curve alone.
            if corners.get(&exit).is_some_and(|at| at.len() < 2) {
                break false;
            }
            (index, entry) = (next, exit);
        };
        if closed {
            loops.push(found);
        }
    }
    false
}

/// Whether `point` lies inside the polygon `outline`.
fn encloses(outline: &[Point], (x, y): Point) -> bool {
    let mut inside = false;
    for (&(ax, ay), &(bx, by)) in outline.iter().zip(outline.iter().cycle().skip(1)) {
        if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
            inside = !inside;
        }
    }
    inside
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// A 10 mm square whose last side ends `gap` millimeters short of the first corner, with a
    /// circle inside.
    fn framed(gap: f64) -> Value {
        json!({"points": [{"pos": [0, 0]}, {"pos": [10, 0]}, {"pos": [10, 10]},
                {"pos": [0, 10]}, {"pos": [0, gap]}, {"pos": [5, 5]}],
            "curves": [{"id": "l1", "type": "line", "a": 0, "b": 1},
                {"id": "l2", "type": "line", "a": 1, "b": 2},
                {"id": "l3", "type": "line", "a": 2, "b": 3},
                {"id": "l4", "type": "line", "a": 3, "b": 4},
                {"id": "c1", "type": "circle", "c": 5, "r": 2}]})
    }

    #[test]
    fn ends_within_the_join_meet_and_wider_gaps_stay() {
        let mut sketch = framed(5e-5);
        join_ends(&mut sketch);
        assert_eq!(sketch["points"][4]["pos"], json!([0.0, 2.5e-5]));
        assert_eq!(sketch["points"][0]["pos"], json!([0.0, 2.5e-5]));
        let mut sketch = framed(2e-4);
        join_ends(&mut sketch);
        assert_eq!(sketch["points"][4]["pos"], json!([0, 2e-4]));
    }

    #[test]
    fn only_the_outer_loop_of_nested_loops_is_taken() {
        let mut sketch = framed(5e-5);
        join_ends(&mut sketch);
        assert_eq!(
            outermost(&sketch).unwrap(),
            Some(vec![vec![
                "l1".to_owned(),
                "l2".to_owned(),
                "l3".to_owned(),
                "l4".to_owned()
            ]])
        );
        // Beside the square instead of inside it.
        sketch["points"][5]["pos"] = json!([20, 5]);
        assert_eq!(outermost(&sketch).unwrap(), None);
        // Across its side.
        sketch["points"][5]["pos"] = json!([10, 5]);
        assert!(outermost(&sketch).is_err());
    }

    #[test]
    fn a_loop_beside_shared_curves_is_refused() {
        let mut sketch = framed(0.0);
        sketch["curves"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "d", "type": "line", "a": 0, "b": 2}));
        join_ends(&mut sketch);
        assert!(outermost(&sketch).is_err());
        sketch["curves"].as_array_mut().unwrap().remove(4);
        assert_eq!(outermost(&sketch).unwrap(), None);
    }

    #[test]
    fn only_tangents_between_curves_that_meet_are_left_out() {
        let mut sketch = json!({"curves": [
                {"id": "l1", "type": "line", "a": 0, "b": 1},
                {"id": "a1", "type": "arc", "a": 1, "b": 2, "c": 3},
                {"id": "c1", "type": "circle", "c": 4, "r": 1}],
            "constraints": [{"type": "tangent", "a": 0, "b": 1},
                {"type": "tangent", "a": 0, "b": 2}, {"type": "equal", "a": 0, "b": 1}]});
        drop_joined_tangents(&mut sketch);
        assert_eq!(
            sketch["constraints"],
            json!([{"type": "tangent", "a": 0, "b": 2}, {"type": "equal", "a": 0, "b": 1}])
        );
    }
}
