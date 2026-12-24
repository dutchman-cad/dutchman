//! What an older file stores about an open join: the box of the body after the step.
use std::f64::consts::{PI, TAU};

use dutchman_core::design_history::states::measures::Corners;
use dutchman_core::FeatureStatus;
use serde_json::{json, Value};

use super::infer::Fit;
use super::open_region::{self, Stock};
use super::sketch::{number, p2};
use super::{shorten, History, Mapping, ResultCheck};

type P = [f64; 2];
type V = [f64; 3];

/// The private field of a written join that keeps the stored box for the replay.
const STEP_BOX: &str = "_open_join_box";

pub(super) const TWO_CLOSINGS: &str = "two different closings of its open profile fit the box the file stores for this step; not supported yet";
pub(super) const OUTSIDE_BOX: &str =
    "its open profile does not close inside the box the file stores for this step; not supported yet";

/// What the mapped row of an open join states from the source.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Evidence {
    /// The corners of the body's box after the step.
    pub(super) corners: Option<Corners>,
}

impl Evidence {
    pub(super) fn read(definition: &Value) -> Self {
        let corner = |at: usize| -> Option<V> {
            let list = definition.get("body_box")?.get(at)?;
            Some([
                list.get(0)?.as_f64()?,
                list.get(1)?.as_f64()?,
                list.get(2)?.as_f64()?,
            ])
        };
        Self {
            corners: corner(0).zip(corner(1)),
        }
    }

    /// Marks `row` for the comparison of its box after the replay.
    pub(super) fn mark(self, row: &mut Value) {
        let Some((low, high)) = self.corners else {
            return;
        };
        if let Some(fields) = row.as_object_mut() {
            fields.insert(STEP_BOX.to_owned(), json!({"low": low, "high": high}));
        }
    }
}

/// Whether the model point lies in the box, within the allowance of a box stated exactly.
fn inside((low, high): Corners, point: V) -> bool {
    let (minimum, share) = crate::tolerances::STORED_EXACT;
    let diagonal = low
        .iter()
        .zip(high)
        .map(|(low, high)| (high - low).powi(2))
        .sum::<f64>()
        .sqrt();
    let allowed = (diagonal * share).max(minimum);
    point
        .iter()
        .zip(low.iter().zip(high))
        .all(|(p, (low, high))| *p >= low - allowed && *p <= high + allowed)
}

/// The model point at `p` of a sketch plane.
fn placed([origin, x, y, _]: [V; 4], [u, v]: P) -> V {
    std::array::from_fn(|i| {
        origin.get(i).copied().unwrap_or(0.0)
            + u * x.get(i).copied().unwrap_or(0.0)
            + v * y.get(i).copied().unwrap_or(0.0)
    })
}

/// Whether the point `p` of the sketch stays in the box over the heights of an extrude.
pub(super) fn extruded(frame: [V; 4], (low, high): (f64, f64), corners: Corners, p: P) -> bool {
    let at = placed(frame, p);
    let [.., normal] = frame;
    [low, high].into_iter().all(|height| {
        inside(
            corners,
            std::array::from_fn(|i| {
                at.get(i).copied().unwrap_or(0.0) + height * normal.get(i).copied().unwrap_or(0.0)
            }),
        )
    })
}

/// A turn about an axis in the sketch plane. A positive angle turns the profile towards the
/// sketch normal.
#[derive(Clone, Copy, Debug)]
pub(super) struct Turn {
    pub(super) origin: V,
    /// Unit length.
    pub(super) direction: V,
    pub(super) angle: f64,
    pub(super) symmetric: bool,
}

/// Whether the point `p` of the sketch stays in the box over the whole turn.
pub(super) fn revolved(frame: [V; 4], turn: Turn, corners: Corners, p: P) -> bool {
    let at = placed(frame, p);
    let [.., normal] = frame;
    let along: f64 = at
        .iter()
        .zip(turn.origin)
        .zip(turn.direction)
        .map(|((p, o), d)| (p - o) * d)
        .sum();
    let foot: V = std::array::from_fn(|i| {
        turn.origin.get(i).copied().unwrap_or(0.0)
            + along * turn.direction.get(i).copied().unwrap_or(0.0)
    });
    let out: V = std::array::from_fn(|i| {
        at.get(i).copied().unwrap_or(0.0) - foot.get(i).copied().unwrap_or(0.0)
    });
    let radius = out.iter().map(|v| v * v).sum::<f64>().sqrt();
    let (from, to) = if TAU - turn.angle.abs() <= super::revolve::FULL_TURN {
        (0.0, TAU)
    } else if turn.symmetric {
        (-turn.angle.abs() * 0.5, turn.angle.abs() * 0.5)
    } else {
        (turn.angle.min(0.0), turn.angle.max(0.0))
    };
    // The ends of the turn, and each angle at which one coordinate is greatest or least.
    let mut angles = vec![from, to];
    for (a, n) in out.iter().zip(normal) {
        let extreme = (n * radius).atan2(*a);
        angles.extend(
            [-2.0, -1.0, 0.0, 1.0, 2.0]
                .map(|half| extreme + half * PI)
                .into_iter()
                .filter(|angle| *angle > from && *angle < to),
        );
    }
    angles.into_iter().all(|angle| {
        let (sin, cos) = angle.sin_cos();
        inside(
            corners,
            std::array::from_fn(|i| {
                foot.get(i).copied().unwrap_or(0.0)
                    + cos * out.get(i).copied().unwrap_or(0.0)
                    + sin * radius * normal.get(i).copied().unwrap_or(0.0)
            }),
        )
    })
}

