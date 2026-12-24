//! What VBA would refuse to compile in a macro, as far as its text tells: no macro runs here.
//! It checks the macros the other tests write, and every helper the writer can add.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    assemble, bodies, curves, datum, dome, edges, extrusion, faces, features, generate, splines,
};
use crate::{history, multi, paths, planes, relations, revolution};

/// VBA's limit for one line.
const MAX_LINE: usize = 1023;
/// VBA's limit for one procedure is 64 kB.
const MAX_PROCEDURE: usize = 64 * 1024;

/// Words and built-in names that need no declaration, and that nothing may be declared as.
const RESERVED: &str = "abs and any application array as asc ascw atn attribute boolean byref \
    byval byte call case choose chr chrw close const cos cstr currency date declare dim dir do \
    double each else elseif empty end enum eqv erase err error event exit false fix for \
    format freefile friend function get global gosub goto hex if iif imp implements in input instr \
    instrrev int integer is isarray isempty isnull lbound left len let like line lock long \
    loop lset me mid mod msgbox name new next not nothing null object on open option optional \
    or output paramarray preserve print private public put redim rem replace resume return right rset \
    seek select set sgn sin single split sqr static step stop str string sub tan then to trim true \
    type typeof ubound unlock until variant vbcrlf vblf vbexclamation vbinformation vbobjecterror \
    wend while with withevents write xor explicit";

fn reserved(word: &str) -> bool {
    RESERVED.split_whitespace().any(|known| known == word)
}

#[derive(Clone, Debug)]
struct Token {
    /// In lower case, as VBA compares names.
    text: String,
    /// Follows a period, so it names a member.
    member: bool,
}

/// A line as names and punctuation, without its comment, and with each string as a number.
fn tokens(line: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let mut chars = line.chars().peekable();
    let mut member = false;
    while let Some(c) = chars.next() {
        if c == '\'' {
            break;
        }
        if c.is_whitespace() {
            continue;
        }
        let mut text = String::new();
        if c == '"' {
            for next in chars.by_ref() {
                if next == '"' {
                    break;
                }
            }
            text.push('0');
        } else if c.is_alphanumeric() || c == '_' {
            text.push(c.to_ascii_lowercase());
            let number = c.is_ascii_digit();
            while let Some(&next) = chars.peek() {
                let more =
                    next.is_alphanumeric() || next == '_' || (number && matches!(next, '.' | '#'));
                if !more {
                    break;
                }
                text.push(next.to_ascii_lowercase());
                chars.next();
            }
        } else {
            text.push(c);
        }
        let period = text == ".";
        out.push(Token { text, member });
        member = period;
    }
    out
}

fn is_name(token: &Token) -> bool {
    !token.member
        && token
            .text
            .starts_with(|c: char| c.is_alphabetic() || c == '_')
}

/// The comma-separated parts of `tokens`, up to the parenthesis that closes what holds them.
fn arguments(tokens: &[Token]) -> Vec<Vec<Token>> {
    let mut out: Vec<Vec<Token>> = Vec::new();
    let mut part = Vec::new();
    let mut depth = 0_usize;
    for token in tokens {
        match token.text.as_str() {
            "(" => depth += 1,
            ")" if depth == 0 => break,
            ")" => depth -= 1,
            "," if depth == 0 => {
                out.push(std::mem::take(&mut part));
                continue;
            }
            _ => {}
        }
        part.push(token.clone());
    }
    if !part.is_empty() || !out.is_empty() {
        out.push(part);
    }
    out
}

/// The kind, name, and parameter names of a line that opens a procedure.
fn header(line: &[Token]) -> Option<(String, String, Vec<String>)> {
    let skip = usize::from(
        line.first()
            .is_some_and(|t| t.text == "private" || t.text == "public"),
    );
    let kind = line.get(skip)?.text.clone();
    if kind != "sub" && kind != "function" {
        return None;
    }
    let name = line.get(skip + 1)?.text.clone();
    let parameters = arguments(line.get(skip + 3..).unwrap_or_default())
        .iter()
        .filter_map(|part| {
            part.iter()
                .find(|t| !matches!(t.text.as_str(), "byval" | "byref" | "optional"))
                .map(|t| t.text.clone())
        })
        .collect();
    Some((kind, name, parameters))
}

