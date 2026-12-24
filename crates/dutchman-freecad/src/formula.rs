//! SolidCraft's expression language restated in FreeCAD's.
//!
//! SolidCraft lets a bare number take a unit from what it is added to, FreeCAD does not, so each
//! unit is written out. Every operation is parenthesized, so that FreeCAD's precedence never
//! matters. What FreeCAD cannot say exactly is refused with a plain reason.
//!
//! The grammar follows `dutchman_solidcraft`'s evaluator, and each formula is worked out here as
//! well, so that a difference from the evaluated value is found before the macro is written.

use std::f64::consts::PI;

use dutchman_solidcraft::saved::{expression_tokens, unit_size, Spaced, Token};

const MAX_DEPTH: usize = 64;
const MAX_ARGUMENTS: usize = 64;
/// The longest formula written. Functions that repeat their argument could grow without end.
const MAX_TEXT: usize = 8192;
const RADIANS: f64 = PI / 180.0;

/// Powers of length and angle. Masses are not carried.
pub(crate) type Dims = [i8; 2];

pub(crate) const NONE: Dims = [0, 0];
pub(crate) const LENGTH: Dims = [1, 0];
pub(crate) const ANGLE: Dims = [0, 1];

/// What a parameter is to a formula that names it: its value in millimeters and radians, and
/// its powers. The error says why it cannot be named.
pub(crate) type Lookup<'a> = dyn Fn(&str) -> Option<Result<(usize, f64, Dims), String>> + 'a;

