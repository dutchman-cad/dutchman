//! Dimensions as expressions over the design's parameters.
//!
//! The reader keeps, for every argument of a call, the text it was written as and that text
//! rewritten over the script's top-level variables (`param_expr`). This module turns such a text
//! into SolidCraft's expression syntax and carries it through the arithmetic the mapping does
//! on a dimension (a half, a sum with a placement, a sign), so a feature can say `width / 2`
//! instead of `10 mm`.
//!
//! Every expression is checked before it is written: it is evaluated with the parameters' values
//! and must come to the number the reader computed. One that does not is written as that number
//! and named as a loss, so a mistake here costs an edit that does not follow, never a wrong solid.

use std::collections::BTreeMap;

use dutchman_core::Severity;
use solidcraft_scad::ir::ArgSource;

use super::geometry::{mul, same, snap, text, M};
use super::Notes;

/// Functions that mean the same in OpenSCAD and in SolidCraft's expressions. The trigonometric
/// ones take degrees in both (a number without a unit is degrees in SolidCraft). `sign` is not
/// here (`sign(0)` differs), nor the inverse trigonometric ones (SolidCraft gives an angle).
const FUNCTIONS: [&str; 14] = [
    "sqrt", "abs", "min", "max", "floor", "ceil", "round", "exp", "sin", "cos", "tan", "pow", "ln",
    "log",
];

/// The longest expression text taken, and the deepest nesting evaluated.
const MAX_TEXT: usize = 4096;
const MAX_DEPTH: usize = 64;

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(String),
    Id(String),
    Op(char),
}

fn lex(source: &str) -> Option<Vec<Tok>> {
    if source.len() > MAX_TEXT {
        return None;
    }
    let chars: Vec<char> = source.chars().collect();
    let at = |i: usize| chars.get(i).copied();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(c) = at(i) {
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == '.' {
            let start = i;
            while at(i).is_some_and(|d| d.is_ascii_digit() || d == '.') {
                i += 1;
            }
            if at(i).is_some_and(|e| e == 'e' || e == 'E') {
                let mut j = i + 1;
                if at(j).is_some_and(|s| s == '+' || s == '-') {
                    j += 1;
                }
                if at(j).is_some_and(|d| d.is_ascii_digit()) {
                    while at(j).is_some_and(|d| d.is_ascii_digit()) {
                        j += 1;
                    }
                    i = j;
                }
            }
            let word: String = chars.get(start..i)?.iter().collect();
            word.parse::<f64>().ok().filter(|n| n.is_finite())?;
            out.push(Tok::Num(word));
        } else if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while at(i).is_some_and(|d| d.is_ascii_alphanumeric() || d == '_') {
                i += 1;
            }
            out.push(Tok::Id(chars.get(start..i)?.iter().collect()));
        } else if "+-*(),".contains(c) {
            out.push(Tok::Op(c));
            i += 1;
        } else if c == '/' {
            if at(i + 1).is_some_and(|n| n == '/' || n == '*') {
                return None;
            }
            out.push(Tok::Op('/'));
            i += 1;
        } else {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Whether the parentheses opening at `open` close at the last token.
fn wraps_all(toks: &[Tok]) -> bool {
    if toks.first() != Some(&Tok::Op('(')) || toks.last() != Some(&Tok::Op(')')) {
        return false;
    }
    let mut depth = 0usize;
    for (i, t) in toks.iter().enumerate() {
        match t {
            Tok::Op('(') => depth += 1,
            Tok::Op(')') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1 == toks.len();
                }
            }
            _ => {}
        }
    }
    false
}

