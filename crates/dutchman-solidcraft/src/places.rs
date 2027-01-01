//! Whether each body of a finished assembly is the one its source has at that place.
//!
//! The check of a part's history opens the part alone, where no other part's body can be hit,
//! and the shapes of an assembly are matched wherever they stand. A step that changed the body
//! of another part, or of another copy, shows only when the finished design is compared with
//! the originals place by place.

use std::time::Duration;

use dutchman_core::{Check, Model, Report, Severity, Stage};
use serde_json::Value;

use crate::tolerances::{
    AREA_RELATIVE, MESH_CHORD_FLOOR_MM, MESH_CHORD_RELATIVE, POSITION_DIAGONAL_RELATIVE,
    POSITION_MIN_MM, VOLUME_RELATIVE,
};
use crate::{assembly, mesh, SolidCraftEvaluator, SolidCraftWriter};

/// A body as SolidCraft measured it, in millimeters.
struct Body {
    name: String,
    /// Its center of mass.
    center: Option<[f64; 3]>,
    /// The corners of its box. A box of curved faces can be stated loosely, so it places only
    /// a body that has no center.
    corners: Option<[[f64; 3]; 2]>,
    volume: Option<f64>,
    area: Option<f64>,
    /// `None` where SolidCraft does not say, as a full evaluation does not.
    visible: Option<bool>,
}

fn point(value: &Value) -> Option<[f64; 3]> {
    let values = value.as_array()?;
    let at = |n: usize| values.get(n).and_then(Value::as_f64);
    Some([at(0)?, at(1)?, at(2)?])
}

fn near(a: &[f64; 3], b: &[f64; 3], slack: f64) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= slack)
}

impl Body {
    /// `None` when the row says nothing of where the body is.
    fn read(row: &Value) -> Option<Self> {
        let corners = row
            .get("bbox")
            .and_then(|bbox| Some([point(bbox.get("min")?)?, point(bbox.get("max")?)?]));
        let center = row.get("center_of_mass").and_then(point);
        let name = row.get("name").and_then(Value::as_str);
        (center.is_some() || corners.is_some()).then(|| Self {
            name: name.unwrap_or("unnamed body").to_owned(),
            center,
            corners,
            volume: row.get("volume_mm3").and_then(Value::as_f64),
            area: row.get("area_mm2").and_then(Value::as_f64),
            visible: row.get("visible").and_then(Value::as_bool),
        })
    }

    fn diagonal(&self) -> f64 {
        self.corners.map_or(0.0, |[low, high]| {
            low.iter()
                .zip(high)
                .map(|(low, high)| (high - low) * (high - low))
                .sum::<f64>()
                .sqrt()
        })
    }

    /// Whether the two are one body at one place, and both are shown or both hidden.
    fn matches(&self, other: &Self) -> bool {
        let seen = self.visible.zip(other.visible).is_none_or(|(a, b)| a == b);
        seen && self.same_shape(other)
    }

    /// Whether the two are one body at one place, and one is shown and the other hidden.
    fn differs_only_in_view(&self, other: &Self) -> bool {
        let area = match (self.area, other.area) {
            (Some(a), Some(b)) => (a - b).abs() <= AREA_RELATIVE * a.abs().max(b.abs()),
            (a, b) => a.is_none() && b.is_none(),
        };
        let seen = self.visible.zip(other.visible);
        seen.is_some_and(|(a, b)| a != b) && area && self.same_shape(other)
    }

    /// Whether the two are one body at one place: position first, then volume.
    fn same_shape(&self, other: &Self) -> bool {
        let size = self.diagonal().max(other.diagonal());
        let slack = (POSITION_DIAGONAL_RELATIVE * size).max(POSITION_MIN_MM);
        let volume = match (self.volume, other.volume) {
            (Some(a), Some(b)) => {
                // Two meshes of one shape differ by their chords over its area.
                let area = self.area.unwrap_or(0.0).abs() + other.area.unwrap_or(0.0).abs();
                let mesh = area * (MESH_CHORD_RELATIVE * size).max(MESH_CHORD_FLOOR_MM);
                (a - b).abs() <= VOLUME_RELATIVE * a.abs().max(b.abs()) + mesh
            }
            (a, b) => a.is_none() && b.is_none(),
        };
        let place = match (self.center, other.center, self.volume) {
            (Some(a), Some(b), Some(_)) => near(&a, &b, slack),
            _ => self
                .corners
                .zip(other.corners)
                .is_some_and(|(a, b)| near(&a[0], &b[0], slack) && near(&a[1], &b[1], slack)),
        };
        place && volume
    }
}

