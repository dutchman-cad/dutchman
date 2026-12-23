//! What the check of a partial history asks SolidCraft to compute, on synthetic histories.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
use serde_json::json;
use std::sync::{Arc, Mutex};

/// One evaluation: its label, the type of each feature with whether it is suppressed, and how
/// many STEP payloads the design holds.
type Call = (String, Vec<(String, bool)>, usize);

/// Answers every design with one 10 mm cube, or with no body when nothing live builds one, and
/// refuses the sketch named `refused`.
#[derive(Debug, Default)]
struct Recording {
    calls: Mutex<Vec<Call>>,
    refused: Option<&'static str>,
}

impl SolidCraftEvaluator for Recording {
    fn evaluate(&self, design: &[u8], _: Duration, label: &str) -> Result<Value, String> {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(design)).unwrap();
        let doc: Value =
            serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
        let steps = archive
            .file_names()
            .filter_map(Result::ok)
            .filter(|name| name.ends_with(".step"))
            .count();
        let features = doc["features"].as_array().unwrap();
        let rows: Vec<(String, bool)> = features
            .iter()
            .map(|feature| {
                (
                    feature["type"].as_str().unwrap().to_owned(),
                    feature["suppressed"] == true,
                )
            })
            .collect();
        let builds = rows
            .iter()
            .any(|(kind, suppressed)| kind != "sketch" && !suppressed);
        let timeline: Vec<Value> = features
            .iter()
            .filter(|feature| {
                feature["suppressed"] != true
                    && self.refused.is_some_and(|name| feature["name"] == name)
            })
            .map(|feature| json!({"name": feature["name"], "error": "Synthetic refusal"}))
            .collect();
        self.calls
            .lock()
            .unwrap()
            .push((label.to_owned(), rows, steps));
        let bodies = if builds {
            json!([{"name": "Body1", "volume_mm3": 1000.0, "area_mm2": 600.0, "faces": 6,
                "closed": true, "bbox": {"min": [0, 0, 0], "max": [10, 10, 10]}}])
        } else {
            json!([])
        };
        Ok(json!({"bodies": bodies, "timeline": timeline}))
    }

    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("no commands expected".to_owned())
    }
}

/// A stopped history of features of the types `kinds`, one for each source row.
fn stopped(kinds: &[&str]) -> (Model, String, history::Mapping) {
    let model = crate::testing::cube();
    let step = step::restate(&model, &mut Report::default()).unwrap();
    let mut mapping = history::map(&model, &mut Report::default(), SolidCraftVersion::default());
    let mut kept = history::History {
        next_id: kinds.len() as u64 + 1,
        stop: Some("feature \"Later\": not supported yet".to_owned()),
        ..Default::default()
    };
    for (row, kind) in kinds.iter().enumerate() {
        let id = row as u64 + 1;
        kept.features
            .push(json!({"id": id, "type": kind, "name": format!("Step {id}"),
            "suppressed": false}));
        kept.sources.insert(id, row);
    }
    mapping.result = Ok(kept);
    (model, step, mapping)
}

fn writer(host: &Arc<Recording>) -> SolidCraftWriter {
    SolidCraftWriter::new()
        .evaluator(host.clone())
        .target_version(Some(SolidCraftVersion::default()))
}

fn kinds(rows: &[(&str, bool)]) -> Vec<(String, bool)> {
    rows.iter()
        .map(|(kind, suppressed)| ((*kind).to_owned(), *suppressed))
        .collect()
}

#[test]
fn sketches_alone_are_checked_without_the_stored_body() {
    let (model, step, mut mapping) = stopped(&["sketch", "sketch"]);
    let host = Arc::new(Recording::default());
    let check = writer(&host)
        .partial(
            &model,
            &mut mapping,
            &step,
            None,
            &mut Report::default(),
            None,
            None,
        )
        .unwrap();
    assert_eq!(
        *host.calls.lock().unwrap(),
        [(
            "prefix".to_owned(),
            kinds(&[("sketch", false), ("sketch", false)]),
            0
        )]
    );
    // Both sketches stay, and nothing claims they were compared with the stored body.
    assert_eq!(mapping.result.unwrap().features.len(), 2);
    let Check::Partial(why) = &check else {
        panic!("{check:?}");
    };
    assert!(
        why.contains("the full history is not verified") && !why.contains("match"),
        "{why}"
    );
}

#[test]
fn a_step_that_builds_a_body_is_checked_as_before() {
    let (model, step, mut mapping) = stopped(&["sketch", "extrude"]);
    let host = Arc::new(Recording::default());
    let check = writer(&host)
        .partial(
            &model,
            &mut mapping,
            &step,
            None,
            &mut Report::default(),
            None,
            None,
        )
        .unwrap();
    assert!(matches!(check, Check::Partial(_)), "{check:?}");
    assert_eq!(
        *host.calls.lock().unwrap(),
        [(
            "prefix".to_owned(),
            kinds(&[("sketch", false), ("extrude", false), ("import", true)]),
            1
        )]
    );
}

#[test]
fn a_sketch_that_does_not_replay_is_dropped_with_its_reason() {
    let (model, step, mut mapping) = stopped(&["sketch", "sketch"]);
    let host = Arc::new(Recording {
        refused: Some("Step 2"),
        ..Recording::default()
    });
    let check = writer(&host)
        .partial(
            &model,
            &mut mapping,
            &step,
            None,
            &mut Report::default(),
            None,
            None,
        )
        .unwrap();
    assert!(matches!(check, Check::Flattened(_)), "{check:?}");
    let Err(why) = mapping.result else {
        panic!("the refused sketch was kept");
    };
    assert!(
        why.contains("feature \"Step 2\" failed: Synthetic refusal"),
        "{why}"
    );
    assert!(host.calls.lock().unwrap().iter().all(|call| call.2 == 0));
}

/// A history that stops at a round is also measured against the final shape. The import check
/// opens the same design next, so one evaluation of it serves both.
#[test]
fn the_check_of_the_kept_steps_hands_the_final_shape_to_the_import_check() {
    let mut reports = Vec::new();
    for reuse in [false, true] {
        let (model, step, mut mapping) = stopped(&["sketch", "extrude"]);
        if let Ok(history) = &mut mapping.result {
            history.growth = vec![
                history::Growth::Inert,
                history::Growth::Builds,
                history::Growth::Rounds,
            ];
        }
        let host = Arc::new(Recording::default());
        let mut writer = writer(&host);
        writer.reuse_evaluations = reuse;
        let evaluator = writer.final_evaluator();
        let mut report = Report::default();
        let check = writer
            .partial(
                &model,
                &mut mapping,
                &step,
                None,
                &mut report,
                None,
                evaluator.as_ref(),
            )
            .unwrap();
        assert!(matches!(check, Check::Partial(_)), "{check:?}");
        let history = mapping.result.unwrap();
        let original = writer
            .history_design(&model, &history, &step, Live::Original, false)
            .unwrap();
        writer.check_import(&model, &original, &mut report, None, evaluator.as_ref());
        let labels: Vec<String> = host
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|call| call.0.clone())
            .collect();
        assert_eq!(
            labels,
            if reuse {
                vec!["prefix", "original"]
            } else {
                vec!["prefix", "prefix", "original", "import"]
            }
        );
        reports.push(format!("{check:?} {report:?}"));
    }
    assert_eq!(reports[0], reports[1]);
}
