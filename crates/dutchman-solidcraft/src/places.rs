//! Whether each body of a finished assembly is the one its source has at that place.
//!
//! The check of a part's history opens the part alone, where no other part's body can be hit,
//! and the shapes of an assembly are matched wherever they stand. A step that changed the body
//! of another part, or of another copy, shows only when the finished design is compared with
//! the originals place by place.

use std::time::Duration;

use dutchman_core::{Check, Model, Report, Severity, Stage};
use serde_json::Value;

use crate::{assembly, mesh, SolidCraftEvaluator, SolidCraftWriter};

/// How far a box can be off, in millimeters, plus this share of its size.
const LENGTH_SLACK: f64 = 0.01;
const LENGTH_SHARE: f64 = 1e-4;
/// The share of its volume a body can be off by.
const VOLUME_SHARE: f64 = 1e-3;

struct Body {
    min: [f64; 3],
    max: [f64; 3],
    volume: Option<f64>,
}

impl Body {
    fn read(row: &Value) -> Option<Self> {
        let corner = |key: &str| -> Option<[f64; 3]> {
            let values = row.get("bbox")?.get(key)?.as_array()?;
            let at = |n: usize| values.get(n).and_then(Value::as_f64);
            Some([at(0)?, at(1)?, at(2)?])
        };
        Some(Self {
            min: corner("min")?,
            max: corner("max")?,
            volume: row.get("volume_mm3").and_then(Value::as_f64),
        })
    }

    fn matches(&self, other: &Self) -> bool {
        let size = self
            .min
            .iter()
            .zip(&self.max)
            .map(|(low, high)| (high - low).abs())
            .fold(0.0, f64::max);
        let slack = LENGTH_SLACK + LENGTH_SHARE * size;
        let near =
            |a: &[f64; 3], b: &[f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= slack);
        near(&self.min, &other.min)
            && near(&self.max, &other.max)
            && match (self.volume, other.volume) {
                (Some(a), Some(b)) => (a - b).abs() <= VOLUME_SHARE * a.abs().max(b.abs()),
                (a, b) => a.is_none() && b.is_none(),
            }
    }
}

/// How many bodies of `originals` and `written` have no match of their own in the other.
fn unmatched(originals: &[Body], written: &[Body]) -> usize {
    let mut taken = vec![false; written.len()];
    let mut alone = 0;
    for original in originals {
        let found = written
            .iter()
            .zip(taken.iter_mut())
            .find(|(body, taken)| !**taken && original.matches(body));
        match found {
            Some((_, taken)) => *taken = true,
            None => alone += 1,
        }
    }
    alone + taken.iter().filter(|taken| !**taken).count()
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
        .map(|row| Body::read(row).ok_or_else(|| "SolidCraft gave a body no box".to_owned()))
        .collect()
}

impl SolidCraftWriter {
    /// Compares the finished assembly in `bytes`, body by body and place by place, with the same
    /// assembly written from its original geometry alone. Only a design that would be reported
    /// as matching is compared.
    pub(crate) fn check_places(
        &self,
        model: &Model,
        assembly: &dutchman_core::Assembly,
        bytes: &[u8],
        report: &mut Report,
        evaluator: Option<&std::sync::Arc<dyn SolidCraftEvaluator>>,
    ) {
        let matched = report
            .outcome()
            .is_some_and(|outcome| matches!(outcome.check, Check::Verified | Check::Partial(_)));
        let Some(cli) = evaluator else {
            return;
        };
        if !matched || assembly.placements.len() < 2 {
            return;
        }
        let compared = (|| -> Result<usize, String> {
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
            let limit = self.opening_budget();
            let originals = bodies(cli.as_ref(), &originals, limit)?;
            let written = bodies(cli.as_ref(), bytes, limit)?;
            Ok(unmatched(&originals, &written))
        })();
        let why = match compared {
            Ok(0) => return,
            Ok(count) => format!(
                "{count} bodies of the finished assembly are not the original ones at their place"
            ),
            Err(why) => format!("the bodies could not be compared place by place: {why}"),
        };
        let differs = why.ends_with("at their place");
        report.push_at(
            Stage::SolidCraft,
            if differs {
                Severity::Degraded
            } else {
                Severity::Info
            },
            crate::HISTORY,
            &why,
        );
        report.revise_check(|check| match check {
            Check::Verified if differs => Check::Differs(why.clone()),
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

    fn cube(x: f64, volume: f64) -> Body {
        Body::read(
            &json!({"bbox": {"min": [x, 0.0, 0.0], "max": [x + 10.0, 10.0, 10.0]},
            "volume_mm3": volume}),
        )
        .unwrap()
    }

    #[test]
    fn a_bevel_on_the_wrong_part_is_found_by_its_place() {
        let originals = [cube(0.0, 1000.0), cube(30.0, 995.0), cube(60.0, 995.0)];
        let right = [cube(60.0, 995.0), cube(0.0, 1000.0), cube(30.0, 995.0)];
        assert_eq!(unmatched(&originals, &right), 0);
        // The same volumes, one of them on the other part.
        let wrong = [cube(0.0, 995.0), cube(30.0, 1000.0), cube(60.0, 995.0)];
        assert_eq!(unmatched(&originals, &wrong), 4);
    }

    #[test]
    fn a_missing_or_extra_body_is_found() {
        let originals = [cube(0.0, 1000.0)];
        assert_eq!(unmatched(&originals, &[]), 1);
        assert_eq!(
            unmatched(&originals, &[cube(0.0, 1000.0), cube(0.0, 1000.0)]),
            1
        );
    }
}
