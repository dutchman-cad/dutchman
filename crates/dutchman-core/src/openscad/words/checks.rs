//! What OpenSCAD 2021.01 does with a value of another kind or length than a shape wants, and
//! with functions that the reader works out differently.
//!
//! The reader takes such a value its own way and says nothing. So a script is read once with
//! checks around these values, and each check stops the reading by name. When none did, the
//! script is read again without them, so its parameters stay as they are.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_scad::ir::Value;
use solidcraft_scad::parser::{Argument, Expr, Expression as E, Statement, StatementKind as S};

use super::super::Includes;
use super::{
    assigned, everywhere, expressions, inside, passes_on, reads, scopes, slice, tree, Edits, Words,
    MORE_SHAPES, SHAPES,
};

/// Functions that do not exist, so the reader stops where they are called: a shape with a value
/// it does not take, a function, an argument given twice, and a variable set in inner braces.
const SHAPE: &str = "dutchman_shape_";
const FUNCTION: &str = "dutchman_function_";
const TWICE: &str = "dutchman_twice_";
const INNER: &str = "dutchman_inner_";
/// A value without a name whose argument is not known, and a special variable that a call both
/// sets and reads.
const UNNAMED: &str = "dutchman_unnamed_";
const ITSELF: &str = "dutchman_itself_";
/// A range with another number of steps than the reader counts.
const RANGE: &str = "dutchman_range";

/// OpenSCAD's own functions, which read no variable of the script.
const OWN_FUNCTIONS: [&str; 37] = [
    "abs",
    "acos",
    "asin",
    "assert",
    "atan",
    "atan2",
    "ceil",
    "chr",
    "concat",
    "cos",
    "cross",
    "echo",
    "exp",
    "floor",
    "is_bool",
    "is_function",
    "is_list",
    "is_num",
    "is_string",
    "is_undef",
    "len",
    "ln",
    "log",
    "lookup",
    "max",
    "min",
    "norm",
    "ord",
    "pow",
    "rands",
    "round",
    "search",
    "sign",
    "sin",
    "sqrt",
    "str",
    "tan",
];

/// Whether an argument hands a special variable on as it is.
fn handed_on(a: &Argument) -> bool {
    matches!(&a.value.kind, E::Name(name) if a.name.as_ref() == Some(name))
}

/// The arguments of a shape in OpenSCAD's order.
fn order(shape: &str) -> &'static [&'static str] {
    match shape {
        "cube" | "square" => &["size", "center"],
        "sphere" | "circle" => &["r"],
        "cylinder" => &["h", "r1", "r2", "center"],
        "polygon" => &["points", "paths", "convexity"],
        "polyhedron" => &["points", "faces", "convexity"],
        "rotate" => &["a", "v"],
        "translate" | "scale" | "mirror" => &["v"],
        "multmatrix" => &["m"],
        "color" => &["c", "alpha"],
        "linear_extrude" => &["height"],
        _ => &[],
    }
}

/// When a value `dutchman_a` of an argument is one that OpenSCAD and the reader take
/// differently.
fn odd(shape: &str, argument: &str, args: &[Argument], text: &str) -> Option<String> {
    let v = "dutchman_a";
    let not_all_numbers = format!("len([for (dutchman_i = {v}) if (!is_num(dutchman_i)) 1]) > 0");
    Some(match (shape, argument) {
        (_, "center") => format!("{v} && !is_bool({v})"),
        ("cube", "size") => {
            format!("is_list({v}) && len({v}) > 0 && (len({v}) != 3 || {not_all_numbers})")
        }
        ("square", "size") => {
            format!("is_list({v}) && len({v}) > 0 && (len({v}) != 2 || {not_all_numbers})")
        }
        ("cylinder" | "circle" | "sphere", "h") => format!("!is_num({v})"),
        ("cylinder" | "circle" | "sphere", "r" | "r1" | "r2") => {
            // Without a value the diameter counts, if there is one.
            let diameter = argument.replace('r', "d");
            let other = args
                .iter()
                .find(|a| a.name.as_deref() == Some(diameter.as_str()))
                .and_then(|a| slice(text, a.value.span.start, a.value.span.end).ok())
                .and_then(|own| super::one_line(own).ok());
            match other {
                Some(other) => format!("!is_num({v}) && !is_num({other})"),
                None => format!("!is_num({v})"),
            }
        }
        ("polygon", "points") => format!(
            "is_list({v}) && len([for (dutchman_i = {v}) if (is_list(dutchman_i) && len(dutchman_i) != 2) 1]) > 0"
        ),
        ("translate" | "mirror", "v") => {
            format!("(is_num({v}) && {v} != 0) || (is_list({v}) && (len({v}) == 1 || len({v}) > 3))")
        }
        ("scale", "v") => format!("is_list({v}) && (len({v}) == 1 || len({v}) > 3)"),
        ("rotate", "v") => format!("is_num({v}) || (is_list({v}) && len({v}) != 3)"),
        ("multmatrix", "m") => {
            format!("is_list({v}) && len({v}) > 3 && {v}[3] != [0, 0, 0, 1]")
        }
        ("rotate_extrude", "angle") => format!("!is_num({v})"),
        ("linear_extrude" | "rotate_extrude", "file" | "layer") => "true".to_owned(),
        _ => return None,
    })
}

