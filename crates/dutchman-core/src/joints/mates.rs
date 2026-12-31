//! SolidWorks mates as joints.
//!
//! A mate relates one plane or axis of a part to one of another part, and is rarely a joint by
//! itself: what two parts can still do is what all the mates between them leave together. Those
//! mates become one joint when they leave exactly the freedom that joint has. Every other mate
//! is a row that says why it is left out: nothing here is inferred from a mate that can't be
//! read, and the joint's frames are taken where the file places the parts, so nothing moves.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::{field, left_out, list, literal, nonempty, text, MAX_PATH};
use crate::placement::{compose, inverse, Placement3x4, IDENTITY};

type Vector = [f64; 3];
/// The part on one side of a mate, by its occurrence; `None` is the assembly itself.
type Part<'a> = Option<&'a str>;

/// Directions closer than this (the sine of their angle) are parallel.
const PARALLEL: f64 = 1e-6;
/// Points closer than this, in mm, are at one place: what placing by joints allows too.
const TOUCHING: f64 = 1e-3;
/// Directions further apart than this lean clearly. Between the two, which freedom is left can't
/// be told from the file's rounded numbers.
const LEANING: f64 = 1e-3;
/// Points further apart than this, in mm, are clearly at two places.
const APART: f64 = 1e-2;
/// The most parts one mate is tracked against by name; past it, it may join any two.
const MAX_TIES: usize = 8;
/// Half a turn about x: how the second frame of a joint meets the first, face to face.
const FACING: Placement3x4 = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, -1.0, 0.0, 0.0],
    [0.0, 0.0, -1.0, 0.0],
];

/// Whether a joint feature is a SolidWorks mate.
pub(super) fn is_mate(id: &str, feature: &Value) -> bool {
    id.starts_with("sldprt:")
        && feature
            .pointer("/definition/operation/kind")
            .and_then(Value::as_str)
            == Some("joint")
}

/// The mates of one assembly, in its order.
#[derive(Default)]
pub(super) struct Mates<'a> {
    mates: Vec<Mate<'a>>,
}

struct Mate<'a> {
    /// Its place among the joint rows, held by a null row until [`Mates::finish`].
    row: usize,
    id: &'a str,
    name: Option<&'a Value>,
    reading: Reading<'a>,
}

