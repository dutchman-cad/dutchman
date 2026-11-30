//! `dutchman sync`: converting again only the sources that changed, and keeping the previous
//! design when that fails.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use sha2::{Digest, Sha256};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures")
        .join(name)
}

fn dutchman(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dutchman"))
        .args(args)
        .env("DUTCHMAN_FEATURE_SYNC", "1")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn sha256(path: &Path) -> String {
    Sha256::digest(std::fs::read(path).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn read_record(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// `in/part.f3d` (the unit cube) converted to `out/part.sc` with its link record, in a new
/// scratch folder.
fn converted() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in/part.f3d");
    std::fs::create_dir_all(input.parent().unwrap()).unwrap();
    std::fs::create_dir_all(dir.path().join("out")).unwrap();
    std::fs::copy(fixture("generated_unit_cube.f3d"), &input).unwrap();
    let output = dir.path().join("out/part.sc");
    let result = dutchman(&[
        "convert",
        "--json",
        "--no-verify",
        "--solidcraft-version",
        "0.44.1",
        input.to_str().unwrap(),
        output.to_str().unwrap(),
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(output.with_file_name("part.link.json").is_file());
    (dir, input, output)
}

fn sync(dir: &tempfile::TempDir, extra: &[&str]) -> Output {
    let mut args = vec!["sync", "--no-verify"];
    args.extend_from_slice(extra);
    let out = dir.path().join("out");
    args.push(out.to_str().unwrap());
    dutchman(&args)
}

/// The same design in a different file: every entry copied, and one more that nothing reads, so
/// the source's bytes change and what is converted from it does not.
fn resave(from: &Path, to: &Path) {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(from).unwrap()).unwrap();
    let mut writer = zip::ZipWriter::new(std::fs::File::create(to).unwrap());
    for index in 0..archive.len() {
        writer
            .raw_copy_file(archive.by_index_raw(index).unwrap())
            .unwrap();
    }
    writer
        .start_file(
            "zz-saved-again.txt",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    writer.write_all(b"saved again").unwrap();
    writer.finish().unwrap();
}

/// Compare design entries while allowing timestamps and the resaved source's fingerprint
/// to change. Geometry, names, IDs and the rest of the embedded mark must stay the same.
fn design_without_times(path: &Path) -> Vec<(String, Value)> {
    fn strip(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                fields.retain(|key, _| {
                    let key = key.to_ascii_lowercase();
                    !["time", "date", "created", "modified", "saved"]
                        .iter()
                        .any(|word| key.contains(word))
                });
                fields.values_mut().for_each(strip);
            }
            Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut entries = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        let name = entry.name().unwrap().to_string();
        let value = match serde_json::from_slice::<Value>(&bytes) {
            Ok(mut value) => {
                // A resave changes provenance, not geometry or stable IDs.
                if name == "dutchman.json" {
                    value["source"].as_object_mut().unwrap().remove("sha256");
                }
                strip(&mut value);
                value
            }
            Err(_) => Value::String(format!("{} bytes", bytes.len())),
        };
        entries.push((name, value));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

fn assert_source_mark(output: &Path, input: &Path) {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(output).unwrap()).unwrap();
    let entry = archive.by_name("dutchman.json").unwrap();
    let mark: Value = serde_json::from_reader(entry).unwrap();
    assert_eq!(mark["source"]["sha256"], sha256(input));
}

fn folder_listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn an_unchanged_source_converts_nothing() {
    let (dir, _input, output) = converted();
    let record_path = output.with_file_name("part.link.json");
    let (design, record) = (
        std::fs::read(&output).unwrap(),
        std::fs::read(&record_path).unwrap(),
    );
    let result = sync(&dir, &[]);
    assert!(result.status.success(), "{}", text(&result));
    assert_eq!(text(&result).lines().count(), 1, "{}", text(&result));
    assert!(
        text(&result).starts_with("unchanged part.sc"),
        "{}",
        text(&result)
    );
    // Not even rewritten: a conversion would have changed the record's time.
    assert_eq!(std::fs::read(&output).unwrap(), design);
    assert_eq!(std::fs::read(&record_path).unwrap(), record);
}

#[test]
fn a_changed_source_replaces_the_design_and_keeps_every_name_and_id() {
    let (dir, input, output) = converted();
    let record_path = output.with_file_name("part.link.json");
    let before = design_without_times(&output);
    let old_record = read_record(&record_path);
    let saved = dir.path().join("saved.f3d");
    resave(&input, &saved);
    std::fs::rename(&saved, &input).unwrap();

    let result = sync(&dir, &[]);
    assert!(result.status.success(), "{}", text(&result));
    assert!(
        text(&result).starts_with("updated part.sc"),
        "{}",
        text(&result)
    );
    assert_source_mark(&output, &input);
    assert_eq!(design_without_times(&output), before);

    let record = read_record(&record_path);
    assert_eq!(record["source"]["sha256"], sha256(&input));
    assert_ne!(record["source"]["sha256"], old_record["source"]["sha256"]);
    assert_eq!(record["output"]["sha256"], sha256(&output));
    assert_eq!(record["source"]["path"], "../in/part.f3d");
    assert_eq!(record["options"], old_record["options"]);
    // No staging folder is left behind.
    assert_eq!(
        folder_listing(&dir.path().join("out")),
        ["part.link.json", "part.sc"]
    );

    let again = sync(&dir, &[]);
    assert!(
        text(&again).starts_with("unchanged part.sc"),
        "{}",
        text(&again)
    );
}

#[test]
fn a_failing_conversion_keeps_the_previous_design_and_record() {
    let (dir, input, output) = converted();
    let record_path = output.with_file_name("part.link.json");
    let (design, record) = (
        std::fs::read(&output).unwrap(),
        std::fs::read(&record_path).unwrap(),
    );
    std::fs::write(&input, [0xffu8; 512]).unwrap();

    let result = sync(&dir, &[]);
    assert!(!result.status.success());
    assert!(
        text(&result).starts_with("failed part.sc"),
        "{}",
        text(&result)
    );
    assert_eq!(std::fs::read(&output).unwrap(), design);
    assert_eq!(std::fs::read(&record_path).unwrap(), record);
    assert_eq!(
        folder_listing(&dir.path().join("out")),
        ["part.link.json", "part.sc"]
    );
}

#[test]
fn a_missing_source_is_reported_and_nothing_changes() {
    let (dir, input, output) = converted();
    let record_path = output.with_file_name("part.link.json");
    let (design, record) = (
        std::fs::read(&output).unwrap(),
        std::fs::read(&record_path).unwrap(),
    );
    std::fs::remove_file(&input).unwrap();

    let result = sync(&dir, &[]);
    assert!(result.status.success(), "{}", text(&result));
    assert!(
        text(&result).starts_with("source missing part.sc"),
        "{}",
        text(&result)
    );
    assert_eq!(std::fs::read(&output).unwrap(), design);
    assert_eq!(std::fs::read(&record_path).unwrap(), record);
}

#[test]
fn records_are_found_in_subfolders() {
    let (dir, _input, _output) = converted();
    let nested = dir.path().join("out/more/deeper");
    std::fs::create_dir_all(&nested).unwrap();
    for name in ["part.sc", "part.link.json"] {
        std::fs::copy(dir.path().join("out").join(name), nested.join(name)).unwrap();
    }
    // The copy's source is named relative to its own folder, so it is missing there.
    let result = sync(&dir, &["--json"]);
    let events: Vec<Value> = text(&result)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.len(), 2, "{}", text(&result));
    let mut seen: Vec<_> = events
        .iter()
        .map(|event| {
            (
                event["path"].as_str().unwrap().replace('\\', "/"),
                event["event"].as_str().unwrap(),
            )
        })
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        [
            ("more/deeper/part.sc".to_owned(), "source_missing"),
            ("part.sc".to_owned(), "unchanged"),
        ]
    );
}

#[test]
fn json_events_carry_the_schema_and_the_conversion_report() {
    let (dir, input, _output) = converted();
    let result = sync(&dir, &["--json"]);
    let lines: Vec<Value> = text(&result)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["schema"], "dutchman.sync-event/1");
    assert_eq!(lines[0]["event"], "unchanged");
    assert_eq!(lines[0]["path"], "part.sc");
    assert!(lines[0]["elapsed_ms"].is_u64());

    let saved = dir.path().join("saved.f3d");
    resave(&input, &saved);
    std::fs::rename(&saved, &input).unwrap();
    let result = sync(&dir, &["--json"]);
    let event: Value = serde_json::from_str(text(&result).lines().next().unwrap()).unwrap();
    assert_eq!(event["schema"], "dutchman.sync-event/1");
    assert_eq!(event["event"], "updated");
    assert_eq!(event["report"]["ok"], true);

    std::fs::write(&input, [0xffu8; 512]).unwrap();
    let result = sync(&dir, &["--json"]);
    let event: Value = serde_json::from_str(text(&result).lines().next().unwrap()).unwrap();
    assert_eq!(event["event"], "failed");
    assert_eq!(event["report"]["ok"], false);
    assert!(!event["message"].as_str().unwrap().is_empty());
}

#[test]
fn the_record_names_the_search_folders_and_options_a_sync_converts_with() {
    let (dir, input, output) = converted();
    // Start fresh so the conversion with replay options owns part.sc.
    std::fs::remove_file(&output).unwrap();
    std::fs::remove_file(output.with_file_name("part.link.json")).unwrap();
    let projects = dir.path().join("projects");
    std::fs::create_dir_all(projects.join("extra")).unwrap();
    let result = dutchman(&[
        "convert",
        "--json",
        "--no-verify",
        "--solidcraft-version",
        "0.44.1",
        "--preset",
        "full",
        "--project",
        projects.to_str().unwrap(),
        "--search",
        projects.join("extra").to_str().unwrap(),
        input.to_str().unwrap(),
        output.to_str().unwrap(),
    ]);
    assert!(result.status.success(), "{}", text(&result));
    let record_path = output.with_file_name("part.link.json");
    let record = read_record(&record_path);
    assert_eq!(record["options"]["project"], "../projects");
    assert_eq!(record["options"]["search"][0], "../projects/extra");

    // A sync converts with them, and the record keeps them.
    let saved = dir.path().join("saved.f3d");
    resave(&input, &saved);
    std::fs::rename(&saved, &input).unwrap();
    let result = sync(&dir, &[]);
    assert!(
        text(&result).starts_with("updated part.sc"),
        "{}",
        text(&result)
    );
    let after = read_record(&record_path);
    assert_eq!(after["options"], record["options"]);
    assert_eq!(after["options"]["preset"], "full");
}

#[test]
fn disabled_sync_is_absent_and_does_not_write() {
    let dir = tempfile::tempdir().unwrap();
    let record = dir.path().join("part.link.json");
    std::fs::write(&record, b"untouched").unwrap();
    for flag in ["0", "unknown"] {
        let run = |args: &[&str]| {
            Command::new(env!("CARGO_BIN_EXE_dutchman"))
                .env("DUTCHMAN_FEATURE_SYNC", flag)
                .args(args)
                .output()
                .unwrap()
        };
        let help = run(&["--help"]);
        assert!(help.status.success());
        assert!(!text(&help).contains("sync"));
        let result = run(&["sync", dir.path().to_str().unwrap()]);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("Sync is not enabled"));
        assert_eq!(std::fs::read(&record).unwrap(), b"untouched");
        assert_eq!(folder_listing(dir.path()), ["part.link.json"]);
    }
}

#[test]
fn protected_output_is_kept() {
    let (dir, input, output) = converted();
    let record = output.with_file_name("part.link.json");
    let previous_record = std::fs::read(&record).unwrap();
    std::fs::write(&output, b"edited design").unwrap();
    std::fs::write(&input, b"changed source").unwrap();
    let result = sync(&dir, &[]);
    assert!(!result.status.success());
    assert!(text(&result).contains("output has been edited"));
    assert_eq!(std::fs::read(&output).unwrap(), b"edited design");
    assert_eq!(std::fs::read(&record).unwrap(), previous_record);
}

#[test]
fn oversized_records_are_bounded() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("part.link.json"), vec![b' '; (1 << 20) + 1]).unwrap();
    let result = dutchman(&["sync", dir.path().to_str().unwrap()]);
    assert!(!result.status.success());
    assert!(text(&result).contains("Convert the source again"));
}

