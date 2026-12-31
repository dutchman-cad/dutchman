//! A body SolidCraft measures from a mesh is compared with a wide allowance for its volume, so a
//! small feature on it can be wrong and still match. Such features are named.
//!
//! A feature's size is how much it changes a body's volume, as SolidCraft measures the body
//! right before and right after it in the rebuilt design: the timeline is rolled to each step.
//! Where that can't be done, the report says so once.
use super::surfaces::{own_name, OUT_OF_TIME};
use super::*;
use serde_json::json;
use std::collections::BTreeMap;

/// The timeline types that hold no volume, as SolidCraft names them. Every other is measured.
const NO_VOLUME: [&str; 4] = [
    "Sketch",
    "ConstructionPlane",
    "ConstructionAxis",
    "ConstructionPoint",
];

/// What a comparison says about a history whose bodies match: `Err` why it is not confirmed, or
/// `Ok` with something to add to "verified".
pub(crate) type Note = Option<Result<String, String>>;

/// The most features to name.
const NAMED: usize = 3;

/// The volume of each body after a step, by name. Pieces under one name count together, so a
/// change of any of them shows.
type Volumes = BTreeMap<String, f64>;

/// The volumes of the bodies `rows`, as SolidCraft lists them.
fn by_name(rows: &[Value]) -> Volumes {
    let mut volumes = Volumes::new();
    for body in rows {
        let name = body.get("name").and_then(Value::as_str);
        let volume = body.get("volume_mm3").and_then(Value::as_f64);
        if let (Some(name), Some(volume)) = (name, volume) {
            *volumes.entry(name.to_owned()).or_insert(0.0) += volume;
        }
    }
    volumes
}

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

/// The volume of each body after each step, and why the steps after those are missing.
type Steps = (Vec<(String, Volumes)>, Option<&'static str>);

const FAILED: &str = "SolidCraft did not measure the design step by step";

/// The volume of each body after each step of `design` that can change one, in batches while the
/// check has time.
fn steps(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    allowance: Allowance,
    design: &[u8],
) -> Result<Steps, &'static str> {
    if !cli.supports_measured_rollbacks() {
        return Err(FAILED);
    }
    let inspect = json!({"command": "document.inspect", "params": {}});
    let left = allowance.left().ok_or(OUT_OF_TIME)?;
    let listed = cli
        .run(design, &[inspect], left, "feature-list")
        .map_err(|_| FAILED)?;
    let timeline = listed
        .first()
        .and_then(|result| result.get("timeline"))
        .and_then(Value::as_array)
        .ok_or(FAILED)?;
    let mut features = Vec::new();
    for entry in timeline {
        let kind = entry.get("type").and_then(Value::as_str).unwrap_or("");
        if entry.get("suppressed").and_then(Value::as_bool) == Some(true)
            || NO_VOLUME.contains(&kind)
        {
            continue;
        }
        let id = entry.get("id").and_then(Value::as_u64).ok_or(FAILED)?;
        let name = entry.get("name").and_then(Value::as_str).ok_or(FAILED)?;
        features.push((id, name.to_owned()));
    }
    let mut measured = Vec::new();
    for batch in features.chunks(BATCH) {
        match measure(cli, allowance, design, batch) {
            Ok(steps) => measured.extend(steps),
            Err(why) => return Ok((measured, Some(why))),
        }
    }
    Ok((measured, None))
}

fn measure(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    allowance: Allowance,
    design: &[u8],
    features: &[(u64, String)],
) -> Result<Vec<(String, Volumes)>, &'static str> {
    let script: Vec<Value> = features
        .iter()
        .flat_map(|(id, _)| {
            [
                json!({"command": "timeline.roll_to", "params": {"feature": id}}),
                json!({"command": "document.inspect", "params": {"measure": true}}),
            ]
        })
        .collect();
    let left = allowance.left().ok_or(OUT_OF_TIME)?;
    let results = cli
        .run(design, &script, left, "feature-sizes")
        .map_err(|_| FAILED)?;
    if results.len() != script.len() {
        return Err(FAILED);
    }
    features
        .iter()
        .zip(results.iter().skip(1).step_by(2))
        .map(|((_, feature), measured)| {
            let rows = measured
                .get("bodies")
                .and_then(Value::as_array)
                .ok_or(FAILED)?;
            Ok((feature.clone(), by_name(rows)))
        })
        .collect()
}