enum Reading<'a> {
    /// The two parts it relates, and how.
    Read([Part<'a>; 2], Relation),
    /// It holds nothing, and why.
    Off(String),
    /// It may hold parts in a way that can't be read, and why.
    Unread(Ties<'a>, String),
    /// It relates these parts, and the file places them where it does not hold.
    Unmet([Part<'a>; 2], String),
}

/// The parts a mate that can't be read may join.
#[derive(Default)]
struct Ties<'a> {
    parts: BTreeSet<Part<'a>>,
    /// How many of its sides name no part.
    unknown: usize,
}

/// A point and a direction in the assembly: a plane and its normal, or an axis.
#[derive(Clone, Copy)]
struct Line {
    at: Vector,
    along: Vector,
}

/// How a mate holds its two parts, in the assembly's coordinates where the file places them.
#[derive(Clone, Copy)]
enum Relation {
    /// Two planes stay parallel, at the distance they are.
    Plane(Line),
    /// Two axes stay on one line.
    Axis(Line),
    /// Two directions stay parallel.
    Parallel(Vector),
    /// Two directions keep the angle between them.
    Angle(Vector, Vector),
}

/// What the mates between two parts leave free together.
enum Freedom {
    Rigid(Line),
    Revolute(Line),
    Slider(Line),
    /// Something no joint Dutchman writes has, in words.
    Other(&'static str),
}

impl<'a> Mates<'a> {
    /// Reads one mate, whose row is the next of `out`.
    pub(super) fn push(
        &mut self,
        feature: &'a Value,
        occurrences: &BTreeMap<&str, &Value>,
        out: &mut Vec<Value>,
    ) {
        self.mates.push(Mate {
            row: out.len(),
            id: feature.get("id").and_then(Value::as_str).unwrap_or(""),
            name: feature.get("name"),
            reading: reading(feature, occurrences),
        });
        out.push(Value::Null);
    }

    /// Replaces the mates' rows with the joints they make together and, for each mate that is
    /// in none, the reason.
    pub(super) fn finish(self, occurrences: &BTreeMap<&str, &Value>, out: &mut Vec<Value>) {
        if self.mates.is_empty() {
            return;
        }
        let mut groups: BTreeMap<[Part; 2], Vec<(&Mate, Relation)>> = BTreeMap::new();
        let mut doubts = Doubts::default();
        for mate in &self.mates {
            match &mate.reading {
                Reading::Read(parts, relation) => {
                    groups
                        .entry(pair(*parts))
                        .or_default()
                        .push((mate, *relation));
                }
                Reading::Off(_) => {}
                Reading::Unread(ties, _) => doubts.unread(ties),
                Reading::Unmet(parts, _) => {
                    doubts.unmet.insert(pair(*parts));
                }
            }
        }
        let mut set = |mate: &Mate, row: Value| {
            if let Some(slot) = out.get_mut(mate.row) {
                *slot = row;
            }
        };
        for mate in &self.mates {
            if let Reading::Off(reason) | Reading::Unread(_, reason) | Reading::Unmet(_, reason) =
                &mate.reading
            {
                set(mate, mate.left_out(reason));
            }
        }
        for (parts, mates) in &groups {
            let relations: Vec<Relation> = mates.iter().map(|(_, relation)| *relation).collect();
            let joint = freedom(&relations)
                .and_then(|freedom| doubts.settle(parts, freedom))
                .and_then(|freedom| joint(&freedom, parts, mates, occurrences));
            match (joint, mates.split_first()) {
                (Ok(row), Some(((first, _), _))) => set(first, row),
                (Err(reason), _) => {
                    for (mate, _) in mates {
                        set(mate, mate.left_out(&reason));
                    }
                }
                (Ok(_), None) => {}
            }
        }
        // A mate that is part of a joint keeps no row of its own.
        out.retain(|row| !row.is_null());
    }
}

impl Mate<'_> {
    fn label(&self) -> &str {
        self.name
            .and_then(Value::as_str)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(self.id)
    }

    fn left_out(&self, reason: &str) -> Value {
        // The reason names the mate, which is no joint in the source program.
        left_out(
            self.id,
            None,
            &format!("mate \"{}\" is left out: {reason}", self.label()),
        )
    }
}

/// The two parts in one order, whichever way a mate names them.
fn pair([a, b]: [Part; 2]) -> [Part; 2] {
    if a <= b {
        [a, b]
    } else {
        [b, a]
    }
}

/// The pairs of parts whose freedom can't be told from the mates that were read.
#[derive(Default)]
struct Doubts<'a> {
    /// A mate that can't be read may join any two parts.
    any: bool,
    /// Parts such a mate joins to a part it does not name.
    with: BTreeSet<Part<'a>>,
    /// Pairs such a mate may join.
    pairs: BTreeSet<[Part<'a>; 2]>,
    /// Pairs with a mate that does not hold where the file places them.
    unmet: BTreeSet<[Part<'a>; 2]>,
}

impl<'a> Doubts<'a> {
    fn unread(&mut self, ties: &Ties<'a>) {
        let unknown = ties.unknown.max(2_usize.saturating_sub(ties.parts.len()));
        if unknown >= 2 || ties.parts.len() > MAX_TIES {
            self.any = true;
            return;
        }
        if unknown == 1 {
            self.with.extend(ties.parts.iter().copied());
        }
        for (index, a) in ties.parts.iter().enumerate() {
            for b in ties.parts.iter().skip(index + 1) {
                self.pairs.insert(pair([*a, *b]));
            }
        }
    }

    /// The freedom left to `parts`, unless a mate that was not read may take some of it. One
    /// that leaves none can't lose any: another mate only repeats what already holds.
    fn settle(&self, parts: &[Part<'a>; 2], freedom: Freedom) -> Result<Freedom, String> {
        if self.unmet.contains(parts) {
            return Err(
                "another mate between its parts does not hold where the file places them"
                    .to_owned(),
            );
        }
        let doubted = self.any
            || self.pairs.contains(parts)
            || parts.iter().any(|part| self.with.contains(part));
        match freedom {
            Freedom::Rigid(_) => Ok(freedom),
            _ if doubted => Err(
                "a mate that can't be read yet may hold its parts too, so what they leave free \
                 is not certain"
                    .to_owned(),
            ),
            _ => Ok(freedom),
        }
    }
}

/// One mate's parts and relation, or why it has none.
fn reading<'a>(feature: &'a Value, occurrences: &BTreeMap<&str, &Value>) -> Reading<'a> {
    let suppressed = feature
        .get("suppressed")
        .and_then(|value| {
            (value.get("kind").and_then(Value::as_str) == Some("literal")).then_some(value)
        })
        .and_then(|value| value.get("value"))
        .and_then(Value::as_bool);
    if suppressed == Some(true) {
        return Reading::Off("it is suppressed in the file".to_owned());
    }
    let unread = |reason: String| {
        let mut ties = Ties::default();
        collect_ties(feature.pointer("/definition/operation/value"), 0, &mut ties);
        Reading::Unread(ties, reason)
    };
    if suppressed.is_none() {
        return unread("whether it is suppressed can't be read yet".to_owned());
    }
    match relation(feature, occurrences) {
        Ok((parts, Ok(relation))) => Reading::Read(parts, relation),
        Ok((parts, Err(reason))) => Reading::Unmet(parts, reason),
        Err(reason) => unread(reason),
    }
}

/// The parts a mate names, wherever its picks are.
fn collect_ties<'a>(value: Option<&'a Value>, depth: usize, ties: &mut Ties<'a>) {
    let Some(value) = value.filter(|_| depth <= MAX_PATH) else {
        ties.unknown = ties.unknown.saturating_add(2);
        return;
    };
    match value {
        Value::Array(rows) => {
            for row in rows {
                collect_ties(Some(row), depth + 1, ties);
            }
        }
        Value::Object(fields) => {
            if let Some(picks) = fields.get("picks") {
                if picks.get("kind").and_then(Value::as_str) != Some("named") {
                    ties.unknown = ties.unknown.saturating_add(1);
                }
            }
            if fields.contains_key("target") {
                match fields.get("context") {
                    Some(context) => match context.pointer("/value/0/occurrence/value") {
                        Some(Value::String(id)) => {
                            ties.parts.insert(Some(id));
                        }
                        _ => ties.unknown = ties.unknown.saturating_add(1),
                    },
                    // The reader witnesses the geometry of the assembly's own entities. A pick
                    // with neither a part nor a witness is of a part it did not find.
                    None if fields.contains_key("witness") => {
                        ties.parts.insert(None);
                    }
                    None => ties.unknown = ties.unknown.saturating_add(1),
                }
                return;
            }
            for (name, row) in fields {
                // Entities past the second are kept as text, which names no part.
                if name == "native_options" {
                    let extra = row
                        .as_object()
                        .is_some_and(|options| options.keys().any(|key| key.contains("operand")));
                    ties.unknown = ties.unknown.saturating_add(usize::from(extra));
                } else {
                    collect_ties(Some(row), depth + 1, ties);
                }
            }
        }
        _ => {}
    }
}

/// How a mate holds its two parts; the inner error, why it does not where they are placed.
type Held<'a> = ([Part<'a>; 2], Result<Relation, String>);