/// Whether a value as it is written is one that needs no check.
fn plain(shape: &str, argument: &str, e: &Expr) -> bool {
    let number = |e: &Expr| match &e.kind {
        E::Literal(Value::Number(_)) => true,
        E::Unary(sign, of) => sign == "-" && matches!(of.kind, E::Literal(Value::Number(_))),
        _ => false,
    };
    match (&e.kind, argument) {
        (E::Literal(Value::Bool(_)), "center") => true,
        (_, "size" | "h" | "r" | "r1" | "r2" | "angle") if number(e) => true,
        (E::Literal(Value::Number(_)), "v") => shape == "scale",
        (E::Vector(items), "size") => {
            items.len() == if shape == "cube" { 3 } else { 2 } && items.iter().all(number)
        }
        (E::Vector(items), "v") => {
            items.len() == 3
                || (items.len() == 2 && shape != "rotate")
                || (items.is_empty() && shape != "rotate")
        }
        (E::Vector(items), "m") => items.len() < 4,
        _ => false,
    }
}

/// Whether an expression can only be a number, or no value.
fn a_number(e: &Expr) -> bool {
    match &e.kind {
        E::Literal(value) => matches!(value, Value::Number(_)),
        E::Unary(sign, _) => sign == "-",
        E::Binary(op, ..) => matches!(op.as_str(), "+" | "-" | "*" | "/" | "%" | "^" | "**"),
        E::Ternary(_, a, b) => a_number(a) && a_number(b),
        E::Call(f, _) => matches!(&f.kind, E::Name(name) if matches!(name.as_str(),
            "abs" | "sign" | "sin" | "cos" | "tan" | "asin" | "acos" | "atan" | "atan2" | "floor"
            | "ceil" | "round" | "sqrt" | "pow" | "exp" | "ln" | "log" | "min" | "max" | "len"
            | "norm")),
        _ => false,
    }
}

/// The names that calls give their arguments, where one without a name stands behind one with a
/// name: OpenSCAD counts only those without. Also a `let` at the end of a list's `for`, and the
/// characters that a text gives by number.
pub(super) fn named(text: &str) -> Words<String> {
    let list = tree(text)?;
    let known = Known::of(&list);
    let mut edits = Edits::default();
    for s in everywhere(&list) {
        if let S::Call(name, args, _) = &s.kind {
            known.name_arguments(name, args, known.shape(name), &mut edits);
        }
        let mut open: Vec<(&Expr, bool)> = expressions(s).into_iter().map(|e| (e, false)).collect();
        while let Some((e, listed)) = open.pop() {
            match &e.kind {
                E::Call(f, args) => {
                    if let E::Name(name) = &f.kind {
                        known.name_arguments(name, args, false, &mut edits);
                    }
                }
                E::Literal(Value::String(_)) => {
                    let own = slice(text, e.span.start, e.span.end)?;
                    if let Some(with) = characters(own) {
                        edits.replace(e.span.start, e.span.end, with);
                    }
                }
                E::Comprehension(kind, args, body) => {
                    let generates = matches!(body.kind, E::Comprehension(..));
                    if kind == "let" && listed && !generates {
                        edits.insert(body.span.start, "[");
                        edits.insert(body.span.end, "]");
                    }
                    let inner = matches!(kind.as_str(), "for" | "if") || (kind == "let" && listed);
                    open.push((body, inner));
                    // The second one of an `if` is what stands behind its `else`.
                    open.extend(
                        args.iter()
                            .enumerate()
                            .map(|(at, a)| (&a.value, kind == "if" && at == 1)),
                    );
                    continue;
                }
                _ => {}
            }
            open.extend(inside(e).into_iter().map(|e| (e, false)));
        }
    }
    edits.apply(text)
}