/// The units bare numbers are read in: a size in millimeters or radians, and FreeCAD's name.
#[derive(Clone, Copy)]
pub(crate) struct Bare {
    length: (f64, &'static str),
    angle: (f64, &'static str),
}

/// Units that are written under their own names.
const KEPT: [&str; 6] = ["mm", "cm", "m", "in", "deg", "rad"];

impl Bare {
    /// Bare numbers are in the unit of the parameter, else millimeters and degrees.
    pub(crate) fn of(unit: &str) -> Bare {
        let mut bare = Bare {
            length: (1.0, "mm"),
            angle: (RADIANS, "deg"),
        };
        let unit = unit.trim();
        let kept = KEPT.iter().copied().find(|kept| *kept == unit);
        if let (Some(kept), Some((size, dims))) = (kept, unit_size(unit)) {
            match dims {
                [1, 0, 0] => bare.length = (size, kept),
                [0, 1, 0] => bare.angle = (size, kept),
                _ => {}
            }
        }
        bare
    }

    fn size(self, [length, angle]: Dims) -> f64 {
        self.length.0.powi(length.into()) * self.angle.0.powi(angle.into())
    }

    /// One of the default unit with the powers `dims`.
    fn one(self, [length, angle]: Dims) -> String {
        let mut factors = Vec::new();
        for (name, power) in [(self.length.1, length), (self.angle.1, angle)] {
            match power {
                0 => {}
                1 => factors.push(format!("(1 {name})")),
                _ => factors.push(format!("((1 {name}) ^ ({power}))")),
            }
        }
        factors.join(" * ")
    }
}

#[derive(Clone)]
struct Term {
    text: String,
    /// In millimeters and radians.
    value: f64,
    dims: Dims,
    /// The number as written, when this is nothing but a number.
    number: Option<f64>,
    /// The unit's name, when this is nothing but one unit.
    unit: Option<&'static str>,
}

fn number(n: f64) -> Term {
    Term {
        text: if n < 0.0 {
            format!("(-{})", -n)
        } else {
            format!("{n}")
        },
        value: n,
        dims: NONE,
        number: Some(n),
        unit: None,
    }
}

fn made(text: String, value: f64, dims: Dims) -> Result<Term, String> {
    if !value.is_finite() {
        return Err("the result is not a finite number".to_owned());
    }
    if text.len() > MAX_TEXT {
        return Err("the FreeCAD form of this expression is too long".to_owned());
    }
    Ok(Term {
        text,
        value,
        dims,
        number: None,
        unit: None,
    })
}

fn unit(name: &str) -> Option<Result<Term, String>> {
    let (size, [length, angle, mass]) = unit_size(name)?;
    if mass != 0 {
        return Some(Err("masses are not carried into FreeCAD".to_owned()));
    }
    let dims = [length, angle];
    let kept = KEPT.iter().find(|kept| **kept == name).copied();
    let text = match kept {
        Some(kept) => format!("(1 {kept})"),
        None if dims == ANGLE => format!("({} deg)", size / RADIANS),
        None if dims == LENGTH => format!("({size} mm)"),
        None => format!("({size} * (1 mm) ^ ({length}))"),
    };
    Some(made(text, size, dims).map(|term| Term { unit: kept, ..term }))
}

/// `term` with the powers `dims`, a bare number taking the default unit.
fn scaled(term: Term, dims: Dims, bare: Bare) -> Result<Term, String> {
    if term.dims == dims {
        return Ok(term);
    }
    if term.dims != NONE {
        return Err("the units do not match".to_owned());
    }
    let value = term.value * bare.size(dims);
    let text = match (term.number, dims) {
        (Some(n), LENGTH) if n >= 0.0 => format!("({n} {})", bare.length.1),
        (Some(n), ANGLE) if n >= 0.0 => format!("({n} {})", bare.angle.1),
        _ => format!("({} * {})", term.text, bare.one(dims)),
    };
    made(text, value, dims)
}

/// Both in one unit, a bare number taking the other's.
fn same(a: Term, b: Term, bare: Bare) -> Result<(Term, Term), String> {
    let dims = if a.dims == NONE { b.dims } else { a.dims };
    Ok((scaled(a, dims, bare)?, scaled(b, dims, bare)?))
}

/// `term` as a plain number of the unit of size `size`, named `one`.
fn plain_of(term: &Term, size: f64, one: &str) -> Result<Term, String> {
    if term.dims == NONE {
        return Ok(term.clone());
    }
    made(format!("({} / {one})", term.text), term.value / size, NONE)
}

/// The value of a plain number times one of `one`, which has the powers `dims`.
fn with_unit(term: Term, size: f64, one: &str, dims: Dims) -> Result<Term, String> {
    if dims == NONE {
        return Ok(term);
    }
    made(format!("({} * {one})", term.text), term.value * size, dims)
}

fn sum(a: Term, b: Term, subtract: bool, bare: Bare) -> Result<Term, String> {
    let (a, b) = same(a, b, bare)?;
    let (sign, value) = if subtract {
        ('-', a.value - b.value)
    } else {
        ('+', a.value + b.value)
    };
    made(format!("({} {sign} {})", a.text, b.text), value, a.dims)
}

fn powers(a: Dims, b: Dims, f: impl Fn(i8, i8) -> Option<i8>) -> Result<Dims, String> {
    let mut out = NONE;
    for (out, (a, b)) in out.iter_mut().zip(a.into_iter().zip(b)) {
        *out = f(a, b)
            .filter(|power| (-16..=16).contains(power))
            .ok_or("the unit powers are too large")?;
    }
    Ok(out)
}

fn product(a: Term, b: Term, divide: bool) -> Result<Term, String> {
    if divide && b.value == 0.0 {
        return Err("division by zero".to_owned());
    }
    let dims = powers(a.dims, b.dims, |a, b| {
        if divide {
            a.checked_sub(b)
        } else {
            a.checked_add(b)
        }
    })?;
    let value = if divide {
        a.value / b.value
    } else {
        a.value * b.value
    };
    let text = match (a.number, b.unit) {
        // A number and its unit stay one quantity, as they were written.
        (Some(n), Some(name)) if !divide && n >= 0.0 => format!("({n} {name})"),
        _ => format!("({} {} {})", a.text, if divide { '/' } else { '*' }, b.text),
    };
    made(text, value, dims)
}

fn raise(base: Term, exponent: Term) -> Result<Term, String> {
    if exponent.dims != NONE {
        return Err("an exponent must be a plain number".to_owned());
    }
    let n = exponent.value;
    let whole = (n - n.round()).abs() < 1e-12 && n.abs() < 16.0;
    let k = if whole { n.round() as i8 } else { 0 };
    if base.dims != NONE && k == 0 && n != 0.0 {
        return Err("a value with units needs a small whole exponent".to_owned());
    }
    let dims = powers(base.dims, [k; 2], i8::checked_mul)?;
    made(
        format!("({} ^ {})", base.text, exponent.text),
        base.value.powf(n),
        dims,
    )
}

/// The remainder that is never negative, and zero when the quotient is all but whole, as
/// SolidCraft takes it. FreeCAD's `mod` keeps the sign of the dividend.
fn modulo(a: Term, b: Term, bare: Bare) -> Result<Term, String> {
    let (a, b) = same(a, b, bare)?;
    let dims = a.dims;
    let one = Bare::of("").one(dims);
    let size = Bare::of("").size(dims);
    let x = plain_of(&a, size, &one)?;
    let y = plain_of(&b, size, &one)?;
    if y.value == 0.0 {
        return Err("modulo by zero".to_owned());
    }
    let quotient = x.value / y.value;
    let whole = quotient.round();
    let exact = whole != 0.0 && (quotient - whole).abs() <= 4.0 * f64::EPSILON * whole.abs();
    let value = if exact {
        0.0
    } else {
        x.value.rem_euclid(y.value)
    };
    let (x, y) = (x.text, y.text);
    let q = format!("({x} / {y})");
    let near = format!(
        "abs({q} - round({q})) <= {:?} * abs(round({q}))",
        4.0 * f64::EPSILON
    );
    let rest = format!("mod(mod({x}; {y}) + abs({y}); abs({y}))");
    let text = format!("(round({q}) == 0 ? {rest} : ({near} ? 0 : {rest}))");
    with_unit(made(text, value, NONE)?, size, &one, dims)
}

fn comparison(name: &str, a: Term, b: Term, bare: Bare) -> Result<Term, String> {
    let (a, b) = same(a, b, bare)?;
    let one = Bare::of("").one(a.dims);
    let size = Bare::of("").size(a.dims);
    // SolidCraft compares in millimeters and radians, and sees values this close as equal.
    let size = if a.dims == ANGLE { 1.0 } else { size };
    let one = if a.dims == ANGLE {
        "(1 rad)".to_owned()
    } else {
        one
    };
    let x = plain_of(&a, size, &one)?;
    let y = plain_of(&b, size, &one)?;
    let close = (x.value - y.value).abs() <= 1e-9 * x.value.abs().max(y.value.abs()).max(1.0);
    let (x_value, y_value) = (x.value, y.value);
    let (x, y) = (x.text, y.text);
    let near = format!("abs({x} - {y}) <= 0.000000001 * max(abs({x}); abs({y}); 1)");
    let (holds, text) = match name {
        "lt" => (
            x_value < y_value && !close,
            format!("({near} ? 0 : ({x} < {y} ? 1 : 0))"),
        ),
        "le" => (
            x_value < y_value || close,
            format!("({near} ? 1 : ({x} < {y} ? 1 : 0))"),
        ),
        "gt" => (
            x_value > y_value && !close,
            format!("({near} ? 0 : ({x} > {y} ? 1 : 0))"),
        ),
        "ge" => (
            x_value > y_value || close,
            format!("({near} ? 1 : ({x} > {y} ? 1 : 0))"),
        ),
        "eq" => (close, format!("({near} ? 1 : 0)")),
        _ => (!close, format!("({near} ? 0 : 1)")),
    };
    made(text, if holds { 1.0 } else { 0.0 }, NONE)
}

/// `floor`, `ceil`, `round`, and `trunc` in the value's default unit, after SolidCraft's snap to
/// a whole number that rounding noise just misses.
fn whole(name: &str, a: &Term, bare: Bare) -> Result<Term, String> {
    let size = bare.size(a.dims);
    let one = bare.one(a.dims);
    let x = plain_of(a, size, &one)?;
    let near = x.value.round();
    let snapped = if (x.value - near).abs() <= (4.0 * f64::EPSILON * near.abs()).min(0.125) {
        near
    } else {
        x.value
    };
    let value = match name {
        "floor" => snapped.floor(),
        "ceil" => snapped.ceil(),
        "trunc" => snapped.trunc(),
        _ => snapped.round(),
    };
    let x = x.text;
    let limit = format!("min({:?} * abs(round({x})); 0.125)", 4.0 * f64::EPSILON);
    let text = format!("{name}(abs({x} - round({x})) <= {limit} ? round({x}) : {x})");
    with_unit(made(text, value, NONE)?, size, &one, a.dims)
}

fn call(name: &str, mut arguments: Vec<Term>, bare: Bare) -> Result<Term, String> {
    let wrong = || format!("{name} has the wrong number of arguments");
    if matches!(name, "min" | "max") {
        let mut dims = NONE;
        for argument in &arguments {
            if argument.dims != NONE {
                dims = argument.dims;
            }
        }
        let arguments = arguments
            .into_iter()
            .map(|argument| scaled(argument, dims, bare))
            .collect::<Result<Vec<_>, _>>()?;
        let value = arguments
            .iter()
            .map(|argument| argument.value)
            .reduce(|a, b| if name == "min" { a.min(b) } else { a.max(b) })
            .ok_or_else(wrong)?;
        let texts: Vec<&str> = arguments.iter().map(|a| a.text.as_str()).collect();
        return made(format!("{name}({})", texts.join("; ")), value, dims);
    }
    if name == "if" {
        if arguments.len() != 3 {
            return Err(wrong());
        }
        let (Some(otherwise), Some(then), Some(condition)) =
            (arguments.pop(), arguments.pop(), arguments.pop())
        else {
            return Err(wrong());
        };
        if condition.dims != NONE {
            return Err("a condition must be a plain number".to_owned());
        }
        let (then, otherwise) = same(then, otherwise, bare)?;
        let value = if condition.value != 0.0 {
            then.value
        } else {
            otherwise.value
        };
        let text = format!(
            "({} != 0 ? {} : {})",
            condition.text, then.text, otherwise.text
        );
        return made(text, value, then.dims);
    }
    let last = arguments.pop().ok_or_else(wrong)?;
    if let Some(first) = arguments.pop() {
        if !arguments.is_empty() {
            return Err(wrong());
        }
        return match name {
            "pow" => raise(first, last),
            "mod" => modulo(first, last, bare),
            "atan2" => {
                let (y, x) = same(first, last, bare)?;
                made(
                    format!("atan2({}; {})", y.text, x.text),
                    y.value.atan2(x.value),
                    ANGLE,
                )
            }
            "hypot" => {
                let (x, y) = same(first, last, bare)?;
                made(
                    format!("hypot({}; {})", x.text, y.text),
                    x.value.hypot(y.value),
                    x.dims,
                )
            }
            "lt" | "le" | "gt" | "ge" | "eq" | "ne" => comparison(name, first, last, bare),
            _ => Err(wrong()),
        };
    }
    let a = last;
    let plain = || {
        if a.dims == NONE {
            Ok(a.value)
        } else {
            Err(format!("{name} needs a plain number"))
        }
    };
    let simple =
        |freecad: &str, value: f64, dims: Dims| made(format!("{freecad}({})", a.text), value, dims);
    match name {
        "sin" | "cos" | "tan" => {
            let angle = match a.dims {
                ANGLE | NONE => scaled(a.clone(), ANGLE, bare)?,
                _ => return Err(format!("{name} needs an angle")),
            };
            let value = match name {
                "sin" => angle.value.sin(),
                "cos" => angle.value.cos(),
                _ => angle.value.tan(),
            };
            // As the evaluator rounds, so that the cosine of a right angle is zero.
            let value = if value.abs() < 1e-15 { 0.0 } else { value };
            made(format!("{name}({})", angle.text), value, NONE)
        }
        "asin" => simple("asin", plain()?.asin(), ANGLE),
        "acos" => simple("acos", plain()?.acos(), ANGLE),
        "atan" => simple("atan", plain()?.atan(), ANGLE),
        "sqrt" => {
            if a.dims.iter().any(|power| power % 2 != 0) || a.value < 0.0 {
                return Err("that square root is not defined".to_owned());
            }
            simple("sqrt", a.value.sqrt(), a.dims.map(|power| power / 2))
        }
        "abs" => simple("abs", a.value.abs(), a.dims),
        "sign" => {
            let x = plain_of(&a, Bare::of("").size(a.dims), &Bare::of("").one(a.dims))?;
            let value = if x.value == 0.0 {
                0.0
            } else {
                x.value.signum()
            };
            let x = x.text;
            made(format!("({x} > 0 ? 1 : ({x} < 0 ? -1 : 0))"), value, NONE)
        }
        "floor" | "ceil" | "round" | "trunc" => whole(name, &a, bare),
        "exp" => simple("exp", plain()?.exp(), NONE),
        "sinh" => simple("sinh", plain()?.sinh(), NONE),
        "cosh" => simple("cosh", plain()?.cosh(), NONE),
        "tanh" => simple("tanh", plain()?.tanh(), NONE),
        // SolidCraft's `log` is to base 10, and FreeCAD's is natural.
        "ln" => simple("log", plain()?.ln(), NONE),
        "log" | "log10" => simple("log10", plain()?.log10(), NONE),
        _ => Err(format!("FreeCAD has no exact form of the {name} function")),
    }
}

struct Parser<'a, 'b> {
    tokens: Vec<Spaced>,
    position: usize,
    depth: usize,
    lookup: &'a Lookup<'b>,
    bare: Bare,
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

    fn sums(&mut self) -> Result<Term, String> {
        self.enter()?;
        let mut value = self.products()?;
        loop {
            let subtract = if self.take('+') {
                false
            } else if self.take('-') {
                true
            } else {
                break;
            };
            let other = self.products()?;
            value = sum(value, other, subtract, self.bare)?;
        }
        self.depth -= 1;
        Ok(value)
    }

    fn products(&mut self) -> Result<Term, String> {
        let mut value = self.signed(true)?;
        loop {
            if self.take('*') {
                value = product(value, self.signed(true)?, false)?;
            } else if self.take('/') {
                value = product(value, self.signed(true)?, true)?;
            } else if self.take('%') {
                let other = self.signed(true)?;
                value = modulo(value, other, self.bare)?;
            } else if matches!(
                self.peek(),
                Some(Token::Word(_) | Token::Number(_) | Token::Sign('('))
            ) {
                value = product(value, self.signed(true)?, false)?;
            } else {
                return Ok(value);
            }
        }
    }

    /// `glue`: a number takes the unit written after it (not in an exponent).
    fn signed(&mut self, glue: bool) -> Result<Term, String> {
        let negate = self.peek() == Some(&Token::Sign('-'));
        if negate || self.peek() == Some(&Token::Sign('+')) {
            self.position += 1;
            self.enter()?;
            let value = self.signed(glue)?;
            self.depth -= 1;
            return if negate {
                made(format!("(-{})", value.text), -value.value, value.dims)
            } else {
                Ok(value)
            };
        }
        self.power(glue)
    }

    fn unit_at(&self, i: usize) -> bool {
        matches!(self.token(i), Some(Token::Word(word))
            if unit_size(word).is_some() && (self.lookup)(word).is_none())
            && self.token(i + 1) != Some(&Token::Sign('('))
    }

    fn power(&mut self, glue: bool) -> Result<Term, String> {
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
                    base = product(base, number(d), true)?;
                }
            }
            if self.unit_at(self.position) {
                let feet = matches!(self.peek(), Some(Token::Word(word)) if word == "ft");
                let unit = self.power(false)?;
                let whole = product(base, unit, false)?;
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
    fn with_inches(&mut self, feet: Term) -> Result<Term, String> {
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
        sum(feet, inches, false, self.bare)
    }

    fn atom(&mut self) -> Result<Term, String> {
        let token = self.peek().cloned();
        self.position += 1;
        match token {
            Some(Token::Number(n)) => Ok(number(n)),
            Some(Token::Sign('(')) => {
                let value = self.sums()?;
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
                            arguments.push(self.sums()?);
                            if self.take(')') {
                                break;
                            }
                            if !self.take(',') {
                                return Err(format!("{word} is not closed"));
                            }
                        }
                    }
                    return call(&word, arguments, self.bare);
                }
                if word == "pi" || word == "PI" {
                    return made("pi".to_owned(), PI, NONE);
                }
                match (self.lookup)(&word) {
                    Some(found) => {
                        let (index, value, dims) = found?;
                        made(format!("${index}$"), value, dims)
                    }
                    None => unit(&word)
                        .unwrap_or_else(|| Err(format!("there is no parameter {word:?}"))),
                }
            }
            _ => Err("a value is missing".to_owned()),
        }
    }
}