/// How the bodies of a finished design differ from the original ones, by name.
#[derive(Debug, Default, PartialEq, Eq)]
struct Differences {
    /// Not the original body at its place.
    wrong: Vec<String>,
    /// The original body at its place, shown where the original hides it.
    shown: Vec<String>,
    /// The original body at its place, hidden where the original shows it.
    hidden: Vec<String>,
}

/// The bodies of `originals` without a match of their own in `written`, and the shown bodies of
/// `written` that match none of them. A hidden body beside the originals, such as a history kept
/// for reference, is not one too many. An error when a body too many cannot be told shown from
/// hidden.
fn unmatched(originals: &[Body], written: &[Body]) -> Result<Differences, String> {
    let mut taken = vec![false; written.len()];
    let mut missing = Vec::new();
    for original in originals {
        let found = written
            .iter()
            .zip(taken.iter_mut())
            .find(|(body, taken)| !**taken && original.matches(body));
        match found {
            Some((_, taken)) => *taken = true,
            None => missing.push(original),
        }
    }
    // Only after every body that agrees in all has its match.
    let mut shown = Vec::new();
    let mut hidden = Vec::new();
    let mut alone = Vec::new();
    for original in missing {
        let found = written
            .iter()
            .zip(taken.iter_mut())
            .find(|(body, taken)| !**taken && original.differs_only_in_view(body));
        match found {
            Some((body, taken)) => {
                *taken = true;
                if body.visible == Some(true) {
                    shown.push(body.name.clone());
                } else {
                    hidden.push(body.name.clone());
                }
            }
            None => alone.push(original.name.clone()),
        }
    }
    let mut unsaid = Vec::new();
    for (body, taken) in written.iter().zip(&taken) {
        match (taken, body.visible) {
            (false, Some(true)) => alone.push(body.name.clone()),
            (false, None) => unsaid.push(body.name.clone()),
            _ => {}
        }
    }
    // A difference already found is reported as one, whatever is shown. Only where there is
    // none does an extra body that may be hidden leave the comparison open.
    if !unsaid.is_empty() {
        if alone.is_empty() && shown.is_empty() && hidden.is_empty() {
            return Err("SolidCraft did not say which bodies are shown".to_owned());
        }
        alone.append(&mut unsaid);
    }
    Ok(Differences {
        wrong: alone,
        shown,
        hidden,
    })
}

/// The note's code and text that the bodies `names` are shown (`shown`) or hidden, other than the
/// original has them; `None` when there are none.
fn view_message(names: &[String], shown: bool) -> Option<(&'static str, String)> {
    let (code, is, original) = if shown {
        (crate::CODE_BODY_SHOWN, "shown", "hides")
    } else {
        (crate::CODE_BODY_HIDDEN, "hidden", "shows")
    };
    let bodies = match names.len() {
        0 => return None,
        1 => format!("1 body of the finished assembly is {is}, though the original {original} it"),
        n => format!(
            "{n} bodies of the finished assembly are {is}, though the original {original} them"
        ),
    };
    Some((
        code,
        format!("{bodies} ({})", dutchman_core::quoted_names(names)),
    ))
}

fn bodies(
    cli: &dyn SolidCraftEvaluator,
    design: &[u8],
    limit: Duration,
) -> Result<Vec<Body>, String> {
    let result = cli.measure(design, limit, "bodies by place")?;
    result
        .get("bodies")
        .and_then(Value::as_array)
        .ok_or("SolidCraft listed no bodies")?
        .iter()
        .map(|row| Body::read(row).ok_or_else(|| "SolidCraft did not place a body".to_owned()))
        .collect()
}