/// OpenSCAD leaves a scalar rotation about the zero vector unchanged. Evaluate the test in
/// the script's own scope, including module arguments, and use zero Euler angles there.
pub(super) fn rotated(text: &str) -> Words<String> {
    let list = tree(text)?;
    let known = Known::of(&list);
    let mut edits = Edits::default();
    for s in everywhere(&list) {
        let S::Call(name, args, _) = &s.kind else {
            continue;
        };
        if name != "rotate" || !known.shape(name) {
            continue;
        }
        let mut positional = args.iter().filter(|a| a.name.is_none());
        let angle = args
            .iter()
            .find(|a| a.name.as_deref() == Some("a"))
            .or_else(|| positional.next());
        let axis = args
            .iter()
            .find(|a| a.name.as_deref() == Some("v"))
            .or_else(|| positional.next());
        let (Some(angle), Some(axis)) = (angle, axis) else {
            continue;
        };
        if matches!(angle.value.kind, E::Vector(_)) {
            continue;
        }
        let a = slice(text, angle.value.span.start, angle.value.span.end)?;
        let v = super::one_line(slice(text, axis.value.span.start, axis.value.span.end)?)?;
        edits.replace(angle.value.span.start, angle.value.span.end, format!(
            "(let (dutchman_angle = {a}) is_list(dutchman_angle) ? dutchman_angle : (({v}) == [0, 0, 0] ? [0, 0, 0] : dutchman_angle))"
        ));
    }
    edits.apply(text)
}

