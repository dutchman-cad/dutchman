//! Evaluates SolidCraft parameter expressions: arithmetic, parentheses, units, parameters, and
//! functions. Lengths are millimeters, angles radians, and masses grams inside.
//!
//! `history/params/expression.rs` checks dimensions of mapped expressions but gives no values,
//! so it cannot serve here.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

pub(super) use super::inputs::InputKind;

const MAX_LENGTH: usize = 4096;
const MAX_DEPTH: usize = 64;
const MAX_ARGUMENTS: usize = 64;

/// A number with its powers of length, angle, and mass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Value {
    v: f64,
    dims: [i8; 3],
}

const NONE: [i8; 3] = [0, 0, 0];
const LENGTH: [i8; 3] = [1, 0, 0];
const ANGLE: [i8; 3] = [0, 1, 0];
const MASS: [i8; 3] = [0, 0, 1];
const AREA: [i8; 3] = [2, 0, 0];
const VOLUME: [i8; 3] = [3, 0, 0];
const RADIANS: f64 = std::f64::consts::PI / 180.0;

fn number(v: f64) -> Value {
    Value { v, dims: NONE }
}

fn unit(name: &str) -> Option<Value> {
    let (v, dims) = match name {
        "mm" => (1.0, LENGTH),
        "cm" => (10.0, LENGTH),
        "m" => (1000.0, LENGTH),
        "um" | "\u{b5}m" | "\u{3bc}m" => (0.001, LENGTH),
        "in" | "inch" => (25.4, LENGTH),
        "ft" => (304.8, LENGTH),
        "yd" => (914.4, LENGTH),
        "km" => (1_000_000.0, LENGTH),
        "mil" => (0.0254, LENGTH),
        "nm" => (1e-6, LENGTH),
        "deg" | "degree" | "degrees" | "°" => (RADIANS, ANGLE),
        "rad" => (1.0, ANGLE),
        "g" => (1.0, MASS),
        "kg" => (1000.0, MASS),
        "lb" => (453.592_37, MASS),
        "ml" => (1000.0, VOLUME),
        "mm³" => (1.0, VOLUME),
        "cm³" => (1000.0, VOLUME),
        "m³" => (1e9, VOLUME),
        "in³" => (16_387.064, VOLUME),
        "ft³" => (28_316_846.592, VOLUME),
        "mm²" => (1.0, AREA),
        "cm²" => (100.0, AREA),
        "m²" => (1e6, AREA),
        "in²" => (645.16, AREA),
        "ft²" => (92_903.04, AREA),
        _ => return None,
    };
    Some(Value { v, dims })
}

/// Millimeters in one of the design's length units.
pub(super) fn length_scale(units: &str) -> f64 {
    unit(units.trim())
        .filter(|u| u.dims == LENGTH)
        .map_or(1.0, |u| u.v)
}

pub(super) fn kind_of_unit(name: &str) -> InputKind {
    match name.trim() {
        "" | "none" | "unitless" => InputKind::Unitless,
        name => match unit(name).map(|u| u.dims) {
            Some(ANGLE) => InputKind::Angle,
            Some(LENGTH) | None => InputKind::Length,
            Some(_) => InputKind::Other,
        },
    }
}

/// How bare numbers are read.
#[derive(Clone, Copy)]
struct Defaults {
    length: f64,
    angle: f64,
    mass: f64,
    area: f64,
    volume: f64,
}

impl Defaults {
    /// Bare numbers are in the parameter's unit. An area or a volume without one follows the
    /// design's length unit, `scale`, whatever the unit of a length parameter.
    fn for_unit(name: &str, scale: f64) -> Defaults {
        let mut defaults = Defaults {
            length: scale,
            angle: RADIANS,
            mass: 1000.0,
            area: scale * scale,
            volume: scale * scale * scale,
        };
        if let Some(u) = unit(name.trim()) {
            match u.dims {
                LENGTH => defaults.length = u.v,
                ANGLE => defaults.angle = u.v,
                MASS => defaults.mass = u.v,
                AREA => defaults.area = u.v,
                VOLUME => defaults.volume = u.v,
                _ => {}
            }
        }
        defaults
    }

    fn scale(self, dims: [i8; 3]) -> f64 {
        match dims {
            LENGTH => self.length,
            AREA => self.area,
            VOLUME => self.volume,
            ANGLE => self.angle,
            MASS => self.mass,
            _ => 1.0,
        }
    }
}

