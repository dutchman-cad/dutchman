//! The size expressions design fields hold: numbers with units, parameter names, `+ - * /`
//! and parentheses. They are only ever read into numbers or rewritten as SolidWorks equations,
//! never run.
use std::collections::{BTreeMap, BTreeSet};

/// The longest expression read, in characters.
const MAX_CHARS: usize = 4_096;
/// The most tokens in one expression, which also bounds how deep it can nest.
const MAX_TOKENS: usize = 256;
/// How many nodes one evaluation visits, parameters included.
const MAX_STEPS: usize = 10_000;

const TOO_DEEP: &str =
    "parameters that refer to each other this deeply are not supported yet in SolidWorks output";

/// What a number measures. Lengths are held in millimeters and angles in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Dim {
    None,
    Length,
    Angle,
}

#[derive(Debug)]
pub(crate) enum Node {
    Number(f64, Dim),
    Name(String),
    Negate(Box<Node>),
    Binary(char, Box<Node>, Box<Node>),
}

#[derive(Debug, PartialEq)]
enum Token {
    Number(f64),
    Name(String),
    Symbol(char),
}

fn unsupported(value: &str) -> String {
    format!("the size {value:?} is not supported yet in SolidWorks output")
}

fn tokens(value: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = value.chars().take(MAX_CHARS + 1).collect();
    if chars.len() > MAX_CHARS {
        return Err("expressions this long are not supported yet in SolidWorks output".to_owned());
    }
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        if c.is_whitespace() {
            at += 1;
        } else if c.is_ascii_digit() || c == '.' {
            let start = at;
            while chars
                .get(at)
                .is_some_and(|c| c.is_ascii_digit() || *c == '.')
            {
                at += 1;
            }
            // An exponent, only when digits follow it.
            if chars.get(at).is_some_and(|c| *c == 'e' || *c == 'E') {
                let mut end = at + 1;
                if chars.get(end).is_some_and(|c| *c == '+' || *c == '-') {
                    end += 1;
                }
                if chars.get(end).is_some_and(char::is_ascii_digit) {
                    while chars.get(end).is_some_and(char::is_ascii_digit) {
                        end += 1;
                    }
                    at = end;
                }
            }
            let text: String = chars.get(start..at).unwrap_or_default().iter().collect();
            out.push(Token::Number(text.parse().map_err(|_| unsupported(value))?));
        } else if c.is_alphabetic() || c == '_' {
            let start = at;
            while chars
                .get(at)
                .is_some_and(|c| c.is_alphanumeric() || *c == '_')
            {
                at += 1;
            }
            out.push(Token::Name(
                chars.get(start..at).unwrap_or_default().iter().collect(),
            ));
        } else if "+-*/()".contains(c) {
            out.push(Token::Symbol(c));
            at += 1;
        } else {
            return Err(unsupported(value));
        }
    }
    Ok(out)
}

/// A unit's kind and the factor to millimeters or degrees.
fn unit(name: &str) -> Option<(Dim, f64)> {
    Some(match name {
        "mm" => (Dim::Length, 1.0),
        "cm" => (Dim::Length, 10.0),
        "m" => (Dim::Length, 1000.0),
        "in" => (Dim::Length, 25.4),
        "deg" => (Dim::Angle, 1.0),
        "rad" => (Dim::Angle, 180.0 / std::f64::consts::PI),
        _ => return None,
    })
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
}

impl Parser<'_> {
    fn symbol(&mut self, wanted: &str) -> Option<char> {
        match self.tokens.get(self.at) {
            Some(Token::Symbol(c)) if wanted.contains(*c) => {
                self.at += 1;
                Some(*c)
            }
            _ => None,
        }
    }

    fn sum(&mut self) -> Option<Node> {
        let mut node = self.product()?;
        while let Some(op) = self.symbol("+-") {
            node = Node::Binary(op, Box::new(node), Box::new(self.product()?));
        }
        Some(node)
    }

    fn product(&mut self) -> Option<Node> {
        let mut node = self.factor()?;
        while let Some(op) = self.symbol("*/") {
            node = Node::Binary(op, Box::new(node), Box::new(self.factor()?));
        }
        Some(node)
    }

    fn factor(&mut self) -> Option<Node> {
        Some(if let Some(sign) = self.symbol("+-") {
            let inner = self.factor()?;
            if sign == '-' {
                Node::Negate(Box::new(inner))
            } else {
                inner
            }
        } else if self.symbol("(").is_some() {
            let inner = self.sum()?;
            self.symbol(")")?;
            inner
        } else {
            match self.tokens.get(self.at)? {
                Token::Number(number) => {
                    self.at += 1;
                    match self.tokens.get(self.at) {
                        Some(Token::Name(name)) => {
                            let (dim, scale) = unit(name)?;
                            self.at += 1;
                            Node::Number(number * scale, dim)
                        }
                        _ => Node::Number(*number, Dim::None),
                    }
                }
                Token::Name(name) => {
                    self.at += 1;
                    Node::Name(name.clone())
                }
                Token::Symbol(_) => return None,
            }
        })
    }
}

pub(crate) fn parse(value: &str) -> Result<Node, String> {
    let tokens = tokens(value)?;
    if tokens.len() > MAX_TOKENS {
        return Err("expressions this long are not supported yet in SolidWorks output".to_owned());
    }
    let mut parser = Parser {
        tokens: &tokens,
        at: 0,
    };
    match parser.sum() {
        Some(node) if parser.at == tokens.len() => Ok(node),
        _ => Err(unsupported(value)),
    }
}