/// The tokens without the parentheses that group nothing: around a single name or number, and
/// around the whole expression.
fn simplify(mut toks: Vec<Tok>) -> Vec<Tok> {
    loop {
        let mut changed = false;
        let mut next: Vec<Tok> = Vec::with_capacity(toks.len());
        let mut i = 0;
        while i < toks.len() {
            let single = matches!(toks.get(i), Some(Tok::Op('(')))
                && matches!(toks.get(i + 1), Some(Tok::Num(_) | Tok::Id(_)))
                && matches!(toks.get(i + 2), Some(Tok::Op(')')));
            let call =
                matches!(next.last(), Some(Tok::Id(name)) if FUNCTIONS.contains(&name.as_str()));
            if single && !call {
                if let Some(inner) = toks.get(i + 1) {
                    next.push(inner.clone());
                }
                i += 3;
                changed = true;
            } else {
                if let Some(t) = toks.get(i) {
                    next.push(t.clone());
                }
                i += 1;
            }
        }
        toks = next;
        if wraps_all(&toks) {
            toks = toks
                .get(1..toks.len().saturating_sub(1))
                .map(<[Tok]>::to_vec)
                .unwrap_or_default();
            changed = true;
        }
        if !changed {
            return toks;
        }
    }
}

fn render(toks: &[Tok]) -> String {
    let mut out = String::new();
    let mut previous: Option<&Tok> = None;
    for t in toks {
        match t {
            Tok::Num(s) | Tok::Id(s) => out.push_str(s),
            Tok::Op(',') => out.push_str(", "),
            Tok::Op(c @ ('(' | ')')) => out.push(*c),
            Tok::Op(c) => {
                let unary = match previous {
                    None => true,
                    Some(Tok::Op(')')) => false,
                    Some(Tok::Op(_)) => true,
                    Some(_) => false,
                };
                if unary {
                    out.push(*c);
                } else {
                    out.push(' ');
                    out.push(*c);
                    out.push(' ');
                }
            }
        }
        previous = Some(t);
    }
    out
}

struct Eval<'a> {
    toks: &'a [Tok],
    at: usize,
    values: &'a BTreeMap<String, f64>,
    depth: usize,
}

impl Eval<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }

    fn eat(&mut self, op: char) -> bool {
        if self.peek() == Some(&Tok::Op(op)) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expr(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let mut a = self.term()?;
        loop {
            if self.eat('+') {
                a += self.term()?;
            } else if self.eat('-') {
                a -= self.term()?;
            } else {
                break;
            }
        }
        self.depth -= 1;
        a.is_finite().then_some(a)
    }

    fn term(&mut self) -> Option<f64> {
        let mut a = self.unary()?;
        loop {
            if self.eat('*') {
                a *= self.unary()?;
            } else if self.eat('/') {
                let b = self.unary()?;
                if b == 0.0 {
                    return None;
                }
                a /= b;
            } else {
                break;
            }
        }
        Some(a)
    }

    fn unary(&mut self) -> Option<f64> {
        if self.eat('-') {
            self.depth += 1;
            if self.depth > MAX_DEPTH {
                return None;
            }
            let v = self.unary()?;
            self.depth -= 1;
            return Some(-v);
        }
        if self.eat('+') {
            return self.unary();
        }
        self.atom()
    }

    fn atom(&mut self) -> Option<f64> {
        let tok = self.peek()?.clone();
        self.at += 1;
        match tok {
            Tok::Num(s) => s.parse().ok(),
            Tok::Op('(') => {
                let v = self.expr()?;
                self.eat(')').then_some(v)
            }
            Tok::Id(name) => {
                if self.eat('(') {
                    let mut args = Vec::new();
                    if !self.eat(')') {
                        loop {
                            args.push(self.expr()?);
                            if self.eat(')') {
                                break;
                            }
                            if !self.eat(',') {
                                return None;
                            }
                        }
                    }
                    return call(&name, &args);
                }
                if name == "pi" || name == "PI" {
                    return Some(std::f64::consts::PI);
                }
                self.values.get(&name).copied()
            }
            Tok::Op(_) => None,
        }
    }
}