#[derive(Default)]
struct Body {
    kind: String,
    name: String,
    locals: BTreeSet<String>,
    labels: BTreeSet<String>,
    used: Vec<(usize, String)>,
    blocks: Vec<&'static str>,
    size: usize,
}

/// Every complaint about `script`, with its line number.
pub(super) fn check(script: &str) -> Vec<String> {
    let mut found = Vec::new();
    let lines: Vec<Vec<Token>> = script.lines().map(tokens).collect();
    let mut procedures: BTreeMap<String, usize> = BTreeMap::new();
    for line in &lines {
        if let Some((_, name, parameters)) = header(line) {
            if procedures.insert(name.clone(), parameters.len()).is_some() {
                found.push(format!("{name} is defined twice"));
            }
        }
    }
    let mut module: BTreeSet<String> = BTreeSet::new();
    let mut body: Option<Body> = None;
    for (index, (line, raw)) in lines.iter().zip(script.lines()).enumerate() {
        let number = index + 1;
        if raw.chars().count() > MAX_LINE {
            found.push(format!("line {number} is too long"));
        }
        // The writer has no use for them, and this check reads one line at a time.
        if raw.trim_end().ends_with(" _") {
            found.push(format!("line {number} continues on the next"));
        }
        if let Some((kind, name, parameters)) = header(line) {
            if body.is_some() {
                found.push(format!("line {number} opens a procedure inside another"));
            }
            let mut opened = Body {
                kind,
                name,
                ..Body::default()
            };
            if opened.kind == "function" {
                opened.locals.insert(opened.name.clone());
            }
            for parameter in parameters {
                if reserved(&parameter) || !opened.locals.insert(parameter.clone()) {
                    found.push(format!("line {number} cannot declare {parameter}"));
                }
            }
            body = Some(opened);
            continue;
        }
        let words: Vec<&str> = line.iter().map(|t| t.text.as_str()).collect();
        let Some(open) = body.as_mut() else {
            match words.as_slice() {
                ["dim" | "const", name, ..] => {
                    if reserved(name)
                        || procedures.contains_key(*name)
                        || !module.insert((*name).to_owned())
                    {
                        found.push(format!("line {number} cannot declare {name}"));
                    }
                    if !procedures.is_empty() && lines[..index].iter().any(|l| header(l).is_some())
                    {
                        found.push(format!("line {number} declares after a procedure"));
                    }
                }
                [] | ["option", "explicit"] => {}
                _ => found.push(format!("line {number} is outside a procedure")),
            }
            continue;
        };
        open.size += raw.len() + 2;
        match words.as_slice() {
            [] => continue,
            ["end", kind @ ("sub" | "function")] => {
                if *kind != open.kind || !open.blocks.is_empty() {
                    found.push(format!(
                        "{} ends at line {number} with {:?} open",
                        open.name, open.blocks
                    ));
                }
                if open.size > MAX_PROCEDURE {
                    found.push(format!("{} is larger than 64 kB", open.name));
                }
                for (at, name) in &open.used {
                    if !(open.locals.contains(name)
                        || open.labels.contains(name)
                        || module.contains(name)
                        || procedures.contains_key(name)
                        || reserved(name))
                    {
                        found.push(format!(
                            "line {at}: {name} is not declared in {}",
                            open.name
                        ));
                    }
                }
                body = None;
                continue;
            }
            [label, ":"] => {
                open.labels.insert((*label).to_owned());
                continue;
            }
            ["dim", ..] => {
                for part in arguments(&line[1..]) {
                    let Some(name) = part.first() else { continue };
                    if reserved(&name.text) || !open.locals.insert(name.text.clone()) {
                        found.push(format!("line {number} cannot declare {}", name.text));
                    }
                }
                continue;
            }
            ["if", .., "then"] => open.blocks.push("if"),
            ["for", ..] => open.blocks.push("for"),
            ["do", ..] => open.blocks.push("do"),
            ["end", "if"] => close(open, "if", number, &mut found),
            ["next", ..] => close(open, "for", number, &mut found),
            ["loop", ..] => close(open, "do", number, &mut found),
            ["else" | "elseif", ..] if open.blocks.last() != Some(&"if") => {
                found.push(format!("line {number} has an Else without an If"));
            }
            _ => {}
        }
        for (at, token) in line.iter().enumerate() {
            if !is_name(token) {
                continue;
            }
            open.used.push((number, token.text.clone()));
            let Some(&wanted) = procedures.get(&token.text) else {
                continue;
            };
            if open.locals.contains(&token.text) {
                continue;
            }
            let next = line.get(at + 1).map(|t| t.text.as_str());
            let starts = at == 0 || matches!(line[at - 1].text.as_str(), "then" | "else");
            let given = if next == Some("(") {
                Some(arguments(&line[at + 2..]).len())
            } else if starts && next != Some("=") {
                Some(arguments(&line[at + 1..]).len())
            } else {
                None
            };
            if given.is_some_and(|given| given != wanted) {
                found.push(format!(
                    "line {number}: {} takes {wanted} arguments",
                    token.text
                ));
            }
        }
    }
    if body.is_some() {
        found.push("the last procedure does not end".to_owned());
    }
    found
}

