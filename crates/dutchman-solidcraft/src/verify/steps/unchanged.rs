//! A cut or join given the wrong body removes or adds nothing, so the rebuilt bodies stay as
//! they were while the source's stored solids change. The change can be far smaller than what
//! the comparison of one step's solids tolerates (SolidCraft measures a mesh), so it is looked
//! for between two steps: each side is compared with itself, where the measures of an
//! untouched body are the same.
use super::*;
use crate::history::History;
use std::collections::BTreeMap;

/// The relative difference in volume or area above which a stored solid changed. Both states
/// are measured from exact faces, so this only has to clear the error of integrating them.
const STORED_RELATIVE: f64 = 1e-5;

/// The same for the corners of a stored solid's box, in millimeters.
const STORED_POSITION_MM: f64 = 1e-4;

/// The relative difference within which SolidCraft's two measurements are of one untouched
/// body.
const REBUILT_RELATIVE: f64 = 1e-9;

/// The cuts, joins, and holes that changed nothing here but did in the source, by source row,
/// with the reason. `rows` has every step by row, `stored` those with stored solids, in row
/// order, and `rebuilt` what SolidCraft gave at each. A step is judged only when the step
/// right before it has stored solids too.
pub(crate) fn unchanged_steps(
    history: &History,
    rows: &BTreeMap<usize, u64>,
    stored: &[(usize, u64, Vec<Solid>)],
    rebuilt: &BTreeMap<u64, Value>,
) -> BTreeMap<usize, String> {
    stored
        .windows(2)
        .filter_map(|pair| {
            let [(before_row, before_id, before), (row, id, after)] = pair else {
                return None;
            };
            let adjacent = rows.range(..*row).next_back().map(|(row, _)| row) == Some(before_row);
            if !adjacent || !cuts_or_joins(history, *row) {
                return None;
            }
            let why = changed_nothing(before, after, rebuilt.get(before_id)?, rebuilt.get(id)?)?;
            Some((*row, why))
        })
        .collect()
}

/// Whether a feature of source row `row` cuts or joins.
fn cuts_or_joins(history: &History, row: usize) -> bool {
    history.features.iter().any(|feature| {
        feature
            .get("id")
            .and_then(Value::as_u64)
            .and_then(|id| history.sources.get(&id))
            == Some(&row)
            && (feature.get("type").and_then(Value::as_str) == Some("hole")
                || matches!(
                    feature.get("operation").and_then(Value::as_str),
                    Some("cut" | "join")
                ))
    })
}

/// Why a step is wrong, when `document.inspect` gave the same bodies before and after it
/// while the solids stored before and after it differ. `None` also when either side cannot
/// tell.
fn changed_nothing(
    before: &[Solid],
    after: &[Solid],
    rebuilt_before: &Value,
    rebuilt_after: &Value,
) -> Option<String> {
    let rebuilt = solids_of(rebuilt_after)?;
    if !same_rebuilt(&solids_of(rebuilt_before)?, &rebuilt) || !changed(before, after) {
        return None;
    }
    Some(format!(
        "this step changed nothing here but did in the source: the file stores {} before it \
         and {} after it; rebuilt {} both times",
        describe(&as_measured(before)),
        describe(&as_measured(after)),
        describe(&rebuilt)
    ))
}

/// The solid bodies of one answer, when all of them are measured and no feature failed.
fn solids_of(inspected: &Value) -> Option<Vec<Measured>> {
    let eval = parse(inspected).ok()?;
    if !eval.errors.is_empty() || eval.bodies.iter().any(|body| body.unmeasured) {
        return None;
    }
    let solids: Vec<Measured> = eval
        .bodies
        .into_iter()
        .filter(|body| body.volume.is_finite() && body.volume > NO_VOLUME)
        .collect();
    solids
        .iter()
        .all(|body| body.area.is_some() && body.bounds.is_some())
        .then_some(solids)
}

fn as_measured(solids: &[Solid]) -> Vec<Measured> {
    solids
        .iter()
        .map(|solid| measured(solid.volume, solid.area, solid.min, solid.max))
        .collect()
}

/// Whether two sets of bodies are the same: as many, and in pairs of the same volume and area
/// within `relative`, with box corners within `position` millimeters.
fn same(before: &[Measured], after: &[Measured], relative: f64, position: f64) -> bool {
    let near = |a: f64, b: f64| within((a - b).abs(), relative * a.abs().max(b.abs()));
    before.len() == after.len()
        && pair_bodies(before, after).into_iter().all(|(one, other)| {
            before.get(one).zip(after.get(other)).is_some_and(|(a, b)| {
                near(a.volume, b.volume)
                    && a.area.zip(b.area).is_some_and(|(a, b)| near(a, b))
                    && a.bounds.zip(b.bounds).is_some_and(|((a, c), (b, d))| {
                        a.iter()
                            .chain(&c)
                            .zip(b.iter().chain(&d))
                            .all(|(a, b)| within((a - b).abs(), position))
                    })
            })
        })
}