/// A shared function applied, as SolidCraft computes it.
fn call(name: &str, args: &[f64]) -> Option<f64> {
    let one = || match args {
        [a] => Some(*a),
        _ => None,
    };
    let v = match name {
        "sqrt" => one().filter(|a| *a >= 0.0)?.sqrt(),
        "abs" => one()?.abs(),
        "floor" => one()?.floor(),
        "ceil" => one()?.ceil(),
        "round" => one()?.round(),
        "exp" => one()?.exp(),
        "sin" => one()?.to_radians().sin(),
        "cos" => one()?.to_radians().cos(),
        "tan" => one()?.to_radians().tan(),
        "ln" => one().filter(|a| *a > 0.0)?.ln(),
        "log" => one().filter(|a| *a > 0.0)?.log10(),
        "pow" => match args {
            [a, b] => a.powf(*b),
            _ => return None,
        },
        "min" | "max" => {
            let (first, rest) = args.split_first()?;
            rest.iter().fold(*first, |acc, a| {
                if name == "min" {
                    acc.min(*a)
                } else {
                    acc.max(*a)
                }
            })
        }
        _ => return None,
    };
    v.is_finite().then_some(v)
}

/// What an expression in SolidCraft's syntax comes to, or `None` when it does not read.
pub(crate) fn evaluate(source: &str, values: &BTreeMap<String, f64>) -> Option<f64> {
    let toks = lex(source)?;
    let mut parser = Eval {
        toks: &toks,
        at: 0,
        values,
        depth: 0,
    };
    let v = parser.expr()?;
    (parser.at == toks.len()).then_some(v)
}

/// A name or a number: needs no parentheses when something multiplies it.
fn atomic(expression: &str) -> bool {
    !expression.is_empty()
        && expression
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

/// A number that may be an expression over the parameters: its value, and when it depends on
/// them the sum `k + c1 * a1 + c2 * a2 ...` whose atoms are expressions in SolidCraft's syntax.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Q {
    pub(crate) v: f64,
    terms: Vec<(f64, String)>,
    k: f64,
}

impl Q {
    pub(crate) fn num(v: f64) -> Self {
        Self {
            v,
            terms: Vec::new(),
            k: 0.0,
        }
    }

    pub(crate) fn atom(v: f64, expression: String) -> Self {
        Self {
            v,
            terms: vec![(1.0, expression)],
            k: 0.0,
        }
    }

    pub(crate) fn sym(&self) -> bool {
        !self.terms.is_empty()
    }

    fn constant(&self) -> f64 {
        if self.terms.is_empty() {
            self.v
        } else {
            self.k
        }
    }

    /// The same expression, with the value the surrounding arithmetic settled on.
    pub(crate) fn with_value(mut self, v: f64) -> Self {
        self.v = v;
        self
    }

    pub(crate) fn add(&self, other: &Q) -> Q {
        let v = self.v + other.v;
        if !self.sym() && !other.sym() {
            return Q::num(v);
        }
        let mut terms = self.terms.clone();
        for (c, a) in &other.terms {
            match terms.iter_mut().find(|(_, mine)| mine == a) {
                Some((mine, _)) => *mine += c,
                None => terms.push((*c, a.clone())),
            }
        }
        terms.retain(|(c, _)| c.abs() > 1e-12);
        if terms.is_empty() {
            return Q::num(v);
        }
        Q {
            v,
            terms,
            k: self.constant() + other.constant(),
        }
    }

    pub(crate) fn scaled(&self, f: f64) -> Q {
        if !self.sym() || f.abs() <= 1e-12 {
            return Q::num(self.v * f);
        }
        Q {
            v: self.v * f,
            terms: self.terms.iter().map(|(c, a)| (c * f, a.clone())).collect(),
            k: self.k * f,
        }
    }

