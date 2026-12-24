//! A body SolidCraft measures from a mesh is compared with a wide allowance for its volume, so a
//! small feature on it can be wrong and still match. Such features are named.
//!
//! A feature's size is how much it changes a body's volume, as SolidCraft measures the body
//! right before and right after it in the rebuilt design: the timeline is rolled to each step.
//! Where that can't be done, the report says so once.
use super::surfaces::own_name;
use super::*;
use serde_json::json;
use std::collections::BTreeMap;

/// The most timeline steps to measure.
const MAX_STEPS: usize = 64;

/// The most features to name.
const NAMED: usize = 3;

/// The volume of each body after a step, by name.
type Volumes = BTreeMap<String, f64>;

/// The features that change a body by no more than the volume `allowed` for it. A body that a
/// later step consumes is held to the least of those allowances: its features end up in one of
/// those bodies.
fn too_small(steps: &[(String, Volumes)], allowed: &Volumes) -> Vec<String> {
    let Some(least) = allowed.values().copied().reduce(f64::min) else {
        return Vec::new();
    };
    let last = steps.last().map(|(_, volumes)| volumes);
    let mut before = &Volumes::new();
    let mut found = Vec::new();
    for (feature, after) in steps {
        let small = before.keys().chain(after.keys()).any(|body| {
            let limit = match allowed.get(body) {
                Some(limit) => *limit,
                None if last.is_some_and(|last| !last.contains_key(body)) => least,
                None => return false,
            };
            let was = before.get(body).copied().unwrap_or(0.0);
            let is = after.get(body).copied().unwrap_or(0.0);
            let change = (is - was).abs();
            change > crate::tolerances::STEP_IDLE.0 * was.abs().max(is.abs()) && change <= limit
        });
        if small {
            found.push(feature.clone());
        }
        before = after;
    }
    found
}

/// The volume of each body after each step of `design` that can change one.
fn steps(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    design: &[u8],
) -> Result<Vec<(String, Volumes)>, &'static str> {
    const FAILED: &str = "SolidCraft did not measure the design step by step";
    if !cli.supports_measured_rollbacks() {
        return Err(FAILED);
    }
    let inspect = json!({"command": "document.inspect", "params": {}});
    let listed = cli
        .run(design, &[inspect], timeout, "feature-list")
        .map_err(|_| FAILED)?;
    let timeline = listed
        .first()
        .and_then(|result| result.get("timeline"))
        .and_then(Value::as_array)
        .ok_or(FAILED)?;
    let mut features = Vec::new();
    for entry in timeline {
        let kind = entry.get("type").and_then(Value::as_str).unwrap_or("");
        // Sketches and construction geometry hold no volume.
        if entry.get("suppressed").and_then(Value::as_bool) == Some(true)
            || ["Sketch", "Plane", "Axis", "Point"]
                .iter()
                .any(|other| kind.contains(other))
        {
            continue;
        }
        let id = entry.get("id").and_then(Value::as_u64).ok_or(FAILED)?;
        let name = entry.get("name").and_then(Value::as_str).ok_or(FAILED)?;
        features.push((id, name.to_owned()));
    }
    if features.len() > MAX_STEPS {
        return Err("the design has more steps than are measured");
    }
    let script: Vec<Value> = features
        .iter()
        .flat_map(|(id, _)| {
            [
                json!({"command": "timeline.roll_to", "params": {"feature": id}}),
                json!({"command": "document.inspect", "params": {"measure": true}}),
            ]
        })
        .collect();
    let results = cli
        .run(design, &script, timeout, "feature-sizes")
        .map_err(|_| FAILED)?;
    if results.len() != script.len() {
        return Err(FAILED);
    }
    features
        .into_iter()
        .zip(results.iter().skip(1).step_by(2))
        .map(|((_, feature), measured)| {
            let rows = measured
                .get("bodies")
                .and_then(Value::as_array)
                .ok_or(FAILED)?;
            let volumes = rows
                .iter()
                .filter_map(|body| {
                    Some((
                        body.get("name")?.as_str()?.to_owned(),
                        body.get("volume_mm3")?.as_f64()?,
                    ))
                })
                .collect();
            Ok((feature, volumes))
        })
        .collect()
}

