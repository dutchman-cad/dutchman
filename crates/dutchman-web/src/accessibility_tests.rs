//! Parse the actual Askama output, including the shared layout, without fetching resources.
use super::*;
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn rendered_reports_are_accessible() {
    let report = json!({"results": [
        {"ok": true, "input": {"path": "partial <part>.f3d"},
         "mode": "history", "history": {"mapped": 1, "total": 2, "features": [
             {"status": "blocked", "name": "Fillet", "reason": "not supported yet"}]},
         "completeness": {"placed_empty": 1},
         "losses": [
             {"level": "Dropped", "subject": "body \"Pin\"", "message": "not supported yet"},
             {"level": "Degraded", "subject": "edge 17", "message": "changed curve"}]},
        {"ok": true, "input": {"path": "complete.f3d"}, "losses": []},
        {"ok": false, "input": {"path": "failed.f3d"},
         "private_report": {"id": "synthetic", "size_bytes": 10},
         "error": {"message": "No geometry found", "kind": "no_geometry"}}
    ]});
    let cards = report::cards(&report);
    assert!(cards[0].incomplete);
    assert_eq!(cards[0].blocked.len(), 1);
    assert_eq!(cards[0].developer_details.len(), 1);
    assert!(cards[2].send.is_some());
    let results = ResultsPage {
        job: "synthetic",
        plan: "3 parts".to_owned(),
        no_solidcraft: true,
        converted: 2,
        failed: 1,
        skipped: 0,
        keep_minutes: 60,
        cards,
    }
    .render()
    .unwrap();
    let index = IndexPage {
        max_upload_mb: 200,
        keep_minutes: 60,
        extensions: ".f3d".to_owned(),
        formats: vec![("Synthetic format", "Geometry")],
        saves: false,
    }
    .render()
    .unwrap();
    let problem = ProblemPage {
        message: "This job has expired. Upload the design again.",
        home: "../",
    }
    .render()
    .unwrap();
    #[allow(clippy::disallowed_methods)] // A test helper; no window can open here.
    let mut parser = Command::new("python3")
        .args(["-c", include_str!("../tests/support/accessibility.py")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    parser
        .stdin
        .take()
        .unwrap()
        .write_all(
            serde_json::to_string(&[results, index, problem])
                .unwrap()
                .as_bytes(),
        )
        .unwrap();
    let output = parser.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "HTML accessibility parser: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