fn relation<'a>(
    feature: &'a Value,
    occurrences: &BTreeMap<&str, &Value>,
) -> Result<Held<'a>, String> {
    let definition = field(feature, "definition")?;
    if ["unstated", "bindings"]
        .iter()
        .any(|name| definition.get(name).is_some_and(nonempty))
    {
        return Err("part of what it states can't be read yet".to_owned());
    }
    let joint = field(field(definition, "operation")?, "value")?;
    if joint.get("source_settings").is_some_and(nonempty) {
        return Err("its settings are not supported yet".to_owned());
    }
    let kind = field(joint, "kind")?;
    let family = text(kind, "kind")?;
    options(joint, family)?;
    let [a, b] = list(joint, "connectors")? else {
        return Err("it does not relate exactly two entities".to_owned());
    };
    let (a, b) = (side(a, occurrences)?, side(b, occurrences)?);
    let parts = [a.part, b.part];
    if a.part == b.part {
        return Err("it relates a part to itself".to_owned());
    }
    let planes = match (a.plane, b.plane) {
        (true, true) => true,
        (false, false) => false,
        _ => return Err("a plane mated with an axis is not supported yet".to_owned()),
    };
    let straight = a.straight && b.straight;
    let (a, b) = (a.line, b.line);
    let value = kind.get("value");
    let stated = |name: &str| value.and_then(|value| value.get(name));
    if stated("limits").is_some_and(nonempty) || stated("offset").is_some_and(nonempty) {
        return Err("its limits or offset are not supported yet".to_owned());
    }
    let parallel = length(cross(a.along, b.along)) <= PARALLEL;
    let apart = sub(b.at, a.at);
    let held = match (family, planes) {
        ("coincident" | "distance", true) => {
            let distance = if family == "distance" {
                literal(stated("distance").ok_or("its distance can't be read yet")?)?
            } else {
                0.0
            };
            let gap = dot(apart, a.along).abs();
            (parallel && (gap - distance).abs() <= TOUCHING).then_some(Relation::Plane(a))
        }
        // Round edges and faces have an axis too, but putting one on another can also stop the
        // slide along it, which only two straight edges are sure to leave.
        ("coincident", false) if !straight => {
            return Err(
                "a coincident mate between round edges or faces is not supported yet".to_owned(),
            );
        }
        ("coincident" | "concentric", false) => {
            let gap = length(reject(apart, a.along));
            (parallel && gap <= TOUCHING).then_some(Relation::Axis(a))
        }
        ("concentric", true) => return Err("it is not between two axes".to_owned()),
        ("parallel", _) => parallel.then_some(Relation::Parallel(a.along)),
        ("angle", true) => {
            let angle = literal(stated("angle").ok_or("its angle can't be read yet")?)?;
            let now = length(cross(a.along, b.along)).atan2(dot(a.along, b.along));
            ((now - angle).abs() <= PARALLEL).then_some(Relation::Angle(a.along, b.along))
        }
        ("perpendicular", _) => {
            (dot(a.along, b.along).abs() <= PARALLEL).then_some(Relation::Angle(a.along, b.along))
        }
        ("distance" | "angle", false) => {
            return Err(format!(
                "{family} mates between two axes are not supported yet"
            ));
        }
        ("tangent", _) => {
            return Err("tangent mates are not supported yet".to_owned());
        }
        _ => return Err("this kind of mate is not supported yet".to_owned()),
    };
    Ok((
        parts,
        held.ok_or_else(|| "it does not hold where the file places its parts".to_owned()),
    ))
}