/// A text with `\x41` and `\u0041` as the characters they stand for, if it has any.
fn characters(own: &str) -> Option<String> {
    let mut out = String::with_capacity(own.len());
    let mut rest = own;
    let mut changed = false;
    while let Some(at) = rest.find('\\') {
        let (before, escaped) = rest.split_at_checked(at)?;
        out.push_str(before);
        let kind = escaped.chars().nth(1)?;
        let digits = match kind {
            'x' => 2,
            'u' => 4,
            'U' => 6,
            _ => 0,
        };
        let length = 1 + kind.len_utf8();
        let given = escaped
            .get(length..length + digits)
            .filter(|_| digits > 0)
            .and_then(|digits| u32::from_str_radix(digits, 16).ok())
            .and_then(char::from_u32)
            .filter(|c| !c.is_control() && !matches!(c, '"' | '\\'));
        let taken = if let Some(c) = given {
            out.push(c);
            changed = true;
            length + digits
        } else {
            out.push_str(escaped.get(..length)?);
            length
        };
        rest = escaped.get(taken..)?;
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// The names a script gives to what the checks ask about.
struct Known<'a> {
    /// The arguments of each module and function, and none where a name has two of them.
    modules: BTreeMap<&'a str, Option<&'a [Argument]>>,
    functions: BTreeMap<&'a str, Option<&'a [Argument]>>,
    /// What each function reads, by its name.
    bodies: BTreeMap<&'a str, Vec<&'a Expr>>,
    /// The variables that only ever hold a range.
    ranges: BTreeSet<&'a str>,
    /// Whether the script compares or measures a text made from numbers.
    texts: bool,
}

impl<'a> Known<'a> {
    fn of(list: &'a [Statement]) -> Self {
        let mut known = Self {
            modules: BTreeMap::new(),
            functions: BTreeMap::new(),
            bodies: BTreeMap::new(),
            ranges: BTreeSet::new(),
            texts: false,
        };
        let mut others = BTreeSet::new();
        let mut texts = BTreeSet::new();
        let mut every: Vec<&'a Expr> = Vec::new();
        for s in everywhere(list) {
            every.extend(expressions(s));
            match &s.kind {
                S::Definition { name, params, .. } => {
                    known
                        .modules
                        .entry(name)
                        .and_modify(|two| *two = None)
                        .or_insert(Some(params));
                    others.extend(params.iter().filter_map(|a| a.name.as_deref()));
                }
                S::Function { name, params, .. } => {
                    known.bodies.entry(name).or_default().extend(expressions(s));
                    known
                        .functions
                        .entry(name)
                        .and_modify(|two| *two = None)
                        .or_insert(Some(params));
                    others.extend(params.iter().filter_map(|a| a.name.as_deref()));
                }
                S::Loop(_, args, _) => {
                    others.extend(args.iter().filter_map(|a| a.name.as_deref()));
                }
                S::Assignment(name, e) => {
                    match &e.kind {
                        E::Range(..) => {
                            known.ranges.insert(name);
                        }
                        E::Function(params, _) => {
                            known.bodies.entry(name).or_default().extend(inside(e));
                            known.functions.insert(name, Some(params));
                        }
                        _ => {
                            others.insert(name);
                        }
                    }
                    if makes_text(e, &BTreeSet::new()) {
                        texts.insert(name.as_str());
                    }
                }
                _ => {}
            }
        }
        while let Some(e) = every.pop() {
            every.extend(inside(e));
            if let E::Function(args, _) | E::Comprehension(_, args, _) = &e.kind {
                others.extend(args.iter().filter_map(|a| a.name.as_deref()));
            }
            let measured = match &e.kind {
                E::Binary(op, a, b)
                    if matches!(op.as_str(), "==" | "!=" | "<" | ">" | "<=" | ">=") =>
                {
                    makes_text(a, &texts) || makes_text(b, &texts)
                }
                E::Index(a, _) => makes_text(a, &texts),
                E::Call(f, args) => {
                    matches!(&f.kind, E::Name(name) if matches!(name.as_str(), "len" | "ord" | "search"))
                        && args.iter().any(|a| makes_text(&a.value, &texts))
                }
                _ => false,
            };
            known.texts |= measured;
        }
        known.ranges.retain(|name| !others.contains(name));
        known
    }

    /// Adds what an expression reads by way of the functions it calls. Gives whether all of them
    /// are known here.
    fn reads_through(&self, e: &Expr, read: &mut BTreeSet<String>) -> bool {
        let mut open = vec![e];
        let mut seen = BTreeSet::new();
        let mut all = true;
        while let Some(e) = open.pop() {
            open.extend(inside(e));
            match &e.kind {
                // A name can also hand a function on.
                E::Name(name) => {
                    read.insert(name.clone());
                    if let Some((name, bodies)) = self.bodies.get_key_value(name.as_str()) {
                        if seen.insert(*name) {
                            open.extend(bodies);
                        }
                    }
                }
                E::Call(f, _) => {
                    all &= matches!(&f.kind, E::Name(name)
                        if self.bodies.contains_key(name.as_str())
                            || OWN_FUNCTIONS.contains(&name.as_str())
                            || name.starts_with("dutchman_"));
                }
                _ => {}
            }
        }
        all
    }

    /// Whether a module is one of OpenSCAD's own.
    fn shape(&self, name: &str) -> bool {
        (SHAPES.contains(&name) || MORE_SHAPES.contains(&name)) && !self.modules.contains_key(name)
    }

    fn a_range(&self, e: &Expr) -> bool {
        match &e.kind {
            E::Range(..) => true,
            E::Name(name) => self.ranges.contains(name.as_str()),
            _ => false,
        }
    }

    fn name_arguments(&self, name: &str, args: &[Argument], shape: bool, edits: &mut Edits) {
        let own = if shape {
            None
        } else {
            self.modules.get(name).or_else(|| self.functions.get(name))
        };
        let mut without = 0_usize;
        for (at, a) in args.iter().enumerate() {
            if a.name.is_some() {
                continue;
            }
            let given = match own {
                // OpenSCAD looks for the height only in the first place.
                None if name == "linear_extrude" => None,
                Some(Some(params)) => params.get(without).and_then(|p| p.name.as_deref()),
                Some(None) => None,
                None => order(name).get(without).copied(),
            };
            if at != without && !matches!(name, "echo" | "assert") {
                let with = match given {
                    Some(given) => format!("{given} = "),
                    None => format!("{UNNAMED}{name}() + "),
                };
                edits.insert(a.value.span.start, with);
            }
            without += 1;
        }
    }
}

/// Whether a text comes from `str`, as it stands here or by way of one of the variables.
fn makes_text(e: &Expr, variables: &BTreeSet<&str>) -> bool {
    match &e.kind {
        E::Name(name) => variables.contains(name.as_str()),
        E::Call(f, _) => matches!(&f.kind, E::Name(name) if name == "str"),
        E::Ternary(_, a, b) => makes_text(a, variables) || makes_text(b, variables),
        _ => false,
    }
}

/// The text with the checks around the values, and with OpenSCAD's number of steps in a range,
/// as `files` says.
pub(super) fn asked(text: &str, files: &mut Includes) -> Words<String> {
    let mut text = text.to_owned();
    if files.way.ranges {
        text = put(&text, false)?;
    }
    if files.way.checks {
        let with = put(&text, true)?;
        files.asked |= with != text;
        text = with;
    }
    Ok(text)
}

fn put(text: &str, checks: bool) -> Words<String> {
    let list = tree(text)?;
    let around = Around {
        text,
        known: Known::of(&list),
        checks,
    };
    let mut edits = Edits::default();
    if checks {
        for scope in scopes(&list) {
            around.inner_braces(scope, &mut edits);
        }
    }
    for s in everywhere(&list) {
        match &s.kind {
            // What is only printed changes no shape.
            S::Call(name, ..) if name == "echo" => {}
            S::Call(name, args, _) if checks && around.sets_and_reads(name, args, &mut edits) => {}
            S::Call(name, args, _) if checks && around.known.shape(name) => {
                around.shape(name, args, &mut edits)?;
            }
            S::Call(name, args, _)
                if checks && around.known.modules.contains_key(name.as_str()) =>
            {
                let twice = twice(args, params(around.known.modules.get(name.as_str())));
                for (at, a) in args.iter().enumerate() {
                    if twice.contains(&at) {
                        edits.replace(
                            a.value.span.start,
                            a.value.span.end,
                            format!("{TWICE}{name}()"),
                        );
                    } else {
                        around.replace(&a.value, &mut edits)?;
                    }
                }
            }
            S::Loop(kind, args, _) if checks && kind != "let" => {
                for a in args {
                    let with = around.steps(&a.value)?;
                    edits.replace(a.value.span.start, a.value.span.end, with);
                }
            }
            _ => {
                for e in expressions(s) {
                    around.replace(e, &mut edits)?;
                }
            }
        }
    }
    edits.apply(text)
}

fn params(of: Option<&Option<&[Argument]>>) -> Vec<String> {
    of.copied()
        .flatten()
        .unwrap_or_default()
        .iter()
        .filter_map(|a| a.name.clone())
        .collect()
}

/// The places of arguments that a call gives a second time.
fn twice(args: &[Argument], order: Vec<String>) -> Vec<usize> {
    let mut seen = BTreeSet::new();
    let mut without = 0_usize;
    let mut found = Vec::new();
    for (at, a) in args.iter().enumerate() {
        let name = a.name.clone().or_else(|| {
            without += 1;
            order.get(without - 1).cloned()
        });
        if name.is_some_and(|name| !seen.insert(name)) {
            found.push(at);
        }
    }
    found
}

struct Around<'a> {
    text: &'a str,
    known: Known<'a>,
    /// Whether to check, or else to give each range OpenSCAD's number of steps.
    checks: bool,
}