/// A value as a parameter reports it: degrees for an angle.
pub(super) fn reported(value: Value, kind: InputKind) -> f64 {
    rounded(if kind == InputKind::Angle {
        value.v / RADIANS
    } else {
        value.v
    })
}

pub(super) fn from_reported(v: f64, unit_name: &str) -> Value {
    let dims = dims_of_unit(unit_name);
    Value {
        v: if dims == ANGLE { v * RADIANS } else { v },
        dims,
    }
}

/// The powers a parameter in this unit has.
fn dims_of_unit(name: &str) -> [i8; 3] {
    match kind_of_unit(name) {
        InputKind::Other => unit(name.trim()).map_or(NONE, |u| u.dims),
        kind => kind_dims(kind),
    }
}

/// `v` without the last bits of rounding noise.
pub(super) fn rounded(v: f64) -> f64 {
    format!("{v:.11e}").parse().unwrap_or(v)
}

fn kind_dims(kind: InputKind) -> [i8; 3] {
    match kind {
        InputKind::Length => LENGTH,
        InputKind::Angle => ANGLE,
        InputKind::Unitless | InputKind::Other => NONE,
    }
}

/// `value` with the powers `dims`, a bare number taking the default unit.
fn to_dims(value: Value, dims: [i8; 3], defaults: Defaults) -> Result<Value, String> {
    let out = if value.dims == dims {
        value
    } else if value.dims == NONE {
        Value {
            v: value.v * defaults.scale(dims),
            dims,
        }
    } else {
        return Err("the expression has the wrong unit".to_owned());
    };
    if out.v.is_finite() {
        Ok(out)
    } else {
        Err("the result is not a finite number".to_owned())
    }
}

type Lookup<'a> = dyn Fn(&str) -> Option<Result<Value, String>> + 'a;

/// The value of `text` as a `kind`: millimeters, degrees, or a plain number. `scale` is the
/// millimeters in a bare length.
pub(super) fn evaluate(
    text: &str,
    lookup: &Lookup<'_>,
    kind: InputKind,
    scale: f64,
) -> Result<f64, String> {
    let defaults = Defaults::for_unit("", scale);
    let value = to_dims(parse(text, lookup, defaults)?, kind_dims(kind), defaults)?;
    Ok(if kind == InputKind::Angle {
        value.v / RADIANS
    } else {
        value.v
    })
}

/// A named expression to resolve.
pub(super) struct Source {
    pub(super) name: String,
    pub(super) expression: String,
    pub(super) unit: String,
    pub(super) model: bool,
    /// Why there is no expression to evaluate.
    pub(super) refused: Option<String>,
}

/// Evaluates every source after the ones it names, without recursing between them, so a long
/// chain or a cycle cannot exhaust the stack.
pub(super) fn resolve(sources: &[Source], scale: f64) -> HashMap<String, Result<Value, String>> {
    let by_name: HashMap<&str, &Source> = sources.iter().map(|s| (s.name.as_str(), s)).collect();
    let mut done: HashMap<String, Result<Value, String>> = HashMap::new();
    let mut visiting: HashSet<&str> = HashSet::new();
    for first in sources {
        let mut stack = vec![first];
        while let Some(source) = stack.last().copied() {
            if done.contains_key(&source.name) {
                stack.pop();
                continue;
            }
            if visiting.insert(&source.name) {
                let before = stack.len();
                for name in names(&source.expression) {
                    if let Some(next) = by_name.get(name.as_str()) {
                        if !done.contains_key(&name) && !visiting.contains(name.as_str()) {
                            stack.push(next);
                        }
                    }
                }
                if stack.len() > before {
                    continue;
                }
            }
            let lookup = |name: &str| {
                by_name.contains_key(name).then(|| {
                    done.get(name)
                        .cloned()
                        .unwrap_or_else(|| Err(format!("parameter {name:?} depends on itself")))
                })
            };
            let defaults = Defaults::for_unit(&source.unit, scale);
            let value = match &source.refused {
                Some(why) => Err(why.clone()),
                None => parse(&source.expression, &lookup, defaults)
                    .and_then(|value| to_dims(value, dims_of_unit(&source.unit), defaults)),
            };
            done.insert(source.name.clone(), value);
            stack.pop();
        }
    }
    done
}