fn close(body: &mut Body, block: &str, number: usize, found: &mut Vec<String>) {
    if body.blocks.pop() != Some(block) {
        found.push(format!("line {number} closes a {block} that is not open"));
    }
}

#[test]
fn the_check_finds_what_vba_refuses() {
    for (broken, complaint) in [
        ("Sub main()\n    X = 1\nEnd Sub\n", "not declared"),
        (
            "Sub main()\n    Dim A As Long\n    Dim a As Long\nEnd Sub\n",
            "cannot declare",
        ),
        (
            "Sub main()\n    Dim Step As Long\nEnd Sub\n",
            "cannot declare",
        ),
        ("Sub main()\n    If True Then\nEnd Sub\n", "open"),
        ("Sub main()\n    Next\nEnd Sub\n", "not open"),
        (
            "Sub One(ByVal A As Long)\nEnd Sub\nSub main()\n    One 1, 2\nEnd Sub\n",
            "takes 1 arguments",
        ),
    ] {
        let found = check(broken);
        assert!(
            found.iter().any(|line| line.contains(complaint)),
            "{broken}: {found:?}"
        );
    }
    let sound = "Option Explicit\nDim M As Long\nPrivate Function F(ByVal A As String) As Long\n    If A = \"x, y\" Then F = M ' not Next\nEnd Function\nSub main()\n    Dim R As Long\n    R = F(\"a\")\nEnd Sub\n";
    assert_eq!(check(sound), Vec::<String>::new());
}

