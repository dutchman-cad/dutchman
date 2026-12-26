//! OpenSCAD scripts (`.scad`), read by the clean-room `solidcraft-scad` crate.
//!
//! The reader evaluates a script into a neutral tree (primitives, transforms, booleans,
//! extrusions, patterns) with its top-level variables as parameters. This module owns the
//! limits it runs under and the one way it may touch the filesystem: `include <...>` and
//! `use <...>` read only files inside the script's own folder. The tree travels in
//! [`Model::openscad`]; the core knows nothing about what a writer makes of it.

use std::collections::{BTreeMap, BTreeSet};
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
    let last_line = text.trim_end().lines().count();
    let (result, skipped) = evaluate(text, root)?;
    let document = result.map_err(|error| {
        let cut_off = cut_off_message(&error.message, error.span.line >= last_line);
        let advice = if cut_off.is_some() {
            "Check that line and save the complete script from OpenSCAD, then convert it again."
        } else {
            "Fix that line, or export a STEP file from OpenSCAD and convert that."
        };
        let message = cut_off.unwrap_or_else(|| match error.message.as_str() {
            "recursion depth limit" => format!(
                "a function or module calls itself too many times; the reader allows at most {} nested calls and evaluations. Reduce the recursion and convert the script again",
                limits().recursion
            ),
            "invalid rotation axis" => "the rotation axis could not be read as a direction. Give `rotate` a list of three finite numbers".to_owned(),
            _ => error.message.trim_end_matches('.').to_owned(),
        });
        Error::Decode(format!(
            "OpenSCAD script, line {}, column {}: {message}. {advice}",
            error.span.line, error.span.column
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
            match (loss.span.line, loss.reason.trim_end_matches('.')) {
                (0, reason) => reason.to_owned(),
                (line, reason) => format!("line {line}: {reason}"),
            },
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

/// What to say when a script looks cut off: a block, string, or comment that never ends (the
/// reader names the line where it starts), or an error on the last line. `None` for a syntax error
/// in the middle, which keeps the reader's own message.
fn cut_off_message(message: &str, on_last_line: bool) -> Option<String> {
    if let Some(what) = message.strip_prefix("unterminated ") {
        return Some(format!(
            "the {what} that starts here never ends; the file may be incomplete"
        ));
    }
    (on_last_line && message.starts_with("expected "))
        .then(|| "the script stops here; the file may be incomplete".to_owned())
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
    includes.sources.insert(None, text.to_owned());
    let mut result = read_as_openscad(text, &mut includes);
    if let Ok(document) = &mut result {
        document
            .losses
            .extend(includes.left_out.iter().map(|name| ir::Loss {
                kind: "include left out".to_owned(),
                reason: format!("the script includes `{name}`, which was not read, and the file can hold solids and values that the design does not have"),
                span: solidcraft_scad::Span::default(),
            }));
    }
    let skipped = includes
        .skipped
        .iter()
        .map(|(name, code, detail)| {
            if *code != LIBRARY_MISSING {
                return (*code, detail.clone());
            }
            let mut locations = includes.sources.iter().flat_map(|(file, source)| {
                include_lines(source, name)
                    .into_iter()
                    .map(move |line| (file, line))
            });
            let first = locations.next();
            let detail = match (first, locations.next()) {
                (Some((file, line)), None) if line > 0 => match file {
                    Some(file) => format!("`{}`, line {line}: {detail}", file.display()),
                    None => format!("line {line}: {detail}"),
                },
                _ => detail.clone(),
            };
            (*code, detail)
        })
        .collect();
    (result, skipped)
}

/// Reads a script in the words of [`words`], and points at the script itself when that fails.
fn read_as_openscad(text: &str, includes: &mut Includes) -> solidcraft_scad::Result<ir::Document> {
    // What the reader cannot parse at all, it explains itself.
    solidcraft_scad::parser::parse(text, &limits())?;
    let mut way = words::Way::asking();
    let mut result = read_reworded(text, way, includes);
    while let Err(error) = &result {
        if way.minus == words::Minus::Asks && words::found_a_minus_list(&error.message) {
            way.minus = words::Minus::Multiplies;
        } else if !way.ranges && words::found_another_range(&error.message) {
            way.ranges = true;
        } else {
            break;
        }
        result = read_reworded(text, way, includes);
    }
    if includes.asked {
        // Nothing stopped at a question, so the script can be read without them.
        let stopped =
            matches!(&result, Err(error) if words::without_value(&error.message).is_some());
        if !stopped {
            let checked = result.is_ok();
            result = read_reworded(text, way.settled(), includes);
            if let (Ok(document), false) = (&mut result, checked) {
                document.losses.push(words::unchecked());
            }
        }
    }
    let mut error = match result {
        Ok(mut document) => {
            words::unmarked(&mut document, includes.spreads);
            return Ok(document);
        }
        Err(error) => error,
    };
    if let Some((name, message)) = words::without_value(&error.message) {
        let line = text
            .lines()
            .nth(error.span.line.saturating_sub(1))
            .unwrap_or_default();
        error.span.column = column_of(line, name);
        error.message = message;
        return Err(error);
    }
    includes.restart(way.settled());
    // Its place in the script as it was written.
    Err(solidcraft_scad::read(text, limits(), includes)
        .err()
        .unwrap_or(error))
}

fn read_reworded(
    text: &str,
    way: words::Way,
    includes: &mut Includes,
) -> solidcraft_scad::Result<ir::Document> {
    includes.restart(way);
    let reworded =
        words::reworded(text, false, includes).map_err(|message| solidcraft_scad::Error {
            span: solidcraft_scad::Span {
                line: 1,
                column: 1,
                ..Default::default()
            },
            message,
        })?;
    solidcraft_scad::read(&reworded, limits(), includes)
}

/// The column of a name in a line, or the first one.
fn column_of(line: &str, name: &str) -> usize {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    line.match_indices(name)
        .find(|(at, _)| {
            let (before, after) = (line.get(..*at), line.get(at.saturating_add(name.len())..));
            !before.is_some_and(|s| s.ends_with(word))
                && !after.is_some_and(|s| s.starts_with(word))
        })
        .and_then(|(at, _)| line.get(..at))
        .map_or(1, |before| before.chars().count().saturating_add(1))
}

/// The script in words the reader takes the way OpenSCAD does.
///
/// The reader hands over what a statement builds solid by solid, while OpenSCAD counts a module,
/// a loop, a `let`, a condition, and `children()` as one part each. It also gives a name without
/// a value no value and says nothing, and a shape then takes its default size. The changes here
/// say in the script itself what OpenSCAD does, and each keeps its line:
///
/// - A part of a `difference` or an `intersection` that can build several solids is put into a
///   `union()`. A part that builds nothing stays an empty part, except for an `if` whose
///   condition does not hold, an `echo`, and an `assert`: those are no part at all.
/// - `children(i)` and `$children` count the statements of the caller.
/// - An `include` that sets variables, or reads the script's, stands in the script itself.
/// - A variable set twice has its last value from the start, and a function that a variable
///   calls stands in front of it.
/// - A `linear_extrude` without a height has OpenSCAD's 100, and `-v` of a list is a list.
/// - A value of another kind or length than a shape wants stops the reading, as [`checks`] says.
/// - A module and its children see the special variables among its arguments.
/// - `PI` is its number, and any other name without a value stops the reading where it is used.
///
/// A script that needs none of this stays as it is.
mod words {
    use std::collections::{BTreeMap, BTreeSet};

    use solidcraft_scad::ir::{
        BooleanOp, Document, Facets, Loss, Node, Primitive2, Primitive3, Value,
    };
    use solidcraft_scad::lexer::{lex, Kind};
    use solidcraft_scad::parser::{
        parse, Argument, Expr, Expression as E, Statement, StatementKind as S,
    };

    use super::{limits, Includes, MAX_SOURCE_BYTES};

    mod checks;
    mod facets;
    pub(super) use checks::found_another_range;

    /// Stands in front of the path of a file read with `use`: only its modules and functions
    /// come along, and they do not see the script's variables.
    pub(super) const USED: &str = "dutchman_use/";
    /// A function that does not exist, so that the reader stops where it is called.
    const NO_VALUE: &str = "dutchman_no_value_";
    /// The same for a variable of a file read with `use`.
    const APART: &str = "dutchman_apart_";
    /// A module that does not exist: what can be no part at all, as a child of a module.
    const MAYBE: &str = "dutchman_maybe_part";
    /// The same around an `echo` or `assert` with children: one part, unless they are none.
    const SPOKEN: &str = "dutchman_spoken_part";
    /// Functions that do not exist, for what stops an extrusion.
    const NEWER: &str = "dutchman_newer_";
    const NO_HEIGHT: &str = "dutchman_no_height";
    /// The text an `assert` says inside each `rotate_extrude`, with the `$fn` there.
    const FEW_SIDED_TURN: &str = "dutchman_few_sided_turn";
    /// The same in front of `children()` where the module sets `$fn`, or with `true` where it
    /// sets another special variable.
    const SETTING: &str = "dutchman_setting";
    const SETTING_LOST: &str =
        "this module sets a special variable for its children, and Dutchman reads them without it";
    /// Below this `$fn` a circle is written as the polygon it is in OpenSCAD.
    const FEW_SIDES: f64 = 9.0;
    /// The reader's own modules whose children see the special variables among their arguments.
    const PASS_ON: [&str; 13] = [
        "color",
        "hull",
        "linear_extrude",
        "minkowski",
        "mirror",
        "multmatrix",
        "offset",
        "projection",
        "render",
        "resize",
        "rotate",
        "rotate_extrude",
        "scale",
    ];
    /// Arguments that newer releases of OpenSCAD use and 2021.01 ignores.
    const NEWER_ARGUMENTS: [(&str, &[&str]); 2] = [
        ("linear_extrude", &["h", "v"]),
        ("rotate_extrude", &["a", "start"]),
    ];
    const PI: &str = "3.141592653589793";
    /// The reader's own modules. Each builds one part.
    const SHAPES: [&str; 25] = [
        "circle",
        "color",
        "cube",
        "cylinder",
        "difference",
        "group",
        "hull",
        "import",
        "intersection",
        "linear_extrude",
        "minkowski",
        "mirror",
        "multmatrix",
        "offset",
        "polygon",
        "polyhedron",
        "projection",
        "render",
        "resize",
        "rotate",
        "rotate_extrude",
        "scale",
        "sphere",
        "square",
        "surface",
    ];
    const MORE_SHAPES: [&str; 3] = ["text", "translate", "union"];

    /// The same for a list with a minus in front of it.
    const MINUS_LIST: &str = "dutchman_minus_list";

    /// What becomes of a minus. For a list the reader gives no value, and whether something is a
    /// list shows only while reading.
    #[derive(Clone, Copy, Default, PartialEq, Eq)]
    pub(super) enum Minus {
        /// It stops the reader where a list follows.
        #[default]
        Asks,
        /// It stays: no list follows one.
        Stays,
        /// It is a product with -1, which the reader works out for lists too.
        Multiplies,
    }

    /// How a script is read this time.
    #[derive(Clone, Copy, Default)]
    pub(super) struct Way {
        pub(super) minus: Minus,
        /// Whether each range gets OpenSCAD's number of steps.
        pub(super) ranges: bool,
        /// Whether values that OpenSCAD takes differently stop the reader.
        pub(super) checks: bool,
    }

    impl Way {
        /// The first time, with every question.
        pub(super) fn asking() -> Self {
            Self {
                checks: true,
                ..Self::default()
            }
        }

        /// The last time, with the answers.
        pub(super) fn settled(self) -> Self {
            Self {
                minus: match self.minus {
                    Minus::Multiplies => Minus::Multiplies,
                    Minus::Asks | Minus::Stays => Minus::Stays,
                },
                checks: false,
                ..self
            }
        }
    }

    type Words<T> = Result<T, String>;

    fn too_large() -> String {
        "the script is too long once its included files are in place".to_owned()
    }

    /// A place in the text that is not where the reader said: our mistake, not the script's.
    fn misplaced() -> String {
        "Dutchman lost its place in the script while preparing it for the reader".to_owned()
    }

    fn tree(text: &str) -> Words<Vec<Statement>> {
        parse(text, &limits()).map_err(|error| error.message)
    }

    /// Changes to a text: what stands from the first to the second byte becomes the string.
    #[derive(Default)]
    struct Edits {
        list: Vec<(usize, usize, String)>,
        /// The bytes of all strings, those left out for being too many included.
        bytes: usize,
    }

    impl Edits {
        fn replace(&mut self, start: usize, end: usize, with: impl Into<String>) {
            let with = with.into();
            self.bytes = self.bytes.saturating_add(with.len());
            if self.fit().is_ok() {
                self.list.push((start, end, with));
            }
        }

        /// Whether the strings so far can still be part of a script.
        fn fit(&self) -> Words<()> {
            if self.bytes > MAX_SOURCE_BYTES {
                return Err(too_large());
            }
            Ok(())
        }

        fn insert(&mut self, at: usize, with: impl Into<String>) {
            self.replace(at, at, with);
        }

        /// The text with every change made. Of two insertions at one place the first one noted
        /// stands first.
        fn apply(mut self, text: &str) -> Words<String> {
            self.fit()?;
            self.list.sort_by_key(|(start, end, _)| (*start, *end));
            let mut out = String::with_capacity(text.len());
            let mut at = 0;
            for (start, end, with) in self.list {
                out.push_str(text.get(at..start).ok_or_else(misplaced)?);
                out.push_str(&with);
                at = end;
            }
            out.push_str(text.get(at..).ok_or_else(misplaced)?);
            if out.len() > MAX_SOURCE_BYTES {
                return Err(too_large());
            }
            Ok(out)
        }
    }

    fn slice(text: &str, start: usize, end: usize) -> Words<&str> {
        text.get(start..end).ok_or_else(misplaced)
    }

    /// A text on one line without its comments, so what follows it keeps its line number.
    fn one_line(text: &str) -> Words<String> {
        let tokens = lex(text, &limits()).map_err(|error| error.message)?;
        let mut out = String::with_capacity(text.len());
        for token in tokens {
            if !matches!(token.kind, Kind::Comment(_) | Kind::Eof) {
                out.push_str(slice(text, token.span.start, token.span.end)?);
                out.push(' ');
            }
        }
        Ok(out)
    }

    /// The expressions directly inside an expression.
    fn inside(e: &Expr) -> Vec<&Expr> {
        match &e.kind {
            E::Literal(_) | E::Name(_) => Vec::new(),
            E::Vector(items) => items.iter().collect(),
            E::Range(a, step, b) => {
                let mut all: Vec<&Expr> = vec![&**a];
                all.extend(step.as_deref());
                all.push(b);
                all
            }
            E::Unary(_, a) | E::Member(a, _) => vec![&**a],
            E::Binary(_, a, b) | E::Index(a, b) => vec![&**a, &**b],
            E::Ternary(a, b, c) => vec![&**a, &**b, &**c],
            E::Call(f, args) => {
                let mut all: Vec<&Expr> = vec![&**f];
                all.extend(args.iter().map(|a| &a.value));
                all
            }
            E::Function(args, body) | E::Comprehension(_, args, body) => {
                let mut all: Vec<&Expr> = args.iter().map(|a| &a.value).collect();
                all.push(body);
                all
            }
        }
    }

    /// The expressions a statement holds itself.
    fn expressions(s: &Statement) -> Vec<&Expr> {
        match &s.kind {
            S::Assignment(_, e) | S::If(e, _, _) => vec![e],
            S::Call(_, args, _) | S::Loop(_, args, _) | S::Definition { params: args, .. } => {
                args.iter().map(|a| &a.value).collect()
            }
            S::Function { params, body, .. } => {
                let mut all: Vec<&Expr> = params.iter().map(|a| &a.value).collect();
                all.push(body);
                all
            }
            S::Empty | S::Block(_) | S::Modifier(..) | S::Include { .. } => Vec::new(),
        }
    }

    /// The statements directly inside a statement.
    fn within(s: &Statement) -> Vec<&Statement> {
        match &s.kind {
            S::Block(list) => list.iter().collect(),
            S::Call(_, _, body)
            | S::Loop(_, _, body)
            | S::Modifier(_, body)
            | S::Definition { body, .. } => vec![&**body],
            S::If(_, yes, no) => {
                let mut all: Vec<&Statement> = vec![&**yes];
                all.extend(no.as_deref());
                all
            }
            S::Empty | S::Assignment(..) | S::Function { .. } | S::Include { .. } => Vec::new(),
        }
    }

    /// Every statement of a list, with everything nested in it.
    fn everywhere(list: &[Statement]) -> Vec<&Statement> {
        let mut all = Vec::new();
        let mut open: Vec<&Statement> = list.iter().rev().collect();
        while let Some(s) = open.pop() {
            all.push(s);
            open.extend(within(s).into_iter().rev());
        }
        all
    }

    /// Whether the parts of one group can stand among those of another in the reader's tree.
    /// A module, an `if`, and a loop are groups in OpenSCAD, and the reader lists their parts
    /// one by one.
    fn spreads(text: &str) -> Words<bool> {
        let several = |body: &Statement| parts(body).len() > 1;
        Ok(everywhere(&tree(text)?).iter().any(|s| match &s.kind {
            S::Definition { body, .. } => several(body),
            S::If(_, yes, no) => several(yes) || no.as_ref().is_some_and(|no| several(no)),
            S::Loop(kind, _, _) => kind != "intersection_for",
            S::Call(name, _, _) => name == "children",
            _ => false,
        }))
    }

    /// Every list of statements that is a scope of its own.
    fn scopes(list: &[Statement]) -> Vec<&[Statement]> {
        let mut all = vec![list];
        all.extend(everywhere(list).into_iter().filter_map(|s| match &s.kind {
            S::Block(inner) => Some(inner.as_slice()),
            _ => None,
        }));
        all
    }

    /// The names an expression reads, those of the functions it calls included.
    fn reads(e: &Expr, out: &mut BTreeSet<String>) {
        if let E::Name(name) = &e.kind {
            out.insert(name.clone());
        }
        for part in inside(e) {
            reads(part, out);
        }
    }

    /// The variables a list of statements sets in its own scope.
    fn assigned(list: &[Statement]) -> BTreeSet<String> {
        list.iter()
            .filter_map(|s| match &s.kind {
                S::Assignment(name, _) => Some(name.clone()),
                _ => None,
            })
            .collect()
    }

    /// The statements a call has as its children.
    fn parts(body: &Statement) -> &[Statement] {
        match &body.kind {
            S::Block(list) => list,
            _ => std::slice::from_ref(body),
        }
    }

    /// `text` as the reader gets it: the script itself, or a file it reads with `use`.
    pub(super) fn reworded(text: &str, used: bool, files: &mut Includes) -> Words<String> {
        files.facet_settings |= facets::sets_settings(text)?;
        let text = in_place(text, used, files, &mut Vec::new())?;
        files.facet_settings |= facets::sets_settings(&text)?;
        files.spreads |= spreads(&text)?;
        let text = settled(&text)?;
        let text = defined(&text)?;
        let text = checks::named(&text)?;
        let text = valued(&text, used)?;
        let text = checks::asked(&text, files)?;
        let text = checks::rotated(&text)?;
        let text = negated(&text, files)?;
        let text = grouped(&text)?;
        if files.facet_settings {
            facets::marked(&text)
        } else {
            Ok(text)
        }
    }

    /// The text with each included file that shares variables put where it is included. The
    /// reader keeps the variables of the two apart.
    fn in_place(
        text: &str,
        used: bool,
        files: &mut Includes,
        open: &mut Vec<String>,
    ) -> Words<String> {
        let list = tree(text)?;
        let mut edits = Edits::default();
        for s in everywhere(&list) {
            let S::Include { path, use_only } = &s.kind else {
                continue;
            };
            if *use_only {
                edits.replace(s.span.start, s.span.end, format!("use <{USED}{path}>"));
                continue;
            }
            // A file that includes itself stays, for the reader to refuse.
            if open.contains(path) || open.len() >= limits().include_depth {
                continue;
            }
            files.count_placed()?;
            files.used = used;
            let inner = files.load(path)?;
            open.push(path.clone());
            let inner = in_place(&inner, used, files, open)?;
            open.pop();
            let own = tree(&inner)?;
            let mut unknown = Edits::default();
            Scope::script(&inner).names(&own, &BTreeSet::new(), false, &mut unknown)?;
            // Of a file read with `use` the reader takes only what stands in it directly.
            if used || !assigned(&own).is_empty() || !unknown.list.is_empty() {
                edits.replace(s.span.start, s.span.end, one_line(&inner)?);
            }
        }
        edits.apply(text)
    }

    /// The text with the last value of a variable where it is first set, as OpenSCAD has it.
    fn settled(text: &str) -> Words<String> {
        let list = tree(text)?;
        let mut edits = Edits::default();
        for scope in scopes(&list) {
            let mut sets: BTreeMap<&str, Vec<(&Statement, &Expr)>> = BTreeMap::new();
            for s in scope {
                if let S::Assignment(name, e) = &s.kind {
                    sets.entry(name).or_default().push((s, e));
                }
            }
            for sets in sets.values() {
                let ([(_, first), later @ ..], Some((_, last))) = (sets.as_slice(), sets.last())
                else {
                    continue;
                };
                if later.is_empty() {
                    continue;
                }
                let lines = |taken: &str| "\n".repeat(taken.matches('\n').count());
                let mut value = one_line(slice(text, last.span.start, last.span.end)?)?;
                value.push_str(&lines(slice(text, first.span.start, first.span.end)?));
                edits.replace(first.span.start, first.span.end, value);
                for (s, _) in later {
                    let taken = slice(text, s.span.start, s.span.end)?;
                    edits.replace(s.span.start, s.span.end, lines(taken));
                }
            }
        }
        edits.apply(text)
    }

    /// The text with the functions of a scope given again in front of a variable that calls
    /// them, where the reader's own function is not there yet or does not see a variable yet.
    fn defined(text: &str) -> Words<String> {
        let list = tree(text)?;
        let mut edits = Edits::default();
        // Functions looked at, and the names they read.
        let mut looked = 0_usize;
        for scope in scopes(&list) {
            let mut functions: BTreeMap<&str, (usize, BTreeSet<String>)> = BTreeMap::new();
            let mut again: BTreeMap<&str, String> = BTreeMap::new();
            // Each variable is set once here: `settled` has seen to that.
            let mut set_at: BTreeMap<&str, usize> = BTreeMap::new();
            for (at, s) in scope.iter().enumerate() {
                match &s.kind {
                    S::Function { name, .. } => {
                        let mut read = BTreeSet::new();
                        expressions(s).into_iter().for_each(|e| reads(e, &mut read));
                        functions.insert(name, (at, read));
                        let own = slice(text, s.span.start, s.span.end)?;
                        again.insert(name, one_line(own)?);
                    }
                    S::Assignment(name, _) => {
                        set_at.insert(name, at);
                    }
                    _ => {}
                }
            }
            for (at, s) in scope.iter().enumerate() {
                let S::Assignment(_, e) = &s.kind else {
                    continue;
                };
                let mut open = BTreeSet::new();
                reads(e, &mut open);
                let mut open: Vec<&str> = open.iter().map(String::as_str).collect();
                let mut called = BTreeSet::new();
                let mut early = false;
                while let Some(name) = open.pop() {
                    let Some((name, (from, read))) = functions.get_key_value(name) else {
                        continue;
                    };
                    if !called.insert(*name) {
                        continue;
                    }
                    looked = looked.saturating_add(1 + read.len());
                    if looked > MAX_SOURCE_BYTES {
                        return Err(too_large());
                    }
                    early |= *from > at
                        || read.iter().any(|name| {
                            set_at
                                .get(name.as_str())
                                .is_some_and(|set| (*from..at).contains(set))
                        });
                    open.extend(read.iter().map(String::as_str));
                }
                if early {
                    for name in called {
                        if let Some(function) = again.get(name) {
                            edits.insert(s.span.start, function.as_str());
                        }
                    }
                    edits.fit()?;
                }
            }
        }
        edits.apply(text)
    }

    /// The text with `PI` as its number, and with a call that stops the reader for every other
    /// name that has no value where it is read.
    fn valued(text: &str, used: bool) -> Words<String> {
        let list = tree(text)?;
        let mut edits = Edits::default();
        let mut scope = Scope::script(text);
        if used {
            scope.apart = assigned(&list);
        }
        scope.names(&list, &BTreeSet::new(), used, &mut edits)?;
        edits.apply(text)
    }

    /// Looks for the names without a value.
    struct Scope<'a> {
        text: &'a str,
        /// The variables of a file read with `use`. OpenSCAD's modules see those of their own
        /// file; the reader does not hand them over.
        apart: BTreeSet<String>,
    }

    impl<'a> Scope<'a> {
        fn script(text: &'a str) -> Self {
            Self {
                text,
                apart: BTreeSet::new(),
            }
        }

        /// The statements of one scope, in which the names `outer` have a value. The variables
        /// that a file read with `use` sets itself (`apart`) have none.
        fn names(
            &self,
            list: &[Statement],
            outer: &BTreeSet<String>,
            apart: bool,
            edits: &mut Edits,
        ) -> Words<()> {
            let mut all = outer.clone();
            if !apart {
                all.extend(assigned(list));
            }
            // A function given again further down is there for the variables in between.
            let mut last: BTreeMap<&str, usize> = BTreeMap::new();
            for (at, s) in list.iter().enumerate() {
                if let S::Function { name, .. } = &s.kind {
                    last.insert(name, at);
                }
            }
            let mut so_far = outer.clone();
            for (at, s) in list.iter().enumerate() {
                match &s.kind {
                    // The reader does not even look at these.
                    S::Assignment(..) if apart => {}
                    S::Assignment(name, e) => {
                        self.expression(e, &so_far, edits)?;
                        so_far.insert(name.clone());
                    }
                    S::Function { name, params, body } => {
                        let known = match last.get(name.as_str()) {
                            Some(last) if *last > at => &so_far,
                            _ => &all,
                        };
                        let local = self.arguments(params, known, edits)?;
                        self.expression(body, &local, edits)?;
                    }
                    _ => self.statement(s, &all, edits)?,
                }
            }
            Ok(())
        }

        fn statement(
            &self,
            s: &Statement,
            known: &BTreeSet<String>,
            edits: &mut Edits,
        ) -> Words<()> {
            match &s.kind {
                S::Block(list) => return self.names(list, known, false, edits),
                S::Definition { params, body, .. } => {
                    let local = self.arguments(params, known, edits)?;
                    return self.statement(body, &local, edits);
                }
                S::Loop(_, args, body) => {
                    let local = self.arguments(args, known, edits)?;
                    return self.statement(body, &local, edits);
                }
                S::Call(name, args, _) if name == "echo" => {
                    for a in args {
                        self.asked(&a.value, known, edits)?;
                    }
                }
                _ => {
                    for e in expressions(s) {
                        self.expression(e, known, edits)?;
                    }
                }
            }
            for inner in within(s) {
                self.statement(inner, known, edits)?;
            }
            Ok(())
        }

        /// Checks the values of `args`, each with the names in front of it, and gives the names
        /// known behind them.
        fn arguments(
            &self,
            args: &[Argument],
            known: &BTreeSet<String>,
            edits: &mut Edits,
        ) -> Words<BTreeSet<String>> {
            let mut local = known.clone();
            for a in args {
                self.expression(&a.value, &local, edits)?;
                local.extend(a.name.clone());
            }
            Ok(local)
        }

        fn expression(&self, e: &Expr, known: &BTreeSet<String>, edits: &mut Edits) -> Words<()> {
            match &e.kind {
                E::Name(name) => return self.name(e, name, known, false, edits),
                E::Function(args, body) | E::Comprehension(_, args, body) => {
                    let local = self.arguments(args, known, edits)?;
                    return self.expression(body, &local, edits);
                }
                E::Call(f, args) => {
                    let asks = matches!(&f.kind, E::Name(name) if name.starts_with("is_"));
                    // The name of a function that is not there stops the reader by itself.
                    if !matches!(f.kind, E::Name(_)) {
                        self.expression(f, known, edits)?;
                    }
                    for a in args {
                        if asks {
                            self.asked(&a.value, known, edits)?;
                        } else {
                            self.expression(&a.value, known, edits)?;
                        }
                    }
                    return Ok(());
                }
                E::Binary(op, a, b) if op == "==" || op == "!=" => {
                    self.asked(a, known, edits)?;
                    return self.asked(b, known, edits);
                }
                _ => {}
            }
            for part in inside(e) {
                self.expression(part, known, edits)?;
            }
            Ok(())
        }

        /// An expression that may have no value: the script asks for that, or only prints it.
        fn asked(&self, e: &Expr, known: &BTreeSet<String>, edits: &mut Edits) -> Words<()> {
            match &e.kind {
                E::Name(name) => self.name(e, name, known, true, edits),
                _ => self.expression(e, known, edits),
            }
        }

        fn name(
            &self,
            e: &Expr,
            name: &str,
            known: &BTreeSet<String>,
            asked: bool,
            edits: &mut Edits,
        ) -> Words<()> {
            if known.contains(name) || matches!(name, "$fn" | "$fa" | "$fs" | "$children") {
                return Ok(());
            }
            let with = match name {
                _ if self.apart.contains(name) => format!("{APART}{name}()"),
                "PI" => PI.to_owned(),
                // As in a render of the finished shape.
                "$t" => format!("(is_undef({name}) ? 0 : {name})"),
                "$preview" => format!("(is_undef({name}) ? false : {name})"),
                // A module sees those of its caller, so this shows only while reading.
                _ if name.starts_with('$') && asked => return Ok(()),
                _ if name.starts_with('$') => {
                    format!("(is_undef({name}) ? {NO_VALUE}{name}() : {name})")
                }
                _ if asked => "undef".to_owned(),
                _ => format!("{NO_VALUE}{name}()"),
            };
            // The parentheses around a name belong to its text.
            let own = slice(self.text, e.span.start, e.span.end)?;
            let with = if own.starts_with('(') {
                format!("({with})")
            } else {
                with
            };
            edits.replace(e.span.start, e.span.end, with);
            Ok(())
        }
    }

    /// What the reader's message means when it stopped at a name without a value: the name, and
    /// what to say.
    pub(super) fn without_value(message: &str) -> Option<(&str, String)> {
        if let Some((_, name)) = message.split_once(NO_VALUE) {
            return Some((name, format!("`{name}` has no value here, so the size of what uses it is not known. Set it above that line, or copy the file that sets it next to the script")));
        }
        if message.contains(NO_HEIGHT) {
            return Some((
                "linear_extrude",
                "the height of this `linear_extrude` is not a number, so its size is not known"
                    .to_owned(),
            ));
        }
        if let Some((_, name)) = message.split_once(NEWER) {
            return Some((name, format!("releases of OpenSCAD differ on `{name}` here: 2021.01 ignores it, newer ones use it. Give the shape without `{name}`, for example with `height` or `angle`")));
        }
        if let Some(stopped) = checks::stopped(message) {
            return Some(stopped);
        }
        let (_, name) = message.split_once(APART)?;
        Some((name, format!("`{name}` is a variable of a file read with `use`, and Dutchman does not read those. Read the file with `include` instead")))
    }

    /// The text with each minus in front of more than a number as `files` says.
    fn negated(text: &str, files: &mut Includes) -> Words<String> {
        if files.way.minus == Minus::Stays {
            return Ok(text.to_owned());
        }
        let list = tree(text)?;
        let mut edits = Edits::default();
        let mut open: Vec<&Expr> = everywhere(&list)
            .into_iter()
            .flat_map(expressions)
            .collect();
        while let Some(e) = open.pop() {
            open.extend(inside(e));
            let E::Unary(sign, of) = &e.kind else {
                continue;
            };
            if sign != "-" || matches!(of.kind, E::Literal(_)) {
                continue;
            }
            // Parentheses and comments can stand in front of the sign.
            let from = e.span.start;
            let sign = lex(slice(text, from, of.span.start)?, &limits())
                .map_err(|error| error.message)?
                .into_iter()
                .find(|token| token.kind == Kind::Symbol("-".to_owned()))
                .ok_or_else(misplaced)?;
            let (start, end) = (from + sign.span.start, from + sign.span.end);
            if files.way.minus == Minus::Asks {
                let own = one_line(slice(text, of.span.start, of.span.end)?)?;
                edits.replace(start, end, format!("(is_list({own}) ? {MINUS_LIST}() : -"));
                files.asked = true;
            } else {
                edits.replace(start, end, "((-1)*");
            }
            edits.insert(of.span.end, ")");
        }
        edits.apply(text)
    }

    /// Whether the reader stopped at a list with a minus in front of it.
    pub(super) fn found_a_minus_list(message: &str) -> bool {
        message.contains(MINUS_LIST)
    }

    /// The text with each part of a shape as one part.
    fn grouped(text: &str) -> Words<String> {
        let list = tree(text)?;
        let all = everywhere(&list);
        let modules: BTreeSet<&str> = all
            .iter()
            .filter_map(|s| match &s.kind {
                S::Definition { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        let mut parts_of = Parts {
            modules,
            edits: Edits::default(),
            closed: Vec::new(),
        };
        for s in &all {
            if let S::Definition { params, body, .. } = &s.kind {
                parts_of.settings(params, body);
            }
        }
        for s in all {
            let S::Call(name, args, body) = &s.kind else {
                if let S::Loop(kind, _, body) = &s.kind {
                    if kind == "intersection_for" {
                        parts(body).iter().for_each(|s| parts_of.part(s));
                    }
                }
                continue;
            };
            parts_of.passed_on(s, name, args, text)?;
            if !parts_of.modules.contains(name.as_str()) {
                parts_of.extruded(s, name, args, body, text)?;
            }
            if name == "children" {
                parts_of.picked(s, args, text)?;
            } else if name == "echo" || name == "assert" {
                // Their children stand for themselves.
            } else if !parts_of.builds_one(name) {
                parts(body).iter().for_each(|s| parts_of.counted(s));
            } else if name == "intersection" {
                parts(body).iter().for_each(|s| parts_of.part(s));
            } else if name == "difference" {
                parts_of.first(parts(body));
            }
        }
        let mut braces: BTreeMap<usize, (String, usize)> = BTreeMap::new();
        for (at, last) in parts_of.closed {
            braces.entry(at).or_insert((last, 0)).1 += 1;
        }
        for (at, (last, count)) in braces {
            let end = at + last.len();
            parts_of
                .edits
                .replace(at, end, format!("{last}{}", " }".repeat(count)));
        }
        parts_of.edits.apply(text)
    }

    /// Whether what a call builds sees the special variables among its arguments. `own` is
    /// whether the script has a module of that name.
    fn passes_on(name: &str, own: bool) -> bool {
        own || !(SHAPES.contains(&name) || MORE_SHAPES.contains(&name))
            || name == "translate"
            || PASS_ON.contains(&name)
    }

    /// An `assert` that always holds, for what stands behind it: the reader notes its values.
    fn said(what: &str, value: &str) -> String {
        format!("assert(true, \"{what}\", {value}) ")
    }

    /// The loss of a script that is read, but not with the checks in it.
    pub(super) fn unchecked() -> Loss {
        Loss {
            kind: "unchecked".to_owned(),
            reason: "the script is too large or too deeply nested to check its values against what OpenSCAD takes".to_owned(),
            span: solidcraft_scad::Span::default(),
        }
    }

    struct Parts<'a> {
        modules: BTreeSet<&'a str>,
        edits: Edits,
        /// The last character of each statement that a brace is to close, once for each brace.
        closed: Vec<(usize, String)>,
    }

    impl Parts<'_> {
        /// Gives the special variables among the arguments of a call to all that it builds: a
        /// module and its children see them, and the reader looks only at the named parameters.
        fn passed_on(
            &mut self,
            s: &Statement,
            name: &str,
            args: &[Argument],
            text: &str,
        ) -> Words<()> {
            if !passes_on(name, self.modules.contains(name)) {
                return Ok(());
            }
            let mut given = Vec::new();
            for a in args {
                if let Some(name) = a.name.as_deref().filter(|name| name.starts_with('$')) {
                    let value = one_line(slice(text, a.value.span.start, a.value.span.end)?)?;
                    given.push(format!("{name} = {value}"));
                }
            }
            if !given.is_empty() {
                self.edits
                    .insert(s.span.start, format!("let ({}) ", given.join(", ")));
            }
            Ok(())
        }

        /// Marks the children of a module that sets a special variable: the reader has built
        /// them before the module runs, so they do not see it.
        fn settings(&mut self, params: &[Argument], body: &Statement) {
            let inside = everywhere(std::slice::from_ref(body));
            let mut set: BTreeSet<&str> = params.iter().filter_map(|a| a.name.as_deref()).collect();
            for s in &inside {
                match &s.kind {
                    S::Assignment(name, _) => {
                        set.insert(name);
                    }
                    S::Loop(_, args, _) | S::Call(_, args, _) => {
                        set.extend(args.iter().filter_map(|a| a.name.as_deref()));
                    }
                    _ => {}
                }
            }
            // These settings reach shapes built in the module itself. The reader has
            // already evaluated children supplied by the caller; keep that existing gap.
            set.retain(|name| name.starts_with('$') && !matches!(*name, "$fa" | "$fs"));
            let value = if set.iter().any(|name| *name != "$fn") {
                "true"
            } else if set.is_empty() {
                return;
            } else {
                "$fn"
            };
            for s in inside {
                if matches!(&s.kind, S::Call(name, _, _) if name == "children") {
                    self.edits.insert(s.span.start, said(SETTING, value));
                }
            }
        }

        /// Sees to an extrusion whose size OpenSCAD and the reader take differently.
        fn extruded(
            &mut self,
            s: &Statement,
            name: &str,
            args: &[Argument],
            body: &Statement,
            text: &str,
        ) -> Words<()> {
            for (extrusion, newer) in NEWER_ARGUMENTS {
                for a in args.iter().filter(|_| extrusion == name) {
                    if let Some(own) = a.name.as_deref().filter(|own| newer.contains(own)) {
                        let (start, end) = (a.value.span.start, a.value.span.end);
                        self.edits.replace(start, end, format!("{NEWER}{own}()"));
                        return Ok(());
                    }
                }
            }
            if name == "rotate_extrude" {
                self.edits
                    .insert(body.span.start, said(FEW_SIDED_TURN, "$fn"));
                return Ok(());
            }
            if name != "linear_extrude" {
                return Ok(());
            }
            let height = args
                .iter()
                .find(|a| a.name.as_deref() == Some("height"))
                .or_else(|| args.first().filter(|a| a.name.is_none()));
            let Some(height) = height else {
                // OpenSCAD extrudes by 100 where the script gives no height.
                let open = lex(slice(text, s.span.start, s.span.end)?, &limits())
                    .map_err(|error| error.message)?
                    .into_iter()
                    .find(|token| token.kind == Kind::Symbol("(".to_owned()))
                    .ok_or_else(misplaced)?;
                let comma = if args.is_empty() { "" } else { ", " };
                let at = s.span.start + open.span.end;
                self.edits.insert(at, format!("height = 100{comma}"));
                return Ok(());
            };
            if matches!(height.value.kind, E::Literal(Value::Number(_))) {
                return Ok(());
            }
            // The reader takes 1 for a height that is no number. The expression itself stays as
            // it is, for the parameter it may be.
            let (start, end) = (height.value.span.start, height.value.span.end);
            let own = one_line(slice(text, start, end)?)?;
            self.edits.insert(
                body.span.start,
                format!("{{ if (is_num(({own})) ? false : {NO_HEIGHT}()) {{}} "),
            );
            self.close(body, text)
        }

        /// A closing brace behind `s`, as part of its last character: an insertion there would
        /// also be in front of what comes next.
        fn close(&mut self, s: &Statement, text: &str) -> Words<()> {
            let last = s.span.end.saturating_sub(1);
            self.closed
                .push((last, slice(text, last, s.span.end)?.to_owned()));
            Ok(())
        }

        fn builds_one(&self, name: &str) -> bool {
            (SHAPES.contains(&name) || MORE_SHAPES.contains(&name)) && !self.modules.contains(name)
        }

        /// Groups the first part of a `difference`, and says whether `list` holds it for sure.
        fn first(&mut self, list: &[Statement]) -> bool {
            for s in list {
                let found = match &s.kind {
                    S::Block(inner) => self.first(inner),
                    S::Modifier(sign, inner) if sign == "#" || sign == "!" => {
                        self.first(std::slice::from_ref(inner))
                    }
                    _ => {
                        self.part(s);
                        match &s.kind {
                            S::Loop(..) | S::If(_, _, Some(_)) => true,
                            S::Call(name, args, _) => match name.as_str() {
                                "children" => args.is_empty(),
                                "echo" | "assert" => false,
                                _ => true,
                            },
                            _ => false,
                        }
                    }
                };
                if found {
                    return true;
                }
            }
            false
        }

        /// Makes `s` one part, where it can build several solids or none.
        fn part(&mut self, s: &Statement) {
            match &s.kind {
                S::Block(list) => list.iter().for_each(|s| self.part(s)),
                S::Modifier(sign, inner) if sign == "#" || sign == "!" => self.part(inner),
                S::If(_, yes, no) => {
                    self.group(yes);
                    if let Some(no) = no {
                        self.group(no);
                    }
                }
                S::Loop(kind, _, _) if kind != "intersection_for" => self.group(s),
                S::Call(name, args, body) => match name.as_str() {
                    "children" if args.is_empty() => self.group(s),
                    "children" => {}
                    "echo" | "assert" => {
                        if !matches!(body.kind, S::Empty) {
                            self.spoken(s, body);
                        }
                    }
                    _ if !self.builds_one(name) => self.group(s),
                    _ => {}
                },
                _ => {}
            }
        }

        fn group(&mut self, s: &Statement) {
            self.edits.insert(s.span.start, "union() ");
        }

        /// Makes `s` one child of a module, also when it builds nothing.
        fn counted(&mut self, s: &Statement) {
            match &s.kind {
                S::Block(list) => list.iter().for_each(|s| self.counted(s)),
                S::Modifier(sign, inner) if sign == "#" || sign == "!" => self.counted(inner),
                S::Modifier(sign, _) if sign == "%" => self.maybe(s),
                S::If(_, yes, no) => {
                    self.maybe(s);
                    self.group(yes);
                    if let Some(no) = no {
                        self.group(no);
                    }
                }
                S::Loop(kind, _, _) if kind != "intersection_for" => self.group(s),
                S::Call(name, args, body) => match name.as_str() {
                    "children" if args.is_empty() => self.group(s),
                    "children" => self.maybe(s),
                    "echo" | "assert" => {
                        self.maybe(s);
                        if !matches!(body.kind, S::Empty) {
                            self.spoken(s, body);
                        }
                    }
                    _ if !self.builds_one(name) => self.group(s),
                    _ => {}
                },
                _ => {}
            }
        }

        /// Makes an `echo` or `assert` one part where its children hold one, and none otherwise.
        fn spoken(&mut self, s: &Statement, body: &Statement) {
            self.edits.insert(s.span.start, format!("{SPOKEN}() "));
            let mut open: Vec<&Statement> = vec![body];
            while let Some(s) = open.pop() {
                match &s.kind {
                    S::Block(list) => open.extend(list),
                    // What shows only while editing is an empty part.
                    S::Modifier(sign, _) if sign == "%" => self.group(s),
                    _ => self.part(s),
                }
            }
        }

        fn maybe(&mut self, s: &Statement) {
            self.edits.insert(s.span.start, format!("{MAYBE}() "));
        }

        /// `children` with an argument: the reader takes a single number only, and a negative
        /// one as the first child.
        fn picked(&mut self, s: &Statement, args: &[Argument], text: &str) -> Words<()> {
            let Some(which) = args.first().map(|a| &a.value) else {
                return Ok(());
            };
            if matches!(which.kind, E::Literal(Value::Number(_))) {
                return Ok(());
            }
            let own = one_line(slice(text, which.span.start, which.span.end)?)?;
            // A list or a range makes one part of its children. A single child stays what it is,
            // which can be no part.
            self.edits.insert(
                s.span.start,
                format!("{{ if (is_list(({own}))) {{ union() for (dutchman_child = concat(({own}))) if (dutchman_child >= 0 && dutchman_child < $children) children(dutchman_child); }} else if (is_num(({own})) && ({own}) >= 0 && ({own}) < $children) "),
            );
            self.close(s, text)
        }
    }

    /// Takes the marks for what can be no part out of the tree again.
    pub(super) fn unmarked(document: &mut Document, spreads: bool) {
        document.params.retain(|p| p.name != facets::EXPLICIT);
        document
            .losses
            .retain(|loss| !matches!(loss.kind.as_str(), MAYBE | SPOKEN | "render" | "group"));
        let losses = &mut document.losses;
        // Children read with another `$fn` than the module gives them, though a round one.
        let mut round = Vec::new();
        document.diagnostics.retain(|said| {
            let few = |value: &str| {
                value == "true"
                    || value
                        .parse::<f64>()
                        .is_ok_and(|sides| sides > 0.0 && sides < FEW_SIDES)
            };
            let value = |mark: &str| {
                said.message
                    .strip_prefix("true, ")
                    .and_then(|rest| rest.strip_prefix(mark))
                    .and_then(|rest| rest.strip_prefix(", "))
            };
            let (matters, kind, reason) = if let Some(value) = value(FEW_SIDED_TURN) {
                (few(value), "few-sided rotate_extrude", "OpenSCAD turns this `rotate_extrude` in the few steps that `$fn` gives, and the design has a round one")
            } else if let Some(value) = value(SETTING) {
                if !few(value) {
                    round.push(said.span);
                }
                (few(value), "setting for children", SETTING_LOST)
            } else if said.kind == "arithmetic" {
                (true, "calculation", "a calculation here has no result (a division by zero, or lists that do not fit together), and OpenSCAD can go on with one")
            } else {
                return true;
            };
            if matters {
                losses.push(Loss {
                    kind: kind.to_owned(),
                    reason: reason.to_owned(),
                    span: said.span,
                });
            }
            false
        });
        let mut seen: Vec<(String, usize)> = Vec::new();
        document.losses.retain(|loss| {
            let place = (loss.kind.clone(), loss.span.line);
            let first = !seen.contains(&place);
            if first && seen.len() < 256 {
                seen.push(place);
            }
            first
        });
        unmark(&mut document.tree);
        let mut found = Few::default();
        document
            .tree
            .iter_mut()
            .for_each(|node| found.cornered(node));
        if found.any {
            document.losses.extend(round.into_iter().map(|span| Loss {
                kind: "setting for children".to_owned(),
                reason: SETTING_LOST.to_owned(),
                span,
            }));
        }
        found.tell(&mut document.losses);
        if mixed(&document.tree, false, false, spreads) {
            document.losses.push(Loss {
                kind: "flat and solid".to_owned(),
                reason: "the script puts flat shapes and solids into one group, and OpenSCAD keeps only the kind that comes first".to_owned(),
                span: solidcraft_scad::Span::default(),
            });
        }
    }

    /// Few sides from `$fn`, or from explicitly chosen `$fa` or `$fs` settings.
    fn few_sides(facets: &Facets, r: f64) -> Option<usize> {
        let n = match facets.fn_ {
            Value::Number(n) if n > 0.0 => n.max(3.0).floor(),
            _ => {
                // The rewriter wraps `$fa` in a one-item list only where the script sets
                // `$fa` or `$fs`. Plain reader defaults keep the existing exact curves.
                let Value::List(marked) = &facets.fa else {
                    return None;
                };
                let (Some(Value::Number(fa)), Value::Number(fs)) = (marked.first(), &facets.fs)
                else {
                    return None;
                };
                if !fa.is_finite() || !fs.is_finite() {
                    return None;
                }
                (360.0 / fa)
                    .min(r * std::f64::consts::TAU / fs)
                    .max(5.0)
                    .ceil()
            }
        };
        (n.is_finite() && n < FEW_SIDES).then_some(n as usize)
    }

    /// The circles with few sides: the first corner is on the X axis, at the radius.
    fn corners(r: f64, sides: usize) -> Primitive2 {
        let points = (0..sides)
            .map(|k| {
                let (sin, cos) = (std::f64::consts::TAU * k as f64 / sides as f64).sin_cos();
                let snap = |v: f64| if v.abs() < 1e-12 { 0.0 } else { r * v };
                Value::List(vec![Value::Number(snap(cos)), Value::Number(snap(sin))])
            })
            .collect();
        Primitive2::Polygon {
            points,
            paths: Vec::new(),
        }
    }

    /// Whether a shape is flat, or nothing for one that can be either.
    fn flat(node: &Node) -> Option<bool> {
        match node {
            Node::Primitive2 { .. } | Node::Projection { .. } => Some(true),
            Node::Primitive3 { .. } | Node::LinearExtrude { .. } | Node::RotateExtrude { .. } => {
                Some(false)
            }
            Node::Transform { child, .. }
            | Node::Color { child, .. }
            | Node::Pattern { child, .. } => flat(child),
            Node::Boolean { children, .. } | Node::Unsupported { children, .. } => {
                children.iter().find_map(flat)
            }
        }
    }

    /// Whether a group holds flat shapes and solids in a way that leaves something else in
    /// OpenSCAD: it keeps the kind of the first one. A flat shape between solids is left out
    /// on both sides, unless it can be the first one of a group whose parts stand in this list
    /// (`spreads`). Intersections and mixed profiles always need a warning.
    fn mixed(nodes: &[Node], profile: bool, all_count: bool, spreads: bool) -> bool {
        let kinds: Vec<bool> = nodes.iter().filter_map(flat).collect();
        let first_flat = kinds.iter().position(|flat| *flat);
        let last_solid = kinds.iter().rposition(|flat| !*flat);
        if let (Some(flat), Some(solid)) = (first_flat, last_solid) {
            if profile || all_count || flat == 0 || (spreads && flat < solid) {
                return true;
            }
        }
        nodes.iter().any(|node| match node {
            Node::Primitive2 { .. } | Node::Primitive3 { .. } => false,
            Node::Transform { child, .. }
            | Node::Color { child, .. }
            | Node::Pattern { child, .. } => {
                mixed(std::slice::from_ref(child), profile, false, spreads)
            }
            Node::Projection { child, .. } => {
                mixed(std::slice::from_ref(child), false, false, spreads)
            }
            Node::LinearExtrude { child2d: child, .. }
            | Node::RotateExtrude { child2d: child, .. } => {
                mixed(std::slice::from_ref(child), true, false, spreads)
            }
            Node::Boolean { op, children, .. } => {
                mixed(children, profile, *op == BooleanOp::Intersection, spreads)
            }
            Node::Unsupported { children, .. } => mixed(children, profile, false, spreads),
        })
    }

    /// What was found among shapes with few sides.
    #[derive(Default)]
    struct Few {
        /// Cones and spheres, which stay round: SolidCraft has no step for them.
        round: BTreeSet<&'static str>,
        /// Whether there was any.
        any: bool,
        /// Variables that a radius depends on, which the corners do not follow.
        fixed: BTreeSet<String>,
    }

    impl Few {
        /// Puts polygons where a circle has few sides.
        fn cornered(&mut self, node: &mut Node) {
            match node {
                Node::Transform { child, .. }
                | Node::Color { child, .. }
                | Node::Projection { child, .. }
                | Node::Pattern { child, .. }
                | Node::LinearExtrude { child2d: child, .. }
                | Node::RotateExtrude { child2d: child, .. } => return self.cornered(child),
                Node::Boolean { children, .. } | Node::Unsupported { children, .. } => {
                    children.iter_mut().for_each(|child| self.cornered(child));
                    return;
                }
                Node::Primitive3 { .. } | Node::Primitive2 { .. } => {}
            }
            match node {
                Node::Primitive2 {
                    sources,
                    shape: shape @ Primitive2::Circle { .. },
                    facets,
                } => {
                    let Primitive2::Circle { r } = &*shape else {
                        return;
                    };
                    let Some(sides) = few_sides(facets, *r) else {
                        return;
                    };
                    self.any = true;
                    if *r > 0.0 {
                        *shape = corners(*r, sides);
                        self.fix(std::mem::take(sources).into_values());
                    }
                }
                Node::Primitive3 {
                    sources,
                    shape,
                    facets,
                } => {
                    let r = match *shape {
                        Primitive3::Cylinder { r1, r2, .. } => r1.max(r2),
                        Primitive3::Sphere { r } => r,
                        _ => return,
                    };
                    let Some(sides) = few_sides(facets, r) else {
                        return;
                    };
                    self.any |= !matches!(
                        shape,
                        Primitive3::Cube { .. } | Primitive3::Polyhedron { .. }
                    );
                    match *shape {
                        Primitive3::Cylinder { h, r1, r2, center } if r1 == r2 && r1 > 0.0 => {
                            let mut sources = std::mem::take(sources);
                            let height = sources.remove("h");
                            self.fix(sources.into_values());
                            *node = Node::LinearExtrude {
                                sources: height
                                    .map(|h| ("height".to_owned(), h))
                                    .into_iter()
                                    .collect(),
                                height: h,
                                center,
                                twist: 0.0,
                                slices: 1,
                                scale: [1.0, 1.0],
                                child2d: Box::new(Node::Primitive2 {
                                    sources: BTreeMap::new(),
                                    shape: corners(r1, sides),
                                    facets: facets.clone(),
                                }),
                            };
                        }
                        Primitive3::Cylinder { .. } => {
                            self.round.insert("cone");
                        }
                        Primitive3::Sphere { .. } => {
                            self.round.insert("sphere");
                        }
                        Primitive3::Cube { .. } | Primitive3::Polyhedron { .. } => {}
                    }
                }
                _ => {}
            }
        }

        fn fix(&mut self, sources: impl Iterator<Item = solidcraft_scad::ir::ArgSource>) {
            self.fixed.extend(
                sources
                    .flat_map(|source| source.refs)
                    .filter(|name| name != facets::EXPLICIT),
            );
        }

        fn tell(self, losses: &mut Vec<Loss>) {
            let mut push = |kind: &str, reason: String| {
                losses.push(Loss {
                    kind: kind.to_owned(),
                    reason,
                    span: solidcraft_scad::Span::default(),
                });
            };
            for shape in self.round {
                push(
                    &format!("few-sided {shape}"),
                    format!(
                        "a {shape} with fewer than {FEW_SIDES} sides has flat sides in OpenSCAD, and the design has a round one"
                    ),
                );
            }
            if !self.fixed.is_empty() {
                let names: Vec<String> =
                    self.fixed.iter().map(|name| format!("`{name}`")).collect();
                push(
                    "parameter-expression",
                    format!(
                        "the corners of circles with fewer than {FEW_SIDES} sides are kept as numbers, so editing {} will not move them",
                        names.join(", ")
                    ),
                );
            }
        }
    }

    fn unmark(nodes: &mut Vec<Node>) {
        let mut kept = Vec::with_capacity(nodes.len());
        for mut node in nodes.drain(..) {
            match &mut node {
                Node::Transform { child, .. }
                | Node::Color { child, .. }
                | Node::Projection { child, .. }
                | Node::Pattern { child, .. }
                | Node::LinearExtrude { child2d: child, .. }
                | Node::RotateExtrude { child2d: child, .. } => unmark_one(child),
                Node::Boolean { children, .. } => unmark(children),
                Node::Unsupported { kind, children, .. } => {
                    unmark(children);
                    if kind == MAYBE || (kind == SPOKEN && children.len() < 2) {
                        kept.append(children);
                        continue;
                    }
                    // `render` and `group` build what is in them, as one part.
                    if matches!(kind.as_str(), SPOKEN | "render" | "group") {
                        kept.push(Node::Boolean {
                            sources: BTreeMap::new(),
                            op: BooleanOp::Union,
                            children: std::mem::take(children),
                        });
                        continue;
                    }
                }
                Node::Primitive3 { .. } | Node::Primitive2 { .. } => {}
            }
            kept.push(node);
        }
        *nodes = kept;
    }

    fn unmark_one(node: &mut Node) {
        let mut one = vec![std::mem::replace(node, none())];
        unmark(&mut one);
        *node = match (one.pop(), one.is_empty()) {
            (Some(only), true) => only,
            (Some(last), false) => {
                one.push(last);
                Node::Boolean {
                    sources: BTreeMap::new(),
                    op: BooleanOp::Union,
                    children: one,
                }
            }
            (None, _) => none(),
        };
    }

    fn none() -> Node {
        Node::Boolean {
            sources: BTreeMap::new(),
            op: BooleanOp::Union,
            children: Vec::new(),
        }
    }
}

/// Locate literal directives for diagnostics only; evaluation remains with the reader.
/// Stop after two matches: more than one possible caller is not a certain location.
/// Two zeroes mark syntax this diagnostic scanner cannot attribute confidently.
fn include_lines(source: &str, name: &str) -> Vec<usize> {
    let mut chars = source.chars().peekable();
    let mut line = 1usize;
    let mut matches = Vec::new();
    while let Some(c) = chars.next() {
        match c {
            '\n' => line = line.saturating_add(1),
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        line = line.saturating_add(1);
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                while let Some(c) = chars.next() {
                    if c == '\n' {
                        line = line.saturating_add(1);
                    }
                    if c == '*' && chars.peek() == Some(&'/') {
                        chars.next();
                        break;
                    }
                }
            }
            '"' => {
                while let Some(c) = chars.next() {
                    if c == '\n' {
                        line = line.saturating_add(1);
                    }
                    if c == '"' {
                        break;
                    }
                    if c == '\\' && chars.next() == Some('\n') {
                        line = line.saturating_add(1);
                    }
                }
            }
            c if c.is_alphabetic() || c == '_' || c == '$' => {
                let start_line = line;
                let mut word = String::from(c);
                while chars
                    .peek()
                    .is_some_and(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
                {
                    if let Some(c) = chars.next() {
                        word.push(c);
                    }
                }
                if word != "include" && word != "use" {
                    continue;
                }
                // Comments between the keyword and path are deliberately not guessed.
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    if chars.next() == Some('\n') {
                        line = line.saturating_add(1);
                    }
                }
                if chars.peek() != Some(&'<') {
                    return vec![0, 0];
                }
                chars.next();
                let mut path = String::new();
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == '\n' {
                        line = line.saturating_add(1);
                    }
                    if c == '>' {
                        closed = true;
                        break;
                    }
                    path.push(c);
                }
                if closed && path == name {
                    matches.push(start_line);
                    if matches.len() == 2 {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    matches
}

fn too_many_includes() -> String {
    format!("more than {MAX_INCLUDES} included files; Dutchman reads at most that many")
}

/// Reads included files, only from inside the script's folder.
struct Includes {
    root: Option<PathBuf>,
    reads: usize,
    /// How often the reader asked for a file, and how often one was put in place.
    resolved: usize,
    placed: usize,
    loaded: BTreeMap<String, String>,
    /// How this reading goes, and whether anything in it asked for the kind of a value.
    way: words::Way,
    asked: bool,
    /// Whether a source sets `$fa` or `$fs`, so defaults and explicit settings are marked apart.
    facet_settings: bool,
    /// Whether the parts of one group can stand among those of another in the reader's tree.
    spreads: bool,
    total: u64,
    /// Includes that were not read, each with its code and a plain sentence.
    skipped: Vec<(String, &'static str, String)>,
    /// Whether the file asked for is read with `use`, and the names of those left out that are
    /// not: such a file can hold solids and values, and not only modules.
    used: bool,
    left_out: BTreeSet<String>,
    sources: BTreeMap<Option<PathBuf>, String>,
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
            resolved: 0,
            placed: 0,
            loaded: BTreeMap::new(),
            way: words::Way::default(),
            asked: false,
            facet_settings: false,
            spreads: false,
            total: 0,
            skipped: Vec::new(),
            used: false,
            left_out: BTreeSet::new(),
            sources: BTreeMap::new(),
        }
    }

    /// Gets ready for another reading of the same files.
    fn restart(&mut self, way: words::Way) {
        self.resolved = 0;
        self.placed = 0;
        self.way = way;
    }

    /// Files that include each other several times add up faster than their number shows.
    fn count_placed(&mut self) -> Result<(), String> {
        self.placed += 1;
        if self.placed > 16 * MAX_INCLUDES {
            return Err(too_many_includes());
        }
        Ok(())
    }

    fn skip(&mut self, name: &str, code: &'static str, detail: String) -> Result<String, String> {
        if !self.used && self.left_out.len() < 64 {
            self.left_out.insert(name.to_owned());
        }
        if !self.skipped.iter().any(|(_, _, seen)| *seen == detail) && self.skipped.len() < 64 {
            self.skipped.push((name.to_owned(), code, detail));
        }
        // An empty file: the script goes on, and what it takes from the file is reported.
        Ok(String::new())
    }

    fn load(&mut self, name: &str) -> Result<String, String> {
        if name.is_empty() || name.contains(['\0', '\\', ':']) {
            return self.skip(
                name,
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
                name,
                INCLUDE_REFUSED,
                format!("`{name}` leaves the script's folder (absolute paths and `..` are not followed), so it was not read"),
            );
        }
        let Some(root) = self.root.clone() else {
            return self.skip(
                name,
                LIBRARY_MISSING,
                format!("`{name}` was not read: the script's folder cannot be opened"),
            );
        };
        if let Some(text) = self.loaded.get(name) {
            return Ok(text.clone());
        }
        if self.reads >= MAX_INCLUDES {
            return Err(too_many_includes());
        }
        let missing = |this: &mut Self| {
            this.skip(
                name,
                LIBRARY_MISSING,
                format!("`{name}` is not in the script's folder. Copy it next to the script to convert what it adds; the modules it defines are left out"),
            )
        };
        let Ok(found) = std::fs::canonicalize(root.join(relative)) else {
            return missing(self);
        };
        if !found.starts_with(&root) {
            return self.skip(
                name,
                INCLUDE_REFUSED,
                format!("`{name}` is a link that leaves the script's folder, so it was not read"),
            );
        }
        let Ok(file) = std::fs::File::open(&found) else {
            return missing(self);
        };
        let Ok(meta) = file.metadata() else {
            return missing(self);
        };
        if !meta.is_file() {
            return missing(self);
        }
        let mut bytes = Vec::new();
        if file
            .take(MAX_INCLUDE_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
        {
            return missing(self);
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
                name,
                LIBRARY_MISSING,
                format!("`{name}` is not a text file, so it was not read"),
            );
        }
        let text = String::from_utf8_lossy(strip_bom(&bytes)).into_owned();
        self.sources.insert(
            found.strip_prefix(&root).ok().map(Path::to_path_buf),
            text.clone(),
        );
        self.loaded.insert(name.to_owned(), text.clone());
        Ok(text)
    }
}

impl Resolver for Includes {
    fn resolve(&mut self, path: &str) -> Result<String, String> {
        if self.resolved >= MAX_INCLUDES {
            return Err(too_many_includes());
        }
        self.resolved += 1;
        let own = path.strip_prefix(words::USED);
        self.used = own.is_some();
        let text = self.load(own.unwrap_or(path))?;
        // A file that does not parse is left for the reader to refuse.
        if solidcraft_scad::parser::parse(&text, &limits()).is_err() {
            return Ok(text);
        }
        words::reworded(&text, own.is_some(), self)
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
            "include <part.scad>\nuse <MCAD/boxes.scad>\ninclude <../outside.scad>\ninclude </etc/passwd>\npeg();\n",
        );
        let (model, report) = convert(&path);
        let document = model.unwrap().openscad.unwrap();
        assert_eq!(document.tree.len(), 1, "the included module is available");
        let codes: Vec<_> = report
            .losses()
            .iter()
            .filter_map(|loss| loss.code.as_deref())
            .collect();
        assert!(codes.contains(&LIBRARY_MISSING), "{codes:?}");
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
    fn missing_include_and_use_name_the_directive_line() {
        for directive in ["include", "use"] {
            let dir = tempfile::tempdir().unwrap();
            let text = format!(
                "// include <gears.scad>\n/* use <gears.scad> */\nlabel = \"include <gears.scad>\";\n{directive} <gears.scad>\ncube(2);\n"
            );
            let path = script(dir.path(), "main.scad", &text);
            let (model, report) = convert(&path);
            assert_eq!(model.unwrap().openscad.unwrap().tree.len(), 1);
            let losses: Vec<_> = report
                .losses()
                .iter()
                .filter(|loss| loss.code.as_deref() == Some(LIBRARY_MISSING))
                .collect();
            assert_eq!(losses.len(), 1);
            assert!(
                losses[0].detail.starts_with("line 4: `gears.scad`"),
                "{:?}",
                losses[0].detail
            );
        }
    }

    #[test]
    fn commented_out_includes_do_not_report_missing_libraries() {
        let dir = tempfile::tempdir().unwrap();
        let path = script(
            dir.path(),
            "main.scad",
            "// include <gears.scad>\n/* use <gears.scad> */\ncube(2);\n",
        );
        let (model, report) = convert(&path);
        assert_eq!(model.unwrap().openscad.unwrap().tree.len(), 1);
        assert!(!report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some(LIBRARY_MISSING)));
    }

    #[test]
    fn nested_missing_include_names_its_source_file() {
        let dir = tempfile::tempdir().unwrap();
        script(
            dir.path(),
            "part.scad",
            "// synthetic library\ninclude <gears.scad>\nmodule peg() cube(2);\n",
        );
        let path = script(dir.path(), "main.scad", "include <part.scad>\npeg();\n");
        let (model, report) = convert(&path);
        assert_eq!(model.unwrap().openscad.unwrap().tree.len(), 1);
        let loss = report
            .losses()
            .iter()
            .find(|loss| loss.code.as_deref() == Some(LIBRARY_MISSING))
            .unwrap();
        assert!(
            loss.detail.starts_with("`part.scad`, line 2: `gears.scad`"),
            "{}",
            loss.detail
        );
    }

    #[test]
    fn diagnostic_locations_ignore_comments_strings_and_uncertain_callers() {
        assert_eq!(
            include_lines("// include <a>\n/* use <a> */\ns = \"use <a>\";", "a"),
            Vec::<usize>::new()
        );
        assert_eq!(
            include_lines("s = \"escaped \\\" include <a>\";\nuse <a>", "a"),
            vec![2]
        );
        assert_eq!(include_lines("include <a>\nuse <a>", "a"), vec![1, 2]);
        let (result, skipped) = run("include <a>\nuse <a>\ncube(2);", PathBuf::new());
        assert!(result.is_ok());
        assert!(skipped.iter().all(|(_, detail)| !detail.contains("line ")));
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

    /// Whether the solid of a node made of cubes, squares, moves, and patterns covers a point.
    fn covers(node: &ir::Node, [x, y, z]: [f64; 3]) -> bool {
        use ir::{BooleanOp, Node, Primitive2, Primitive3};
        // Where the point stood before the move `m`, a turn or a mirror of the axes included.
        let back = |m: &ir::Matrix, p: [f64; 3]| {
            let d = [p[0] - m[0][3], p[1] - m[1][3], p[2] - m[2][3]];
            [0, 1, 2].map(|j| (0..3).map(|i| m[i][j] * d[i]).sum::<f64>())
        };
        let within = |size: &[f64], at: &[f64], center: bool| {
            size.iter().zip(at).all(|(size, at)| {
                let at = if center { at + size / 2.0 } else { *at };
                at > 0.0 && at < *size
            })
        };
        let any = |nodes: &[Node], p| nodes.iter().any(|node| covers(node, p));
        let p = [x, y, z];
        match node {
            Node::Primitive3 {
                shape: Primitive3::Cube { size, center },
                ..
            } => within(size, &p, *center),
            Node::Primitive2 {
                shape: Primitive2::Square { size, center },
                ..
            } => within(size, &[x, y], *center),
            Node::LinearExtrude {
                height, child2d, ..
            } => z > 0.0 && z < *height && covers(child2d, p),
            Node::Transform { matrix, child, .. } => covers(child, back(matrix, p)),
            Node::Color { child, .. } => covers(child, p),
            Node::Pattern {
                count, step, child, ..
            } => {
                let mut p = p;
                (0..*count).any(|_| {
                    let found = covers(child, p);
                    p = back(step, p);
                    found
                })
            }
            Node::Boolean { op, children, .. } => match (op, children.split_first()) {
                (_, None) => false,
                (BooleanOp::Union, _) => any(children, p),
                (BooleanOp::Intersection, _) => children.iter().all(|node| covers(node, p)),
                (BooleanOp::Difference, Some((first, rest))) => covers(first, p) && !any(rest, p),
            },
            Node::Unsupported { children, .. } => any(children, p),
            other => panic!("not a node of these tests: {other:?}"),
        }
    }

    /// The volume a script builds, counted in cubes of 1 mm. All sizes in it are whole numbers.
    fn volume(files: &[(&str, &str)], text: &str) -> usize {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            script(dir.path(), name, text);
        }
        let (result, _) = run(text, dir.path().to_path_buf());
        let tree = result
            .unwrap_or_else(|error| panic!("{text}: {}", error.message))
            .tree;
        let mut cells = 0;
        for x in -2..72 {
            for y in -2..24 {
                for z in -2..24 {
                    let p = [x, y, z].map(|v| f64::from(v) + 0.5);
                    cells += usize::from(tree.iter().any(|node| covers(node, p)));
                }
            }
        }
        cells
    }

    /// Two cubes of 10 mm, 10 mm apart.
    const TWO: &str = "module two() { cube(10); translate([20, 0, 0]) cube(10); }\n";
    /// Two cubes for a module to take as they are.
    const PAIR: &str = "{ cube(10); translate([20, 0, 0]) cube(10); }";
    /// A bar of 2 x 2 mm along X through every cube of 10 mm. It takes 40 mm3 out of each.
    const BAR: &str = "translate([-1, 4, 4]) cube([80, 2, 2]);";

    /// The volumes here are worked out by hand, and OpenSCAD 2021.01 builds the same.
    #[test]
    fn a_difference_takes_from_everything_its_first_part_builds() {
        for (first, expected) in [
            ("two();", 1920),
            ("#two();", 1920),
            ("translate([5, 0, 0]) two();", 1920),
            ("color(\"red\") two();", 1920),
            ("render() two();", 1920),
            ("for (x = [0, 20, 50]) translate([x, 0, 0]) cube(10);", 2880),
            ("for (x = [0, 20]) translate([x, 0, 0]) cube(10);", 1920),
            (&format!("let (a = 10) {PAIR}"), 1920),
            (&format!("if (true) {PAIR}"), 1920),
            (&format!("if (false) cube(3); else {PAIR}"), 1920),
            // A block without a name is no part of its own: the second cube is taken away.
            (PAIR, 960),
        ] {
            let text = format!("{TWO}difference() {{ {first} {BAR} }}");
            assert_eq!(volume(&[], &text), expected, "{first}");
        }
        let text = format!(
            "{TWO}module four() {{ two(); translate([40, 0, 0]) two(); }}\ndifference() {{ four(); {BAR} }}"
        );
        assert_eq!(volume(&[], &text), 3840);
        let nested = format!(
            "{TWO}difference() {{ difference() {{ two(); {BAR} }} translate([-1, -1, 8]) cube([60, 20, 5]); }}"
        );
        assert_eq!(volume(&[], &nested), 2 * (800 - 40));
        let flat = "module r() { square(10); translate([20, 0]) square(10); }\nlinear_extrude(5) difference() { r(); translate([-1, 4]) square([60, 2]); }";
        assert_eq!(volume(&[], flat), 2 * 5 * 80);
        let library = [("lib.scad", TWO)];
        let used = format!("use <lib.scad>\ndifference() {{ two(); {BAR} }}");
        assert_eq!(volume(&library, &used), 1920);
    }

    #[test]
    fn a_first_part_that_builds_nothing_leaves_nothing_unless_it_is_no_part() {
        for (first, expected) in [
            // The next one is the first part.
            ("if (false) cube(20);", 875),
            ("#if (false) cube(20);", 875),
            ("echo(\"x\");", 875),
            ("echo(\"x\") {}", 875),
            ("echo(\"x\") { if (false) cube(3); }", 875),
            ("echo(\"x\") echo(\"y\");", 875),
            ("assert(true) { if (false) cube(3); }", 875),
            ("assert(true);", 875),
            ("module peg() { cube(2); }", 875),
            ("*cube(20);", 875),
            ("%cube(20);", 875),
            (";", 875),
            ("{}", 875),
            // An empty part, from which nothing can be taken.
            ("union() {}", 0),
            ("echo(\"x\") union() {}", 0),
            ("echo(\"x\") %cube(3);", 0),
            ("echo(\"x\") for (x = []) cube(20);", 0),
            ("let (a = 1) { if (false) cube(3); }", 0),
            ("for (x = []) cube(20);", 0),
            ("if (true) {}", 0),
            ("if (false) cube(20); else {}", 0),
            ("if (false) cube(20); else if (false) cube(20);", 0),
            ("if (true) if (false) cube(20);", 0),
            ("none();", 0),
        ] {
            let text = format!(
                "module none() {{ if (false) cube(5); }}\ndifference() {{ {first} cube(10); cube(5); }}"
            );
            assert_eq!(volume(&[], &text), expected, "{first}");
        }
    }

    #[test]
    fn an_intersection_takes_each_part_whole() {
        for (parts, expected) in [
            (format!("two(); {BAR}"), 80),
            (format!("{BAR} two();"), 80),
            (
                format!("for (x = [0, 20, 50]) translate([x, 0, 0]) cube(10); {BAR}"),
                120,
            ),
            ("cube(10); if (false) cube(5);".to_owned(), 1000),
            ("cube(10); none();".to_owned(), 0),
            ("echo(1); cube(10); cube(5);".to_owned(), 125),
        ] {
            let text = format!(
                "{TWO}module none() {{ if (false) cube(5); }}\nintersection() {{ {parts} }}"
            );
            assert_eq!(volume(&[], &text), expected, "{parts}");
        }
        for (rounds, expected) in [
            ("translate([x, 0, 0]) cube(10);", 5 * 10 * 10),
            ("translate([x, 0, 0]) two();", 2 * 5 * 10 * 10),
            // Every cube of every round.
            (
                "{ translate([x, 0, 0]) cube(4); translate([x + 20, 0, 0]) cube(4); }",
                0,
            ),
        ] {
            let text = format!("{TWO}intersection_for (x = [0, 2, 5]) {rounds}");
            assert_eq!(volume(&[], &text), expected, "{rounds}");
        }
    }

    #[test]
    fn children_are_the_statements_of_the_caller() {
        let count = "module n() { cube($children); }\n";
        for (children, expected) in [
            (
                "{ cube(1); if (false) cube(1); for (x = [0, 5, 9]) cube(x + 1); echo(1); }",
                4,
            ),
            ("{ two(); }", 1),
            ("{ { cube(1); cube(2); } cube(3); }", 3),
            ("{ *cube(1); %cube(2); cube(3); #cube(4); }", 3),
            ("{ a = 3; cube(a); ; }", 1),
            ("for (i = [0:2]) cube(i + 1);", 1),
        ] {
            let text = format!("{TWO}{count}n() {children}");
            assert_eq!(
                volume(&[], &text),
                expected * expected * expected,
                "{children}"
            );
        }
        for (which, expected) in [
            ("0", 1000),
            ("1", 2000),
            ("2", 27),
            ("$children - 1", 27),
            ("[1:2]", 2027),
            ("[0, 2]", 1027),
            ("[0, 9, -1]", 1000),
            // Neither is there, and neither stands for another one.
            ("9", 0),
            ("-1", 0),
        ] {
            let text = format!(
                "{TWO}module pick() {{ children({which}); }}\npick() {{ translate([40, 0, 0]) cube(10); two(); translate([55, 0, 0]) cube(3); }}"
            );
            assert_eq!(volume(&[], &text), expected, "{which}");
        }
        for (body, kids, expected) in [
            ("children();", format!("{PAIR} "), 1920),
            ("children(0);", "two();".to_owned(), 1920),
            ("children([0:1]);", PAIR.to_owned(), 1920),
            ("children(9); cube(10);", ";".to_owned(), 960),
            ("children(-1); cube(10);", "cube(3);".to_owned(), 960),
            ("children(); cube(10);", ";".to_owned(), 0),
            (
                "children(0); cube(10);",
                "if (false) cube(3);".to_owned(),
                960,
            ),
            ("children(0); cube(10);", "if (true) {}".to_owned(), 0),
        ] {
            let text =
                format!("{TWO}module cut() {{ difference() {{ {body} {BAR} }} }}\ncut() {kids}");
            assert_eq!(volume(&[], &text), expected, "{body} {kids}");
        }
        // What follows without a space, and an `else`, stay where they are.
        let text = format!(
            "module m(i) {{ if (i > 1) children(i);else children(0);children(i-1);}}\nm(1) {PAIR}"
        );
        assert_eq!(volume(&[], &text), 1000);
        let text =
            format!("module m(i) {{ if (i > 1) children(i-1);else children(i);}}\nm(1) {PAIR}");
        assert_eq!(volume(&[], &text), 1000);
        // Each child at its own height.
        let text = format!("{TWO}module stack() {{ for (i = [0:$children - 1]) translate([0, 0, i * 10]) children(i); }}\nstack() {{ cube(10); two(); }}");
        assert_eq!(volume(&[], &text), 3000);
    }

    /// The edge of the only cube a script builds.
    fn edge(text: &str) -> f64 {
        fn cube(node: &ir::Node) -> Option<f64> {
            match node {
                ir::Node::Primitive3 {
                    shape: ir::Primitive3::Cube { size, .. },
                    ..
                } => Some(size[0]),
                ir::Node::Boolean { children, .. } => children.iter().find_map(cube),
                _ => None,
            }
        }
        let (result, _) = run(text, PathBuf::new());
        result.unwrap().tree.iter().find_map(cube).unwrap()
    }

    #[test]
    fn pi_is_its_number_unless_the_script_sets_it() {
        let pi = std::f64::consts::PI;
        for (text, expected) in [
            ("cube(PI);", pi),
            ("cube((PI));", pi),
            ("side = 2 * PI;\ncube(side);", 2.0 * pi),
            (
                "function round_it(r) = 2 * PI * r;\ncube(round_it(3));",
                6.0 * pi,
            ),
            ("module m(a = PI) { cube(a); }\nm();", pi),
            ("cube([PI, 1][0]);", pi),
            ("PI = 4;\ncube(PI);", 4.0),
            ("module m(PI) { cube(PI); }\nm(6);", 6.0),
            ("module m(PI = 3) { cube(PI); }\nm(PI = 7);", 7.0),
            ("function f(PI) = PI;\ncube(f(2));", 2.0),
            ("cube(let (PI = 2) PI);", 2.0),
            ("cube(len(\"PI\")); // PI", 2.0),
        ] {
            assert!((edge(text) - expected).abs() < 1e-12, "{text}");
        }
    }

    #[test]
    fn a_name_without_a_value_stops_the_reading_where_it_is_used() {
        for text in [
            "cube(widht);",
            "cube((widht));",
            "cube([10, widht, 10]);",
            "cube(10 + widht);",
            "translate([widht, 0, 0]) cube(10);",
            "linear_extrude(widht) square(5);",
            "cylinder(h = 5, r = widht);",
            "a = widht;\ncube(a);",
            "a = widht;\nwidht = 3;\ncube(a);",
            "module m(a = widht) { cube(a); }\nm();",
            "module m() { widht = 3; }\nm();\ncube(widht);",
            "function f(x) = x * widht;\ncube(f(2));",
            "for (x = [0:widht]) cube(5);",
            "cube(widht ? 5 : 8);",
            "module m() { cube($widht); }\nm();",
        ] {
            let name = if text.contains('$') {
                "`$widht`"
            } else {
                "`widht`"
            };
            let error = run(text, PathBuf::new()).0.unwrap_err();
            assert!(error.message.starts_with(name), "{text}: {}", error.message);
            assert!(error.message.contains("has no value"), "{text}");
        }
        let error = run("cube(5);\n  cube([1, widht, 1]);", PathBuf::new())
            .0
            .unwrap_err();
        assert_eq!((error.span.line, error.span.column), (2, 12));
        let unknown = run("cube(nope(3));", PathBuf::new()).0.unwrap_err();
        assert_eq!(unknown.message, "unknown function nope");
        // The script asks whether there is a value, or never comes to that line.
        for (text, expected) in [
            ("cube(is_undef(widht) ? 5 : 8);", 5.0),
            ("cube(widht == undef ? 4 : 6);", 4.0),
            ("echo(widht);\ncube(2);", 2.0),
            ("cube(true ? 7 : widht);", 7.0),
            ("module never() { cube(widht); }\ncube(3);", 3.0),
            ("module m() { cube(q); }\nq = 4;\nm();", 4.0),
            ("module m() { cube(z); z = 6; }\nm();", 6.0),
            ("$size = 4;\nmodule m() { cube($size); }\nm();", 4.0),
            ("module m() { cube($size); }\nm($size = 4);", 4.0),
            ("cube($t + 2);", 2.0),
            ("cube($preview ? 2 : 3);", 3.0),
        ] {
            assert!((edge(text) - expected).abs() < 1e-12, "{text}");
        }
    }

    #[test]
    fn variables_have_the_values_openscad_gives_them() {
        let files = [
            ("sizes.scad", "wide = 4; // [1:9]\ntall = wide + 2;\n"),
            ("plate.scad", "module plate() { cube([wide, 2, 1]); }\n"),
            (
                "own.scad",
                "wide = 7;\nmodule plate() { cube([wide, 2, 1]); }\nmodule block() { side = 3; cube(side); }\n",
            ),
            (
                "ask.scad",
                "module ask() { cube(is_undef(wide) ? 2 : wide); }\n",
            ),
            ("both.scad", "include <sizes.scad>\ninclude <plate.scad>\n"),
        ];
        for (text, expected) in [
            ("a = 1;\nb = a + 1;\na = 5;\ncube([a, b, 1]);", 5 * 6),
            ("function f(x) = x * k;\nk = 3;\nw = f(2);\ncube(w);", 216),
            ("k = 3;\nw = f(2);\nfunction f(x) = x * k;\ncube(w);", 216),
            ("include <sizes.scad>\ncube([wide, 2, 3]);", 24),
            (
                "include <sizes.scad>\nwide = 9;\ncube([wide, tall, 1]);",
                9 * 11,
            ),
            ("wide = 5;\ninclude <plate.scad>\nplate();", 10),
            ("include <both.scad>\nplate();", 8),
            // Only the modules of this file come along, not its variables.
            ("wide = 3;\nuse <ask.scad>\nask();", 8),
            ("use <own.scad>\nblock();", 27),
        ] {
            assert_eq!(volume(&files, text), expected, "{text}");
        }
        let dir = tempfile::tempdir().unwrap();
        script(dir.path(), files[2].0, files[2].1);
        let error = run(
            "wide = 3;\nuse <own.scad>\nplate();",
            dir.path().to_path_buf(),
        )
        .0
        .unwrap_err();
        assert!(error
            .message
            .starts_with("`wide` is a variable of a file read with `use`"));
    }

    #[test]
    fn a_child_picked_by_a_calculation_is_the_child_itself() {
        for (first, expected) in [
            // No part: the 10 mm cube is the first one, and the bar goes through it.
            ("if (false) cube(3);", 960),
            ("%cube(3);", 960),
            ("echo(1);", 960),
            ("echo(1) {}", 960),
            // An empty part, or one that lies inside the 10 mm cube.
            ("cube(3);", 0),
            ("union() {}", 0),
            ("if (true) {}", 0),
        ] {
            let built = format!(
                "module cut(i = 0) {{ difference() {{ children(i); cube(10); {BAR} }} }}\ncut() {{ {first} cube(12); }}"
            );
            assert_eq!(volume(&[], &built), expected, "{first}");
            // A list makes one part of its children, also of none.
            let list = built.replace("cut(i = 0)", "cut(i = [0])");
            assert_eq!(volume(&[], &list), 0, "a list with {first}");
        }
        for (which, expected) in [
            ("i % 2 == 0 ? 0 : 1", 2250),
            ("i > 1 ? 1 : 0", 2250),
            ("i < 2 ? [0, 1] : []", 2000),
            ("i - 2", 1125),
        ] {
            let text = format!(
                "module m() {{ for (i = [0:3]) translate([15 * i, 0, 0]) children({which}); }}\nm() {{ cube(10); cube(5); }}"
            );
            assert_eq!(volume(&[], &text), expected, "{which}");
        }
    }

    #[test]
    fn an_extrusion_of_an_unclear_size_is_refused_by_name() {
        for (text, name) in [
            ("linear_extrude(h = 5) square(2);", "`h`"),
            (
                "linear_extrude(height = 5, v = [1, 0, 1]) square(2);",
                "`v`",
            ),
            (
                "rotate_extrude(angle = 90, start = 10) translate([5, 0]) square(2);",
                "`start`",
            ),
            (
                "x = undef;\nlinear_extrude(height = x) square(2);",
                "not a number",
            ),
            ("x = [5];\nlinear_extrude(x) square(2);", "not a number"),
        ] {
            let error = run(text, PathBuf::new()).0.unwrap_err();
            assert!(error.message.contains(name), "{text}: {}", error.message);
            assert!(!error.message.contains("dutchman_"), "{}", error.message);
            assert_eq!(error.span.line, text.lines().count(), "{text}");
        }
        // A module the script gives itself has its own arguments, and one it never calls has no say.
        for text in [
            "module linear_extrude(h) { cube(h); }\nlinear_extrude(h = 5);",
            "module old() { linear_extrude(h = 5) square(2); }\ncube(5);",
        ] {
            assert_eq!(volume(&[], text), 125, "{text}");
        }
        // Heights inside each other keep their braces and their expression.
        let text = "a = 3;\nlinear_extrude(a) projection() linear_extrude(a + 1) square(2);";
        let document = run(text, PathBuf::new()).0.unwrap();
        let [ir::Node::LinearExtrude {
            height, sources, ..
        }] = document.tree.as_slice()
        else {
            panic!("{:?}", document.tree)
        };
        assert_eq!(*height, 3.0);
        let source = sources.get("height").and_then(|v| v.param_expr.as_deref());
        assert_eq!(source, Some("a"));
    }

    /// The corners of the first polygon, and whether a report would name a shape as another one.
    fn read_ok(text: &str) -> ir::Document {
        run(text, PathBuf::new())
            .0
            .unwrap_or_else(|error| panic!("{text}: {}", error.message))
    }

    fn sides(text: &str) -> usize {
        fn found(node: &ir::Node) -> Option<usize> {
            match node {
                ir::Node::Primitive2 {
                    shape: ir::Primitive2::Polygon { points, .. },
                    ..
                } => Some(points.len()),
                ir::Node::Primitive2 { .. } | ir::Node::Primitive3 { .. } => None,
                ir::Node::Transform { child, .. }
                | ir::Node::Color { child, .. }
                | ir::Node::Projection { child, .. }
                | ir::Node::Pattern { child, .. }
                | ir::Node::LinearExtrude { child2d: child, .. }
                | ir::Node::RotateExtrude { child2d: child, .. } => found(child),
                ir::Node::Boolean { children, .. } | ir::Node::Unsupported { children, .. } => {
                    children.iter().find_map(found)
                }
            }
        }
        read_ok(text).tree.iter().find_map(found).unwrap_or(0)
    }

    /// The sides are those of OpenSCAD 2021.01.
    #[test]
    fn a_circle_with_a_small_fn_is_the_polygon_it_is_in_openscad() {
        for (text, count) in [
            (
                "$fn = 3;\nmodule m() cylinder(r = 5, h = 9);\nm($fn = $fn * 2);",
                6,
            ),
            ("cylinder(r = 5, h = 3, $fn = 6);", 6),
            ("cylinder(r = 5, h = 3, $fn = 2);", 3),
            ("cylinder(r = 5, h = 3, $fn = 6.5);", 6),
            ("cylinder(r = 5, h = 3, $fn = 8.5);", 8),
            ("cylinder(r = 5, h = 3, $fn = 8);", 8),
            ("cylinder(r = 5, h = 3, $fn = 9);", 0),
            ("cylinder(r = 5, h = 3, $fn = 0);", 0),
            ("cylinder(r = 5, h = 3);", 0),
            ("$fn = 6;\ncylinder(d = 5, h = 3, center = true);", 6),
            ("linear_extrude(2) circle(5, $fn = 4);", 4),
            ("linear_extrude(2, $fn = 5) circle(5);", 5),
            ("rotate(0, $fn = 6) cylinder(r = 4, h = 2);", 6),
            ("union($fn = 6) cylinder(r = 4, h = 2);", 0),
            ("module m() cylinder(r = 4, h = 2);\nm($fn = 6);", 6),
            (
                "module m() children();\nm($fn = 6) cylinder(r = 4, h = 2);",
                6,
            ),
            ("module m() { $fn = 6; cylinder(r = 4, h = 2); }\nm();", 6),
            ("for ($fn = [6]) cylinder(r = 4, h = 2);", 6),
        ] {
            assert_eq!(sides(text), count, "{text}");
        }
        let document = read_ok("w = 5;\ncylinder(r = w, h = w, $fn = 4, center = true);");
        let [ir::Node::LinearExtrude {
            height,
            center: true,
            sources,
            child2d,
            ..
        }] = document.tree.as_slice()
        else {
            panic!("{:?}", document.tree)
        };
        assert_eq!(*height, 5.0);
        assert!(sources.contains_key("height"));
        let ir::Node::Primitive2 {
            shape: ir::Primitive2::Polygon { points, .. },
            ..
        } = &**child2d
        else {
            panic!("{child2d:?}")
        };
        let at = |x: f64, y: f64| ir::Value::List(vec![ir::Value::Number(x), ir::Value::Number(y)]);
        assert_eq!(
            points,
            &[at(5.0, 0.0), at(0.0, 5.0), at(-5.0, 0.0), at(0.0, -5.0)]
        );
        assert!(document
            .losses
            .iter()
            .any(|loss| loss.reason.contains("`w`")));
    }

    #[test]
    fn openscad_explicit_fa_and_fs_choose_few_sides() {
        for (text, count) in [
            ("$fa=60; $fs=5; cylinder(r=5,h=10);", 6),
            ("cylinder(r=5,h=10,$fa=60,$fs=5);", 6),
            ("module m() { $fa=60; $fs=5; cylinder(r=5,h=10); } m();", 6),
            ("module m($fa=60,$fs=5) cylinder(r=5,h=10); m();", 6),
            ("module m() cylinder(r=5,h=10); m($fa=60,$fs=5);", 6),
            ("let($fa=60,$fs=5) linear_extrude(2) circle(5);", 6),
            ("for($fa=[60]) cylinder(r=5,h=10);", 6),
            ("cylinder(r=5,h=10,$fa=90);", 5),
            ("cylinder(r=5,h=10,$fs=5);", 7),
            ("cylinder(d=10,h=10,$fs=5);", 7),
            ("$fa=60; $fs=5; cylinder(r=5,h=10,$fn=4);", 4),
            ("$fa=60; $fs=5; cylinder(r=5,h=10,$fn=30);", 0),
            ("cylinder(r=1,h=10);", 0),
            ("cylinder(r=1,h=10,$fa=12,$fs=2);", 5),
            ("cylinder(r=5,h=10,$fa=5,$fs=0.1);", 0),
            (
                "$fa=60; module m() cylinder(r=5,h=10); cylinder(r=5,h=10);",
                6,
            ),
            (
                "module m() { $fa=60; cylinder(r=5,h=10); } cylinder(r=1,h=10);",
                0,
            ),
        ] {
            assert_eq!(sides(text), count, "{text}");
        }
    }

    #[test]
    fn openscad_zero_rotation_axis_keeps_the_shape_in_place() {
        for text in [
            "rotate(90,[0,0,0]) cube(3);",
            "rotate(v=[0,0,0],a=90) cube(3);",
            "module m(axis) rotate(90,axis) cube(3); m([0,0,0]);",
            "module m(axis) rotate(a=90,v=axis) cube(3); m([0,0,0]);",
        ] {
            let tree = read_ok(text).tree;
            let [ir::Node::Transform { matrix, .. }] = tree.as_slice() else {
                panic!("{text}: {tree:?}");
            };
            for (row, values) in matrix.iter().enumerate() {
                for (col, value) in values.iter().enumerate() {
                    assert_eq!(*value, if row == col { 1.0 } else { 0.0 }, "{text}");
                }
            }
        }
        // A vector of Euler angles still turns even if an unused axis is zero.
        let tree = read_ok("rotate([90,0,0], [0,0,0]) cube(3);").tree;
        let [ir::Node::Transform { matrix, .. }] = tree.as_slice() else {
            panic!()
        };
        assert!((matrix[1][2] + 1.0).abs() < 1e-12);
    }

    #[test]
    fn openscad_recursion_and_errors_after_rewrites_name_the_original_line() {
        let prefixes = [
            "",
            "values = [\n  3 :\n  1\n];\n\n",
            "for (i = [\n  0 :\n  0.1 :\n  0.3\n]) cube(1);\n\n",
            "values = [for (i = [\n  0 :\n  0.1 :\n  0.3\n]) i];\n\n",
        ];
        for prefix in prefixes {
            let document = read_ok(&format!("{prefix}\necho(\"location\");\nhull() cube(1);"));
            let echo_line = prefix.matches('\n').count() + 2;
            assert!(document
                .diagnostics
                .iter()
                .any(|d| d.kind == "echo" && d.span.line == echo_line));
            assert!(document
                .losses
                .iter()
                .any(|loss| loss.kind == "hull" && loss.span.line == echo_line + 1));
            for fault in [
                "cube(missing);\ncube(1);",
                "cube(search(1, [1]));\ncube(1);",
                "assert(false);\ncube(1);",
                "function f(x)=x>0?f(x-1):0;\ncube(f(100000)+3);",
            ] {
                let text = format!("{prefix}{fault}");
                let mut report = Report::default();
                let Err(Error::Decode(message)) =
                    read(Path::new("lines.scad"), text.as_bytes(), &mut report)
                else {
                    panic!("expected an error: {text}");
                };
                let line = prefix.lines().count() + 1;
                assert!(
                    message.contains(&format!("line {line},")),
                    "{text}: {message}"
                );
                if fault.starts_with("function") {
                    assert!(message.contains("calls itself too many times"), "{message}");
                    assert!(message.contains("128"), "{message}");
                }
            }
        }
    }

    #[test]
    fn a_shape_with_few_sides_that_stays_round_is_named() {
        for (text, kind) in [
            (
                "$fn = 6;\nmodule m() { $fn = 60; children(); }\nm() cylinder(r = 3, h = 2);",
                Some("setting for children"),
            ),
            ("square(5);\ncube(3);", Some("flat and solid")),
            (
                "module m() { square(5); cube(3); }\ncube(3);\nm();",
                Some("flat and solid"),
            ),
            (
                "difference() { square(5); cube(3); }",
                Some("flat and solid"),
            ),
            (
                "intersection() { cube(3); square(5); }",
                Some("flat and solid"),
            ),
            (
                "color(\"red\") circle(0);\ncube(3);",
                Some("flat and solid"),
            ),
            (
                "linear_extrude(2) union() { cube(3); square(5); }",
                Some("flat and solid"),
            ),
            ("cube(3);\nsquare(5);", None),
            ("cube(3); square(5); cube(2);", None),
            ("union() { cube(3); square(5); cube(2); }", None),
            ("module m() { cube(2); }\ncube(3); square(5); m();", None),
            (
                "cube(3);\nif (true) { square(5); cube(2); }",
                Some("flat and solid"),
            ),
            (
                "cube(3);\nfor (i = [0, 1]) if (i == 0) square(5); else cube(2);",
                Some("flat and solid"),
            ),
            (
                "module m() children();\ncube(3);\nm() { square(5); cube(2); }",
                Some("flat and solid"),
            ),
            ("difference() { cube(3); square(5); }", None),
            ("include <none.scad>\ncube(3);", Some("include left out")),
            ("include <../none.scad>\ncube(3);", Some("include left out")),
            ("use <none.scad>\ncube(3);", None),
            ("sphere(5, $fn = 6);", Some("few-sided sphere")),
            (
                "cylinder(r1 = 5, r2 = 0, h = 4, $fn = 4);",
                Some("few-sided cone"),
            ),
            (
                "rotate_extrude($fn = 6) translate([5, 0]) square(2);",
                Some("few-sided rotate_extrude"),
            ),
            (
                "$fn = 6;\nrotate_extrude() translate([5, 0]) square(2);",
                Some("few-sided rotate_extrude"),
            ),
            (
                "module m() { $fn = 6; children(); }\nm() cylinder(r = 3, h = 2);",
                Some("setting for children"),
            ),
            (
                "module m() { $w = 60; children(); }\n$w = 1;\nm() cube($w);",
                Some("setting for children"),
            ),
            (
                "module m() { $fn = 60; children(); }\nm() cylinder(r = 3, h = 2);",
                None,
            ),
            ("sphere(5, $fn = 60);", None),
            (
                "rotate_extrude($fn = 60) translate([5, 0]) square(2);",
                None,
            ),
            ("render() cube(2);", None),
            ("x = 1 / 0;\ncube(3);", Some("calculation")),
            ("x = [1, 2] + [3];\ncube(3);", Some("calculation")),
        ] {
            let document = read_ok(text);
            let kinds: Vec<&str> = document.losses.iter().map(|l| l.kind.as_str()).collect();
            assert_eq!(kinds, kind.into_iter().collect::<Vec<_>>(), "{text}");
            assert!(
                document.diagnostics.is_empty(),
                "{:?}",
                document.diagnostics
            );
        }
    }

    #[test]
    fn a_value_openscad_takes_differently_stops_the_reading_by_name() {
        for (text, name) in [
            ("$w = 2;\nfunction f() = $w;\nmodule m(r) { cube(r); }\nm($w = 5, r = f());", "`$w`"),
            ("$w = 2;\nfunction g() = $w;\nfunction f() = g() + 1;\nmodule m(r) { cube(r); }\nm($w = 5, r = f());", "`$w`"),
            ("$w = 2;\nfunction f() = $w;\nmodule m() { cube($w); }\nm($w = f());", "`$w`"),
            ("$w = 2;\nmodule m($w = 4) { cube($w); }\nm($w = $w);", "`$w`"),
            (
                "linear_extrude(center = true, 5) square(2);",
                "without a name",
            ),
            ("cube(str(-0) == \"0\" ? 2 : 1);", "`str`"),
            (
                "$w = 2;\nmodule m(r) { cube(r); }\nm($w = 5, r = $w);",
                "`$w`",
            ),
            (
                "$a = 2;\nmodule m() { cube($b); }\nm($a = 5, $b = $a);",
                "`$a`",
            ),
            (
                "$fn = 3;\nmodule m($fn = 5) { cylinder(r = 5, h = 9); }\nm($fn = $fn * 2);",
                "`$fn`",
            ),
            ("$w = 2;\ntranslate([$w, 0, 0], $w = 5) cube($w);", "`$w`"),
            ("$w = 1;\nfunction f() = $w;\ncube(f($w = 5));", "`$w`"),
            (
                "module m(a, b) cube(a);\nmodule m(b, a) cube(a);\nm(b = 5, 7);",
                "without a name",
            ),
            ("cube(4, 1);", "`center`"),
            (
                "c = \"yes\";\ncylinder(h = 3, r = 2, center = c);",
                "`center`",
            ),
            ("linear_extrude(5, true) square(2);", "without a name"),
            ("linear_extrude(5, height = 7) square(2);", "twice"),
            ("cube(size = 3, size = 5);", "twice"),
            ("cube([1, 2]);", "`size`"),
            ("s = [1, 2, 3, 4];\ncube(s);", "`size`"),
            ("s = [1, undef, 3];\ncube(s);", "`size`"),
            ("cylinder(h = \"5\", r = 2);", "`h`"),
            ("linear_extrude(2) circle(r = undef);", "`r`"),
            ("linear_extrude(2) square([1, 2, 3]);", "`size`"),
            ("translate(5) cube(3);", "`v`"),
            ("v = [1, 2, 3, 4];\nscale(v) cube(3);", "`v`"),
            ("rotate(90, 5) cube(3);", "`v`"),
            (
                "rotate_extrude(90) translate([5, 0]) square(2);",
                "without a name",
            ),
            (
                "rotate_extrude(angle = \"x\") translate([5, 0]) square(2);",
                "`angle`",
            ),
            (
                "multmatrix([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 2]]) cube(3);",
                "`m`",
            ),
            ("cube([1:3]);", "`size`"),
            ("for (x = \"abc\") cube(3);", "`for`"),
            ("cube(len([0:3]));", "`len`"),
            ("r = [0:3];\ncube(r[2]);", "range"),
            ("cube(search(2, [1, 2])[0]);", "`search`"),
            ("cube(log(2, 8));", "`log`"),
            ("cube(max(3, \"a\"));", "`max`"),
            ("cube(norm(3));", "`norm`"),
            ("cube(cross([1, 2], [3, 4]));", "`cross`"),
            ("a = \"a\";\nif (a < \"b\") cube(3);", "compares"),
            ("t = str(1 / 3);\nif (t == \"0.333333\") cube(3);", "`str`"),
            ("x = 3;\n{ x = 5; cube(x); }", "`x`"),
        ] {
            let Err(error) = run(text, PathBuf::new()).0 else {
                panic!("{text} was read")
            };
            assert!(error.message.contains(name), "{text}: {}", error.message);
            assert!(!error.message.contains("dutchman_"), "{}", error.message);
        }
    }

    #[test]
    fn a_negative_angle_of_a_turn_is_read() {
        for text in [
            "rotate_extrude(angle = -90) translate([5, 0]) square(2);",
            "a = -90;\nrotate_extrude(angle = a) translate([5, 0]) square(2);",
            "w = 45;\nrotate_extrude(angle = -2 * w) translate([5, 0]) square(2);",
        ] {
            let tree = run(text, PathBuf::new())
                .0
                .unwrap_or_else(|error| panic!("{text}: {}", error.message))
                .tree;
            let read = format!("{tree:?}");
            assert!(read.contains("angle: -90.0"), "{text}: {read}");
        }
    }

    #[test]
    fn a_value_that_fits_is_read_as_before() {
        for (text, volume_of_it) in [
            ("$w = 3;\nmodule m(r) { cube(r); }\nm($fa = $fa, $fs = $fs, $w = $w, r = $w);", 27),
            ("$w = 3;\nfunction f(x) = x + 1;\nmodule m(r) { cube(r); }\nm($w = 5, r = f(2));", 27),
            ("module cubes(size) { cube(size); }\nmodule m() { cubes($s); }\nm($s = max(2, 3));", 27),
            ("translate(0) cube(3);", 27),
            ("cube(str(0, 12, 0.5) == \"0120.5\" ? 3 : 1);", 27),
            ("s = [2, 3, 4];\ncube(s, false);", 24),
            ("s = 5;\ncube(s);", 125),
            ("v = [1, 2];\ntranslate(v) cube(3);", 27),
            // Only values without a name count for the place.
            ("cube(center = false, 3);", 27),
            ("module a(x = 2, y = 3) cube([x, y, 1]);\na(y = 5, 7);", 35),
            // OpenSCAD counts four steps here, and turns the second range around.
            ("for (i = [0:0.1:0.3]) translate([i * 20, 0, 0]) cube(1);", 4),
            ("for (i = [3:0]) translate([i * 5, 0, 0]) cube(1);", 4),
            ("n = 0;\nfor (i = [1:1:n]) translate([i * 5, 0, 0]) cube(1);\ncube(2);", 8),
            ("cube([for (i = [0:3]) let (j = i * 2) j][3]);", 216),
            ("cube(max([1, 2, 3]));", 27),
            ("a = \"b\";\necho(str(1 / 3), search(\"a\", \"abc\"));\nif (a == \"b\") cube(3);", 27),
            ("cube(\"\\x41\" == \"A\" ? 3 : 1);", 27),
            ("module old() { cube([1, 2]); }\ncube(3);", 27),
            ("module cube(size) { square_of(size); }\nmodule square_of(s) { linear_extrude(s[0]) square(s[0]); }\ncube([3]);", 27),
        ] {
            assert_eq!(volume(&[], text), volume_of_it, "{text}");
        }
        // The checks are gone from what is read in the end.
        let document = read_ok("w = 5;\ncube([w, w * 2, 3], center = w > 9);");
        let [ir::Node::Primitive3 { sources, .. }] = document.tree.as_slice() else {
            panic!("{:?}", document.tree)
        };
        let size = sources.get("size").and_then(|v| v.param_expr.as_deref());
        assert_eq!(size, Some("[w, w * 2, 3]"));
    }

    #[test]
    fn many_copies_of_a_function_stop_early() {
        let sum = "1 + ".repeat(20_000);
        let mut text: String = (0..20_000).map(|n| format!("a{n} = f(1);\n")).collect();
        text.push_str(&format!("function f(x) = {sum} x;\ncube(a1);"));
        let start = crate::time::Instant::now();
        let error = run(&text, PathBuf::new()).0.unwrap_err();
        assert!(!error.message.is_empty());
        assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
        // The same with functions in order, each calling the one before it.
        let mut text = "function f0(x) = x;\n".to_owned();
        for n in 1..8_000 {
            text.push_str(&format!("function f{n}(x) = f{}(x);\n", n - 1));
        }
        for n in 0..8_000 {
            text.push_str(&format!("a{n} = f7999(1);\n"));
        }
        let start = crate::time::Instant::now();
        assert!(run(&text, PathBuf::new()).0.is_err());
        assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
    }

    #[test]
    fn an_extrusion_without_a_height_is_100_high() {
        for (call, expected) in [
            ("linear_extrude()", 100.0),
            ("linear_extrude(center = true)", 100.0),
            ("linear_extrude /* ( */ (convexity = 2)", 100.0),
            ("linear_extrude(5)", 5.0),
            ("linear_extrude(center = false, height = 7)", 7.0),
        ] {
            let text = format!("{call} square(2);");
            let document = run(&text, PathBuf::new()).0.unwrap();
            let [ir::Node::LinearExtrude { height, .. }] = document.tree.as_slice() else {
                panic!("{:?}", document.tree)
            };
            assert_eq!(*height, expected, "{call}");
        }
    }

    #[test]
    fn a_minus_in_front_of_a_list_turns_it_around() {
        let place = |files: &[(&str, &str)], text: &str| {
            let dir = tempfile::tempdir().unwrap();
            for (name, text) in files {
                script(dir.path(), name, text);
            }
            let (result, _) = run(text, dir.path().to_path_buf());
            let document = result.unwrap_or_else(|error| panic!("{text}: {}", error.message));
            let [ir::Node::Transform {
                matrix, sources, ..
            }] = document.tree.as_slice()
            else {
                panic!("{:?}", document.tree)
            };
            let source = sources.get("v").and_then(|v| v.param_expr.clone());
            ([matrix[0][3], matrix[1][3], matrix[2][3]], source)
        };
        for text in [
            "v = [1, 2, 3];\ntranslate(-v) cube(2);",
            "translate(-[1, 2, 3]) cube(2);",
            "v = [1, 2, 3];\ntranslate((- /* - */ (v))) cube(2);",
            "v = [2, 4, 6];\ntranslate(-v / 2) cube(2);",
            "function back(a) = -a;\ntranslate(back([1, 2, 3])) cube(2);",
            "v = [-1, -2, -3];\ntranslate(-(-v)) cube(2);",
        ] {
            assert_eq!(place(&[], text).0, [-1.0, -2.0, -3.0], "{text}");
        }
        let library = [("back.scad", "function back(a) = -a;\n")];
        let used = "use <back.scad>\ntranslate(back([1, 2, 3])) cube(2);";
        assert_eq!(place(&library, used).0, [-1.0, -2.0, -3.0]);
        // A minus in front of numbers alone leaves the expression as the script has it.
        let (at, source) = place(&[], "h = 4;\ntranslate([-h, 0, -h / 2]) cube(2);");
        assert_eq!(at, [-4.0, 0.0, -2.0]);
        assert_eq!(source.as_deref(), Some("[-h, 0, -h / 2]"));
    }

    #[test]
    fn files_that_include_each_other_come_to_an_end() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..15 {
            let next = format!("include <{}.scad>\n", i + 1).repeat(3);
            script(dir.path(), &format!("{i}.scad"), &next);
        }
        script(dir.path(), "15.scad", "a = 1;\n");
        script(dir.path(), "self.scad", "include <self.scad>\nb = 1;\n");
        for name in ["0", "self"] {
            let text = format!("include <{name}.scad>\ncube(1);");
            assert!(run(&text, dir.path().to_path_buf()).0.is_err(), "{name}");
        }
    }

    #[test]
    fn a_script_that_needs_no_other_words_keeps_its_own() {
        for text in [
            "w = 12; // [5:20]\ncube([w, 4, 5]);\n",
            "difference() { cube(10); cylinder(h = 5, r = 2); }",
            "difference() { union() { cube(3); cube(4); } for (i = [0:2]) cube(i + 1); }",
            "module m(a) { translate([a, 0, 0]) children(0); }\nm(3) cube(2);",
        ] {
            let mut files = Includes::new(PathBuf::new());
            assert_eq!(words::reworded(text, false, &mut files).unwrap(), text);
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
            ("brace", "module peg() {\n  cube(2);\n", 1),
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
    fn a_syntax_error_in_the_middle_is_not_called_incomplete() {
        let mut report = Report::default();
        let text = "cube(2);\nsphere(3 4);\ncube(5);\ncube(6);\n";
        let Err(Error::Decode(message)) =
            read(Path::new("middle.scad"), text.as_bytes(), &mut report)
        else {
            panic!("expected a readable decoding error");
        };
        assert!(message.contains("line 2,"), "{message}");
        assert!(!message.contains("may be incomplete"), "{message}");
        assert!(message.contains("Fix that line"), "{message}");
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
    fn loss_codes_are_stable_words() {
        assert_eq!(loss_code("hull"), "openscad/hull");
        assert_eq!(loss_code("Minkowski sum"), "openscad/minkowski-sum");
        assert_eq!(loss_code("!"), "openscad/unsupported");
    }
}