/// Refuses the options whose effect on the joint is not known.
fn options(joint: &Value, family: &str) -> Result<(), String> {
    let native = joint.get("native_options").and_then(Value::as_object);
    let mut lock = None;
    for (name, option) in native.into_iter().flatten() {
        let set = option.pointer("/value/value").and_then(Value::as_bool);
        match (name.as_str(), set) {
            ("sldprt:lock_rotation", Some(true)) => {
                return Err("a locked rotation is not supported yet".to_owned());
            }
            ("sldprt:lock_rotation", Some(false)) => lock = Some(false),
            // A dimension's flip only chooses the side its parts are on, which their stored
            // placement shows, but no file has shown a flipped one read right.
            ("sldprt:dimension_flip", Some(true)) => {
                return Err("a flipped dimension is not supported yet".to_owned());
            }
            ("sldprt:dimension_flip", Some(false)) => {}
            _ => return Err("one of its options is not supported yet".to_owned()),
        }
    }
    // Unlike a flip, a rotation lock changes what the mate leaves free.
    if family == "concentric" && lock.is_none() {
        return Err("whether it locks the rotation can't be read yet".to_owned());
    }
    Ok(())
}

/// One side of a mate, in the assembly's coordinates.
struct Side<'a> {
    part: Part<'a>,
    plane: bool,
    /// It lies on what it picks, as on a straight edge, rather than being the axis of
    /// something round.
    straight: bool,
    line: Line,
}

