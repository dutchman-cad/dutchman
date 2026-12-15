//! OpenSCAD scripts (`.scad`), read by the clean-room `solidcraft-scad` crate.
//!
//! The reader evaluates a script into a neutral tree (primitives, transforms, booleans,
//! extrusions, patterns) with its top-level variables as parameters. This module owns the
//! limits it runs under and the one way it may touch the filesystem: `include <...>` and
//! `use <...>` read only files inside the script's own folder. The tree travels in
//! [`Model::openscad`]; the core knows nothing about what a writer makes of it.

use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use solidcraft_scad::{ir, Limits, Resolver};

use crate::{Error, Model, Report, Severity};

/// The largest script, in bytes. The reader enforces the same cap on every file it reads.
pub const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;
/// The most `include` and `use` files one script may read.
pub const MAX_INCLUDES: usize = 64;
/// The largest included file, in bytes.
pub const MAX_INCLUDE_BYTES: u64 = 1024 * 1024;
/// The most bytes all included files may add up to.
pub const MAX_INCLUDED_TOTAL: u64 = 8 * 1024 * 1024;
/// The most solids a script may build (each becomes at least one SolidCraft feature).
pub const MAX_NODES: usize = 20_000;
/// Stack for the evaluator thread: its recursion limit is bounded, but each level is deep.
#[cfg(not(target_family = "wasm"))]
const EVALUATOR_STACK: usize = 128 * 1024 * 1024;

/// Code for an include file that is not there (typically a library such as MCAD or BOSL2).
pub const LIBRARY_MISSING: &str = "openscad/library-missing";
/// Code for an include path that leaves the script's folder.
pub const INCLUDE_REFUSED: &str = "openscad/include-refused";

/// The limits the reader runs under: its defaults, tightened where a file becomes SolidCraft
/// features. All of them are work counters: a hostile script returns an error, never hangs.
pub fn limits() -> Limits {
    Limits {
        source_bytes: MAX_SOURCE_BYTES,
        tokens: 500_000,
        ast_depth: 128,
        recursion: 128,
        iterations: 1_000_000,
        nodes: MAX_NODES,
        list_length: 1_000_000,
        string_length: 1024 * 1024,
        steps: 5_000_000,
        include_depth: 16,
    }
}

/// Whether `bytes` could be an OpenSCAD script: text, not a binary file with the suffix.
pub fn looks_like_script(bytes: &[u8]) -> bool {
    let head = bytes.get(..bytes.len().min(8192)).unwrap_or(bytes);
    !head.contains(&0) && std::str::from_utf8(strip_bom(bytes)).is_ok()
}

fn strip_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

/// Reads the script `bytes` of the file at `path` into a model that carries its tree.
pub(crate) fn read(path: &Path, bytes: &[u8], report: &mut Report) -> Result<Model, Error> {
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(Error::TooLarge {
            path: path.to_path_buf(),
            bytes: bytes.len() as u64,
            limit: MAX_SOURCE_BYTES as u64,
        });
    }
    if !looks_like_script(bytes) {
        return Err(Error::Decode(
            "this .scad file is not text. Save the script as UTF-8 text from OpenSCAD and convert that."
                .to_owned(),
        ));
    }
    let text = String::from_utf8_lossy(strip_bom(bytes)).into_owned();
    let root = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let (result, skipped) = evaluate(text, root)?;
    let document = result.map_err(|error| {
        Error::Decode(format!(
            "OpenSCAD script, line {}, column {}: {}",
            error.span.line,
            error.span.column,
            explain(&error.message)
        ))
    })?;
    for (code, detail) in skipped {
        report.push_coded(Severity::Degraded, "includes", code, detail);
    }
    for loss in &document.losses {
        report.push_coded(
            Severity::Degraded,
            "openscad",
            &loss_code(&loss.kind),
            format!(
                "line {}: `{}` is not supported yet ({})",
                loss.span.line,
                loss.kind,
                loss.reason.trim_end_matches('.')
            ),
        );
    }
    for diagnostic in &document.diagnostics {
        report.push(
            Severity::Info,
            "openscad",
            format!(
                "line {}: {} {}",
                diagnostic.span.line, diagnostic.kind, diagnostic.message
            ),
        );
    }
    if document.tree.is_empty() {
        return Err(Error::EmptyExport(
            "the script builds no solid, so there is nothing to convert. Check that its modules are called at the top level."
                .to_owned(),
        ));
    }
    Ok(Model {
        ir: cadmpeg_ir::CadIr::empty(),
        fidelity: None,
        name: path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .filter(|stem| !stem.trim().is_empty())
            .unwrap_or_else(|| "Design".to_owned()),
        source_file: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: Some(Arc::new(document)),
    })
}