#[test]
fn one_failed_source_does_not_prevent_other_updates() {
    let (dir, input, output) = converted();
    let other = dir.path().join("in/other.f3d");
    std::fs::copy(&input, &other).unwrap();
    let other_output = dir.path().join("out/other.sc");
    let result = dutchman(&[
        "convert",
        "--no-verify",
        "--solidcraft-version",
        "0.44.1",
        other.to_str().unwrap(),
        other_output.to_str().unwrap(),
    ]);
    assert!(result.status.success());
    let previous = std::fs::read(&output).unwrap();
    std::fs::write(&input, b"synthetic failed conversion").unwrap();
    let saved = dir.path().join("resaved.f3d");
    resave(&other, &saved);
    std::fs::rename(saved, &other).unwrap();
    let result = sync(&dir, &["--json"]);
    assert!(!result.status.success());
    let events: Vec<Value> = text(&result)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.len(), 2);
    assert!(events.iter().any(|event| event["event"] == "failed"));
    assert!(events.iter().any(|event| event["event"] == "updated"));
    assert_eq!(std::fs::read(output).unwrap(), previous);
    assert_source_mark(&other_output, &other);
}

#[test]
fn default_and_explicit_targets_survive_sync() {
    for version in [None, Some("0.44.1")] {
        let (dir, input, output) = converted();
        let record_path = dutchman::link::path_for(&output);
        std::fs::remove_file(&output).unwrap();
        std::fs::remove_file(&record_path).unwrap();
        let mut args = vec!["convert", "--no-verify"];
        if let Some(version) = version {
            args.extend(["--solidcraft-version", version]);
        }
        args.extend([input.to_str().unwrap(), output.to_str().unwrap()]);
        assert!(dutchman(&args).status.success());
        let target = read_record(&record_path)["options"]["solidcraft_version"].clone();
        let expected = version.map(str::to_owned).unwrap_or_else(|| {
            dutchman_solidcraft::SolidCraftVersion::detected(
                &dutchman::ConvertOptions::default().verification(),
            )
            .to_string()
        });
        assert_eq!(target, expected);
        resave(&fixture("generated_unit_cube.f3d"), &input);
        let result = sync(&dir, &[]);
        assert!(result.status.success(), "{}", text(&result));
        assert!(text(&result).contains("updated"), "{}", text(&result));
        assert_eq!(
            read_record(&record_path)["options"]["solidcraft_version"],
            target
        );
        assert_source_mark(&output, &input);
    }
}