    /// The sum written in SolidCraft's syntax, or `None` for a plain number.
    pub(crate) fn expression(&self) -> Option<String> {
        if !self.sym() {
            return None;
        }
        let alone = self.terms.len() == 1 && self.k.abs() <= 1e-12;
        let mut out = String::new();
        for (i, (c, a)) in self.terms.iter().enumerate() {
            let mag = c.abs();
            let body = if atomic(a) || (alone && *c > 0.0 && same(mag, 1.0)) {
                a.clone()
            } else {
                format!("({a})")
            };
            let piece = if same(mag, 1.0) {
                body
            } else if same(mag, 0.5) {
                format!("{body} / 2")
            } else {
                format!("{} * {body}", text(snap(mag)))
            };
            if i == 0 {
                if *c < 0.0 {
                    out.push('-');
                }
            } else {
                out.push_str(if *c < 0.0 { " - " } else { " + " });
            }
            out.push_str(&piece);
        }
        if self.k.abs() > 1e-12 {
            out.push_str(if self.k < 0.0 { " - " } else { " + " });
            out.push_str(&text(snap(self.k.abs())));
        }
        Some(out)
    }
}

/// A rigid or scaling placement: its matrix, and the three translation entries as numbers that
/// may depend on the parameters (the matrix part stays numeric).
#[derive(Clone, Debug)]
pub(crate) struct Place {
    pub(crate) m: M,
    pub(crate) t: [Q; 3],
}

impl Place {
    pub(crate) fn plain(m: M) -> Self {
        let t = std::array::from_fn(|i| {
            Q::num(m.get(i).and_then(|r| r.get(3)).copied().unwrap_or(0.0))
        });
        Self { m, t }
    }

    pub(crate) fn identity() -> Self {
        Self::plain(super::geometry::IDENTITY)
    }

    fn cell(&self, row: usize, col: usize) -> f64 {
        self.m
            .get(row)
            .and_then(|r| r.get(col))
            .copied()
            .unwrap_or(0.0)
    }

    /// `self` applied after `inner`: the matrix product, with the translations combined.
    pub(crate) fn then(&self, inner: &Place) -> Place {
        let m = mul(&self.m, &inner.m);
        let mut t = Vec::with_capacity(3);
        for i in 0..3 {
            let mut q = self.t.get(i).cloned().unwrap_or_default();
            for (k, inner_t) in inner.t.iter().enumerate() {
                q = q.add(&inner_t.scaled(self.cell(i, k)));
            }
            let v = m.get(i).and_then(|r| r.get(3)).copied().unwrap_or(0.0);
            t.push(if q.sym() { q.with_value(v) } else { Q::num(v) });
        }
        let [a, b, c]: [Q; 3] = match t.try_into() {
            Ok(t) => t,
            Err(_) => return Place::plain(m),
        };
        Place { m, t: [a, b, c] }
    }

    /// The placement that undoes this one, or `None` when it flattens space.
    pub(crate) fn inverse(&self) -> Option<Place> {
        let m = super::geometry::invert(&self.m)?;
        let linear = Place::plain(m);
        let t = std::array::from_fn(|i| {
            let mut q = Q::num(0.0);
            for (k, mine) in self.t.iter().enumerate() {
                q = q.add(&mine.scaled(-linear.cell(i, k)));
            }
            let v = linear.cell(i, 3);
            if q.sym() {
                q.with_value(v)
            } else {
                Q::num(v)
            }
        });
        Some(Place { m, t })
    }

    /// `self * step * self^-1`: `step` carried into the frame this placement makes.
    pub(crate) fn conjugate(&self, step: &Place) -> Option<Place> {
        Some(self.then(step).then(&self.inverse()?))
    }

    /// This placement raised to the power `k`.
    pub(crate) fn power(&self, k: usize) -> Place {
        let mut out = Place::identity();
        for _ in 0..k {
            out = out.then(self);
        }
        out
    }

