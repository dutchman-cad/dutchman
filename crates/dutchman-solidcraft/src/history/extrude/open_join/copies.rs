//! The copies that patterns and mirrors made of earlier straight steps.
use serde_json::Value;

use super::{sweep, Context, Sweep, ALONG_NORMAL};
use crate::history;
use crate::history::sketch::{cross, dot, number, unit, v3};

type V = [f64; 3];

/// The most places of one pattern that are read.
const PLACES: u64 = 64;

/// A rigid map of space: the rows of its linear part, then its shift.
struct Move([V; 3], V);

const SAME: [V; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

impl Move {
    fn turn(&self, v: V) -> V {
        self.0.map(|row| dot(row, v))
    }

    fn point(&self, p: V) -> V {
        let q = self.turn(p);
        std::array::from_fn(|i| {
            q.get(i).copied().unwrap_or(0.0) + self.1.get(i).copied().unwrap_or(0.0)
        })
    }
}

/// The copies the pattern `row` made of the seeds that can be read, and whether every seed was
/// read. None for a layout whose places are not certain.
pub(super) fn read<'a>(row: &Value, ctx: &Context<'a>) -> (Vec<Sweep<'a>>, bool) {
    let definition = history::operation(row);
    let moves = definition
        .get("pattern")
        .filter(|_| definition.get("compute").and_then(Value::as_str) != Some("adjust"))
        .and_then(places);
    let seeds = definition.get("seeds").and_then(Value::as_array);
    let (Some(moves), Some(seeds), true) = (moves, seeds, super::in_history(row, ctx)) else {
        return (Vec::new(), false);
    };
    let (mut copies, mut whole) = (Vec::new(), seeds.len() <= 64);
    for seed in seeds.iter().take(64) {
        let source = seed
            .get("value")
            .and_then(Value::as_str)
            .filter(|_| seed.get("kind").and_then(Value::as_str) == Some("feature"))
            .and_then(|id| ctx.row("features", id));
        for place in &moves {
            let Some(mut copy) = source.and_then(|source| sweep(source, ctx)) else {
                whole = false;
                break;
            };
            let [origin, x, y, normal] = copy.frame;
            copy.frame = [
                place.point(origin),
                place.turn(x),
                place.turn(y),
                place.turn(normal),
            ];
            copies.push(copy);
        }
    }
    (copies, whole)
}

/// Where the copies of a layout stand, without the original.
fn places(pattern: &Value) -> Option<Vec<Move>> {
    if pattern
        .get("omitted_instances")
        .and_then(Value::as_array)
        .is_some_and(|omitted| !omitted.is_empty())
    {
        return None;
    }
    match pattern.get("kind")?.as_str()? {
        "mirror" => {
            let origin = v3(pattern.get("plane_origin"))?;
            let n = unit(v3(pattern.get("plane_normal"))?)?;
            let rows: [V; 3] = std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    let same = SAME.get(i).and_then(|row| row.get(j)).copied();
                    let a = n.get(i).copied().unwrap_or(0.0);
                    let b = n.get(j).copied().unwrap_or(0.0);
                    same.unwrap_or(0.0) - 2.0 * a * b
                })
            });
            let twice = 2.0 * dot(origin, n);
            Some(vec![Move(rows, n.map(|c| c * twice))])
        }
        "linear" => {
            let direction = |value: &Value| -> Option<(V, u64)> {
                if value.get("symmetric").and_then(Value::as_bool) == Some(true) {
                    return None;
                }
                let spacing = number(value.get("spacing")).filter(|s| *s > 0.0)?;
                let along = unit(v3(value.get("direction"))?)?;
                let count = value.get("count")?.as_u64()?;
                (1..=PLACES)
                    .contains(&count)
                    .then(|| (along.map(|c| c * spacing), count))
            };
            let (first, count) = direction(pattern)?;
            let (second, rows) = match pattern.get("second").filter(|second| !second.is_null()) {
                Some(second) => direction(second)?,
                None => ([0.0; 3], 1),
            };
            if count.saturating_mul(rows) > PLACES {
                return None;
            }
            let mut moves = Vec::new();
            for j in 0..rows {
                for i in 0..count {
                    if i == 0 && j == 0 {
                        continue;
                    }
                    let (i, j) = (i as f64, j as f64);
                    let shift = std::array::from_fn(|k| {
                        i * first.get(k).copied().unwrap_or(0.0)
                            + j * second.get(k).copied().unwrap_or(0.0)
                    });
                    moves.push(Move(SAME, shift));
                }
            }
            Some(moves)
        }
        // Only a full turn: its places do not depend on the sense of the angle.
        "circular" => {
            let center = v3(pattern.get("axis_origin"))?;
            let axis = unit(v3(pattern.get("axis_dir"))?)?;
            let angle = number(pattern.get("angle"))?;
            let count = pattern.get("count")?.as_u64()?;
            if (angle - std::f64::consts::TAU).abs() > 1.0 - ALONG_NORMAL
                || !(2..=PLACES).contains(&count)
            {
                return None;
            }
            Some(
                (1..count)
                    .map(|k| {
                        let (sin, cos) =
                            (std::f64::consts::TAU * k as f64 / count as f64).sin_cos();
                        // Each column is the turned unit vector; transposed below into rows.
                        let columns = SAME.map(|e| {
                            let side = cross(axis, e);
                            let lift = dot(axis, e) * (1.0 - cos);
                            std::array::from_fn::<f64, 3, _>(|i| {
                                cos * e.get(i).copied().unwrap_or(0.0)
                                    + sin * side.get(i).copied().unwrap_or(0.0)
                                    + lift * axis.get(i).copied().unwrap_or(0.0)
                            })
                        });
                        let rows: [V; 3] = std::array::from_fn(|i| {
                            columns.map(|column| column.get(i).copied().unwrap_or(0.0))
                        });
                        let turned = Move(rows, [0.0; 3]).turn(center);
                        let shift = std::array::from_fn(|i| {
                            center.get(i).copied().unwrap_or(0.0)
                                - turned.get(i).copied().unwrap_or(0.0)
                        });
                        Move(rows, shift)
                    })
                    .collect(),
            )
        }
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The writer builds a pattern both ways along one line as one centered direction. The
    /// copies read here for a later join must stand on the same places.
    #[test]
    fn copies_both_ways_along_one_line_stand_on_the_places_of_the_centered_line() {
        let both = json!({"kind": "linear", "direction": {"x": 1.0, "y": 0.0, "z": 0.0},
            "spacing": 10.0, "count": 4, "symmetric": false, "omitted_instances": [],
            "second": {"direction": {"x": -1.0, "y": 0.0, "z": 0.0}, "spacing": 10.0,
                "count": 4, "symmetric": false}});
        let mut at: Vec<i64> = places(&both)
            .unwrap()
            .iter()
            .map(|place| place.point([0.0; 3]))
            .inspect(|point| assert_eq!([point[1], point[2]], [0.0, 0.0]))
            .map(|point| point[0].round() as i64)
            .collect();
        at.sort_unstable();
        at.dedup();
        // Seven places, with the original in the middle.
        assert_eq!(at, [-30, -20, -10, 0, 10, 20, 30]);
    }
}