fn side<'a>(
    connector: &'a Value,
    occurrences: &BTreeMap<&str, &Value>,
) -> Result<Side<'a>, String> {
    let (plane, along) = match text(connector, "kind")? {
        "plane" => (true, "normal"),
        "axis" => (false, "direction"),
        "entity" => return Err("the geometry it picks can't be read yet".to_owned()),
        _ => return Err("it picks something other than a plane or an axis".to_owned()),
    };
    if ["after", "resolved_in"]
        .iter()
        .any(|name| connector.get(name).is_some_and(nonempty))
    {
        return Err("geometry that depends on a configuration is not supported yet".to_owned());
    }
    let resolved = connector
        .get("resolved")
        .filter(|value| !value.is_null())
        .ok_or("the geometry it picks can't be read yet")?;
    let line = Line {
        at: vector(field(resolved, "origin")?)?,
        along: vector(field(resolved, along)?)?,
    };
    let [input] = list(connector, "inputs")? else {
        return Err("the part it picks can't be read yet".to_owned());
    };
    let picks = input
        .pointer("/reference/value/picks")
        .ok_or("the part it picks can't be read yet")?;
    if text(picks, "kind")? != "named" {
        return Err("the part it picks can't be read yet".to_owned());
    }
    let [pick] = list(picks, "value")? else {
        return Err("it picks several entities on one side".to_owned());
    };
    let (part, placed) = match pick.get("context") {
        // Resolved geometry with no part is the assembly's own.
        None => (None, IDENTITY),
        Some(context) => {
            if text(context, "kind")? != "occurrence" {
                return Err("the part it picks can't be read yet".to_owned());
            }
            let [step] = list(context, "value")? else {
                return Err(
                    "it picks a part inside a sub-assembly, and whether that sub-assembly moves \
                     as one part can't be read yet"
                        .to_owned(),
                );
            };
            if step.get("configuration").is_some_and(nonempty) {
                return Err(
                    "geometry that depends on a configuration is not supported yet".to_owned(),
                );
            }
            let id = text(field(step, "occurrence")?, "value")?;
            (Some(id), placed(id, occurrences)?)
        }
    };
    let relation = input.pointer("/role/relation/kind").and_then(Value::as_str);
    let along = unit(turned(&placed, line.along)).ok_or("the direction it picks has no length")?;
    Ok(Side {
        part,
        plane,
        straight: relation == Some("coincident"),
        line: Line {
            at: moved(&placed, line.at),
            along,
        },
    })
}

/// Where the assembly places a part.
fn placed(id: &str, occurrences: &BTreeMap<&str, &Value>) -> Result<Placement3x4, String> {
    let row = occurrences
        .get(id)
        .ok_or("it joins a component the design does not place")?;
    if row.get("suppressed").and_then(Value::as_bool) == Some(true) {
        return Err("it joins a component the file suppresses".to_owned());
    }
    let transform: Placement3x4 = row
        .get("transform")
        .cloned()
        .and_then(|transform| serde_json::from_value(transform).ok())
        .ok_or("where its part is placed can't be read yet")?;
    match crate::placement::rigid(&transform) {
        Ok((_, false)) => Ok(transform),
        _ => Err("it joins a mirrored or scaled component".to_owned()),
    }
}

