//! A cut or join given the wrong body removes or adds nothing, so the rebuilt bodies stay as
//! they were while the source's stored solids change. The change can be far smaller than what
//! the comparison of one step's solids tolerates (SolidCraft measures a mesh), so it is looked
//! for between two steps: each side is compared with itself, where the measures of an
//! untouched body are the same.
use super::*;
use crate::history::History;
use crate::step_check::changes_bodies;
use dutchman_core::{FeatureOutcome, FeatureStatus};
use std::collections::BTreeMap;

/// The relative difference in volume or area above which a stored solid changed. Both states
/// are measured from exact faces, so this only has to clear the error of integrating them. A
/// larger error that the measure states itself counts instead.
const STORED_RELATIVE: f64 = 1e-5;

/// The same for the corners of a stored solid's box, in millimeters.
const STORED_POSITION_MM: f64 = 1e-4;

/// The relative difference within which SolidCraft's two measurements are of one untouched
/// body.
const REBUILT_RELATIVE: f64 = 1e-9;

/// The cuts, joins, and holes that changed nothing here but did in the source, by source row,
/// with the reason. `features` has every source row, `stored` the steps with stored solids, in
/// row order, and `rebuilt` what SolidCraft gave at each.
///
/// A step is judged only when the step before it has stored solids that the rebuild there
/// equals, and nothing but this step changes a body between the two, in the source and in the
/// written history.
pub(crate) fn unchanged_steps(
    history: &History,
    features: &[FeatureOutcome],
    stored: &[(usize, u64, Vec<Solid>)],
    rebuilt: &BTreeMap<u64, Result<Value, &'static str>>,
) -> BTreeMap<usize, String> {
    let answer = |id: &u64| rebuilt.get(id).and_then(|answer| answer.as_ref().ok());
    stored
        .windows(2)
        .filter_map(|pair| {
            let [(before_row, before_id, before), (row, id, after)] = pair else {
                return None;
            };
            if !cuts_or_joins(history, *row)
                || !next_in_source(features, *before_row, *row)
                || !next_as_written(history, features, (*before_id, *id), *row)
            {
                return None;
            }
            let rebuilt_before = answer(before_id)?;
            if compare(before, rebuilt_before) != StepShape::Equal {
                return None;
            }
            let why = changed_nothing(before, after, rebuilt_before, answer(id)?)?;
            Some((*row, why))
        })
        .collect()
}

/// Whether no source row between `before` and `row` can have changed a body.
fn next_in_source(features: &[FeatureOutcome], before: usize, row: usize) -> bool {
    features
        .get(before.saturating_add(1)..row)
        .is_some_and(|between| {
            between.iter().all(|feature| {
                matches!(
                    feature.status,
                    FeatureStatus::LeftOut | FeatureStatus::NotNeeded
                ) || !changes_bodies(&feature.kind)
            })
        })
}