/// Adds `feature_sizes` to `evidence` when a body pair in it was measured from a mesh.
pub(super) fn check(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    history: &[u8],
    source: &Eval,
    written: &Eval,
    evidence: &mut Value,
) {
    let at = |eval: &Eval, index: Option<&Value>| -> Option<Measured> {
        let index = usize::try_from(index?.as_u64()?).ok()?;
        eval.bodies.get(index).cloned()
    };
    let mut allowed = Volumes::new();
    let mut unnamed = false;
    for body in evidence
        .get("bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if body.get("measured").and_then(Value::as_str) != Some("mesh") {
            continue;
        }
        let (Some(want), Some(got)) = (
            at(source, body.get("source_index")),
            at(written, body.get("written_index")),
        ) else {
            continue;
        };
        if !got.is_solid() {
            continue;
        }
        match body
            .get("written_index")
            .and_then(|index| own_name(written, index))
        {
            Some(name) => {
                allowed.insert(name, volume_allowed(&want, &got));
            }
            None => unnamed = true,
        }
    }
    if allowed.is_empty() && !unnamed {
        return;
    }
    let found = if unnamed {
        Err("a body measured from a mesh has no name of its own")
    } else {
        steps(cli, timeout, history).map(|steps| too_small(&steps, &allowed))
    };
    let sizes = match found {
        Ok(features) if features.is_empty() => json!({"status": "pass"}),
        Ok(features) => json!({"status": "not_confirmed", "features": features}),
        Err(reason) => json!({"status": "not_checked", "reason": reason}),
    };
    if let Some(evidence) = evidence.as_object_mut() {
        evidence.insert("feature_sizes".to_owned(), sizes);
    }
}

/// What the last comparison of `part` in `report` says about its small features: `Err` when
/// some are not confirmed, which a history must not be called verified with, and `Ok` with a
/// note when their sizes could not be told.
pub(crate) fn note(report: &dutchman_core::Report, part: &str) -> Option<Result<String, String>> {
    let entry = report
        .verification_checks()
        .iter()
        .rev()
        .find(|entry| entry.get("part").and_then(Value::as_str) == Some(part))?;
    let checks: Vec<&Value> = entry
        .pointer("/geometry/bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|body| body.pointer("/checks/surfaces"))
        .collect();
    let said = |status: &str, key: &str| {
        checks
            .iter()
            .filter(|check| check.get("status").and_then(Value::as_str) == Some(status))
            .find_map(|check| check.get(key)?.as_str())
    };
    if let Some(surface) = said("not_confirmed", "surface") {
        return Some(Err(format!(
            "not confirmed: {surface} may lie in a free-form face"
        )));
    }
    // A body measured from a mesh has no surfaces to compare, which `feature_sizes` covers.
    let skipped = said("not_checked", "reason")
        .filter(|reason| *reason != super::surfaces::MESH)
        .map(|reason| format!("the surfaces of a body were not compared: {reason}"));
    let Some(sizes) = entry.pointer("/geometry/feature_sizes") else {
        return skipped.map(Ok);
    };
    match sizes.get("status")?.as_str()? {
        "not_confirmed" => {
            let features: Vec<&str> = sizes
                .get("features")?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .collect();
            Some(Err(unconfirmed(&features)))
        }
        "not_checked" => Some(Ok(format!(
            "whether a feature is too small for the check to see on a body measured from a mesh \
             could not be told: {}",
            sizes.get("reason")?.as_str()?
        ))),
        _ => skipped.map(Ok),
    }
}

fn unconfirmed(features: &[&str]) -> String {
    let named = features
        .iter()
        .take(NAMED)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    let more = features.len().saturating_sub(NAMED);
    let (named, verb) = match (features.len(), more) {
        (1, _) => (named, "changes"),
        (_, 0) => (named, "change"),
        _ => (format!("{named}, and {more} more"), "change"),
    };
    format!(
        "not confirmed: {named} {verb} a body measured from a mesh by less than the check can see"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volumes(bodies: &[(&str, f64)]) -> Volumes {
        bodies
            .iter()
            .map(|(name, volume)| ((*name).to_owned(), *volume))
            .collect()
    }

    #[test]
    fn only_a_feature_smaller_than_the_allowance_is_named() {
        let steps = [
            ("Box".to_owned(), volumes(&[("A", 100_000.0)])),
            ("Move".to_owned(), volumes(&[("A", 100_000.0)])),
            ("Bore".to_owned(), volumes(&[("A", 99_965.0)])),
            ("Pocket".to_owned(), volumes(&[("A", 90_000.0)])),
        ];
        assert_eq!(too_small(&steps, &volumes(&[("A", 340.0)])), ["Bore"]);
        assert!(too_small(&steps, &volumes(&[("A", 1.0)])).is_empty());
        assert!(too_small(&steps, &volumes(&[("Other", 340.0)])).is_empty());
    }

    #[test]
    fn a_feature_on_a_body_joined_later_counts() {
        let steps = [
            ("Box".to_owned(), volumes(&[("A", 1000.0)])),
            ("Pin".to_owned(), volumes(&[("A", 1000.0), ("B", 500.0)])),
            ("Bore".to_owned(), volumes(&[("A", 1000.0), ("B", 499.0)])),
            ("Join".to_owned(), volumes(&[("A", 1499.0)])),
        ];
        assert_eq!(too_small(&steps, &volumes(&[("A", 10.0)])), ["Bore"]);
    }

    #[test]
    fn many_small_features_are_said_in_one_line() {
        assert!(unconfirmed(&["Hole1"]).starts_with("not confirmed: Hole1 changes "));
        assert!(unconfirmed(&["a", "b", "c", "d", "e"])
            .starts_with("not confirmed: a, b, c, and 2 more change "));
    }
}
