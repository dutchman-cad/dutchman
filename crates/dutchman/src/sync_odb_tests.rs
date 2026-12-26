//! Synthetic job sources exercise the comparison shared by all three Sync surfaces.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;
use serde_json::json;

fn context() -> Context {
    Context {
        program: None,
        limits: worker::Limits::default(),
        no_verify: true,
        solidcraft: None,
    }
}

fn recorded() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let job = dir.path().join("job");
    std::fs::create_dir_all(job.join("matrix")).unwrap();
    std::fs::create_dir_all(job.join("steps/nested")).unwrap();
    std::fs::write(job.join("matrix/matrix"), b"synthetic matrix").unwrap();
    std::fs::write(job.join("steps/nested/data"), b"first").unwrap();
    let output = dir.path().join("job.sc");
    std::fs::write(&output, b"previous design").unwrap();
    let record = link::record(
        &job,
        &output,
        &ConvertOptions::default(),
        &json!({}),
        &link::Source::read(&job),
    )
    .unwrap();
    let path = link::path_for(&output);
    std::fs::write(&path, record.to_string()).unwrap();
    (dir, job, path)
}

fn assert_surfaces(record: &Path, scan: ScanStatus, event: Event) {
    assert_eq!(read_entry(record).unwrap().status, scan);
    assert_eq!(
        check_record(record, &context(), None, false, &|_| {})
            .event
            .names(),
        event.names()
    );
    let stop = AtomicBool::new(false);
    struct Rows<'a> {
        stop: &'a AtomicBool,
        wanted: Event,
        count: usize,
    }
    impl Sink for Rows<'_> {
        fn auto_update(&self) -> bool {
            false
        }
        fn event(&mut self, _: &Path, _: Instant, outcome: &Outcome) -> Result<(), String> {
            assert_eq!(
                outcome.event.names(),
                self.wanted.names(),
                "{}",
                outcome.message
            );
            self.count += 1;
            self.stop.store(true, Ordering::Relaxed);
            Ok(())
        }
    }
    let mut rows = Rows {
        stop: &stop,
        wanted: event,
        count: 0,
    };
    watch_folder(
        &Timing {
            settle: Duration::ZERO,
            interval: Duration::from_millis(1),
        },
        record.parent().unwrap(),
        &context(),
        &stop,
        &mut rows,
    )
    .unwrap();
    assert_eq!(rows.count, 1);
}

#[test]
fn odb_job_unchanged_and_changed_added_removed_files_agree_on_all_surfaces() {
    let (_dir, job, record) = recorded();
    assert_surfaces(&record, ScanStatus::Current, Event::Unchanged);
    // Same size, and a nested save does not update the root directory's timestamp.
    let root_modified = std::fs::metadata(&job).unwrap().modified().unwrap();
    std::fs::write(job.join("steps/nested/data"), b"other").unwrap();
    assert_eq!(
        std::fs::metadata(&job).unwrap().modified().unwrap(),
        root_modified
    );
    assert_surfaces(&record, ScanStatus::Changed, Event::Changed);
    std::fs::write(job.join("steps/nested/data"), b"first").unwrap();
    assert_surfaces(&record, ScanStatus::Current, Event::Unchanged);
    std::fs::write(job.join("steps/nested/extra"), b"").unwrap();
    assert_surfaces(&record, ScanStatus::Changed, Event::Changed);
    std::fs::remove_file(job.join("steps/nested/extra")).unwrap();
    assert_surfaces(&record, ScanStatus::Current, Event::Unchanged);
    std::fs::remove_file(job.join("steps/nested/data")).unwrap();
    assert_surfaces(&record, ScanStatus::Changed, Event::Changed);
}

#[test]
fn odb_job_gone_or_no_longer_a_job_agree_on_all_surfaces() {
    let (dir, job, record) = recorded();
    std::fs::rename(&job, dir.path().join("moved")).unwrap();
    assert_surfaces(&record, ScanStatus::Missing, Event::SourceMissing);
    std::fs::rename(dir.path().join("moved"), &job).unwrap();
    std::fs::remove_file(job.join("matrix/matrix")).unwrap();
    let ScanStatus::Unreadable(why) = read_entry(&record).unwrap().status else {
        panic!("expected a named failure")
    };
    assert!(why.contains("no longer an ODB++ job"), "{why}");
    assert_surfaces(&record, ScanStatus::Unreadable(why), Event::Failed);
}