/// Every helper at once, under every module variable any of them reads.
#[test]
fn every_helper_compiles_beside_the_others() {
    let mut script = String::from("Option Explicit\n");
    for name in [
        "swApp",
        "Part",
        "Made(0 To 9)",
        "Axes(0 To 1)",
        "DrillSide",
        "Turned",
        "Flips(0 To 9)",
        "Segs()",
        "Pts()",
        "InputDims",
        "WantX()",
        "WantY()",
        "Rhs",
        "Dropped",
        "LastName",
        "Tools()",
        "AxisBackwards(0 To 2)",
        "StepFile",
        "StepName",
        "StepTitle",
        "StopReason",
        "DesignName",
        "ResultSteps",
        "Rebuilt",
        "EXPECTED_VOLUME",
        "EXPECTED_AREA",
        "EXPECTED_LOW_X",
        "EXPECTED_LOW_Y",
        "EXPECTED_LOW_Z",
        "EXPECTED_HIGH_X",
        "EXPECTED_HIGH_Y",
        "EXPECTED_HIGH_Z",
        "VOLUME_TOLERANCE",
        "BOX_TOLERANCE_MM",
        "SKIPPED_CONSTRAINTS",
        "EXPECTED_BODIES",
        "Scope()",
        "ScopeCount",
        "PickIn",
        "Held",
        "HeldCount",
        "Order",
        "PoleX()",
        "PoleY()",
        "PoleW()",
        "LastBezier",
        "FlatFace",
        "FaceSide",
        "SCRIPT_ID",
    ] {
        script.push_str(&format!("Dim {name}\n"));
    }
    for helper in [
        generate::PRELUDE,
        generate::CUT_PRELUDE,
        generate::EXTRUDE_ENDS_PRELUDE,
        generate::CUT_ENDS_PRELUDE,
        generate::PLANES_PRELUDE,
        generate::REVOLVE_PRELUDE,
        extrusion::SHAPED_PRELUDE,
        extrusion::FLAT_PRELUDE,
        faces::REPLACE_PRELUDE,
        revolution::TURN_PRELUDE,
        planes::PRELUDE,
        datum::PLANE_STEP_PRELUDE,
        datum::START_FACE_PRELUDE,
        curves::ELLIPSE_PRELUDE,
        curves::ELLIPSE_AT_PRELUDE,
        splines::BEZIER_PRELUDE,
        splines::BEZIER_AT_PRELUDE,
        relations::PRELUDE,
        relations::EQUATIONS_PRELUDE,
        features::PRELUDE,
        features::PICK_PRELUDE,
        features::DISTANCE_PRELUDE,
        features::ON_FACE_PRELUDE,
        features::ENTRY_PRELUDE,
        features::SIDE_PRELUDE,
        features::FILLET_PRELUDE,
        features::CHAMFER_PRELUDE,
        edges::CHAMFER_PRELUDE,
        paths::SWEEP_PRELUDE,
        paths::LOFT_PRELUDE,
        paths::TWIST_PRELUDE,
        paths::TIP_PRELUDE,
        paths::DOT_PRELUDE,
        paths::DOT_AT_PRELUDE,
        paths::COIL_PRELUDE,
        bodies::PRELUDE,
        faces::COMMON_PRELUDE,
        faces::SPLIT_FACE_PRELUDE,
        faces::FACE_OUTLINE_PRELUDE,
        features::SHELL_PRELUDE,
        features::DRAFT_PRELUDE,
        features::COMBINE_PRELUDE,
        features::NAME_BODY_PRELUDE,
        features::AXIS_PRELUDE,
        features::LINEAR_PRELUDE,
        features::CIRCULAR_PRELUDE,
        features::MIRROR_PRELUDE,
        features::PLANE_PICK_PRELUDE,
        features::ORIGIN_PICK_PRELUDE,
        history::MEASURE_PRELUDE,
        history::IMPORT_PRELUDE,
        bodies::SCALE_PRELUDE,
        bodies::REMOVE_PRELUDE,
        history::PRELUDE,
        multi::SCOPE_PRELUDE,
        multi::KEEP_NAMES_PRELUDE,
        multi::COMMON_WITH_PRELUDE,
        dome::PRELUDE,
    ] {
        script.push_str(helper);
    }
    let limited = multi::picking_in(features::PICK_PRELUDE);
    assert!(limited.contains("Count > 1 And Named = 1"));
    script = script.replacen(features::PICK_PRELUDE, &limited, 1);
    // Every feature call that takes bodies is limited to them.
    let scoped = multi::scoped(&script);
    assert_eq!(scoped.matches("\n    SelectScope\n").count(), 11);
    assert!(!scoped.contains("Merge, True, True"));
    assert!(!scoped.contains("True, True, False, False, False, 0, 0, False)"));
    script = multi::scoped(&script);
    script.push_str("\nPrivate Sub StepRows()\nEnd Sub\n");
    script.push_str(&history::closing(
        Some(&assemble::Original {
            step_file: "part-original.step",
        }),
        2,
    ));
    let probe = edges::finished_probe("part-finished.step");
    for finished in [probe.as_str(), edges::NO_PROBE_PRELUDE] {
        assert_eq!(check(&format!("{script}{finished}")), Vec::<String>::new());
    }
}