fn same_rebuilt(before: &[Measured], after: &[Measured]) -> bool {
    same(before, after, REBUILT_RELATIVE, REBUILT_RELATIVE)
}

fn changed(before: &[Solid], after: &[Solid]) -> bool {
    !same(
        &as_measured(before),
        &as_measured(after),
        STORED_RELATIVE,
        STORED_POSITION_MM,
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A cube of side 100 at `x`.
    fn cube(x: f64) -> Solid {
        Solid {
            volume: 1e6,
            area: 6e4,
            min: [x, 0.0, 0.0],
            max: [x + 100.0, 100.0, 100.0],
        }
    }

    /// Two such cubes, the second with a blind hole of 2 mm by 5 mm.
    fn drilled() -> Vec<Solid> {
        let pi = std::f64::consts::PI;
        let mut second = cube(200.0);
        second.volume -= pi * 5.0;
        second.area += pi * 10.0;
        vec![cube(0.0), second]
    }

    fn two() -> Vec<Solid> {
        vec![cube(0.0), cube(200.0)]
    }

    /// What SolidCraft gives for the two cubes without the hole.
    fn uncut() -> Value {
        let bodies: Vec<Value> = [0.0, 200.0]
            .iter()
            .map(|&x| {
                json!({"volume_mm3": 1e6, "area_mm2": 6e4,
                    "bbox": {"min": [x, 0, 0], "max": [x + 100.0, 100, 100]}})
            })
            .collect();
        json!({"bodies": bodies})
    }

    /// Rows 1, 2, and 3 with row 2 of `kind`, rebuilt with no change at any of them.
    fn judged(kind: &Value, stored: [Option<Vec<Solid>>; 3]) -> Vec<usize> {
        let mut feature = kind.clone();
        feature["id"] = json!(2);
        let history = History {
            features: vec![feature],
            sources: BTreeMap::from([(2, 2)]),
            ..History::default()
        };
        let rows = BTreeMap::from([(1, 1), (2, 2), (3, 3)]);
        let stored: Vec<(usize, u64, Vec<Solid>)> = stored
            .into_iter()
            .zip(1..)
            .filter_map(|(solids, row)| Some((row, row as u64, solids?)))
            .collect();
        let rebuilt = BTreeMap::from([(1, uncut()), (2, uncut()), (3, uncut())]);
        unchanged_steps(&history, &rows, &stored, &rebuilt)
            .into_keys()
            .collect()
    }

    fn cut() -> Value {
        json!({"type": "extrude", "operation": "cut"})
    }

    #[test]
    fn a_cut_on_the_wrong_body_stops_at_the_cut() {
        // The hole is too small for the comparison of the step alone to see.
        assert_eq!(compare(&drilled(), &uncut()), StepShape::Equal);
        for kind in [
            cut(),
            json!({"type": "combine", "operation": "join"}),
            json!({"type": "hole"}),
        ] {
            let stored = [Some(two()), Some(drilled()), Some(drilled())];
            assert_eq!(judged(&kind, stored), [2], "{kind}");
        }
        let why = changed_nothing(&two(), &drilled(), &uncut(), &uncut()).unwrap();
        assert!(
            why.starts_with("this step changed nothing here but did in the source"),
            "{why}"
        );
    }

    #[test]
    fn a_cut_that_takes_nothing_in_the_source_goes_on() {
        let stored = [Some(two()), Some(two()), Some(two())];
        assert!(judged(&cut(), stored).is_empty());
    }

    #[test]
    fn a_missing_state_changes_nothing() {
        assert!(judged(&cut(), [None, Some(drilled()), Some(drilled())]).is_empty());
        assert!(judged(&cut(), [Some(two()), None, Some(drilled())]).is_empty());
    }

    #[test]
    fn only_a_cut_or_join_that_left_the_rebuild_as_it_was_is_judged() {
        let fillet = json!({"type": "fillet"});
        let stored = [Some(two()), Some(drilled()), Some(drilled())];
        assert!(judged(&fillet, stored).is_empty());
        // The rebuild changed, however little.
        let mut changed = uncut();
        changed["bodies"][1]["volume_mm3"] = json!(999_999.0);
        assert_eq!(
            changed_nothing(&two(), &drilled(), &uncut(), &changed),
            None
        );
        // SolidCraft could not say.
        assert_eq!(
            changed_nothing(&two(), &drilled(), &uncut(), &json!({})),
            None
        );
    }
}