#[test]
fn odb_job_limits_leave_the_design_and_record_as_they_were() {
    for depth in [false, true] {
        let (_dir, job, record) = recorded();
        let old_design = std::fs::read(job.with_extension("sc")).unwrap();
        let old_record = std::fs::read(&record).unwrap();
        if depth {
            let mut nested = job.join("steps");
            for _ in 0..33 {
                nested = nested.join("d");
            }
            std::fs::create_dir_all(nested).unwrap();
        } else {
            std::fs::File::create(job.join("huge"))
                .unwrap()
                .set_len(dutchman_core::MAX_INPUT_BYTES)
                .unwrap();
        }
        let outcome = check_record(&record, &context(), None, true, &|_| {});
        assert_eq!(outcome.event.names(), Event::Failed.names());
        assert!(
            outcome.message.contains(if depth {
                "32 folder levels"
            } else {
                "input limit"
            }),
            "{}",
            outcome.message
        );
        assert_surfaces(
            &record,
            ScanStatus::Unreadable(outcome.message),
            Event::Failed,
        );
        assert!(update(&read_entry(&record).unwrap(), &context(), None, &|_| {}).is_err());
        assert_eq!(std::fs::read(job.with_extension("sc")).unwrap(), old_design);
        assert_eq!(std::fs::read(&record).unwrap(), old_record);
    }
}

#[test]
fn odb_job_copied_record_finds_original_folder_and_ordinary_folders_stay_refused() {
    let (dir, job, record) = recorded();
    let mut value: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    value["source"]["path"] = json!("missing/job");
    std::fs::write(&record, value.to_string()).unwrap();
    assert_eq!(load(&record).unwrap().source, job);
    assert_surfaces(&record, ScanStatus::Current, Event::Unchanged);
    let ordinary = dir.path().join("ordinary");
    std::fs::create_dir(&ordinary).unwrap();
    value["source"] = json!({"path": ordinary});
    std::fs::write(&record, value.to_string()).unwrap();
    assert_surfaces(&record, ScanStatus::Missing, Event::SourceMissing);
    assert!(update(&read_entry(&record).unwrap(), &context(), None, &|_| {}).is_err());
}

#[cfg(unix)]
#[test]
fn odb_job_links_are_named_failures_and_do_not_replace_either_file() {
    let (_dir, job, record) = recorded();
    let before = std::fs::read(&record).unwrap();
    std::os::unix::fs::symlink("matrix/matrix", job.join("link")).unwrap();
    let outcome = check_record(&record, &context(), None, true, &|_| {});
    assert_eq!(outcome.event.names(), Event::Failed.names());
    assert!(
        outcome.message.contains("link or special file"),
        "{}",
        outcome.message
    );
    assert_surfaces(
        &record,
        ScanStatus::Unreadable(outcome.message),
        Event::Failed,
    );
    assert_eq!(std::fs::read(&record).unwrap(), before);
    assert_eq!(
        std::fs::read(job.with_extension("sc")).unwrap(),
        b"previous design"
    );
}

#[test]
fn odb_job_support_keeps_file_source_record_fields_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("part.step");
    let output = dir.path().join("part.sc");
    std::fs::write(&input, b"synthetic file").unwrap();
    std::fs::write(&output, b"synthetic design").unwrap();
    let source = link::Source::read(&input);
    let record = link::record(
        &input,
        &output,
        &ConvertOptions::default(),
        &json!({}),
        &source,
    )
    .unwrap();
    let fields = record["source"].as_object().unwrap();
    assert_eq!(
        fields
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>(),
        [
            "path",
            "original_path",
            "url",
            "sha256",
            "size",
            "modified",
            "read_at"
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(fields["sha256"], watch::hash(&input).unwrap());
    assert_eq!(fields["size"], 14);
}

#[test]
fn odb_job_watch_notices_a_nested_save_after_an_unchanged_scan() {
    let (_dir, job, record) = recorded();
    let stop = AtomicBool::new(false);
    let settle = Duration::from_millis(20);
    struct Rows<'a> {
        stop: &'a AtomicBool,
        job: &'a Path,
        saved: Option<Instant>,
        events: usize,
        started: Instant,
        settle: Duration,
    }
    impl Sink for Rows<'_> {
        fn auto_update(&self) -> bool {
            false
        }
        fn event(&mut self, _: &Path, _: Instant, outcome: &Outcome) -> Result<(), String> {
            self.events += 1;
            if let Some(saved) = self.saved {
                assert_eq!(outcome.event.names(), Event::Changed.names());
                assert!(saved.elapsed() >= self.settle);
                self.stop.store(true, Ordering::Relaxed);
            } else {
                assert_eq!(outcome.event.names(), Event::Unchanged.names());
                std::fs::write(self.job.join("steps/nested/data"), b"other").unwrap();
                self.saved = Some(Instant::now());
            }
            Ok(())
        }
        fn scanned(&mut self) {
            if self.started.elapsed() > Duration::from_secs(30) {
                self.stop.store(true, Ordering::Relaxed);
            }
        }
    }
    let mut rows = Rows {
        stop: &stop,
        job: &job,
        saved: None,
        events: 0,
        started: Instant::now(),
        settle,
    };
    watch_folder(
        &Timing {
            settle,
            interval: Duration::from_millis(2),
        },
        record.parent().unwrap(),
        &context(),
        &stop,
        &mut rows,
    )
    .unwrap();
    assert_eq!(rows.events, 2);
}