impl Around<'_> {
    fn replace(&self, e: &Expr, edits: &mut Edits) -> Words<()> {
        if let Some(with) = self.expression(e)? {
            edits.replace(e.span.start, e.span.end, with);
        }
        Ok(())
    }

    /// Stops where a call reads a special variable that it sets for what it builds: the value
    /// outside counts there. A module's only such argument can read its own.
    fn sets_and_reads(&self, call: &str, args: &[Argument], edits: &mut Edits) -> bool {
        let own = self.known.modules.get(call);
        if !passes_on(call, own.is_some()) || matches!(call, "echo" | "assert" | "children") {
            return false;
        }
        let special = |a: &Argument| a.name.clone().filter(|name| name.starts_with('$'));
        let listed = |name: &String| match own {
            Some(Some(params)) => params.iter().any(|p| p.name.as_ref() == Some(name)),
            Some(None) => true,
            None => !self.known.shape(call),
        };
        // `$fa = $fa` changes nothing, unless the module has a value of its own for it.
        let set: BTreeSet<String> = args
            .iter()
            .filter(|a| !handed_on(a) || special(a).is_some_and(|name| listed(&name)))
            .filter_map(special)
            .collect();
        if set.is_empty() {
            return false;
        }
        let mut reading: Vec<(&Argument, String, bool)> = Vec::new();
        for a in args {
            let mut direct = BTreeSet::new();
            reads(&a.value, &mut direct);
            let mut read = BTreeSet::new();
            let known = self.known.reads_through(&a.value, &mut read);
            let found = read.intersection(&set).next().cloned();
            if let Some(found) = found {
                let own = known && direct.contains(&found) && read == direct;
                reading.push((a, found, own));
            } else if !known {
                reading.extend(set.first().map(|name| (a, name.clone(), false)));
            }
        }
        if let [(a, read, true)] = reading.as_slice() {
            if set.len() == 1 && special(a).as_ref() == Some(read) && !listed(read) {
                return false;
            }
        }
        for (a, read, _) in &reading {
            edits.insert(a.value.span.start, format!("{ITSELF}{read}() + "));
        }
        !reading.is_empty()
    }

    /// Braces that stand for themselves set the variables around them in OpenSCAD.
    fn inner_braces(&self, scope: &[Statement], edits: &mut Edits) {
        let outer = assigned(scope);
        for s in scope {
            let S::Block(inner) = &s.kind else {
                continue;
            };
            for s in inner {
                if let S::Assignment(name, e) = &s.kind {
                    if outer.contains(name) {
                        edits.replace(e.span.start, e.span.start, format!("{INNER}{name}() + "));
                    }
                }
            }
        }
    }

    fn shape(&self, name: &str, args: &[Argument], edits: &mut Edits) -> Words<()> {
        let names = order(name);
        let twice = twice(args, names.iter().map(|&name| name.to_owned()).collect());
        let mut without = 0_usize;
        for (at, a) in args.iter().enumerate() {
            let (start, end) = (a.value.span.start, a.value.span.end);
            let argument = match a.name.as_deref() {
                Some(given) => Some(given),
                None => {
                    without += 1;
                    names.get(without - 1).copied()
                }
            };
            if twice.contains(&at) {
                edits.replace(start, end, format!("{TWICE}{name}()"));
                continue;
            }
            let Some(argument) = argument else {
                // OpenSCAD has other arguments in these places than its manual says.
                if matches!(name, "linear_extrude" | "rotate_extrude") {
                    edits.replace(start, end, format!("{SHAPE}{name}__arguments()"));
                }
                continue;
            };
            let stop = format!("{SHAPE}{name}__{argument}()");
            if argument.starts_with('$') {
                self.replace(&a.value, edits)?;
            } else if self.known.a_range(&a.value) && !matches!(argument, "convexity" | "slices") {
                edits.replace(start, end, stop);
            } else {
                match odd(name, argument, args, self.text) {
                    Some(odd) if !plain(name, argument, &a.value) => {
                        let own = self.own(&a.value)?;
                        edits.replace(
                            start,
                            end,
                            format!("(let (dutchman_a = {own}) ({odd}) ? {stop} : dutchman_a)"),
                        );
                    }
                    _ => self.replace(&a.value, edits)?,
                }
            }
        }
        Ok(())
    }

    /// What a `for` goes through. OpenSCAD also takes the letters of a text, and a single value.
    fn steps(&self, e: &Expr) -> Words<String> {
        let own = self.own(e)?;
        if matches!(e.kind, E::Range(..) | E::Vector(_)) {
            return Ok(own);
        }
        Ok(format!("(let (dutchman_a = {own}) is_list(dutchman_a) || is_undef(dutchman_a) ? dutchman_a : {FUNCTION}for())"))
    }

    fn own(&self, e: &Expr) -> Words<String> {
        match self.expression(e)? {
            Some(with) => Ok(with),
            None => Ok(slice(self.text, e.span.start, e.span.end)?.to_owned()),
        }
    }

    /// The expression with its changes, on as many lines as before, or nothing for none.
    fn expression(&self, e: &Expr) -> Words<Option<String>> {
        let with = self.changed(e)?;
        let Some(with) = with else {
            return Ok(None);
        };
        let own = slice(self.text, e.span.start, e.span.end)?;
        // Rewrites can repeat endpoints or arguments. Copying their newlines repeats those
        // too, so first put the result on one line, then restore exactly the original count.
        let mut with = super::one_line(&with)?;
        with.push_str(&"\n".repeat(own.matches('\n').count()));
        if with.len() > super::MAX_SOURCE_BYTES {
            return Err(super::too_large());
        }
        Ok(Some(with))
    }

    fn changed(&self, e: &Expr) -> Words<Option<String>> {
        if let E::Range(a, step, b) = &e.kind {
            return self.range(e, a, step.as_deref(), b);
        }
        if self.checks {
            if let Some(with) = self.checked(e)? {
                return Ok(Some(with));
            }
        }
        // Only what is inside changes.
        let mut inner = Vec::new();
        for part in inside(e) {
            if let Some(with) = self.expression(part)? {
                inner.push((part.span.start, part.span.end, with));
            }
        }
        if inner.is_empty() {
            return Ok(None);
        }
        inner.sort_by_key(|(start, ..)| *start);
        let mut out = String::new();
        let mut at = e.span.start;
        for (start, end, with) in inner {
            out.push_str(slice(self.text, at, start)?);
            out.push_str(&with);
            at = end;
        }
        out.push_str(slice(self.text, at, e.span.end)?);
        Ok(Some(out))
    }

    /// OpenSCAD counts a step that is short by the last digit only, and turns a range around
    /// that runs backward without a step.
    fn range(&self, e: &Expr, a: &Expr, step: Option<&Expr>, b: &Expr) -> Words<Option<String>> {
        let whole = |e: &Expr| match &e.kind {
            E::Literal(Value::Number(n)) => (n.fract() == 0.0).then_some(*n),
            _ => None,
        };
        if let (Some(from), Some(to), true) =
            (whole(a), whole(b), step.is_none_or(|s| whole(s).is_some()))
        {
            if step.is_some() || from <= to {
                return Ok(None);
            }
        }
        let by = match step {
            Some(step) => self.own(step)?,
            None => "1".to_owned(),
        };
        let values = format!(
            "let (dutchman_a = {}, dutchman_b = {}, dutchman_s = {by})",
            self.own(a)?,
            self.own(b)?
        );
        // Half of the last digit of a number, as its share.
        let digit = "1.1102230246251565e-16";
        let own = slice(self.text, e.span.start, e.span.end)?;
        let turned = step.is_none();
        if self.checks {
            let steps = "(dutchman_b - dutchman_a) / dutchman_s";
            let around = if turned {
                "dutchman_a > dutchman_b || "
            } else {
                ""
            };
            return Ok(Some(format!(
                "({values} is_num(dutchman_a) && is_num(dutchman_b) && is_num(dutchman_s) && dutchman_s != 0 && ({around}floor({steps}) != floor({steps} + {steps} * {digit})) ? {RANGE}() : [dutchman_a : dutchman_s : dutchman_b])"
            )));
        }
        let (from, to) = if turned {
            ("min(dutchman_a, dutchman_b)", "max(dutchman_a, dutchman_b)")
        } else {
            ("dutchman_a", "dutchman_b")
        };
        let steps = format!("({to} - {from}) / dutchman_s");
        let end = format!("({values} dutchman_s == 0 ? {to} : {from} + dutchman_s * (floor({steps} + {steps} * {digit}) + 0.5))");
        let start = if turned {
            format!("({values} {from})")
        } else {
            self.own(a)?
        };
        let by = step.map_or_else(String::new, |_| format!("{by} : "));
        let (open, close) = if own.starts_with('(') {
            ("(", ")")
        } else {
            ("", "")
        };
        Ok(Some(format!("{open}[{start} : {by}{end}]{close}")))
    }

    fn checked(&self, e: &Expr) -> Words<Option<String>> {
        Ok(match &e.kind {
            E::Binary(op, a, b)
                if matches!(op.as_str(), "<" | ">" | "<=" | ">=")
                    && !a_number(a)
                    && !a_number(b) =>
            {
                let odd = |v: &str| format!("!is_num({v}) && !is_undef({v})");
                Some(format!(
                    "(let (dutchman_a = {}, dutchman_b = {}) {} && {} ? {FUNCTION}comparison() : dutchman_a {op} dutchman_b)",
                    self.own(a)?, self.own(b)?, odd("dutchman_a"), odd("dutchman_b")
                ))
            }
            E::Binary(op, a, b) if matches!(op.as_str(), "^" | "**") => self.power(op, a, b)?,
            E::Index(a, _) | E::Member(a, _) if self.known.a_range(a) => {
                Some(format!("{FUNCTION}range()"))
            }
            E::Comprehension(kind, args, body) if kind == "for" => {
                let mut out = String::new();
                let mut at = e.span.start;
                for a in args {
                    out.push_str(slice(self.text, at, a.value.span.start)?);
                    out.push_str(&self.steps(&a.value)?);
                    at = a.value.span.end;
                }
                out.push_str(slice(self.text, at, body.span.start)?);
                out.push_str(&self.own(body)?);
                out.push_str(slice(self.text, body.span.end, e.span.end)?);
                Some(out)
            }
            E::Call(f, args) => match &f.kind {
                E::Name(name) => self.function(name, args)?,
                _ => None,
            },
            _ => None,
        })
    }

    fn power(&self, op: &str, a: &Expr, b: &Expr) -> Words<Option<String>> {
        if matches!(b.kind, E::Literal(_))
            || matches!(a.kind, E::Literal(Value::Number(n)) if n != 0.0)
        {
            return Ok(None);
        }
        let power = if op == "pow" {
            "pow(dutchman_a, dutchman_b)".to_owned()
        } else {
            format!("dutchman_a {op} dutchman_b")
        };
        Ok(Some(format!(
            "(let (dutchman_a = {}, dutchman_b = {}) dutchman_a == 0 && dutchman_b < 0 ? {FUNCTION}pow() : {power})",
            self.own(a)?,
            self.own(b)?
        )))
    }

    fn function(&self, name: &str, args: &[Argument]) -> Words<Option<String>> {
        let stop = format!("{FUNCTION}{name}()");
        if let Some(own) = self.known.functions.get(name) {
            // The reader gives a function only the arguments it lists.
            let listed = params(Some(own));
            let special = args
                .iter()
                .filter(|a| !handed_on(a))
                .filter_map(|a| a.name.as_ref())
                .find(|name| name.starts_with('$') && !listed.contains(name));
            if let Some(special) = special {
                return Ok(Some(format!("{ITSELF}{special}()")));
            }
            let twice = !twice(args, params(Some(own))).is_empty();
            return Ok(twice.then(|| format!("{TWICE}{name}()")));
        }
        let builtin = matches!(
            name,
            "len"
                | "str"
                | "concat"
                | "min"
                | "max"
                | "norm"
                | "cross"
                | "search"
                | "lookup"
                | "ln"
                | "log"
                | "pow"
                | "is_list"
                | "is_undef"
        );
        if !builtin {
            return Ok(None);
        }
        if args.iter().any(|a| self.known.a_range(&a.value)) {
            return Ok(Some(stop));
        }
        let not_all_numbers = "!is_list(dutchman_a) || len([for (dutchman_i = dutchman_a) if (!is_num(dutchman_i)) 1]) > 0";
        Ok(match (name, args) {
            // The reader looks for whole entries only, and gives every place.
            ("search", _) => Some(stop),
            ("log", [_, _, ..]) => Some(stop),
            ("ln" | "log", [a]) if !matches!(a.value.kind, E::Literal(Value::Number(n)) if n != 0.0) => {
                Some(format!(
                    "(let (dutchman_a = {}) dutchman_a == 0 ? {stop} : {name}(dutchman_a))",
                    self.own(&a.value)?
                ))
            }
            ("pow", [a, b]) => self.power(name, &a.value, &b.value)?,
            ("min" | "max", args) if args.is_empty() || args.iter().all(|a| matches!(a.value.kind, E::Literal(Value::Number(_)))) => None,
            ("min" | "max", args) => {
                let list = if let [only] = args {
                    self.own(&only.value)?
                } else {
                    self.listed(args)?
                };
                Some(format!("(let (dutchman_a = {list}) {not_all_numbers} ? {stop} : {name}(dutchman_a))"))
            }
            ("norm", [a]) => Some(format!(
                "(let (dutchman_a = {}) {not_all_numbers} ? {stop} : norm(dutchman_a))",
                self.own(&a.value)?
            )),
            ("cross", [a, b]) => Some(format!(
                "(let (dutchman_a = {}, dutchman_b = {}) len(dutchman_a) == 3 && len(dutchman_b) == 3 ? cross(dutchman_a, dutchman_b) : {stop})",
                self.own(&a.value)?,
                self.own(&b.value)?
            )),
            // OpenSCAD writes six digits of a number, and lists in its own way.
            ("str", args) if self.known.texts => Some(format!(
                "(let (dutchman_t = {}) len([for (dutchman_i = dutchman_t) if (is_list(dutchman_i) || (is_num(dutchman_i) && !((dutchman_i != 0 || atan2(0, dutchman_i) == 0) && ((abs(dutchman_i) < 1000000 && dutchman_i == round(dutchman_i)) || (abs(dutchman_i) < 1000 && dutchman_i == round(dutchman_i * 1000) / 1000))))) 1]) > 0 ? {stop} : str({}))",
                self.listed(args)?,
                (0..args.len()).map(|at| format!("dutchman_t[{at}]")).collect::<Vec<_>>().join(", ")
            )),
            _ => None,
        })
    }

    fn listed(&self, args: &[Argument]) -> Words<String> {
        let mut all = Vec::with_capacity(args.len());
        for a in args {
            all.push(self.own(&a.value)?);
        }
        Ok(format!("[{}]", all.join(", ")))
    }
}