/// One word of an expression, as SolidCraft reads it.
#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Number(f64),
    Word(String),
    Sign(char),
}

/// A word and how it was written.
#[derive(Clone, Debug, PartialEq)]
pub struct Spaced {
    pub token: Token,
    /// Whether space precedes it.
    pub spaced: bool,
}

/// The words of an expression, for a writer that restates it in another language.
pub fn expression_tokens(text: &str) -> Result<Vec<Spaced>, String> {
    lex(text)
}

/// The size of a unit in millimeters, radians, and grams, with its powers of length, angle,
/// and mass.
pub fn unit_size(name: &str) -> Option<(f64, [i8; 3])> {
    unit(name).map(|unit| (unit.v, unit.dims))
}

pub(super) fn names(text: &str) -> Vec<String> {
    let Ok(tokens) = lex(text) else {
        return Vec::new();
    };
    tokens
        .into_iter()
        .filter_map(|t| match t.token {
            Token::Word(word) => Some(word),
            _ => None,
        })
        .collect()
}

fn lex(text: &str) -> Result<Vec<Spaced>, String> {
    if text.len() > MAX_LENGTH {
        return Err("the expression is too long".to_owned());
    }
    let text = folded(text);
    let text = defined(&text).trim_start();
    let chars: Vec<char> = text.strip_prefix('=').unwrap_or(text).chars().collect();
    let at = |i: usize| chars.get(i).copied();
    let digit = |i: usize| at(i).is_some_and(|c| c.is_ascii_digit());
    let mut tokens: Vec<Spaced> = Vec::new();
    // Open parentheses, true for a function call's, where a comma separates arguments.
    let mut calls: Vec<bool> = Vec::new();
    let mut spaced = false;
    let mut i = 0;
    while let Some(c) = at(i) {
        if c.is_whitespace() {
            spaced = true;
            i += 1;
            continue;
        }
        // A comma starts a number (`,5`) where an operand is expected, outside a call.
        let leading_comma = c == ','
            && calls.last() != Some(&true)
            && digit(i + 1)
            && match tokens.last().map(|t| &t.token) {
                None => true,
                Some(Token::Sign(sign)) => "(+-*/^".contains(*sign),
                Some(_) => false,
            };
        let token = if c.is_ascii_digit() || c == '.' || leading_comma {
            let start = i;
            if leading_comma {
                i += 1;
            }
            while at(i).is_some_and(|c| c.is_ascii_digit() || c == '.') {
                i += 1;
            }
            let has_point = chars.get(start..i).is_some_and(|s| s.contains(&'.'));
            if calls.last() != Some(&true)
                && !leading_comma
                && !has_point
                && at(i) == Some(',')
                && digit(i + 1)
            {
                i += 1;
                while digit(i) {
                    i += 1;
                }
            }
            if matches!(at(i), Some('e' | 'E')) {
                let sign = matches!(at(i + 1), Some('+' | '-'));
                let first = i + if sign { 2 } else { 1 };
                if digit(first) {
                    i = first;
                    while digit(i) {
                        i += 1;
                    }
                }
            }
            let word: String = chars.get(start..i).unwrap_or_default().iter().collect();
            let mut value = word
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("{word:?} is not a number"))?;
            // `2 1/8` is one number, two and an eighth.
            if word.chars().all(|c| c.is_ascii_digit()) {
                if let Some((fraction, end)) = fraction(&chars, i, calls.last() == Some(&true)) {
                    value += fraction;
                    i = end;
                }
            }
            Token::Number(value)
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while at(i).is_some_and(|c| c.is_alphanumeric() || c == '_') {
                i += 1;
            }
            Token::Word(chars.get(start..i).unwrap_or_default().iter().collect())
        } else {
            i += 1;
            match c {
                '°' => Token::Word("deg".to_owned()),
                '"' | '″' => Token::Word("in".to_owned()),
                '\'' | '′' => Token::Word("ft".to_owned()),
                '×' | '·' => Token::Sign('*'),
                '÷' => Token::Sign('/'),
                '−' => Token::Sign('-'),
                ';' => Token::Sign(','),
                '(' => {
                    calls.push(matches!(
                        tokens.last(),
                        Some(Spaced {
                            token: Token::Word(_),
                            ..
                        })
                    ));
                    Token::Sign('(')
                }
                ')' => {
                    calls.pop();
                    Token::Sign(')')
                }
                '+' | '-' | '*' | '/' | '^' | ',' | '%' => Token::Sign(c),
                _ => return Err(format!("unexpected {c:?}")),
            }
        };
        tokens.push(Spaced { token, spaced });
        spaced = false;
    }
    Ok(tokens)
}