/// Whether the written history builds `after` later than `before`, with no body of another
/// source row's feature in between: rolling back to each then differs by `row` alone.
fn next_as_written(
    history: &History,
    features: &[FeatureOutcome],
    (before, after): (u64, u64),
    row: usize,
) -> bool {
    let position = |id: u64| {
        history
            .features
            .iter()
            .position(|feature| feature.get("id").and_then(Value::as_u64) == Some(id))
    };
    let Some((from, to)) = position(before).zip(position(after)) else {
        return false;
    };
    history
        .features
        .get(from.saturating_add(1)..to)
        .is_some_and(|between| {
            between.iter().all(|feature| {
                let source = feature
                    .get("id")
                    .and_then(Value::as_u64)
                    .and_then(|id| history.sources.get(&id));
                feature.get("type").and_then(Value::as_str) == Some("sketch")
                    || feature.get("suppressed").and_then(Value::as_bool) == Some(true)
                    || source.is_some_and(|&source| {
                        source == row
                            || features
                                .get(source)
                                .is_some_and(|feature| !changes_bodies(&feature.kind))
                    })
            })
        })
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
/// within `relative` (or within `error` of the pair, if larger), with box corners within
/// `position` millimeters.
fn same(
    before: &[Measured],
    after: &[Measured],
    relative: f64,
    position: f64,
    error: impl Fn(usize, usize) -> (f64, f64),
) -> bool {
    let near = |a: f64, b: f64, error: f64| {
        within((a - b).abs(), error.max(relative * a.abs().max(b.abs())))
    };
    before.len() == after.len()
        && pair_bodies(before, after).into_iter().all(|(one, other)| {
            let (volume, area) = error(one, other);
            before.get(one).zip(after.get(other)).is_some_and(|(a, b)| {
                near(a.volume, b.volume, volume)
                    && a.area.zip(b.area).is_some_and(|(a, b)| near(a, b, area))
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
    same(before, after, REBUILT_RELATIVE, REBUILT_RELATIVE, |_, _| {
        (0.0, 0.0)
    })
}

fn changed(before: &[Solid], after: &[Solid]) -> bool {
    !same(
        &as_measured(before),
        &as_measured(after),
        STORED_RELATIVE,
        STORED_POSITION_MM,
        |one, other| {
            before
                .get(one)
                .zip(after.get(other))
                .map_or((0.0, 0.0), |(a, b)| {
                    (a.volume_error + b.volume_error, a.area_error + b.area_error)
                })
        },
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
            volume_error: 0.0,
            area_error: 0.0,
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

    fn row(kind: &str, status: FeatureStatus) -> FeatureOutcome {
        FeatureOutcome {
            source_id: None,
            selected_face_ids: Vec::new(),
            fillet_order_evidence: None,
            blend_diagnostics: Vec::new(),
            output: Default::default(),
            name: None,
            kind: kind.to_owned(),
            status,
            reason: None,
            ordinal: None,
            variant: None,
            profile_unverified: false,
            body_unchecked: false,
            shape_check: None,
            reapplied: false,
            final_body: false,
            inferred: None,
        }
    }

    /// Features 10, 11, and 12 of source rows 0, 2, and 3, with feature 11 of `kind`, and
    /// `between` as source row 1.
    fn parts(kind: &Value, between: FeatureOutcome) -> (History, Vec<FeatureOutcome>) {
        let extrude = || row("extrude", FeatureStatus::Mapped);
        let mut feature = kind.clone();
        feature["id"] = json!(11);
        let history = History {
            features: vec![
                json!({"id": 10, "type": "extrude"}),
                feature,
                json!({"id": 12, "type": "extrude"}),
            ],
            sources: BTreeMap::from([(10, 0), (11, 2), (12, 3)]),
            ..History::default()
        };
        (history, vec![extrude(), between, extrude(), extrude()])
    }

    fn sketch() -> FeatureOutcome {
        row("sketch", FeatureStatus::Mapped)
    }

    type Stored = [Option<Vec<Solid>>; 3];

    /// The rows judged, rebuilt with no change at any step.
    fn judged_in(history: &History, features: &[FeatureOutcome], stored: Stored) -> Vec<usize> {
        let stored: Vec<(usize, u64, Vec<Solid>)> = stored
            .into_iter()
            .zip([(0, 10), (2, 11), (3, 12)])
            .filter_map(|(solids, (row, id))| Some((row, id, solids?)))
            .collect();
        let rebuilt = [10, 11, 12].map(|id| (id, Ok(uncut()))).into();
        unchanged_steps(history, features, &stored, &rebuilt)
            .into_keys()
            .collect()
    }

    fn judged(kind: &Value, stored: Stored) -> Vec<usize> {
        let (history, features) = parts(kind, sketch());
        judged_in(&history, &features, stored)
    }

    fn wrong() -> Stored {
        [Some(two()), Some(drilled()), Some(drilled())]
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
            assert_eq!(judged(&kind, wrong()), [2], "{kind}");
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
    fn a_change_that_another_step_may_have_made_is_not_blamed_on_the_cut() {
        // A step in between that changes bodies, with no stored solid of its own.
        let fillet = row("fillet", FeatureStatus::Mapped);
        let (history, features) = parts(&cut(), fillet);
        assert!(judged_in(&history, &features, wrong()).is_empty());
        // A suppressed one changes nothing.
        let suppressed = row("fillet", FeatureStatus::LeftOut);
        let (mut history, features) = parts(&cut(), suppressed);
        assert_eq!(judged_in(&history, &features, wrong()), [2]);
        // Written in another order, the two rollbacks do not differ by the cut.
        history.features.swap(0, 1);
        assert!(judged_in(&history, &features, wrong()).is_empty());
        // The rebuild before the cut is not shown equal to the stored solid there.
        let stored = [
            Some(vec![cube(0.0), cube(300.0)]),
            Some(drilled()),
            Some(drilled()),
        ];
        assert!(judged(&cut(), stored).is_empty());
    }

    #[test]
    fn a_change_within_the_stated_error_is_no_change() {
        let mut after = drilled();
        for solid in &mut after {
            (solid.volume_error, solid.area_error) = (20.0, 40.0);
        }
        assert!(!changed(&two(), &after));
        assert!(changed(&two(), &drilled()));
    }

    #[test]
    fn only_a_cut_or_join_that_left_the_rebuild_as_it_was_is_judged() {
        assert!(judged(&json!({"type": "fillet"}), wrong()).is_empty());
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