    /// Where the placement puts the point `p`.
    pub(crate) fn apply(&self, p: &[Q; 3]) -> [Q; 3] {
        let mut out = Vec::with_capacity(3);
        for i in 0..3 {
            let mut q = self.t.get(i).cloned().unwrap_or_default();
            for (k, pk) in p.iter().enumerate() {
                q = q.add(&pk.scaled(self.cell(i, k)));
            }
            out.push(q);
        }
        match out.try_into() {
            Ok(q) => q,
            Err(_) => [Q::num(0.0), Q::num(0.0), Q::num(0.0)],
        }
    }

    /// The placement's action on a point of the xy plane.
    pub(crate) fn apply2(&self, p: &[Q; 2]) -> [Q; 2] {
        let [x, y, _] = self.apply(&[p[0].clone(), p[1].clone(), Q::num(0.0)]);
        [x, y]
    }

    /// Whether the matrix part is the identity (a pure translation).
    pub(crate) fn translation_only(&self) -> bool {
        (0..3).all(|i| (0..3).all(|j| same(self.cell(i, j), if i == j { 1.0 } else { 0.0 })))
    }
}

/// The design's parameters as the expressions see them.
#[derive(Default)]
pub(crate) struct Params {
    /// The script's name for each parameter, to the name written in the design.
    names: BTreeMap<String, String>,
    /// The written name's value.
    values: BTreeMap<String, f64>,
}

impl Params {
    pub(crate) fn insert(&mut self, script_name: &str, written: &str, value: f64) {
        self.names
            .insert(script_name.to_owned(), written.to_owned());
        self.values.insert(written.to_owned(), value);
    }

    /// The expression `source` (OpenSCAD syntax, over the script's variables) as SolidCraft
    /// reads it, or `None` when it uses anything the two languages do not share.
    pub(crate) fn translate(&self, source: &str) -> Option<String> {
        let toks = lex(source)?;
        let mut out = Vec::with_capacity(toks.len());
        for (i, t) in toks.iter().enumerate() {
            match t {
                Tok::Id(name) => {
                    let call = toks.get(i + 1) == Some(&Tok::Op('('));
                    if call {
                        if !FUNCTIONS.contains(&name.as_str()) {
                            return None;
                        }
                        out.push(t.clone());
                    } else if let Some(written) = self.names.get(name) {
                        out.push(Tok::Id(written.clone()));
                    } else if name == "PI" {
                        out.push(Tok::Id("pi".to_owned()));
                    } else {
                        return None;
                    }
                }
                other => out.push(other.clone()),
            }
        }
        let rendered = render(&simplify(out));
        evaluate(&rendered, &self.values)?;
        Some(rendered)
    }

    /// Whether `expression` comes to `value` with the parameters' values.
    pub(crate) fn agrees(&self, expression: &str, value: f64) -> bool {
        evaluate(expression, &self.values)
            .is_some_and(|got| (got - value).abs() <= 1e-9 * got.abs().max(value.abs()).max(1.0))
    }

    /// `expression` for the value `value`, when it translates and agrees.
    fn atom(&self, expression: Option<&str>, value: f64) -> Option<String> {
        let written = self.translate(expression?)?;
        self.agrees(&written, value).then_some(written)
    }