/// The ASCII character a full-width form stands for, as Japanese, Chinese, and Korean input
/// methods type them: the set SolidCraft folds, which leaves letters as they are.
fn ascii_form(c: char) -> char {
    match c {
        '\u{ff05}' | '\u{ff08}'..='\u{ff19}' | '\u{ff3e}' => {
            char::from_u32(u32::from(c) - 0xfee0).unwrap_or(c)
        }
        '\u{3000}' => ' ',
        _ => c,
    }
}

fn folded(text: &str) -> Cow<'_, str> {
    if text.chars().all(|c| ascii_form(c) == c) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.chars().map(ascii_form).collect())
    }
}

/// The expression of a definition (`name = expression`), or `text` itself.
fn defined(text: &str) -> &str {
    let Some((name, expression)) = text.split_once('=') else {
        return text;
    };
    let name = name.trim();
    let name = name.strip_prefix('#').unwrap_or(name);
    let named = name
        .chars()
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    if named && !expression.trim_start().starts_with('=') {
        expression
    } else {
        text
    }
}

/// The proper fraction of a mixed number whose whole part ends at `i`: space, then `n/d` with
/// nothing after it that would continue the number. Its value, and where it ends.
fn fraction(chars: &[char], mut i: usize, in_call: bool) -> Option<(f64, usize)> {
    let at = |i: usize| chars.get(i).copied();
    let space = i;
    while matches!(at(i), Some(' ' | '\t')) {
        i += 1;
    }
    let digits = |mut i: usize| {
        let start = i;
        while at(i).is_some_and(|c| c.is_ascii_digit()) {
            i += 1;
        }
        let number = chars.get(start..i)?.iter().collect::<String>();
        Some((number.parse::<f64>().ok()?, i))
    };
    if i == space {
        return None;
    }
    let (numerator, slash) = digits(i)?;
    if at(slash) != Some('/') {
        return None;
    }
    let (denominator, end) = digits(slash + 1)?;
    let continues = match at(end) {
        Some('.') => true,
        Some(',') => !in_call && at(end + 1).is_some_and(|c| c.is_ascii_digit()),
        Some('e' | 'E') => at(end + 1).is_some_and(|c| c.is_ascii_digit() || c == '-' || c == '+'),
        _ => false,
    };
    (numerator < denominator && !continues).then(|| (numerator / denominator, end))
}

/// Whether `text` is just a number, with or without a unit. SolidCraft reads such a feature
/// input in millimeters or degrees, whatever unit the design is in.
pub(super) fn is_literal(text: &str) -> bool {
    let text = folded(text);
    if defined(&text) != text {
        return false;
    }
    let Ok(tokens) = lex(&text) else {
        return false;
    };
    let mut tokens = tokens.into_iter().map(|t| t.token).peekable();
    tokens.next_if(|t| matches!(t, Token::Sign('-' | '+')));
    match (tokens.next(), tokens.next(), tokens.next()) {
        (Some(Token::Number(_)), None, _) => true,
        (Some(Token::Number(_)), Some(Token::Word(word)), None) => unit(&word).is_some(),
        _ => false,
    }
}

fn parse(text: &str, lookup: &Lookup<'_>, defaults: Defaults) -> Result<Value, String> {
    let mut parser = Parser {
        tokens: lex(text)?,
        position: 0,
        depth: 0,
        lookup,
        defaults,
    };
    let value = parser.sum()?;
    if parser.position < parser.tokens.len() {
        return Err("the expression has something left over".to_owned());
    }
    Ok(value)
}

struct Parser<'a, 'b> {
    tokens: Vec<Spaced>,
    position: usize,
    depth: usize,
    lookup: &'a Lookup<'b>,
    defaults: Defaults,
}

impl Parser<'_, '_> {
    fn token(&self, i: usize) -> Option<&Token> {
        self.tokens.get(i).map(|t| &t.token)
    }

    fn peek(&self) -> Option<&Token> {
        self.token(self.position)
    }