/// What `relations`, all between the same two parts, leave free together. The parts are where
/// all of them hold, so each only has to say which small and large moves keep it.
fn freedom(relations: &[Relation]) -> Result<Freedom, String> {
    // A plane or axis kept parallel lets its part turn about that direction alone; two such
    // directions stop it turning.
    let mut turn: Option<Vector> = None;
    let mut locked = false;
    for relation in relations {
        let along = match relation {
            Relation::Plane(line) | Relation::Axis(line) => line.along,
            Relation::Parallel(along) => *along,
            Relation::Angle(..) => continue,
        };
        match turn {
            None => turn = Some(along),
            Some(first) => locked |= !parallel(first, along)?,
        }
    }
    let Some(about) = turn else {
        return Ok(Freedom::Other("turn in more than one way"));
    };
    // Turning about a direction changes the angle between two others only when both lean away
    // from it.
    for relation in relations {
        if let Relation::Angle(a, b) = relation {
            locked |= !parallel(about, *a)? && !parallel(about, *b)?;
        }
    }
    let axes = || {
        relations.iter().filter_map(|relation| match relation {
            Relation::Axis(line) => Some(*line),
            _ => None,
        })
    };
    let planes = || {
        relations.iter().filter_map(|relation| match relation {
            Relation::Plane(line) => Some(*line),
            _ => None,
        })
    };
    let axis = axes().next();
    // Two parallel axes apart from each other stop the part turning about either.
    if let (false, Some(first)) = (locked, axis) {
        for other in axes().skip(1) {
            locked |= past(
                length(reject(sub(other.at, first.at), first.along)),
                TOUCHING,
                APART,
            )?;
        }
    }
    if !locked {
        return Ok(match (axis, planes().next()) {
            (Some(axis), Some(plane)) => {
                // The hinge is where its axis meets the plane.
                let up = dot(sub(plane.at, axis.at), axis.along);
                Freedom::Revolute(Line {
                    at: add(axis.at, scale(axis.along, up)),
                    along: axis.along,
                })
            }
            (Some(_), None) => Freedom::Other("slide along an axis and turn about it"),
            (None, Some(_)) => Freedom::Other("slide on a plane and turn on it"),
            (None, None) => Freedom::Other("move anywhere and turn about one direction"),
        });
    }
    // Without turning, a plane stops moves along its normal, and an axis every move across it.
    let mut stopped: Vec<Vector> = Vec::new();
    let across = axes().flat_map(|line| {
        let side = square_to(line.along);
        [side, cross(line.along, side)]
    });
    for normal in planes().map(|line| line.along).chain(across) {
        let left = stopped
            .iter()
            .fold(normal, |left, other| reject(left, *other));
        if past(length(left), PARALLEL, LEANING)? {
            stopped.extend(unit(left));
        }
    }
    let at = axis.or_else(|| planes().next()).map(|line| line.at);
    Ok(match (at, stopped.as_slice()) {
        (Some(at), [_, _, _]) => Freedom::Rigid(Line { at, along: about }),
        (Some(at), [a, b]) => Freedom::Slider(Line {
            at,
            along: cross(*a, *b),
        }),
        _ => Freedom::Other("slide in more than one direction"),
    })
}