    /// Names an argument that depends on parameters but is written as its value.
    pub(crate) fn unbound(
        &self,
        src: &ArgSource,
        what: &str,
        value: Option<f64>,
        notes: &mut Notes,
    ) {
        let names = src
            .refs
            .iter()
            .map(|r| format!("`{r}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let written = match value {
            Some(v) => format!("its value {}", text(v)),
            None => "its values".to_owned(),
        };
        notes.push(
            Severity::Degraded,
            "openscad/parameter-expression",
            format!(
                "`{}` in {what} depends on {names}: SolidCraft cannot take that as an expression, so it is written as {written} and editing {names} will not update it",
                src.expr.trim(),
            ),
        );
    }

    /// An argument's value as a number tied to the parameters it was written from.
    pub(crate) fn bind(
        &self,
        src: Option<&ArgSource>,
        value: f64,
        what: &str,
        notes: &mut Notes,
    ) -> Q {
        let Some(src) = src.filter(|s| !s.refs.is_empty()) else {
            return Q::num(value);
        };
        if !value.is_finite() {
            return Q::num(value);
        }
        match self.atom(src.param_expr.as_deref(), value) {
            Some(written) => Q::atom(value, written),
            None => {
                self.unbound(src, what, Some(value), notes);
                Q::num(value)
            }
        }
    }

    /// A vector argument, element by element. With `broadcast`, a single number stands for every
    /// element (`cube(w)`).
    pub(crate) fn vector<const N: usize>(
        &self,
        src: Option<&ArgSource>,
        values: [f64; N],
        broadcast: bool,
        what: &str,
        notes: &mut Notes,
    ) -> [Q; N] {
        let mut out = values.map(Q::num);
        let Some(src) = src.filter(|s| !s.refs.is_empty()) else {
            return out;
        };
        if !src.items.is_empty() {
            for (q, (value, item)) in out.iter_mut().zip(values.iter().zip(src.items.iter())) {
                *q = self.bind(Some(item), *value, what, notes);
            }
            return out;
        }
        let first = values.first().copied().unwrap_or(0.0);
        if broadcast && values.iter().all(|v| same(*v, first)) {
            if let Some(written) = self.atom(src.param_expr.as_deref(), first) {
                return values.map(|v| Q::atom(v, written.clone()));
            }
        }
        self.unbound(src, what, Some(first), notes);
        out
    }

    /// How many times a `for` loop runs, from the range it loops over: `[a:b]` or `[a:step:b]`.
    pub(crate) fn count(&self, src: Option<&ArgSource>, n: usize, notes: &mut Notes) -> Q {
        let value = n as f64;
        let Some(src) = src.filter(|s| !s.refs.is_empty()) else {
            return Q::num(value);
        };
        match self.range_count(src.param_expr.as_deref(), value) {
            Some(written) => Q::atom(value, written),
            None => {
                self.unbound(src, "a loop's range", Some(value), notes);
                Q::num(value)
            }
        }
    }

    fn range_count(&self, range: Option<&str>, value: f64) -> Option<String> {
        let inner = range?.trim().strip_prefix('[')?.strip_suffix(']')?;
        let mut parts: Vec<String> = Vec::new();
        let mut depth = 0i32;
        let mut current = String::new();
        for c in inner.chars() {
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                _ => {}
            }
            if c == ':' && depth == 0 {
                parts.push(std::mem::take(&mut current));
            } else {
                current.push(c);
            }
        }
        parts.push(current);
        let translated: Option<Vec<String>> =
            parts.iter().map(|part| self.translate(part)).collect();
        let (from, step, to) = match translated?.as_slice() {
            [from, to] => (from.clone(), None, to.clone()),
            [from, step, to] => (from.clone(), Some(step.clone()), to.clone()),
            _ => return None,
        };
        let span = if from == "0" {
            to.clone()
        } else {
            format!("({to}) - ({from})")
        };
        let written = match (&step, span.strip_suffix(" - 1")) {
            (None, Some(whole)) if from == "0" => whole.to_owned(),
            (None, _) => format!("floor({span}) + 1"),
            (Some(step), _) => format!("floor(({span}) / ({step})) + 1"),
        };
        let written = self.translate(&written)?;
        self.agrees(&written, value).then_some(written)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn params(list: &[(&str, f64)]) -> Params {
        let mut p = Params::default();
        for (name, value) in list {
            p.insert(name, name, *value);
        }
        p
    }

    #[test]
    fn script_expressions_become_solidcraft_expressions() {
        let p = params(&[("width", 20.0), ("n", 4.0)]);
        assert_eq!(p.translate("(width)").as_deref(), Some("width"));
        assert_eq!(p.translate("[(width)/2]"), None);
        assert_eq!(p.translate("(width)/2").as_deref(), Some("width / 2"));
        assert_eq!(
            p.translate("max((width), 3) + 1e-3").as_deref(),
            Some("max(width, 3) + 1e-3")
        );
        assert_eq!(p.translate("PI * (n)").as_deref(), Some("pi * n"));
        assert_eq!(p.translate("-(width) * 2").as_deref(), Some("-width * 2"));
        assert_eq!(p.translate("sin(30) * n").as_deref(), Some("sin(30) * n"));
        for refused in [
            "width % 3",
            "[1, 2]",
            "a ? 1 : 2",
            "other * 2",
            "\"x\"",
            "1 // 2",
            "sign(n)",
            "atan(n)",
            "$fn * 2",
            "width(2)",
            "1 / 0",
        ] {
            assert!(p.translate(refused).is_none(), "{refused}");
        }
    }

    #[test]
    fn an_expression_is_checked_against_the_number_it_stands_for() {
        let p = params(&[("width", 20.0)]);
        assert!(p.agrees("width / 2", 10.0));
        assert!(!p.agrees("width / 2", 11.0));
        assert!(p.agrees("sin(30) * 4", 2.0));
        assert!(p.agrees("round(2.5) + floor(-0.5)", 2.0));
    }

    #[test]
    fn sums_keep_their_parameters() {
        let a = Q::atom(20.0, "width".to_owned());
        let half = a.scaled(0.5);
        assert_eq!(half.expression().as_deref(), Some("width / 2"));
        let moved = half.add(&Q::num(3.0));
        assert_eq!(moved.expression().as_deref(), Some("width / 2 + 3"));
        assert!((moved.v - 13.0).abs() < 1e-12);
        let flipped = moved.scaled(-1.0);
        assert_eq!(flipped.expression().as_deref(), Some("-width / 2 - 3"));
        let gone = a.add(&a.scaled(-1.0));
        assert!(!gone.sym());
        let composite = Q::atom(4.0, "w + 1".to_owned());
        assert_eq!(composite.expression().as_deref(), Some("w + 1"));
        assert_eq!(
            composite.scaled(2.0).expression().as_deref(),
            Some("2 * (w + 1)")
        );
    }

    #[test]
    fn a_translation_follows_the_parameters_through_a_placement() {
        let mut shift = Place::identity();
        shift.m[0][3] = 20.0;
        shift.t[0] = Q::atom(20.0, "width".to_owned());
        let flip = Place::plain([
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]);
        let placed = flip.then(&shift);
        assert!((placed.m[0][3] + 20.0).abs() < 1e-12);
        assert_eq!(placed.t[0].expression().as_deref(), Some("-width"));
        assert!(!placed.t[1].sym());
        // A translation carried through itself is itself.
        let same_shift = shift.conjugate(&shift).unwrap();
        assert_eq!(same_shift.t[0].expression().as_deref(), Some("width"));
        let twice = shift.power(2);
        assert_eq!(twice.t[0].expression().as_deref(), Some("2 * width"));
    }

    #[test]
    fn a_loop_range_gives_its_count() {
        let p = params(&[("count", 4.0), ("lo", 1.0)]);
        let counted = |range: &str, n: usize| {
            let mut notes = Notes::default();
            let src = ArgSource {
                expr: range.to_owned(),
                param_expr: Some(range.to_owned()),
                refs: vec!["count".to_owned()],
                items: Vec::new(),
            };
            p.count(Some(&src), n, &mut notes).expression()
        };
        assert_eq!(counted("[0:(count)-1]", 4).as_deref(), Some("count"));
        assert_eq!(
            counted("[(lo):(count)]", 4).as_deref(),
            Some("floor(count - lo) + 1")
        );
        assert_eq!(
            counted("[0:2:(count)]", 3).as_deref(),
            Some("floor(count / 2) + 1")
        );
        assert_eq!(counted("[0:(count)-1]", 9), None, "a count that disagrees");
        assert_eq!(counted("[for (i = [0:3]) i]", 4), None);
    }
}