    fn take(&mut self, sign: char) -> bool {
        let found = self.peek() == Some(&Token::Sign(sign));
        if found {
            self.position += 1;
        }
        found
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            Err("the expression is nested too deeply".to_owned())
        } else {
            Ok(())
        }
    }

    fn sum(&mut self) -> Result<Value, String> {
        self.enter()?;
        let mut value = self.product()?;
        loop {
            let subtract = if self.take('+') {
                false
            } else if self.take('-') {
                true
            } else {
                break;
            };
            let other = self.product()?;
            value = add(value, other, subtract, self.defaults)?;
        }
        self.depth -= 1;
        Ok(value)
    }

    fn product(&mut self) -> Result<Value, String> {
        let mut value = self.signed(true)?;
        loop {
            if self.take('*') {
                value = multiply(value, self.signed(true)?, false)?;
            } else if self.take('/') {
                value = multiply(value, self.signed(true)?, true)?;
            } else if self.take('%') {
                let other = self.signed(true)?;
                value = modulo(value, other, self.defaults)?;
            } else {
                match self.peek() {
                    Some(Token::Word(_) | Token::Sign('(')) => {
                        value = multiply(value, self.signed(true)?, false)?;
                    }
                    Some(Token::Number(_)) => {
                        value = multiply(value, self.signed(true)?, false)?;
                    }
                    _ => return Ok(value),
                }
            }
        }
    }

    /// `glue`: a number takes the unit written after it (not in an exponent).
    fn signed(&mut self, glue: bool) -> Result<Value, String> {
        let negate = self.peek() == Some(&Token::Sign('-'));
        if negate || self.peek() == Some(&Token::Sign('+')) {
            self.position += 1;
            self.enter()?;
            let value = self.signed(glue)?;
            self.depth -= 1;
            return Ok(Value {
                v: if negate { -value.v } else { value.v },
                ..value
            });
        }
        self.power(glue)
    }

    fn unit_at(&self, i: usize) -> bool {
        matches!(self.token(i), Some(Token::Word(word)) if unit(word).is_some() && (self.lookup)(word).is_none())
            && self.token(i + 1) != Some(&Token::Sign('('))
    }

    fn power(&mut self, glue: bool) -> Result<Value, String> {
        let at = self.position;
        let is_number = matches!(self.peek(), Some(Token::Number(_)));
        let mut base = self.atom()?;
        if glue && is_number {
            // `1/2 in` is half an inch. After a division, only when written closed up.
            if let (Some(Token::Sign('/')), Some(Token::Number(d))) =
                (self.peek(), self.token(self.position + 1))
            {
                let d = *d;
                let after_division = at
                    .checked_sub(1)
                    .and_then(|i| self.token(i))
                    .is_some_and(|t| *t == Token::Sign('/'));
                let closed = self
                    .tokens
                    .get(self.position..self.position + 2)
                    .is_some_and(|t| t.iter().all(|t| !t.spaced));
                if self.unit_at(self.position + 2) && (!after_division || closed) {
                    self.position += 2;
                    base = multiply(base, number(d), true)?;
                }
            }
            if self.unit_at(self.position) {
                let feet = matches!(self.peek(), Some(Token::Word(word)) if word == "ft");
                let unit = self.power(false)?;
                let whole = multiply(base, unit, false)?;
                return if feet {
                    self.with_inches(whole)
                } else {
                    Ok(whole)
                };
            }
        }
        if self.take('^') {
            self.enter()?;
            let exponent = self.signed(false)?;
            self.depth -= 1;
            return raise(base, exponent);
        }
        Ok(base)
    }

    /// `5' 3"` is five feet and three inches, one length.
    fn with_inches(&mut self, feet: Value) -> Result<Value, String> {
        let start = self.position;
        let inch =
            |i| matches!(self.token(i), Some(Token::Word(word)) if word == "in" || word == "inch");
        let number = |i| matches!(self.token(i), Some(Token::Number(_)));
        let after = if self.token(start + 1) == Some(&Token::Sign('/')) && number(start + 2) {
            start + 3
        } else {
            start + 1
        };
        if feet.dims != LENGTH || !number(start) || !inch(after) {
            return Ok(feet);
        }
        let inches = self.power(true)?;
        if inches.dims != LENGTH {
            self.position = start;
            return Ok(feet);
        }
        Ok(Value {
            v: feet.v + inches.v,
            ..feet
        })
    }

    fn atom(&mut self) -> Result<Value, String> {
        let token = self.peek().cloned();
        self.position += 1;
        match token {
            Some(Token::Number(v)) => Ok(number(v)),
            Some(Token::Sign('(')) => {
                let value = self.sum()?;
                if self.take(')') {
                    Ok(value)
                } else {
                    Err("a parenthesis is not closed".to_owned())
                }
            }
            Some(Token::Word(word)) => {
                if self.take('(') {
                    let mut arguments = Vec::new();
                    if !self.take(')') {
                        loop {
                            if arguments.len() >= MAX_ARGUMENTS {
                                return Err(format!("{word} has too many arguments"));
                            }
                            arguments.push(self.sum()?);
                            if self.take(')') {
                                break;
                            }
                            if !self.take(',') {
                                return Err(format!("{word} is not closed"));
                            }
                        }
                    }
                    return call(&word, &arguments, self.defaults);
                }
                if word == "pi" || word == "PI" {
                    return Ok(number(std::f64::consts::PI));
                }
                (self.lookup)(&word)
                    .or_else(|| unit(&word).map(Ok))
                    .unwrap_or_else(|| Err(format!("there is no parameter {word:?}")))
            }
            _ => Err("a value is missing".to_owned()),
        }
    }
}