/// The material of `inner` that also lies where `holds` says.
struct Boxed<'a, S> {
    inner: &'a S,
    holds: &'a dyn Fn(P) -> bool,
}

impl<S: Stock> Stock for Boxed<'_, S> {
    // A box holds a whole straight edge, and its sweep, when it holds both ends.
    fn holds_segment(&self, a: P, b: P) -> bool {
        (self.holds)(a) && (self.holds)(b) && self.inner.holds_segment(a, b)
    }

    fn reach(&self, p: P, d: P) -> Option<f64> {
        let ([u, v], [du, dv]) = (p, d);
        self.inner
            .reach(p, d)
            .filter(|t| (self.holds)([u + t * du, v + t * dv]))
    }

    fn heights(&self, height: &dyn Fn(P) -> f64, out: &mut Vec<f64>) {
        self.inner.heights(height, out);
    }
}

/// Points along the curves of `rows`.
fn samples(rows: &[Value]) -> Vec<P> {
    let mut points = open_region::spline_poles(rows);
    for row in rows {
        if row.get("construction").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let g = row.get("geometry").unwrap_or(&Value::Null);
        match g.get("kind").and_then(Value::as_str) {
            Some("line") => points.extend(["start", "end"].iter().filter_map(|k| p2(g.get(*k)))),
            Some(kind @ ("arc" | "circle")) => {
                let (Some([u, v]), Some(radius)) = (p2(g.get("center")), number(g.get("radius")))
                else {
                    continue;
                };
                let (start, end) = (kind == "arc")
                    .then(|| number(g.get("start_angle")).zip(number(g.get("end_angle"))))
                    .flatten()
                    .unwrap_or((0.0, TAU));
                points.extend((0..=64).map(|step| {
                    let angle = start + (end - start) * f64::from(step) / 64.0;
                    [u + radius * angle.cos(), v + radius * angle.sin()]
                }));
            }
            _ => {}
        }
    }
    points
}

/// [`open_region::enclose_join`], keeping the closed region where `holds` says when the file
/// stores a box.
pub(super) fn enclose_join(
    entities: &[Value],
    side: Option<&str>,
    stock: &impl Stock,
    holds: Option<&dyn Fn(P) -> bool>,
) -> Result<Vec<Value>, String> {
    let Some(holds) = holds else {
        return open_region::enclose_join(entities, side, stock);
    };
    let boxed = Boxed {
        inner: stock,
        holds,
    };
    let rows = open_region::enclose_join(entities, side, &boxed).map_err(|why| {
        // Say that the box is what rules the closing out, when the material alone allows it.
        if open_region::enclose_join(entities, side, stock).is_ok() {
            OUTSIDE_BOX.to_owned()
        } else {
            why
        }
    })?;
    if samples(&rows).into_iter().all(holds) {
        Ok(rows)
    } else {
        Err(OUTSIDE_BOX.to_owned())
    }
}

fn close(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a
            .as_f64()
            .zip(b.as_f64())
            .is_some_and(|(a, b)| (a - b).abs() <= 1e-6),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| close(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.get(key).is_some_and(|b| close(a, b)))
        }
        _ => a == b,
    }
}

/// Whether two closed regions of one profile have the same curves.
pub(super) fn same_region(a: &[Value], b: &[Value]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.get("geometry")
                .zip(b.get("geometry"))
                .is_some_and(|(a, b)| close(a, b))
        })
}

/// The stored boxes of the written joins, by id. The marks leave the rows here, before any
/// render or replay.
pub(super) fn take(mapping: &mut Mapping) -> Vec<(u64, Corners)> {
    let Ok(history) = &mut mapping.result else {
        return Vec::new();
    };
    history
        .features
        .iter_mut()
        .filter_map(|feature| {
            let mark = feature.as_object_mut()?.remove(STEP_BOX)?;
            let corner = |key: &str| -> Option<V> {
                let list = mark.get(key)?;
                Some([
                    list.get(0)?.as_f64()?,
                    list.get(1)?.as_f64()?,
                    list.get(2)?.as_f64()?,
                ])
            };
            Some((
                feature.get("id").and_then(Value::as_u64)?,
                (corner("low")?, corner("high")?),
            ))
        })
        .collect()
}

/// Compares the box of the replayed bodies after each marked join with the stored one, and stops
/// the history at a join that differs. A box that matches proves nothing: other shapes fill it.
pub(super) fn refuse(
    mapping: &mut Mapping,
    boxes: &[(u64, Corners)],
    result: &mut impl FnMut(&mut History, u64, bool, ResultCheck) -> Result<Fit, String>,
) {
    for &(id, corners) in boxes {
        let Ok(history) = &mut mapping.result else {
            return;
        };
        let present = history
            .features
            .iter()
            .any(|feature| feature.get("id").and_then(Value::as_u64) == Some(id));
        if !present {
            continue;
        }
        let Ok(Fit::Differs(why)) = result(history, id, false, ResultCheck::StepBox(corners))
        else {
            continue;
        };
        let reason = format!("an open profile join: {why}");
        let Some(source) = history.sources.get(&id).copied() else {
            mapping.result = Err(reason);
            return;
        };
        if let Some(outcome) = mapping.features.get_mut(source) {
            outcome.status = FeatureStatus::Blocked;
            outcome.reason = Some(why);
        }
        shorten(mapping, source, reason);
    }
}

#[cfg(test)]
#[path = "open_evidence/tests.rs"]
mod tests;
