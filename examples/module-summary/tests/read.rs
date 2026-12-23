//! End to end: Dutchman reads a file through a community module the person named, against a
//! test module that reads an invented list of boxes (`tests/support/readbox.rs`). Everything here
//! is synthetic, and it runs on every platform CI builds on.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::path::{Path, PathBuf};
use std::time::Duration;

use dutchman_core::module::Limits;
use dutchman_core::module_host::{self, ModuleInfo};
use dutchman_core::{Error, Model, PartSearch, Report, Writer};

const READBOX: &str = env!("CARGO_BIN_EXE_dutchman-readbox");

const BOXES: &str = "# an invented list of boxes: name width depth height x y z\n\
                     left 10 20 5 0 0 0\n\
                     right 10 20 5 30 0 0\n\
                     tall 4 4 40 0 50 0\n";

/// A writer that says how many parts the design places.
struct Counting;

impl Writer for Counting {
    fn extension(&self) -> &'static str {
        "txt"
    }

    fn write(
        &self,
        model: &Model,
        out: &mut dyn std::io::Write,
        _report: &mut Report,
    ) -> Result<(), Error> {
        let placed = model.assembly.as_ref().map_or(0, |a| a.placements.len());
        write!(out, "placed={placed}").map_err(|err| Error::Encode(err.to_string()))
    }
}