/// Both values in one unit, a bare number taking the other's.
fn same(a: Value, b: Value, defaults: Defaults) -> Result<([i8; 3], f64, f64), String> {
    let dims = if a.dims == NONE {
        b.dims
    } else if b.dims == NONE || a.dims == b.dims {
        a.dims
    } else {
        return Err("the units do not match".to_owned());
    };
    let scaled = |x: Value| {
        if x.dims == NONE {
            x.v * defaults.scale(dims)
        } else {
            x.v
        }
    };
    Ok((dims, scaled(a), scaled(b)))
}

fn add(a: Value, b: Value, subtract: bool, defaults: Defaults) -> Result<Value, String> {
    let (dims, x, y) = same(a, b, defaults)?;
    Ok(Value {
        v: if subtract { x - y } else { x + y },
        dims,
    })
}

fn combine(a: [i8; 3], b: [i8; 3], f: impl Fn(i8, i8) -> Option<i8>) -> Result<[i8; 3], String> {
    let mut out = NONE;
    for (out, (a, b)) in out.iter_mut().zip(a.into_iter().zip(b)) {
        *out = f(a, b)
            .filter(|p| (-16..=16).contains(p))
            .ok_or("the unit powers are too large")?;
    }
    Ok(out)
}

fn multiply(a: Value, b: Value, divide: bool) -> Result<Value, String> {
    if divide && b.v == 0.0 {
        return Err("division by zero".to_owned());
    }
    let dims = combine(a.dims, b.dims, |a, b| {
        if divide {
            a.checked_sub(b)
        } else {
            a.checked_add(b)
        }
    })?;
    Ok(Value {
        v: if divide { a.v / b.v } else { a.v * b.v },
        dims,
    })
}

fn modulo(a: Value, b: Value, defaults: Defaults) -> Result<Value, String> {
    let (dims, x, y) = same(a, b, defaults)?;
    if y == 0.0 {
        return Err("modulo by zero".to_owned());
    }
    let quotient = x / y;
    let whole = quotient.round();
    let exact = whole != 0.0 && (quotient - whole).abs() <= 4.0 * f64::EPSILON * whole.abs();
    Ok(Value {
        v: if exact { 0.0 } else { x.rem_euclid(y) },
        dims,
    })
}

fn raise(base: Value, exponent: Value) -> Result<Value, String> {
    if exponent.dims != NONE {
        return Err("an exponent must be a plain number".to_owned());
    }
    let n = exponent.v;
    let whole = (n - n.round()).abs() < 1e-12 && n.abs() < 16.0;
    let k = if whole { n.round() as i8 } else { 0 };
    if base.dims != NONE && k == 0 && n != 0.0 {
        return Err("a value with units needs a small whole exponent".to_owned());
    }
    Ok(Value {
        v: base.v.powf(n),
        dims: combine(base.dims, [k; 3], i8::checked_mul)?,
    })
}