impl SolidCraftWriter {
    /// Compares the finished assembly in `bytes`, body by body and place by place, with the same
    /// assembly written from its original geometry alone. A design with no history written has
    /// no step that could change a body, and one that differs already is reported so. One placed
    /// part is compared too: its own check opens it alone, not as the assembly's design holds it.
    pub(crate) fn check_places(
        &self,
        model: &Model,
        assembly: &dutchman_core::Assembly,
        bytes: &[u8],
        report: &mut Report,
        evaluator: Option<&std::sync::Arc<dyn SolidCraftEvaluator>>,
        checking: dutchman_core::time::Instant,
    ) {
        let undecided = report.outcome().is_some_and(|outcome| {
            outcome.mode != dutchman_core::Mode::Import
                && matches!(
                    outcome.check,
                    Check::Verified | Check::Partial(_) | Check::Unverified(_)
                )
        });
        let Some(cli) = evaluator else {
            return;
        };
        if !undecided {
            return;
        }
        let compared = (|| -> Result<Differences, String> {
            if let Some(why) = self.memory_refusal() {
                return Err(why.to_string());
            }
            let mut plain = self.clone();
            plain.import_only = true;
            let mut notes = Report::default();
            let originals = assembly::write(&plain, model, assembly, &mut notes, None)
                .map_err(|err| err.to_string())?;
            let meshes = mesh::bodies(model, plain.resolved_version());
            let originals = if meshes.is_empty() {
                originals
            } else {
                mesh::add_to_container(
                    &originals,
                    model,
                    &meshes,
                    plain.should_stand_up(),
                    &mut notes,
                )
                .map_err(|err| err.to_string())?
            };
            // What is left of the check's time. The finished design was measured when it was
            // checked, so only the originals should take much of it.
            let left = || {
                Some(self.opening_budget().saturating_sub(checking.elapsed()))
                    .filter(|left| !left.is_zero())
                    .ok_or_else(|| "no time was left for the check".to_owned())
            };
            let written = bodies(cli.as_ref(), bytes, left()?)?;
            let originals = bodies(cli.as_ref(), &originals, left()?)?;
            unmatched(&originals, &written)
        })();
        let advice = "Compare the assembly with the original before you edit it.";
        let why = match compared {
            // The result is then partial, and its first line says so. A body that is only shown or
            // hidden is the right one, so it leaves the result as it is.
            Ok(found) => {
                for (names, shown) in [(&found.shown, true), (&found.hidden, false)] {
                    if let Some((code, why)) = view_message(names, shown) {
                        report.push_coded_at(
                            Stage::SolidCraft,
                            Severity::Degraded,
                            crate::HISTORY,
                            code,
                            why,
                        );
                    }
                }
                let wrong = found.wrong;
                if wrong.is_empty() {
                    return;
                }
                report.record_wrong_bodies(wrong);
                if let Some(why) = report.wrong_body_message() {
                    report.push_at(Stage::SolidCraft, Severity::Degraded, crate::HISTORY, &why);
                }
                return;
            }
            Err(why) => format!("the assembly was not compared with its original: {why}. {advice}"),
        };
        report.push_at(Stage::SolidCraft, Severity::Info, crate::HISTORY, &why);
        report.revise_check(|check| match check {
            Check::Verified => Check::Unverified(why.clone()),
            Check::Partial(previous) => Check::Partial(format!("{previous}; {why}")),
            other => other.clone(),
        });
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn count(originals: &[Body], written: &[Body]) -> Result<usize, String> {
        unmatched(originals, written)
            .map(|found| found.wrong.len() + found.shown.len() + found.hidden.len())
    }

    fn cube(x: f64, volume: f64) -> Body {
        Body::read(
            &json!({"bbox": {"min": [x, 0.0, 0.0], "max": [x + 10.0, 10.0, 10.0]},
            "center_of_mass": [x + 5.0, 5.0, 5.0], "volume_mm3": volume,
            "name": "Body", "visible": true}),
        )
        .unwrap()
    }

    /// A SolidCraft that opens the originals as the first value, and the design `finished` as the
    /// second.
    #[derive(Debug)]
    struct Opens(Result<Value, String>, Value);

    impl SolidCraftEvaluator for Opens {
        fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
            if design == b"finished" {
                Ok(self.1.clone())
            } else {
                self.0.clone()
            }
        }

        fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
            Err("No commands expected".to_owned())
        }
    }

    /// Cubes as SolidCraft lists them, each by where it starts and its volume.
    fn rows(cubes: &[(f64, f64)]) -> Value {
        let bodies: Vec<Value> = cubes
            .iter()
            .map(|(x, volume)| {
                json!({"bbox": {"min": [x, 0.0, 0.0], "max": [x + 10.0, 10.0, 10.0]},
                    "center_of_mass": [x + 5.0, 5.0, 5.0], "volume_mm3": volume,
                    "name": "Body", "visible": true})
            })
            .collect();
        json!({"bodies": bodies})
    }

    /// The check of an assembly with a cube at each of `places` after its comparison: SolidCraft
    /// opens the originals as `originals` and the finished design as `finished`.
    fn compared(
        places: &[f64],
        before: Check,
        originals: Result<Value, String>,
        finished: &[(f64, f64)],
    ) -> Check {
        compared_as(
            dutchman_core::Mode::History,
            places,
            before,
            originals,
            finished,
        )
    }

    fn compared_as(
        mode: dutchman_core::Mode,
        places: &[f64],
        before: Check,
        originals: Result<Value, String>,
        finished: &[(f64, f64)],
    ) -> Check {
        let evaluator = Opens(originals, rows(finished));
        checked(
            mode,
            places,
            before,
            std::sync::Arc::new(evaluator),
            b"finished",
        )
    }

    /// The check of an assembly with a cube at each of `places` after `evaluator` compared the
    /// design `finished` with its originals.
    fn checked(
        mode: dutchman_core::Mode,
        places: &[f64],
        before: Check,
        evaluator: std::sync::Arc<dyn SolidCraftEvaluator>,
        finished: &[u8],
    ) -> Check {
        let report = report_of(mode, places, before, evaluator, finished);
        report.outcome().unwrap().check.clone()
    }

    /// The report of [`checked`].
    fn report_of(
        mode: dutchman_core::Mode,
        places: &[f64],
        before: Check,
        evaluator: std::sync::Arc<dyn SolidCraftEvaluator>,
        finished: &[u8],
    ) -> Report {
        let part = crate::testing::cube();
        let place = |x: &f64| dutchman_core::Placement {
            unproven: false,
            name: None,
            part: 0,
            transform: [
                [1.0, 0.0, 0.0, *x],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
            hidden: false,
        };
        let mut model = part.clone();
        let assembly = dutchman_core::Assembly {
            placements: places.iter().map(place).collect(),
            parts: vec![part].into(),
            own_part: None,
            joints: Vec::new(),
            left_out: Vec::new(),
            held: Vec::new(),
            joint_notes: Vec::new(),
            recorded_joints: Vec::new(),
            stored_placements: Vec::new(),
            identities: Vec::new(),
            definitions: Vec::new(),
        };
        model.assembly = Some(assembly.clone());
        let mut report = Report::default();
        report.set_outcome(dutchman_core::Outcome {
            mode,
            check: before,
            features: Vec::new(),
        });
        SolidCraftWriter::new().check_places(
            &model,
            &assembly,
            finished,
            &mut report,
            Some(&evaluator),
            dutchman_core::time::Instant::now(),
        );
        report
    }

    #[test]
    fn an_assembly_without_a_written_history_is_not_compared() {
        for before in [
            Check::Verified,
            Check::Partial("a body was refused".to_owned()),
            Check::Unverified("a part was not checked".to_owned()),
        ] {
            let after = compared_as(
                dutchman_core::Mode::Import,
                &[0.0],
                before.clone(),
                Err("must not open".to_owned()),
                &[(0.0, 500.0)],
            );
            assert_eq!(after, before);
        }
    }

    #[test]
    fn an_assembly_is_compared_whatever_its_steps_name() {
        let two = [(0.0, 1000.0), (30.0, 1000.0)];
        let check =
            |before, finished: &[_]| compared(&[0.0, 30.0], before, Ok(rows(&two)), finished);
        let unverified = || Check::Unverified("a part was not checked".to_owned());
        let right = [(30.0, 1000.0), (0.0, 1000.0)];
        assert_eq!(check(Check::Verified, &right), Check::Verified);
        assert_eq!(check(unverified(), &right), unverified());
        for wrong in [
            vec![(0.0, 1000.0), (30.0, 1000.0), (60.0, 1000.0)],
            vec![(0.0, 1000.0), (30.0, 900.0)],
            vec![(0.0, 1000.0)],
        ] {
            for before in [Check::Verified, unverified()] {
                let after = check(before, &wrong);
                assert!(
                    matches!(&after, Check::Partial(why)
                        if why.contains("of the finished assembly") && why.contains("\"Body\"")),
                    "{wrong:?}: {after:?}"
                );
            }
        }
    }

    #[test]
    fn an_assembly_of_one_part_is_compared_too() {
        let one = [(30.0, 1000.0)];
        let check =
            |originals, finished: &[_]| compared(&[30.0], Check::Verified, originals, finished);
        assert_eq!(check(Ok(rows(&one)), &one), Check::Verified);
        // Another volume, and the right body at another place.
        for wrong in [[(30.0, 2500.0)], [(0.0, 1000.0)]] {
            let after = check(Ok(rows(&one)), &wrong);
            assert!(matches!(after, Check::Partial(_)), "{wrong:?}: {after:?}");
        }
        // Without the comparison nothing is called verified.
        let after = check(Err("no time was left for the check".to_owned()), &one);
        assert!(
            matches!(&after, Check::Unverified(why) if why.contains("no time was left")),
            "{after:?}"
        );
    }

    #[test]
    fn a_center_places_a_body_whatever_its_box() {
        let body = |center: f64, side: f64| {
            Body::read(
                &json!({"bbox": {"min": [0.0, 0.0, 0.0], "max": [side, side, side]},
                "center_of_mass": [center, 5.0, 5.0], "volume_mm3": 1000.0}),
            )
            .unwrap()
        };
        // A box stated loosely.
        assert!(body(5.0, 10.0).matches(&body(5.0, 10.2)));
        // A mirrored copy: one box and volume, another center.
        assert!(!body(4.0, 10.0).matches(&body(6.0, 10.0)));
    }

    #[test]
    fn a_bevel_on_the_wrong_part_is_found_by_its_place() {
        let originals = [cube(0.0, 1000.0), cube(30.0, 995.0), cube(60.0, 995.0)];
        let right = [cube(60.0, 995.0), cube(0.0, 1000.0), cube(30.0, 995.0)];
        assert_eq!(count(&originals, &right), Ok(0));
        // The same volumes, one of them on the other part.
        let wrong = [cube(0.0, 995.0), cube(30.0, 1000.0), cube(60.0, 995.0)];
        assert_eq!(count(&originals, &wrong), Ok(4));
    }

    #[test]
    fn a_hidden_history_beside_the_originals_is_not_one_too_many() {
        // As `document.inspect` lists a hidden body; a full evaluation says nothing of it.
        let row = |visible: Option<bool>| {
            let mut row = json!({"name": "Body", "volume_mm3": 1000.0, "area_mm2": 600.0,
                "bbox": {"min": [0.0, 0.0, 0.0], "max": [10.0, 10.0, 10.0]},
                "center_of_mass": [5.0, 5.0, 5.0], "closed": true});
            if let Some(visible) = visible {
                row["visible"] = json!(visible);
            }
            Body::read(&row).unwrap()
        };
        let shown = || row(Some(true));
        let hidden = || row(Some(false));
        assert_eq!(count(&[shown()], &[shown(), hidden()]), Ok(0));
        // A hidden body does not stand in for a shown one.
        assert_eq!(count(&[shown()], &[hidden()]), Ok(1));
        assert_eq!(count(&[hidden()], &[hidden()]), Ok(0));
        // Where nothing says whether an extra body is shown, nothing is claimed.
        assert!(count(&[shown()], &[row(None), row(None)]).is_err());
    }

    /// A flat body at `x`, as SolidCraft lists a surface.
    fn skin(name: &str, x: f64, area: f64, visible: bool) -> Value {
        json!({"name": name, "visible": visible, "area_mm2": area, "volume_mm3": 0.0,
            "bbox": {"min": [x, 0.0, 0.0], "max": [x + 10.0, 10.0, 0.0]}})
    }

    #[test]
    fn a_body_that_is_only_shown_or_hidden_is_not_called_a_wrong_one() {
        let read = |rows: &[Value]| rows.iter().map(|row| Body::read(row).unwrap()).collect();
        let found = |originals: &[Value], written: &[Value]| {
            let (originals, written): (Vec<Body>, Vec<Body>) = (read(originals), read(written));
            unmatched(&originals, &written).unwrap()
        };
        let hidden = [
            skin("Solid", 0.0, 100.0, true),
            skin("Skin", 30.0, 100.0, false),
        ];
        let shown = [
            skin("Skin (1)", 30.0, 100.0, true),
            skin("Solid", 0.0, 100.0, true),
        ];
        let one = found(&hidden, &shown);
        assert_eq!(one.shown, ["Skin (1)"]);
        assert!(one.wrong.is_empty() && one.hidden.is_empty(), "{one:?}");
        let other = found(&shown, &hidden);
        assert_eq!(other.hidden, ["Skin"]);
        assert!(
            other.wrong.is_empty() && other.shown.is_empty(),
            "{other:?}"
        );
        // At another place, or with another shape in the same box, it is another body.
        for body in [
            skin("Skin", 60.0, 100.0, true),
            skin("Skin", 30.0, 90.0, true),
        ] {
            let found = found(&hidden, &[skin("Solid", 0.0, 100.0, true), body]);
            assert_eq!(found.wrong, ["Skin", "Skin"]);
            assert!(found.shown.is_empty(), "{found:?}");
        }
    }

    #[test]
    fn a_body_that_is_only_shown_or_hidden_is_reported_and_leaves_the_check() {
        for (shown, code, text) in [
            (
                true,
                "history/body-shown",
                "1 body of the finished assembly is shown, though the original hides it (\"Skin\")",
            ),
            (
                false,
                "history/body-hidden",
                "1 body of the finished assembly is hidden, though the original shows it (\"Skin\")",
            ),
        ] {
            let one = |visible| json!({"bodies": [skin("Skin", 0.0, 100.0, visible)]});
            let report = report_of(
                dutchman_core::Mode::History,
                &[0.0],
                Check::Verified,
                std::sync::Arc::new(Opens(Ok(one(!shown)), one(shown))),
                b"finished",
            );
            assert_eq!(report.outcome().unwrap().check, Check::Verified);
            let losses: Vec<_> = report
                .losses()
                .iter()
                .filter(|loss| loss.code.as_deref() == Some(code))
                .collect();
            assert_eq!(losses.len(), 1, "{report:?}");
            assert_eq!(losses[0].detail, text);
            assert_eq!(losses[0].severity, Severity::Degraded);
            // Text output, app, and plugin show a note that has a plain sentence of its own.
            let row = dutchman_core::row_for(Some(code), "", "").unwrap();
            assert!(matches!(row.shown, dutchman_core::Shown::Yes));
        }
        assert_eq!(view_message(&[], true), None);
    }

    #[test]
    fn a_mesh_with_neither_volume_nor_center_is_placed_by_its_box() {
        let mesh = |x: f64| {
            Body::read(
                &json!({"bbox": {"min": [x, 0.0, 0.0], "max": [x + 10.0, 10.0, 0.0]},
                "volume_mm3": null}),
            )
            .unwrap()
        };
        assert_eq!(count(&[mesh(0.0)], &[mesh(0.0)]), Ok(0));
        assert_eq!(count(&[mesh(0.0)], &[mesh(30.0)]), Ok(2));
    }

    #[test]
    fn a_missing_or_extra_body_is_found() {
        let originals = [cube(0.0, 1000.0)];
        assert_eq!(count(&originals, &[]), Ok(1));
        assert_eq!(
            count(&originals, &[cube(0.0, 1000.0), cube(0.0, 1000.0)]),
            Ok(1)
        );
    }

    /// The real SolidCraft: it opens `right` in place of the originals.
    #[derive(Debug)]
    struct Replaced {
        cli: crate::evaluator::CliEvaluator,
        finished: Vec<u8>,
        right: Vec<u8>,
    }

    impl SolidCraftEvaluator for Replaced {
        fn evaluate(&self, design: &[u8], limit: Duration, label: &str) -> Result<Value, String> {
            self.measure(design, limit, label)
        }

        fn measure(&self, design: &[u8], limit: Duration, label: &str) -> Result<Value, String> {
            let design = if design == self.finished {
                &self.finished
            } else {
                &self.right
            };
            self.cli.measure(design, limit, label)
        }

        fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
            Err("No commands expected".to_owned())
        }
    }

    /// A design of two parts that lie on each other, each step with the part it is in.
    fn two_parts(steps: &[(u64, Value)]) -> Vec<u8> {
        let still = json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]);
        let mut features = Vec::new();
        for (component, step) in steps {
            let mut step = step.clone();
            step["component"] = json!(component);
            step["suppressed"] = json!(false);
            features.push(step);
        }
        let document = json!({
            "format": "solidcraft/23", "name": "Touching", "units": "mm", "params": [],
            "next_id": 100, "features": features,
            "components": [{"id": 1, "name": "Neighbor", "parent": 0},
                {"id": 2, "name": "Own", "parent": 0}],
            "occurrences": [
                {"id": 3, "component": 1, "name": "Neighbor:1", "parent": 0, "grounded": false,
                    "transform": still},
                {"id": 4, "component": 2, "name": "Own:1", "parent": 0, "grounded": false,
                    "transform": still}],
            "sheet": {"active": "Sheet 1 mm", "rules": [{"name": "Sheet 1 mm",
                "thickness": "1 mm", "bend_radius": "Thickness", "corner_relief": "Thickness * 4.0",
                "corner_relief_shape": "notch", "gap": "Thickness", "hem_gap": "0.01 mm",
                "k_factor": "0.44", "relief_depth": "Thickness * 0.5",
                "relief_width": "Thickness"}]},
        });
        crate::container::Container::empty()
            .finish(&document)
            .unwrap()
    }

    /// A closed polygon on the plane at `origin` with the axes `x` and `y`.
    fn polygon(id: u64, origin: [f64; 3], y: [f64; 3], corners: &[[f64; 2]]) -> Value {
        let mut points = vec![json!({"fixed": true, "id": "origin", "pos": [0.0, 0.0]})];
        let mut curves = Vec::new();
        for (at, corner) in corners.iter().enumerate() {
            points.push(json!({"fixed": false, "id": format!("p{}", at + 1), "pos": corner}));
            curves.push(
                json!({"type": "line", "id": format!("l{}", at + 1), "a": at + 1,
                "b": (at + 1) % corners.len() + 1, "construction": false}),
            );
        }
        json!({"id": id, "name": format!("Sketch{id}"), "type": "sketch",
            "plane": {"type": "custom",
                "plane": {"origin": origin, "x_dir": [1.0, 0.0, 0.0], "y_dir": y}},
            "sketch": {"constraints": [], "points": points, "curves": curves}})
    }

    fn body(id: u64, sketch: u64, name: &str, extent: Value) -> Value {
        json!({"id": id, "name": name, "type": "extrude", "operation": "new_body",
            "sketch": sketch, "profiles": {"type": "all"}, "extent": extent,
            "body_names": [name]})
    }

    /// What the comparison says of `finished` when `right` holds the bodies it should have.
    fn said_of(finished: &[(u64, Value)], right: &[(u64, Value)]) -> Option<Check> {
        let cli = std::env::var_os(crate::CLI_ENV)?;
        let (finished, right) = (two_parts(finished), two_parts(right));
        let evaluator = Replaced {
            cli: crate::evaluator::CliEvaluator::new(std::path::Path::new(&cli)),
            finished: finished.clone(),
            right,
        };
        Some(checked(
            dutchman_core::Mode::History,
            &[0.0, 0.0],
            Check::Verified,
            std::sync::Arc::new(evaluator),
            &finished,
        ))
    }

    fn named(check: &Check, body: &str) -> bool {
        matches!(check, Check::Partial(why)
            if why.contains("of the finished assembly") && why.contains(&format!("\"{body}\"")))
    }

    /// SolidCraft takes the face a point lies on from whichever part it finds first. No step of
    /// these designs names a body, and the wrong one is still found: by its volume where the
    /// extrude ends on the neighbor's face, by its place alone where it starts there.
    #[test]
    fn solidcraft_ends_or_starts_an_extrude_on_a_touching_part_and_the_comparison_names_it() {
        let up = json!({"direction": "positive", "distance": "10 mm"});
        let neighbor = [
            (
                1,
                polygon(
                    11,
                    [0.0; 3],
                    [0.0, 1.0, 0.0],
                    &[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
                ),
            ),
            (1, body(12, 11, "Neighbor", up.clone())),
        ];
        // Its top slopes through the neighbor's flat top at x = 1.5.
        let own = [
            (
                2,
                polygon(
                    21,
                    [0.0, 5.0, 0.0],
                    [0.0, 0.0, 1.0],
                    &[[0.0, 0.0], [5.0, 0.0], [5.0, 13.5], [0.0, 8.5]],
                ),
            ),
            (2, body(22, 21, "Own", up)),
        ];
        let square = |z: f64| {
            let corners = [[1.0, 1.0], [3.0, 1.0], [3.0, 3.0], [1.0, 3.0]];
            polygon(31, [0.0, 0.0, z], [0.0, 1.0, 0.0], &corners)
        };
        // What each post is on its own part's face, drawn with numbers alone: SolidCraft 0.18
        // can't end an extrude on a sloped face.
        let sloped = polygon(
            31,
            [0.0, 3.0, 0.0],
            [0.0, 0.0, 1.0],
            &[[1.0, 0.0], [3.0, 0.0], [3.0, 11.5], [1.0, 9.5]],
        );
        for (extent, drawn, length) in [
            (
                json!({"direction": "positive", "distance": "0 mm", "to": [1.5, 2.0, 10.0]}),
                sloped,
                "2 mm",
            ),
            (
                json!({"direction": "positive", "distance": "15 mm", "from": [1.5, 2.0, 10.0],
                    "start_offset": "0 mm"}),
                square(10.5),
                "15 mm",
            ),
        ] {
            let parts = [&neighbor[..], &own].concat();
            let post = [(2, square(0.0)), (2, body(32, 31, "Post", extent))];
            let finished = [&parts[..], &post].concat();
            let plain = json!({"direction": "positive", "distance": length});
            let post = [(2, drawn), (2, body(32, 31, "Post", plain))];
            let right = [&parts[..], &post].concat();
            let Some(check) = said_of(&finished, &right) else {
                return;
            };
            assert!(named(&check, "Post"), "{check:?}");
            assert_eq!(said_of(&right, &right), Some(Check::Verified));
        }
    }

    /// A flange without a body takes the first sheet with an edge at its point. SolidCraft 0.58 and
    /// newer look only among the sheets of the flange's own part, 0.54 and older in every part.
    #[test]
    fn solidcraft_bends_the_first_sheet_of_the_flanges_part_and_the_comparison_names_it() {
        let sheet = |id: u64, component: u64, width: f64, name: &str| {
            let corners = [[0.0, 0.0], [40.0, 0.0], [40.0, width], [0.0, width]];
            [
                (component, polygon(id, [0.0; 3], [0.0, 1.0, 0.0], &corners)),
                (
                    component,
                    json!({"id": id + 1, "name": name, "type": "sheet_base", "sketch": id,
                        "profiles": {"type": "all"}, "rule": "Sheet 1 mm", "body_names": [name]}),
                ),
            ]
        };
        let flange = json!({"id": 31, "name": "Wall", "type": "sheet_flange",
            "edges": [[20.0, 0.0, 0.0]], "height": "10 mm", "angle": "90 deg",
            "radius": "1 mm", "position": "inside"});
        let mut stated = flange.clone();
        stated["body"] = json!("Own");
        for other in [1, 2] {
            let sheets = [sheet(11, other, 30.0, "Other"), sheet(21, 2, 50.0, "Own")].concat();
            let right = [&sheets[..], &[(2, stated.clone())]].concat();
            let bare = [&sheets[..], &[(2, flange.clone())]].concat();
            let Some(check) = said_of(&bare, &right) else {
                return;
            };
            if other == 2 {
                assert!(named(&check, "Own") && named(&check, "Other"), "{check:?}");
            } else {
                assert!(
                    check == Check::Verified || named(&check, "Own"),
                    "{check:?}"
                );
            }
        }
    }
}