fn copy_to(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(format!("dutchman-{name}{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(READBOX, &path).unwrap();
    path
}

/// Whether the program was started: it leaves `<program>.ran` beside itself.
fn started(program: &Path) -> bool {
    let mut ran = program.as_os_str().to_owned();
    ran.push(".ran");
    Path::new(&ran).exists()
}

/// Asks a module about itself. A program copied a moment ago can be "busy" while a test running
/// beside this one starts a process, so that answer is asked again.
fn info_of(path: &Path, name: &str) -> ModuleInfo {
    for _ in 0..30 {
        match module_host::info(path, name) {
            Err(err) if err.contains("busy") => std::thread::sleep(Duration::from_millis(100)),
            other => return other.unwrap(),
        }
    }
    module_host::info(path, name).unwrap()
}

struct Case {
    dir: tempfile::TempDir,
    program: PathBuf,
    info: ModuleInfo,
    input: PathBuf,
}

/// The module `name` installed in a folder of its own, and a list of boxes with `extension`.
fn case(name: &str, extension: &str) -> Case {
    let dir = tempfile::tempdir().unwrap();
    let program = copy_to(dir.path(), name);
    let info = info_of(&program, name);
    let input = dir.path().join(format!("plate.{extension}"));
    std::fs::write(&input, BOXES).unwrap();
    // The question `info` is not a read: forget that the program ran.
    let mut ran = program.as_os_str().to_owned();
    ran.push(".ran");
    std::fs::remove_file(&ran).unwrap();
    Case {
        dir,
        program,
        info,
        input,
    }
}

fn read(case: &Case, limits: &Limits) -> (Result<Model, Error>, Report) {
    let mut report = Report::default();
    let result = module_host::read(&case.program, &case.info, &case.input, limits, &mut report);
    (result, report)
}

fn with(case: &Case) -> PartSearch {
    PartSearch {
        with_module: Some(case.program.to_string_lossy().into_owned()),
        ..PartSearch::default()
    }
}

fn message(err: &Error) -> String {
    err.to_string()
}

#[test]
fn a_named_module_reads_a_list_of_boxes() {
    let case = case("boxes", "boxes");
    let (model, report) = read(&case, &Limits::default());
    let model = model.unwrap();
    let assembly = model.assembly.as_ref().unwrap();
    assert_eq!(assembly.placements.len(), 3);
    // Two boxes share a size: two models, three placements.
    assert_eq!(assembly.parts.len(), 2);
    assert_eq!(
        report.community_module,
        Some(("boxes".to_owned(), "0.4.2".to_owned()))
    );
    let notes: Vec<&str> = report.losses().iter().map(|l| l.detail.as_str()).collect();
    assert!(
        notes
            .iter()
            .any(|n| n.contains("community module boxes 0.4.2")),
        "{notes:?}"
    );
    // The module's own notes and its standard error come through, as with electronics.
    assert!(notes.contains(&"read from a list of boxes"), "{notes:?}");
    assert!(
        notes.iter().any(|n| n.contains("read 3 boxes")),
        "{notes:?}"
    );
}

#[test]
fn a_conversion_with_a_named_module_converts_the_result_like_any_design() {
    let case = case("boxes", "boxes");
    let output = case.dir.path().join("plate.txt");
    let report = dutchman_core::convert_traced(
        &case.input,
        &output,
        &Counting,
        false,
        &with(&case),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "placed=3");
    assert_eq!(
        report.community_module,
        Some(("boxes".to_owned(), "0.4.2".to_owned()))
    );
}

#[test]
fn a_module_is_never_started_because_a_file_has_its_extension() {
    let case = case("boxes", "boxes");
    let output = case.dir.path().join("plate.txt");
    let err = dutchman_core::convert_traced(
        &case.input,
        &output,
        &Counting,
        false,
        &PartSearch::default(),
        &mut |_| {},
    )
    .unwrap_err();
    assert!(matches!(err, Error::UnknownFormat { .. }), "{err:?}");
    assert!(!output.exists());
    assert!(!started(&case.program));
}

#[test]
fn a_module_cannot_take_over_a_type_dutchman_reads_unless_it_is_named() {
    // The module says it reads `.step`, which Dutchman reads itself.
    let case = case("readstep", "step");
    assert_eq!(case.info.reads, ["step"]);
    let output = case.dir.path().join("plate.txt");
    // Not named: Dutchman's own reader is used, which cannot read this list.
    let unnamed = dutchman_core::convert_traced(
        &case.input,
        &output,
        &Counting,
        false,
        &PartSearch::default(),
        &mut |_| {},
    );
    assert!(unnamed.is_err());
    assert!(!started(&case.program));
    // Named: the module reads it.
    let report = dutchman_core::convert_traced(
        &case.input,
        &output,
        &Counting,
        false,
        &with(&case),
        &mut |_| {},
    )
    .unwrap();
    assert!(started(&case.program));
    assert_eq!(std::fs::read_to_string(&output).unwrap(), "placed=3");
    assert_eq!(report.community_module.unwrap().0, "readstep");
}

#[test]
fn the_electronics_module_cannot_be_named_as_a_community_module() {
    let case = case("boxes", "boxes");
    let mut report = Report::default();
    let search = PartSearch {
        with_module: Some("electronics".to_owned()),
        ..PartSearch::default()
    };
    let err =
        dutchman_core::read_with_module("electronics", &case.input, &search, &mut report, None)
            .unwrap_err();
    assert!(message(&err).contains("already uses"), "{err}");
    assert!(report.community_module.is_none());
}

#[test]
fn a_named_module_that_does_not_list_the_type_is_refused_before_it_reads() {
    let case = case("boxes", "step");
    let (result, report) = read(&case, &Limits::default());
    let err = message(&result.unwrap_err());
    assert!(
        err.contains("does not read .step files; it reads .boxes"),
        "{err}"
    );
    assert!(!started(&case.program));
    assert!(report.community_module.is_none());
}

#[test]
fn a_module_that_runs_too_long_is_stopped() {
    let case = case("slow", "boxes");
    let limits = Limits {
        timeout: Duration::from_secs(1),
        ..Limits::default()
    };
    let (result, _) = read(&case, &limits);
    let err = message(&result.unwrap_err());
    assert!(
        err.contains("did not finish reading this file within 1 seconds and was stopped"),
        "{err}"
    );
}

#[test]
fn a_module_that_says_it_failed_gives_its_own_message() {
    let case = case("fail", "boxes");
    let (result, report) = read(&case, &Limits::default());
    let err = message(&result.unwrap_err());
    assert!(
        err.contains("could not read this file") && err.contains("this is not a list of boxes"),
        "{err}"
    );
    assert!(report.community_module.is_none());
}

#[test]
fn a_module_that_floods_its_output_is_stopped() {
    let case = case("flood", "boxes");
    let (result, _) = read(&case, &Limits::default());
    let err = message(&result.unwrap_err());
    assert!(err.contains("more than 16 MiB"), "{err}");
}

#[test]
fn a_module_that_writes_no_manifest_gives_nothing_to_read() {
    let case = case("nomanifest", "boxes");
    let (result, _) = read(&case, &Limits::default());
    let err = message(&result.unwrap_err());
    assert!(err.contains("wrote no manifest.json"), "{err}");
}

#[test]
fn a_module_that_writes_more_than_the_limit_is_stopped() {
    let case = case("boxes", "boxes");
    let limits = Limits {
        output_bytes: 100,
        ..Limits::default()
    };
    let (result, _) = read(&case, &limits);
    let err = message(&result.unwrap_err());
    assert!(err.contains("wrote more than Dutchman accepts"), "{err}");
}

#[test]
fn a_package_that_names_a_file_outside_its_folder_is_refused() {
    let case = case("escape", "boxes");
    let (result, _) = read(&case, &Limits::default());
    let err = message(&result.unwrap_err());
    assert!(err.contains("parts package is refused"), "{err}");
}