/// Adds `feature_sizes` to `evidence` when a body pair in it was measured from a mesh.
pub(super) fn check(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    allowance: Allowance,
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
        steps(cli, allowance, history)
            .map(|(steps, missing)| (too_small(&steps, &allowed), missing))
    };
    let sizes = match found {
        Ok((features, _)) if !features.is_empty() => {
            json!({"status": "not_confirmed", "features": features})
        }
        Ok((_, None)) => json!({"status": "pass"}),
        Ok((_, Some(reason))) | Err(reason) => {
            json!({"status": "not_checked", "reason": reason})
        }
    };
    if let Some(evidence) = evidence.as_object_mut() {
        evidence.insert("feature_sizes".to_owned(), sizes);
    }
}

/// What the evidence of one comparison says about a history whose bodies match. Surfaces that
/// were not compared, or may lie in a free-form face, and small features a mesh can't show leave
/// it not confirmed. Feature sizes that could not be told, and faces that this SolidCraft is too
/// old to be asked about, are a note: the surfaces were compared.
pub(crate) fn note(entry: &Value) -> Note {
    let checks: Vec<&Value> = entry
        .pointer("/geometry/bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|body| body.pointer("/checks/surfaces"))
        .collect();
    let with = |status: &str| {
        checks
            .iter()
            .find(|check| check.get("status").and_then(Value::as_str) == Some(status))
    };
    let said = |check: &Value, key: &str| {
        check
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_owned()
    };
    if let Some(check) = with("not_checked") {
        return Some(Err(format!(
            "not confirmed: the surfaces of body {} were not compared: {}",
            said(check, "body"),
            said(check, "reason")
        )));
    }
    if let Some(check) = with("not_confirmed") {
        if let Some(reason) = check.get("reason").and_then(Value::as_str) {
            return Some(Err(format!(
                "not confirmed: on body {}, {reason}",
                said(check, "body")
            )));
        }
        return Some(Err(format!(
            "not confirmed: on body {}, {} may lie in a free-form face",
            said(check, "body"),
            said(check, "surface")
        )));
    }
    let old = checks
        .iter()
        .find(|check| check.get("sides_not_checked").is_some())
        .map(|check| {
            format!(
                "on body {}, {}",
                said(check, "body"),
                said(check, "sides_not_checked")
            )
        });
    match (size_note(entry), old) {
        (Some(Ok(sizes)), Some(old)) => Some(Ok(format!("{sizes}; {old}"))),
        (None, old) => old.map(Ok),
        (sizes, _) => sizes,
    }
}

/// What the evidence says about features too small to see on a body measured from a mesh.
fn size_note(entry: &Value) -> Note {
    let sizes = entry.pointer("/geometry/feature_sizes")?;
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
        _ => None,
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
    fn a_small_feature_on_one_of_two_pieces_under_one_name_is_named() {
        let pieces = |first: f64| {
            by_name(&[
                json!({"name": "A", "volume_mm3": first}),
                json!({"name": "A", "volume_mm3": 1000.0}),
                json!({"name": "B", "volume_mm3": 500.0}),
                json!({"name": "C"}),
            ])
        };
        assert_eq!(pieces(90_000.0), volumes(&[("A", 91_000.0), ("B", 500.0)]));
        let steps = [
            ("Box".to_owned(), volumes(&[("A", 100_000.0), ("B", 500.0)])),
            ("Slot".to_owned(), pieces(90_000.0)),
            ("Bore".to_owned(), pieces(89_965.0)),
        ];
        assert_eq!(too_small(&steps, &volumes(&[("A", 340.0)])), ["Bore"]);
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

    /// A timeline of the given types, recording which steps are rolled to.
    #[derive(Debug, Default)]
    struct Timeline {
        types: Vec<&'static str>,
        rolled: std::sync::Mutex<Vec<u64>>,
    }

    impl SolidCraftEvaluator for Timeline {
        fn supports_measured_rollbacks(&self) -> bool {
            true
        }

        fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
            Err("not used".to_owned())
        }

        fn run(
            &self,
            _: &[u8],
            commands: &[Value],
            _: Duration,
            _: &str,
        ) -> Result<Vec<Value>, String> {
            let timeline: Vec<Value> = (0u64..)
                .zip(&self.types)
                .map(|(id, kind)| json!({"id": id, "name": kind, "type": kind}))
                .collect();
            Ok(commands
                .iter()
                .map(|command| {
                    if let Some(id) = command.pointer("/params/feature").and_then(Value::as_u64) {
                        if let Ok(mut rolled) = self.rolled.lock() {
                            rolled.push(id);
                        }
                    }
                    json!({"timeline": timeline, "bodies": []})
                })
                .collect())
        }
    }

    #[test]
    fn only_the_types_that_hold_no_volume_are_skipped() {
        let cli = Timeline {
            types: vec![
                "Sketch",
                "ConstructionPlane",
                "ConstructionAxis",
                "ConstructionPoint",
                "SplitBodyFeature",
                "PointedSomethingNew",
            ],
            ..Timeline::default()
        };
        let measured = steps(&cli, Allowance::new(Duration::from_secs(60)), b"design");
        assert!(measured.is_ok_and(|(steps, missing)| steps.len() == 2 && missing.is_none()));
        assert_eq!(
            cli.rolled.lock().map(|r| r.clone()).unwrap_or_default(),
            [4, 5]
        );
    }

    #[test]
    fn more_steps_than_one_run_reads_are_read_in_batches() {
        let cli = Timeline {
            types: vec!["HoleFeature"; 100],
            ..Timeline::default()
        };
        let measured = steps(&cli, Allowance::new(Duration::from_secs(60)), b"design");
        assert!(measured.is_ok_and(|(steps, missing)| steps.len() == 100 && missing.is_none()));
    }

    fn entry(surfaces: Value, sizes: Option<Value>) -> Value {
        let mut geometry = json!({"bodies": [{"checks": {"surfaces": surfaces}}]});
        if let Some(sizes) = sizes {
            geometry["feature_sizes"] = sizes;
        }
        json!({"part": "Bracket", "geometry": geometry})
    }

    #[test]
    fn surfaces_not_compared_are_never_verified() {
        let skipped = json!({"status": "not_checked", "body": "A", "reason": "why"});
        let said = note(&entry(skipped, None));
        assert_eq!(
            said,
            Some(Err(
                "not confirmed: the surfaces of body A were not compared: why".to_owned()
            ))
        );
        let untold = json!({"status": "not_checked", "reason": "why"});
        let said = note(&entry(json!({"status": "pass"}), Some(untold)));
        assert!(matches!(said, Some(Ok(_))));
        assert_eq!(note(&entry(json!({"status": "pass"}), None)), None);
    }

    #[test]
    fn a_solidcraft_too_old_for_a_look_is_a_note_and_takes_nothing_away() {
        let old = json!({"status": "pass", "body": "A", "sides_not_checked": "it is old"});
        let said = note(&entry(old.clone(), None));
        assert_eq!(said, Some(Ok("on body A, it is old".to_owned())));
        let untold = json!({"status": "not_checked", "reason": "why"});
        let Some(Ok(both)) = note(&entry(old.clone(), Some(untold))) else {
            panic!("a note")
        };
        assert!(both.ends_with("why; on body A, it is old"), "{both}");
        // What leaves the design unconfirmed still does.
        let small = json!({"status": "not_confirmed", "features": ["Hole1"]});
        assert!(matches!(
            note(&entry(old.clone(), Some(small))),
            Some(Err(_))
        ));
        let mut open = old;
        open["status"] = json!("not_confirmed");
        open["surface"] = json!("a plane");
        assert!(matches!(note(&entry(open, None)), Some(Err(_))));
    }
}