/// The parameters an expression names directly.
pub(crate) fn names(node: &Node, out: &mut BTreeSet<String>) {
    match node {
        Node::Number(..) => {}
        Node::Name(name) => {
            out.insert(name.clone());
        }
        Node::Negate(inner) => names(inner, out),
        Node::Binary(_, a, b) => {
            names(a, out);
            names(b, out);
        }
    }
}

struct Evaluation<'a> {
    parameters: &'a BTreeMap<String, String>,
    steps: usize,
}

impl Evaluation<'_> {
    fn text(&mut self, value: &str, depth: usize) -> Result<(f64, Dim), String> {
        if depth > crate::generate::MAX_PARAMETER_DEPTH {
            return Err(TOO_DEEP.to_owned());
        }
        // A whole value that is a parameter's name, however it is spelled.
        let trimmed = value.trim().trim_matches(|c| c == '(' || c == ')').trim();
        let (sign, name) = match trimmed.strip_prefix('-') {
            Some(rest) => (-1.0, rest.trim()),
            None => (1.0, trimmed),
        };
        let name = name.trim_matches(|c| c == '(' || c == ')').trim();
        if let Some(solved) = self.parameters.get(name) {
            let (number, dim) = self.text(solved, depth + 1)?;
            return Ok((sign * number, dim));
        }
        let node = parse(value)?;
        self.node(&node, value, depth)
    }

    fn node(&mut self, node: &Node, value: &str, depth: usize) -> Result<(f64, Dim), String> {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return Err(TOO_DEEP.to_owned());
        }
        Ok(match node {
            Node::Number(number, dim) => (*number, *dim),
            Node::Name(name) => {
                let solved = self
                    .parameters
                    .get(name)
                    .ok_or_else(|| unsupported(value))?;
                self.text(solved, depth + 1)?
            }
            Node::Negate(inner) => {
                let (number, dim) = self.node(inner, value, depth)?;
                (-number, dim)
            }
            Node::Binary(op, a, b) => {
                let (a, da) = self.node(a, value, depth)?;
                let (b, db) = self.node(b, value, depth)?;
                match op {
                    '+' | '-' => {
                        if da != Dim::None && db != Dim::None && da != db {
                            return Err(unsupported(value));
                        }
                        let dim = if da == Dim::None { db } else { da };
                        (if *op == '+' { a + b } else { a - b }, dim)
                    }
                    '*' => {
                        if da != Dim::None && db != Dim::None {
                            return Err(unsupported(value));
                        }
                        (a * b, if da == Dim::None { db } else { da })
                    }
                    _ => {
                        if b == 0.0 {
                            return Err(format!("the size {value:?} divides by zero"));
                        }
                        let dim = match (da, db) {
                            (da, Dim::None) => da,
                            (da, db) if da == db => Dim::None,
                            _ => return Err(unsupported(value)),
                        };
                        (a / b, dim)
                    }
                }
            }
        })
    }
}

/// The value of an expression, and what it measures.
pub(crate) fn evaluate(
    value: &str,
    parameters: &BTreeMap<String, String>,
    depth: usize,
) -> Result<(f64, Dim), String> {
    let mut evaluation = Evaluation {
        parameters,
        steps: 0,
    };
    let (number, dim) = evaluation.text(value, depth)?;
    if number.is_finite() {
        Ok((number, dim))
    } else {
        Err(unsupported(value))
    }
}

/// An angle in degrees. A bare number is degrees.
pub(crate) fn angle(value: &str, parameters: &BTreeMap<String, String>) -> Result<f64, String> {
    match evaluate(value, parameters, 0)? {
        (number, Dim::None | Dim::Angle) => Ok(number),
        _ => Err(unsupported(value)),
    }
}

/// The right side of a SolidWorks equation for `node`: the same arithmetic, with parameters
/// as quoted global variables and units spelled where the document's own units could differ.
/// `None` when it names something that is not one of the `defined` global variables.
pub(crate) fn equation(
    node: &Node,
    want: Dim,
    defined: &BTreeSet<String>,
    parameters: &BTreeMap<String, String>,
) -> Option<String> {
    let dim = |node: &Node| {
        let mut evaluation = Evaluation {
            parameters,
            steps: 0,
        };
        evaluation
            .node(node, "", 0)
            .map(|(_, dim)| dim)
            .unwrap_or(Dim::None)
    };
    let inner = |node: &Node, want: Dim| -> Option<String> {
        let text = equation(node, want, defined, parameters)?;
        Some(if matches!(node, Node::Binary(..) | Node::Negate(_)) {
            format!("({text})")
        } else {
            text
        })
    };
    Some(match node {
        Node::Number(number, own) => {
            let kind = if *own == Dim::None { want } else { *own };
            let suffix = match kind {
                Dim::None => "",
                Dim::Length => "mm",
                Dim::Angle => "deg",
            };
            format!("{}{suffix}", crate::generate::decimal(*number))
        }
        Node::Name(name) => {
            if !defined.contains(name) {
                return None;
            }
            format!("\"{name}\"")
        }
        Node::Negate(node) => format!("-{}", inner(node, want)?),
        Node::Binary(op, a, b) => {
            let (want_a, want_b) = match op {
                '+' | '-' => (want, want),
                '*' => match (dim(a), dim(b)) {
                    (Dim::None, Dim::None) => (want, Dim::None),
                    (da, db) => (da, db),
                },
                _ => match (dim(a), dim(b)) {
                    (Dim::None, db) => (want, db),
                    (da, db) => (da, db),
                },
            };
            format!("{} {op} {}", inner(a, want_a)?, inner(b, want_b)?)
        }
    })
}