/// Turns the reader's short error text into a sentence that says what happened and what to do.
fn explain(message: &str) -> String {
    let lower = message.to_ascii_lowercase();
    let may_be_incomplete = [
        "expected",
        "unexpected",
        "unterminated",
        "unclosed",
        "end of",
        "eof",
    ]
    .iter()
    .any(|word| lower.contains(word));
    let next = if may_be_incomplete {
        "The file may be incomplete. Check that line and save the complete script from OpenSCAD, then convert it again."
    } else {
        "Fix that line and convert again, or export a STEP file from OpenSCAD and convert that."
    };
    let limit = "The script is larger or more deeply nested than Dutchman reads. Split it into smaller parts, or export a STEP file from OpenSCAD and convert that.";
    let message = message.trim().trim_end_matches('.');
    if let Some(what) = message.strip_prefix("expected ") {
        return if what == "expression" || what == "identifier" {
            format!("an {what} is expected here. {next}")
        } else {
            format!("`{what}` is expected here. {next}")
        };
    }
    if let Some(name) = message.strip_prefix("unknown function ") {
        return format!(
            "`{name}` is not a function or module Dutchman knows, and it is not supported yet. Define it in the script, or put it in a file next to the script and `include` it. Otherwise export a STEP file from OpenSCAD and convert that."
        );
    }
    match message {
        "unterminated comment" => {
            format!("this `/*` comment is never closed with `*/`. {next}")
        }
        "unterminated string" => format!("this string is never closed with a quote. {next}"),
        "unterminated block" => format!("this block is never closed with `}}`. {next}"),
        "invalid number" => format!("this number cannot be read. {next}"),
        "nonfinite literal" | "nonfinite transform" => {
            format!("a number here is too large to use. {next}")
        }
        "invalid include path" => format!(
            "`include` and `use` need a file name in angle brackets, like `include <part.scad>`. {next}"
        ),
        "modifier" | "unary operator" => {
            "this form is not supported yet. Rewrite it with the plain operator or module, or export a STEP file from OpenSCAD and convert that.".to_owned()
        }
        "invalid range step" => format!("this range has a step that cannot reach its end. {next}"),
        "invalid mirror normal" => format!("`mirror` needs a vector that is not all zeros. {next}"),
        "invalid rotation axis" => format!("`rotate` needs an axis that is not all zeros. {next}"),
        "assertion failed" => {
            format!("an `assert` in the script failed. Check the values it tests. {next}")
        }
        "include cycle" => {
            "these files include each other. Remove one of the includes, or copy what you need into the main script.".to_owned()
        }
        "include depth limit" => {
            "includes are nested too deeply. Flatten them into fewer files.".to_owned()
        }
        "recursion depth limit"
        | "AST depth limit"
        | "evaluation steps limit"
        | "loop iterations limit"
        | "list length limit"
        | "string length limit"
        | "CSG nodes limit"
        | "tokens limit"
        | "source bytes limit" => limit.to_owned(),
        _ if may_be_incomplete => {
            format!("the script stops making sense here. {next}")
        }
        other => format!("{other}. {next}"),
    }
}