fn call(name: &str, arguments: &[Value], defaults: Defaults) -> Result<Value, String> {
    let wrong = || format!("{name} has the wrong number of arguments");
    if matches!(name, "min" | "max") {
        let (first, rest) = arguments.split_first().ok_or_else(wrong)?;
        return rest.iter().try_fold(*first, |best, next| {
            let (dims, x, y) = same(best, *next, defaults)?;
            let v = if name == "min" { x.min(y) } else { x.max(y) };
            Ok(Value { v, dims })
        });
    }
    if name == "if" {
        let [condition, then, otherwise] = arguments else {
            return Err(wrong());
        };
        let (dims, x, y) = same(*then, *otherwise, defaults)?;
        let v = if plain(*condition)? != 0.0 { x } else { y };
        return Ok(Value { v, dims });
    }
    if let [a, b] = arguments {
        return match name {
            "pow" => raise(*a, *b),
            "mod" => modulo(*a, *b, defaults),
            "atan2" => {
                let (_, y, x) = same(*a, *b, defaults)?;
                Ok(Value {
                    v: y.atan2(x),
                    dims: ANGLE,
                })
            }
            "hypot" => {
                let (dims, x, y) = same(*a, *b, defaults)?;
                Ok(Value {
                    v: x.hypot(y),
                    dims,
                })
            }
            "lt" | "le" | "gt" | "ge" | "eq" | "ne" => {
                let (_, x, y) = same(*a, *b, defaults)?;
                // All six comparisons see values this close as equal.
                let near = (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0);
                let holds = match name {
                    "lt" => x < y && !near,
                    "le" => x < y || near,
                    "gt" => x > y && !near,
                    "ge" => x > y || near,
                    "eq" => near,
                    _ => !near,
                };
                Ok(number(if holds { 1.0 } else { 0.0 }))
            }
            _ => Err(wrong()),
        };
    }
    let [a] = arguments else {
        return Err(wrong());
    };
    let a = *a;
    let radians = || match a.dims {
        ANGLE => Ok(a.v),
        NONE => Ok(a.v * defaults.angle),
        _ => Err(format!("{name} needs an angle")),
    };
    let angle = |v| Value { v, dims: ANGLE };
    let value = match name {
        // Rounded, so that the cosine of a right angle is zero.
        "sin" => number(zeroed(radians()?.sin())),
        "cos" => number(zeroed(radians()?.cos())),
        "tan" => number(zeroed(radians()?.tan())),
        "asin" => angle(plain(a)?.asin()),
        "acos" => angle(plain(a)?.acos()),
        "atan" => angle(plain(a)?.atan()),
        "sqrt" => {
            if a.dims.iter().any(|p| p % 2 != 0) || a.v < 0.0 {
                return Err("that square root is not defined".to_owned());
            }
            Value {
                v: a.v.sqrt(),
                dims: a.dims.map(|p| p / 2),
            }
        }
        "abs" => Value { v: a.v.abs(), ..a },
        "sign" => number(if a.v == 0.0 { 0.0 } else { a.v.signum() }),
        "floor" | "ceil" | "round" | "trunc" => {
            let scale = if a.dims == NONE {
                1.0
            } else {
                defaults.scale(a.dims)
            };
            let x = a.v / scale;
            let near = x.round();
            let x = if (x - near).abs() <= (4.0 * f64::EPSILON * near.abs()).min(0.125) {
                near
            } else {
                x
            };
            let rounded = match name {
                "floor" => x.floor(),
                "ceil" => x.ceil(),
                "trunc" => x.trunc(),
                _ => x.round(),
            };
            Value {
                v: rounded * scale,
                ..a
            }
        }
        "exp" => number(plain(a)?.exp()),
        "sinh" => number(plain(a)?.sinh()),
        "cosh" => number(plain(a)?.cosh()),
        "tanh" => number(plain(a)?.tanh()),
        "asinh" => number(plain(a)?.asinh()),
        "acosh" => number(plain(a)?.acosh()),
        "atanh" => number(plain(a)?.atanh()),
        "ln" => number(plain(a)?.ln()),
        "log" | "log10" => number(plain(a)?.log10()),
        _ => return Err(format!("the function {name} is not supported yet")),
    };
    if value.v.is_finite() {
        Ok(value)
    } else {
        Err(format!("{name} is not defined for that value"))
    }
}

fn zeroed(v: f64) -> f64 {
    if v.abs() < 1e-15 {
        0.0
    } else {
        v
    }
}

fn plain(value: Value) -> Result<f64, String> {
    if value.dims == NONE {
        Ok(value.v)
    } else {
        Err("a plain number is needed".to_owned())
    }
}