/// `text` as a FreeCAD expression with the powers `dims`, and its value in millimeters and
/// radians. A parameter is written as `$n$`, its place in the table.
pub(crate) fn translate(
    text: &str,
    lookup: &Lookup<'_>,
    dims: Dims,
    bare: Bare,
) -> Result<(String, f64), String> {
    let mut parser = Parser {
        tokens: expression_tokens(text)?,
        position: 0,
        depth: 0,
        lookup,
        bare,
    };
    let value = parser.sums()?;
    if parser.position < parser.tokens.len() {
        return Err("the expression has something left over".to_owned());
    }
    let value = scaled(value, dims, bare)?;
    Ok((value.text, value.value))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn said(text: &str, dims: Dims) -> Result<(String, f64), String> {
        let lookup = |name: &str| match name {
            "w" => Some(Ok((0, 10.0, LENGTH))),
            "n" => Some(Ok((1, 3.0, NONE))),
            _ => None,
        };
        translate(text, &lookup, dims, Bare::of("mm"))
    }

    #[test]
    fn bare_numbers_take_the_unit_of_what_they_join() {
        assert_eq!(said("w + 5", LENGTH).unwrap().0, "($0$ + (5 mm))");
        assert_eq!(said("2 * w", LENGTH).unwrap().0, "(2 * $0$)");
        assert_eq!(said("12", LENGTH).unwrap().0, "(12 mm)");
        assert_eq!(said("12 mm", LENGTH).unwrap().0, "(12 mm)");
        assert_eq!(said("n", NONE).unwrap().0, "$1$");
    }

    #[test]
    fn precedence_is_written_out() {
        assert_eq!(said("-2^2", NONE).unwrap(), ("(-(2 ^ 2))".to_owned(), -4.0));
        let (text, value) = said("w - 2 - 1 mm", LENGTH).unwrap();
        assert_eq!((text.as_str(), value), ("(($0$ - (2 mm)) - (1 mm))", 7.0));
    }

    #[test]
    fn functions_keep_their_meaning() {
        assert_eq!(said("sin(30)", NONE).unwrap().0, "sin((30 deg))");
        assert_eq!(said("log(100)", NONE).unwrap().0, "log10(100)");
        assert!((said("mod(-7, 3)", NONE).unwrap().1 - 2.0).abs() < 1e-12);
        assert!(said("asinh(1)", NONE).unwrap_err().contains("asinh"));
        assert!(said("w + 2 kg", LENGTH).is_err());
    }
}