/// Whether the reader stopped at a range that OpenSCAD goes through in other steps.
pub(in super::super) fn found_another_range(message: &str) -> bool {
    message.contains(RANGE)
}

/// What the reader's message means when a check stopped it: the name, and what to say.
pub(super) fn stopped(message: &str) -> Option<(&str, String)> {
    if let Some((_, both)) = message.split_once(SHAPE) {
        let (shape, argument) = both.split_once("__")?;
        let detail = if argument == "arguments" {
            format!("OpenSCAD takes a second value without a name in `{shape}` for something else than its manual says, so the shape it builds is not known. Give each value its name, for example `height = 5, center = true`")
        } else if argument == "angle" {
            "Dutchman reads the `angle` of a `rotate_extrude` only as a number, and this one is something else. Give it a number of degrees, or leave `angle` out for the full turn".to_owned()
        } else {
            format!("OpenSCAD does not take the value of `{argument}` in this `{shape}` as it is given: it has another kind or another number of entries than `{argument}` needs, so the shape is not known. Give `{argument}` a value of the right kind")
        };
        return Some((shape, detail));
    }
    if let Some((_, name)) = message.split_once(FUNCTION) {
        let detail = match name {
            "comparison" => "this compares values that are not numbers, and Dutchman does not do that the way OpenSCAD does".to_owned(),
            "for" => "this `for` goes through a text or a single value, and Dutchman does not do that the way OpenSCAD does. Give it a list or a range".to_owned(),
            "range" => "this takes a single entry of a range, and Dutchman does not do that the way OpenSCAD does. Use a list".to_owned(),
            _ => format!("Dutchman does not work out this `{name}` the way OpenSCAD does, so what uses it is not known. Put the result in the script instead"),
        };
        return Some((name, detail));
    }
    if let Some((_, name)) = message.split_once(TWICE) {
        return Some((name, format!("this `{name}` gives the same argument twice, so it is not clear which one counts. Give it once")));
    }
    if let Some((_, name)) = message.split_once(UNNAMED) {
        return Some((name, format!("this `{name}` has a value without a name behind one with a name, and it is not clear which argument that is. Give each value its name")));
    }
    if let Some((_, name)) = message.split_once(ITSELF) {
        return Some((name, format!("this call sets `{name}` where a value also needs it, and Dutchman does not do that the way OpenSCAD does. Give that value another name first")));
    }
    let (_, name) = message.split_once(INNER)?;
    Some((name, format!("`{name}` is set in inner braces and outside of them, and OpenSCAD uses one value for both. Set it once")))
}