/// The loss code for one of the reader's construct names: `openscad/` and the name in
/// lower-case words.
fn loss_code(kind: &str) -> String {
    let mut code = String::from("openscad/");
    let mut dash = true;
    for c in kind.chars().take(48) {
        if c.is_ascii_alphanumeric() {
            code.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash {
            code.push('-');
            dash = true;
        }
    }
    while code.ends_with('-') {
        code.pop();
    }
    if code == "openscad/" {
        code.push_str("unsupported");
    }
    code
}

type Evaluated = (
    solidcraft_scad::Result<ir::Document>,
    Vec<(&'static str, String)>,
);

/// Runs the reader on its own thread with a large stack, so a deeply recursive script reaches
/// the reader's recursion limit instead of the end of the stack.
#[cfg(not(target_family = "wasm"))]
fn evaluate(text: String, root: PathBuf) -> Result<Evaluated, Error> {
    let work = move || run(&text, root);
    std::thread::Builder::new()
        .name("openscad".to_owned())
        .stack_size(EVALUATOR_STACK)
        .spawn(work)
        .map_err(|error| Error::Decode(format!("cannot start the OpenSCAD reader: {error}")))?
        .join()
        .map_err(|_| {
            Error::Decode("the OpenSCAD reader failed unexpectedly on this file".to_owned())
        })
}

#[cfg(target_family = "wasm")]
fn evaluate(text: String, root: PathBuf) -> Result<Evaluated, Error> {
    Ok(run(&text, root))
}

fn run(text: &str, root: PathBuf) -> Evaluated {
    let mut includes = Includes::new(root);
    let result = solidcraft_scad::read(text, limits(), &mut includes);
    (result, includes.skipped)
}

/// Reads included files, only from inside the script's folder.
struct Includes {
    root: Option<PathBuf>,
    reads: usize,
    total: u64,
    /// Includes that were not read, each with its code and a plain sentence.
    skipped: Vec<(&'static str, String)>,
}

impl Includes {
    fn new(root: PathBuf) -> Self {
        let root = if root.as_os_str().is_empty() {
            Path::new(".")
        } else {
            root.as_path()
        };
        Self {
            root: std::fs::canonicalize(root).ok(),
            reads: 0,
            total: 0,
            skipped: Vec::new(),
        }
    }

    fn skip(&mut self, code: &'static str, detail: String) -> Result<String, String> {
        if !self.skipped.iter().any(|(_, seen)| *seen == detail) && self.skipped.len() < 64 {
            self.skipped.push((code, detail));
        }
        // An empty file: the script goes on, and what it takes from the file is reported.
        Ok(String::new())
    }

    fn load(&mut self, name: &str) -> Result<String, String> {
        if name.is_empty() || name.contains(['\0', '\\', ':']) {
            return self.skip(
                INCLUDE_REFUSED,
                format!("`{name}` is not a path inside the script's folder, so it was not read"),
            );
        }
        let relative = Path::new(name);
        if relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
        {
            return self.skip(
                INCLUDE_REFUSED,
                format!("`{name}` leaves the script's folder (absolute paths and `..` are not followed), so it was not read"),
            );
        }
        let Some(root) = self.root.clone() else {
            return self.skip(
                LIBRARY_MISSING,
                format!("`{name}` was not read: the script's folder cannot be opened"),
            );
        };
        if self.reads >= MAX_INCLUDES {
            return Err(format!(
                "more than {MAX_INCLUDES} included files; Dutchman reads at most that many"
            ));
        }
        let missing = || {
            Err(format!(
                "`{name}` could not be read from the script's folder. Copy the missing file next to the script and try again"
            ))
        };
        let Ok(found) = std::fs::canonicalize(root.join(relative)) else {
            return missing();
        };
        if !found.starts_with(&root) {
            return self.skip(
                INCLUDE_REFUSED,
                format!("`{name}` is a link that leaves the script's folder, so it was not read"),
            );
        }
        let Ok(file) = std::fs::File::open(&found) else {
            return missing();
        };
        let Ok(meta) = file.metadata() else {
            return missing();
        };
        if !meta.is_file() {
            return missing();
        }
        let mut bytes = Vec::new();
        if file
            .take(MAX_INCLUDE_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
        {
            return missing();
        }
        if bytes.len() as u64 > MAX_INCLUDE_BYTES {
            return Err(format!(
                "`{name}` is over {} MiB, the most Dutchman reads from one included file",
                MAX_INCLUDE_BYTES / (1024 * 1024)
            ));
        }
        self.total = self.total.saturating_add(bytes.len() as u64);
        if self.total > MAX_INCLUDED_TOTAL {
            return Err("the included files add up to more than 8 MiB".to_owned());
        }
        self.reads += 1;
        if !looks_like_script(&bytes) {
            return self.skip(
                LIBRARY_MISSING,
                format!("`{name}` is not a text file, so it was not read"),
            );
        }
        Ok(String::from_utf8_lossy(strip_bom(&bytes)).into_owned())
    }
}

impl Resolver for Includes {
    fn resolve(&mut self, path: &str) -> Result<String, String> {
        self.load(path)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn script(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    fn convert(path: &Path) -> (Result<Model, Error>, Report) {
        let mut report = Report::default();
        let bytes = std::fs::read(path).unwrap();
        let model = read(path, &bytes, &mut report);
        (model, report)
    }

    #[test]
    fn a_plain_script_carries_its_tree_and_parameters() {
        let dir = tempfile::tempdir().unwrap();
        let path = script(dir.path(), "box.scad", "w = 12;\ncube([w, 4, 5]);\n");
        let (model, _) = convert(&path);
        let model = model.unwrap();
        let document = model.openscad.unwrap();
        assert_eq!(document.params.len(), 1);
        assert_eq!(document.tree.len(), 1);
        assert_eq!(model.name, "box");
    }

    #[test]
    fn includes_stay_inside_the_scripts_folder() {
        let dir = tempfile::tempdir().unwrap();
        script(
            dir.path(),
            "part.scad",
            "module peg() cylinder(h=4, r=1);\n",
        );
        let path = script(
            dir.path(),
            "main.scad",
            "include <part.scad>\ninclude <../outside.scad>\ninclude </etc/passwd>\npeg();\n",
        );
        let (model, report) = convert(&path);
        let document = model.unwrap().openscad.unwrap();
        assert_eq!(document.tree.len(), 1, "the included module is available");
        let codes: Vec<_> = report
            .losses()
            .iter()
            .filter_map(|loss| loss.code.as_deref())
            .collect();
        assert_eq!(
            codes
                .iter()
                .filter(|code| **code == INCLUDE_REFUSED)
                .count(),
            2,
            "{codes:?}"
        );
    }

    #[test]
    fn missing_include_and_use_name_the_file_and_line() {
        let dir = tempfile::tempdir().unwrap();
        for directive in ["include", "use"] {
            let path = script(
                dir.path(),
                "main.scad",
                &format!(
                    "// Synthetic missing dependency.\n\n{directive} <missing.scad>\ncube(2);\n"
                ),
            );
            let (model, _) = convert(&path);
            let error = model.err().unwrap().to_string();
            assert!(error.contains("missing.scad"), "{error}");
            assert!(error.contains("line 3,"), "{error}");
        }
    }

    #[test]
    fn a_link_out_of_the_folder_is_not_followed() {
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            script(outside.path(), "secret.scad", "cube(99);\n");
            let dir = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(
                outside.path().join("secret.scad"),
                dir.path().join("link.scad"),
            )
            .unwrap();
            let path = script(dir.path(), "main.scad", "include <link.scad>\nsphere(1);\n");
            let (model, report) = convert(&path);
            assert_eq!(model.unwrap().openscad.unwrap().tree.len(), 1);
            assert!(report
                .losses()
                .iter()
                .any(|loss| loss.code.as_deref() == Some(INCLUDE_REFUSED)));
        }
    }

    #[test]
    fn hostile_scripts_come_back_as_errors() {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in [
            (
                "recursion.scad",
                "module forever() { forever(); }\nforever();\n".to_owned(),
            ),
            (
                "loop.scad",
                "for (i = [0:1000000000]) cube(1);\n".to_owned(),
            ),
            (
                "nested.scad",
                format!(
                    "{}cube(1);{}",
                    "translate([1,0,0]) {".repeat(5000),
                    "}".repeat(5000)
                ),
            ),
            ("unclosed.scad", "cube([1,2,3\n".to_owned()),
        ] {
            let path = script(dir.path(), name, &text);
            let (model, _) = convert(&path);
            assert!(
                matches!(model, Err(Error::Decode(_))),
                "{name}: {:?}",
                model.map(|_| ())
            );
        }
    }

    // These scripts are synthetic and deliberately stop in unfinished statements.
    #[test]
    fn truncated_scripts_name_the_line_and_suggest_a_complete_file() {
        for (name, text, line) in [
            ("brace", "module peg() {\n  cube(2);\n", 3),
            ("string", "cube(2);\nlabel = \"unfinished", 2),
            ("call", "module peg(h) { cube(h); }\npeg(\n  h =", 3),
        ] {
            let mut report = Report::default();
            let result = read(Path::new("truncated.scad"), text.as_bytes(), &mut report);
            let Err(Error::Decode(message)) = result else {
                panic!("{name}: expected a readable decoding error");
            };
            assert!(
                message.contains(&format!("line {line},")),
                "{name}: {message}"
            );
            assert!(
                message.contains("file may be incomplete"),
                "{name}: {message}"
            );
            assert!(
                message.contains("save the complete script"),
                "{name}: {message}"
            );
            assert!(
                !message.to_ascii_lowercase().contains("invalid"),
                "{name}: {message}"
            );
            assert!(!message.contains("Eof"), "{name}: {message}");
        }
    }

    #[test]
    fn a_huge_file_and_a_binary_file_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let big = vec![b' '; MAX_SOURCE_BYTES + 1];
        let path = dir.path().join("big.scad");
        let mut report = Report::default();
        assert!(matches!(
            read(&path, &big, &mut report),
            Err(Error::TooLarge { .. })
        ));
        assert!(matches!(
            read(&path, b"\x00\x01\x02cube(1);", &mut report),
            Err(Error::Decode(_))
        ));
    }

    #[test]
    fn a_script_with_no_solid_is_an_empty_export() {
        let dir = tempfile::tempdir().unwrap();
        let path = script(dir.path(), "none.scad", "a = 1;\n");
        let (model, _) = convert(&path);
        assert!(matches!(model, Err(Error::EmptyExport(_))));
    }

    #[test]
    fn a_syntax_error_names_the_line_and_what_to_do() {
        let dir = tempfile::tempdir().unwrap();
        for (name, text, line, wanted) in [
            (
                "open.scad",
                "cube(1);\ncube([1,2,3\n",
                2,
                "is expected here",
            ),
            (
                "comment.scad",
                "cube(1);\n/* never closed\n",
                2,
                "never closed",
            ),
            (
                "string.scad",
                "a = 1;\nb = \"open;\ncube(1);\n",
                2,
                "never closed",
            ),
            (
                "unknown.scad",
                "cube(1);\nx = nothing_here(2);\ncube(x);\n",
                2,
                "not supported yet",
            ),
        ] {
            let path = script(dir.path(), name, text);
            let (model, _) = convert(&path);
            let message = model.map(|_| ()).unwrap_err().to_string();
            // The reader reports an unclosed bracket where it gives up: the line or the one after.
            let near = [line, line + 1]
                .iter()
                .any(|n| message.contains(&format!("line {n},")));
            assert!(near, "{name}: {message}");
            assert!(message.contains(wanted), "{name}: {message}");
            if name == "unknown.scad" {
                assert!(message.contains("STEP file"), "{name}: {message}");
            } else {
                assert!(
                    message.contains("file may be incomplete"),
                    "{name}: {message}"
                );
                assert!(
                    message.contains("save the complete script"),
                    "{name}: {message}"
                );
            }
            for banned in ["invalid", "corrupt"] {
                assert!(
                    !message.to_lowercase().contains(banned),
                    "{name}: {message}"
                );
            }
        }
    }

    #[test]
    fn a_missing_include_says_where_to_put_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = script(dir.path(), "main.scad", "include <gears.scad>\ncube(2);\n");
        let (model, report) = convert(&path);
        assert!(model.is_ok());
        let loss = report
            .losses()
            .iter()
            .find(|loss| loss.code.as_deref() == Some(LIBRARY_MISSING))
            .unwrap();
        assert!(loss.detail.contains("gears.scad"), "{}", loss.detail);
        assert!(loss.detail.contains("Copy it next to the script"));
        assert!(!loss.detail.to_lowercase().contains("invalid"));
    }

    #[test]
    fn an_unsupported_construct_says_not_supported_yet_with_its_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = script(
            dir.path(),
            "mink.scad",
            "cube(1);\nminkowski() { cube(2); sphere(1); }\n",
        );
        let (model, report) = convert(&path);
        assert!(model.is_ok());
        let loss = report
            .losses()
            .iter()
            .find(|loss| loss.code.as_deref() == Some("openscad/minkowski"))
            .unwrap();
        assert!(loss.detail.starts_with("line 2:"), "{}", loss.detail);
        assert!(loss.detail.contains("not supported yet"), "{}", loss.detail);
    }

    #[test]
    fn loss_codes_are_stable_words() {
        assert_eq!(loss_code("hull"), "openscad/hull");
        assert_eq!(loss_code("Minkowski sum"), "openscad/minkowski-sum");
        assert_eq!(loss_code("!"), "openscad/unsupported");
    }
}