#[test]
fn minor_only_target_is_accepted() {
    let (dir, input, output) = converted();
    let record_path = dutchman::link::path_for(&output);
    let mut record = read_record(&record_path);
    record["options"]["solidcraft_version"] = "0.51".into();
    let options = dutchman::link::options_from_record(&record, output.parent().unwrap()).unwrap();
    assert_eq!(options.solidcraft_version.unwrap().to_string(), "0.51.0");
    std::fs::write(&record_path, serde_json::to_vec(&record).unwrap()).unwrap();
    resave(&fixture("generated_unit_cube.f3d"), &input);
    let result = sync(&dir, &[]);
    assert!(result.status.success(), "{}", text(&result));
    assert!(text(&result).contains("updated"), "{}", text(&result));
    assert_eq!(
        read_record(&record_path)["options"]["solidcraft_version"],
        "0.51.0"
    );
}

#[test]
fn polling_engine_acceptance() {
    if std::env::var_os("SYNC_ENGINE_CHILD").is_none() {
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "polling_engine_acceptance", "--nocapture"])
            .env("SYNC_ENGINE_CHILD", "1")
            .env("DUTCHMAN_FEATURE_SYNC", "1")
            .status()
            .unwrap();
        assert!(result.success());
        return;
    }
    use dutchman::sync::{Observed, Observer, Status, WatchSettings};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    let (dir, input, output) = converted();
    let original = std::fs::read(&input).unwrap();
    let stop = AtomicBool::new(false);
    struct Probe<'a> {
        input: PathBuf,
        original: Vec<u8>,
        stop: &'a AtomicBool,
        statuses: Vec<Status>,
        progress: Vec<u8>,
        changed_during_conversion: bool,
        started: Instant,
        saved: Option<Instant>,
    }
    impl Observer for Probe<'_> {
        fn event(&mut self, event: Observed) {
            if event.status == Status::Failed {
                assert!(self.saved.unwrap().elapsed() >= Duration::from_millis(200));
            }
            self.statuses.push(event.status);
            match self.statuses.as_slice() {
                [Status::Unchanged] => {
                    self.saved = Some(Instant::now());
                    std::fs::write(&self.input, b"synthetic unreadable source").unwrap()
                }
                [Status::Unchanged, Status::Failed] => {
                    std::fs::write(&self.input, &self.original).unwrap()
                }
                [Status::Unchanged, Status::Failed, Status::Unchanged] => {
                    let temp = self.input.with_extension("tmp");
                    resave(&self.input, &temp);
                    std::fs::rename(temp, &self.input).unwrap();
                }
                [Status::Unchanged, Status::Failed, Status::Unchanged, Status::Updated] => {}
                [Status::Unchanged, Status::Failed, Status::Unchanged, Status::Updated, Status::Updated] => {
                    self.stop.store(true, Ordering::Relaxed)
                }
                _ => panic!(
                    "unexpected outcomes: {:?}: {}",
                    self.statuses, event.message
                ),
            }
        }
        fn updating(&mut self, _design: &Path, percent: u8) {
            if percent == 0 {
                self.progress.clear();
            }
            assert!(self.progress.last().is_none_or(|last| *last <= percent));
            self.progress.push(percent);
            if percent >= 80 && !self.changed_during_conversion {
                self.changed_during_conversion = true;
                std::fs::write(&self.input, &self.original).unwrap();
            }
        }
        fn scanned(&mut self) {
            assert!(
                self.started.elapsed() < Duration::from_secs(60),
                "engine did not recover: {:?}",
                self.statuses
            );
        }
    }
    let mut probe = Probe {
        input,
        original,
        stop: &stop,
        statuses: vec![],
        progress: vec![],
        changed_during_conversion: false,
        started: Instant::now(),
        saved: None,
    };
    let mut settings = WatchSettings::new(env!("CARGO_BIN_EXE_dutchman").into());
    settings.interval = Duration::from_millis(100);
    settings.settle = Duration::from_millis(200);
    settings.no_verify = true;
    dutchman::sync::watch(output.parent().unwrap(), &settings, &stop, &mut probe).unwrap();
    assert!(probe.changed_during_conversion);
    assert_eq!(probe.statuses.len(), 5);
    drop(dir);
}