/// The joint row for the mates of two parts.
fn joint(
    freedom: &Freedom,
    parts: &[Part; 2],
    mates: &[(&Mate, Relation)],
    occurrences: &BTreeMap<&str, &Value>,
) -> Result<Value, String> {
    let (kind, line) = match freedom {
        Freedom::Rigid(line) => ("fixed", line),
        Freedom::Revolute(line) => ("revolute", line),
        Freedom::Slider(line) => ("slider", line),
        Freedom::Other(free) => {
            let with = if mates.len() == 1 {
                "it leaves"
            } else {
                "with the other mates between them, it leaves"
            };
            return Err(format!(
                "{with} its parts free to {free}, which is not a joint Dutchman writes yet"
            ));
        }
    };
    let z = line.along;
    let x = square_to(z);
    let y = cross(z, x);
    let [frame_x, frame_y, frame_z] = [0, 1, 2]
        .map(|row| [x, y, z, line.at].map(|column| column.get(row).copied().unwrap_or(0.0)));
    let frame = [frame_x, frame_y, frame_z];
    let connector = |part: Part, frame: Placement3x4| -> Result<Value, String> {
        let (at, container) = match part {
            None => (IDENTITY, json!({"kind": "root"})),
            Some(id) => (
                placed(id, occurrences)?,
                json!({"kind": "occurrence", "occurrence": id, "occurrence_path": []}),
            ),
        };
        Ok(json!({"frame": compose(&inverse(&at), &frame),
            "operand": {"container": container, "subelements": []}}))
    };
    let [a, b] = *parts;
    let first = mates.first().map(|(mate, _)| *mate);
    let names: Vec<&str> = mates.iter().map(|(mate, _)| mate.label()).collect();
    Ok(json!({
        "id": first.map(|mate| mate.id),
        "name": first.and_then(|mate| mate.name),
        "mates": names,
        "suppressed": false,
        "operands": {"kind": "pair", "value": {
            "connectors": [connector(a, frame)?, connector(b, compose(&frame, &FACING))?],
            "kind": {"kind": kind, "angle": 0.0, "distance": 0.0,
                "translation_offset": [0.0, 0.0, 0.0]},
            "frame_sense": "opposed"}}
    }))
}

/// Whether `value` is `clear` of zero rather than within `limit` of it, or an error when it is
/// between the two.
fn past(value: f64, limit: f64, clear: f64) -> Result<bool, String> {
    if value <= limit {
        Ok(false)
    } else if value >= clear {
        Ok(true)
    } else {
        Err("its planes or axes are too close to lined up to tell what they leave free".to_owned())
    }
}

/// Whether two unit directions are parallel, whichever way they point.
fn parallel(a: Vector, b: Vector) -> Result<bool, String> {
    past(length(cross(a, b)), PARALLEL, LEANING).map(|past| !past)
}

fn vector(value: &Value) -> Result<Vector, String> {
    let coordinate = |name: &str| {
        field(value, name)?
            .as_f64()
            .filter(|number| number.is_finite())
            .ok_or_else(|| "the geometry it picks is not finite".to_owned())
    };
    Ok([coordinate("x")?, coordinate("y")?, coordinate("z")?])
}

fn turned(placement: &Placement3x4, vector: Vector) -> Vector {
    placement.map(|[x, y, z, _]| dot([x, y, z], vector))
}
fn moved(placement: &Placement3x4, point: Vector) -> Vector {
    placement.map(|[x, y, z, by]| dot([x, y, z], point) + by)
}
fn dot([a, b, c]: Vector, [d, e, f]: Vector) -> f64 {
    a * d + b * e + c * f
}
fn cross([a, b, c]: Vector, [d, e, f]: Vector) -> Vector {
    [b * f - c * e, c * d - a * f, a * e - b * d]
}
fn add([a, b, c]: Vector, [d, e, f]: Vector) -> Vector {
    [a + d, b + e, c + f]
}
fn sub([a, b, c]: Vector, [d, e, f]: Vector) -> Vector {
    [a - d, b - e, c - f]
}
fn scale(vector: Vector, by: f64) -> Vector {
    vector.map(|value| value * by)
}
fn length(vector: Vector) -> f64 {
    dot(vector, vector).sqrt()
}
fn unit(vector: Vector) -> Option<Vector> {
    let length = length(vector);
    (length.is_finite() && length > 0.0).then(|| scale(vector, 1.0 / length))
}
/// What of `vector` is square to the unit direction `along`.
fn reject(vector: Vector, along: Vector) -> Vector {
    sub(vector, scale(along, dot(vector, along)))
}
/// A unit direction square to the unit direction `along`, the same one each time.
fn square_to(along: Vector) -> Vector {
    let [x, _, _] = along;
    let seed = if x.abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    unit(reject(seed, along)).unwrap_or(seed)
}

#[cfg(test)]
mod tests;
