//! Sketch geometry the source projects from an edge or a corner of the model.
//!
//! A sketch entity row with an `external` field is a projection. Its curve is written at its
//! solved position on points of its own and held there: a dimension to it moves the sketch's own
//! geometry, never the reference. Once the rest of the history maps, SolidCraft replays it up to
//! the sketch ([`bind`]). When exactly one edge or corner of the bodies there is the one the
//! source names, and projecting it gives the curve the source saved, the curve becomes a live
//! SolidCraft projection of it and follows the model. Otherwise it stays held where it was
//! saved, and the report says so and why.

use std::collections::{BTreeMap, BTreeSet};

use dutchman_core::{Report, Severity};
use serde_json::{json, Value};

use super::sketch::{distance, dot, unit, Builder, Curve, Mapped, Shape, GAP, P2, PARALLEL, V3};
use super::{Context, History, Mapping, Replayed};
use crate::verify::{ReplayedBodies, ReplayedEdge};

/// How far (mm) a rebuilt edge may lie from the stored one, and a projection from the curve the
/// source saved for it. Kernels fit intersection curves about this closely.
const NEAR: f64 = 1e-4;

/// The report code of projected geometry that stays where the source saved it.
pub(crate) const HELD: &str = "history/projected-geometry-held";
/// The report code of projected geometry whose reference is broken in the source.
pub(crate) const BROKEN: &str = "history/projected-geometry-broken";

/// Why a projection stays free when the sketch draws onto its end without saying so.
const UNTIED: &str = "a drawn curve ends on it without a coincidence constraint, so it stays \
    joined to the drawing as it was saved; add that constraint in the source to have it followed";

/// Why a projection that would follow the model stays held beside one that does not.
const CORNER: &str = "it meets a defining edge that does not follow the model, so both are held \
    to keep the profile closed";

/// A sketch with projected geometry, until [`bind`] settles what it follows.
#[derive(Clone, Debug)]
pub(crate) struct Pending {
    /// The SolidCraft sketch feature's id.
    sketch: u64,
    subject: String,
    /// The sketch's origin, x axis, y axis, and unit normal.
    frame: [V3; 4],
    /// Why this target cannot link sketch geometry to the model.
    unsupported: Option<&'static str>,
    items: Vec<Item>,
}

/// One projected entity.
#[derive(Clone, Debug)]
struct Item {
    /// The source's name for what it projects, such as `Pad.Edge7`, or its place in the sketch.
    name: String,
    /// Its curve's index in the sketch, unless it is a point.
    curve: Option<usize>,
    /// Its points' indices in the sketch.
    points: Vec<usize>,
    saved: Saved,
    source: Source,
    /// Whether it is part of the profile, not construction geometry.
    defining: bool,
}

/// The curve the source saved, in sketch coordinates.
#[derive(Clone, Debug)]
enum Saved {
    Point(P2),
    Line(P2, P2),
    Circle(P2, f64),
    /// Center, then the two ends.
    Arc(P2, P2, P2),
    Other,
}

/// Whether two curves, each given by its ends, meet at one of them.
fn meet(a: &[P2; 2], b: &[P2; 2]) -> bool {
    a.iter().any(|a| b.iter().any(|b| distance(*a, *b) <= GAP))
}

impl Saved {
    fn ends(&self) -> Option<[P2; 2]> {
        match self {
            Self::Line(a, b) | Self::Arc(_, a, b) => Some([*a, *b]),
            Self::Point(_) | Self::Circle(..) | Self::Other => None,
        }
    }
}

impl Item {
    /// Whether this and `other` are both part of the profile and share a corner of it.
    fn meets(&self, other: &Self) -> bool {
        self.defining
            && other.defining
            && matches!(
                (self.saved.ends(), other.saved.ends()),
                (Some(a), Some(b)) if meet(&a, &b)
            )
    }
}

/// Keeps a profile closed: of two defining edges that meet, one follows the model only if the
/// other does. `follows` says what becomes of each of `items`, `None` for a broken one.
fn hold_corners<T>(items: &[Item], follows: &mut [Option<Result<T, String>>]) {
    loop {
        let open: Vec<&Item> = items
            .iter()
            .zip(follows.iter())
            .filter(|(_, follow)| !matches!(follow, Some(Ok(_))))
            .map(|(item, _)| item)
            .collect();
        let mut changed = false;
        for (item, follow) in items.iter().zip(follows.iter_mut()) {
            if matches!(follow, Some(Ok(_))) && open.iter().any(|other| item.meets(other)) {
                *follow = Some(Err(CORNER.to_owned()));
                changed = true;
            }
        }
        if !changed {
            return;
        }
    }
}

/// What the source says the entity projects.
#[derive(Clone, Debug)]
enum Source {
    Edge(Box<Edge>),
    Vertex(V3),
    /// The reference is lost in the source file.
    Broken,
    Unknown(String),
}

#[derive(Clone, Debug)]
struct Edge {
    start: V3,
    end: V3,
    middle: V3,
    straight: bool,
    /// Center, unit axis, and radius, for a circle or a part of one.
    circle: Option<(V3, V3, f64)>,
}

/// Whether a source row is projected geometry, or a point of some.
pub(super) fn is_external(entity: &Value) -> bool {
    entity.get("external").is_some()
}

/// Whether a source row is a point the reader made for an end or the center of projected
/// geometry.
pub(super) fn is_role(entity: &Value) -> bool {
    entity.pointer("/external/of").is_some()
}

/// Gives a point the reader made for an end or the center of projected geometry the point that
/// curve already has. `false` for any other row.
pub(super) fn place_role(entity: &Value, builder: &mut Builder) -> bool {
    let external = entity.get("external").unwrap_or(&Value::Null);
    let text = |key: &str| external.get(key).and_then(Value::as_str);
    let (Some(of), Some(role)) = (text("of"), text("role")) else {
        return false;
    };
    let point = match builder.shapes.get(of) {
        Some(Shape::Curve(curve)) => match role {
            "start" => curve.start,
            "end" => curve.end,
            _ => curve.center,
        },
        Some(Shape::Point(point) | Shape::Collapsed(point)) => Some(*point),
        None => None,
    };
    let (Some(point), Some(id)) = (point, entity.get("id").and_then(Value::as_str)) else {
        return false;
    };
    builder.shapes.insert(id.to_owned(), Shape::Point(point));
    true
}

/// What [`hold`] did with the projected geometry of a sketch.
#[derive(Debug, Default)]
pub(super) struct Held {
    /// The points held where they were saved.
    pub(super) points: BTreeSet<usize>,
    /// The entities left free because the sketch draws onto them without a coincidence.
    untied: BTreeSet<String>,
}

/// Every point of a projected curve, and of each piece of it.
fn pieces_of(curve: &Curve) -> Vec<&Curve> {
    if curve.pieces.is_empty() {
        vec![curve]
    } else {
        curve.pieces.iter().chain([curve]).collect()
    }
}

/// Which points the coincidences among `constraints` make one with `point`.
fn joined(point: usize, constraints: &[Value]) -> BTreeSet<usize> {
    let ends = |constraint: &Value| {
        let at = |key: &str| usize::try_from(constraint.get(key)?.as_u64()?).ok();
        (constraint.get("type").and_then(Value::as_str) == Some("coincident"))
            .then(|| Some((at("p")?, at("q")?)))
            .flatten()
    };
    let mut found = BTreeSet::from([point]);
    loop {
        let before = found.len();
        for (p, q) in constraints.iter().filter_map(ends) {
            if found.contains(&p) || found.contains(&q) {
                found.extend([p, q]);
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

/// Holds the projected geometry of `entities` in place, so constraints move what the sketch
/// draws and never what it refers to.
///
/// A projected edge that closes a profile may have drawn curves ending on it with nothing in the
/// source saying they stay there. Holding or linking it would open the profile once either side
/// moves, so it stays free and joined to them, as one point would be.
pub(super) fn hold(
    entities: &[&Value],
    builder: &mut Builder,
    constraints: &mut Vec<Value>,
) -> Held {
    let shapes: Vec<(&str, Shape)> = entities
        .iter()
        .filter(|entity| is_external(entity))
        .filter_map(|entity| {
            let id = entity.get("id").and_then(Value::as_str)?;
            Some((id, builder.shapes.get(id)?.clone()))
        })
        .collect();
    let mut projected_curves = BTreeSet::new();
    let mut projected_points = BTreeSet::new();
    for (_, shape) in &shapes {
        match shape {
            Shape::Point(point) | Shape::Collapsed(point) => {
                projected_points.insert(*point);
            }
            Shape::Curve(curve) => {
                for piece in pieces_of(curve) {
                    projected_curves.insert(piece.index);
                    projected_points
                        .extend([piece.start, piece.end, piece.center].into_iter().flatten());
                }
            }
        }
    }
    // The ends of the drawn profile curves.
    let drawn: Vec<usize> = (0..builder.curve_count())
        .filter(|index| !projected_curves.contains(index))
        .filter_map(|index| builder.curve_json(index))
        .filter(|curve| curve.get("construction").and_then(Value::as_bool) == Some(false))
        .flat_map(|curve| ["a", "b"].map(|end| usize::try_from(curve.get(end)?.as_u64()?).ok()))
        .flatten()
        .collect();
    let mut held = Held::default();
    let mut ties = Vec::new();
    for (id, shape) in &shapes {
        let Shape::Curve(curve) = shape else { continue };
        let defining = builder
            .curve_json(curve.index)
            .and_then(|curve| curve.get("construction"))
            .and_then(Value::as_bool)
            == Some(false);
        if !defining {
            continue;
        }
        for end in [curve.start, curve.end].into_iter().flatten() {
            let Some(at) = builder.positions.get(end).copied() else {
                continue;
            };
            let here = |index: &usize| {
                builder
                    .positions
                    .get(*index)
                    .is_some_and(|other| distance(*other, at) <= GAP)
            };
            let Some(first) = drawn.iter().copied().find(&here) else {
                continue;
            };
            // Tied to this end, or to another projected point at the same place.
            let tied = drawn.iter().copied().filter(&here).any(|point| {
                joined(point, constraints)
                    .iter()
                    .any(|other| projected_points.contains(other) && here(other))
            });
            if !tied {
                ties.push((first, end));
                held.untied.insert((*id).to_owned());
            }
        }
    }
    for (p, q) in ties {
        constraints.push(json!({
            "id": format!("k{}", constraints.len() + 1),
            "type": "coincident",
            "p": p,
            "q": q,
        }));
    }
    for (id, shape) in &shapes {
        if held.untied.contains(*id) {
            continue;
        }
        match shape {
            Shape::Point(point) | Shape::Collapsed(point) => {
                held.points.insert(*point);
            }
            Shape::Curve(curve) => {
                for piece in pieces_of(curve) {
                    held.points
                        .extend([piece.start, piece.end, piece.center].into_iter().flatten());
                }
                let pieces = if curve.pieces.is_empty() {
                    std::slice::from_ref(curve)
                } else {
                    curve.pieces.as_slice()
                };
                for piece in pieces {
                    // A line has no shape of its own beyond its two points.
                    if piece.kind != "line" {
                        builder.fix_curve(piece.index);
                    }
                }
            }
        }
    }
    // A point shared with geometry left free stays free with it.
    for (id, shape) in &shapes {
        if let Shape::Curve(curve) = shape {
            if held.untied.contains(*id) {
                for point in [curve.start, curve.end, curve.center].into_iter().flatten() {
                    held.points.remove(&point);
                }
            }
        }
    }
    for point in &held.points {
        builder.fix_point(*point);
    }
    held
}

/// Queues a mapped sketch's projected geometry for [`bind`].
pub(super) fn queue(
    entities: &[&Value],
    subject: &str,
    mapped: &Mapped,
    builder: &Builder,
    held: &Held,
    ctx: &mut Context,
) {
    let mut items = Vec::new();
    for entity in entities {
        let Some(external) = entity
            .get("external")
            .filter(|external| external.get("of").is_none())
        else {
            continue;
        };
        let name = external
            .get("name")
            .and_then(Value::as_str)
            .map_or_else(|| format!("reference {}", items.len() + 1), str::to_owned);
        let id = entity.get("id").and_then(Value::as_str);
        let shape = id.and_then(|id| builder.shapes.get(id));
        let at = |index: Option<usize>| index.and_then(|i| builder.positions.get(i)).copied();
        let (curve, points, saved) = match shape {
            Some(Shape::Point(point)) => (
                None,
                vec![*point],
                at(Some(*point)).map_or(Saved::Other, Saved::Point),
            ),
            Some(Shape::Curve(curve)) => {
                let saved = match (curve.kind, at(curve.start), at(curve.end), at(curve.center)) {
                    ("line", Some(start), Some(end), _) => Some(Saved::Line(start, end)),
                    ("arc", Some(start), Some(end), Some(center)) => {
                        Some(Saved::Arc(center, start, end))
                    }
                    ("circle", _, _, Some(center)) => builder
                        .curve_json(curve.index)
                        .and_then(|curve| curve.get("r")?.as_f64())
                        .map(|radius| Saved::Circle(center, radius)),
                    _ => None,
                };
                (
                    Some(curve.index),
                    [curve.start, curve.end, curve.center]
                        .into_iter()
                        .flatten()
                        .collect(),
                    saved.unwrap_or(Saved::Other),
                )
            }
            // A curve the sketch leaves out has its own note.
            Some(Shape::Collapsed(_)) | None => continue,
        };
        let source = match Source::read(external) {
            Source::Broken => Source::Broken,
            _ if id.is_some_and(|id| held.untied.contains(id)) => Source::Unknown(UNTIED.into()),
            source => source,
        };
        let defining = curve
            .and_then(|index| builder.curve_json(index))
            .and_then(|curve| curve.get("construction"))
            .and_then(Value::as_bool)
            == Some(false);
        items.push(Item {
            defining,
            name,
            curve,
            points,
            saved,
            source,
        });
    }
    if items.is_empty() {
        return;
    }
    ctx.projections.push(Pending {
        sketch: mapped.feature,
        subject: subject.to_owned(),
        frame: [mapped.origin, mapped.x_dir, mapped.y_dir, mapped.normal],
        unsupported: (!crate::VersionGate::SketchProjection.supported(ctx.target_version))
            .then_some("a sketch that follows an edge of the model needs SolidCraft 0.60 or newer"),
        items,
    });
}

fn v3(value: Option<&Value>) -> Option<V3> {
    let value = value?;
    let mut out = [0.0; 3];
    for (slot, key) in out.iter_mut().zip(["x", "y", "z"]) {
        *slot = value.get(key)?.as_f64().filter(|v| v.is_finite())?;
    }
    Some(out)
}

impl Source {
    fn read(external: &Value) -> Self {
        let unknown = || {
            Self::Unknown("the file does not say which edge or corner it was projected from".into())
        };
        match external.get("link").and_then(Value::as_str) {
            Some("broken") => return Self::Broken,
            Some("locked") => {
                return Self::Unknown("the source keeps it frozen where it is".into());
            }
            _ => {}
        }
        if let Some(reason) = external.get("reason").and_then(Value::as_str) {
            return Self::Unknown(reason.to_owned());
        }
        if let Some(point) = v3(external.get("vertex")) {
            return Self::Vertex(point);
        }
        let Some(edge) = external.get("edge") else {
            return unknown();
        };
        let (Some(start), Some(end), Some(middle)) = (
            v3(edge.get("start")),
            v3(edge.get("end")),
            v3(edge.get("interior")),
        ) else {
            return unknown();
        };
        let circle = edge
            .pointer("/carrier/curve")
            .filter(|curve| curve.get("kind").and_then(Value::as_str) == Some("circle"))
            .and_then(|curve| {
                Some((
                    v3(curve.get("center"))?,
                    unit(v3(curve.get("axis"))?)?,
                    curve.get("radius")?.as_f64().filter(|r| *r > 0.0)?,
                ))
            });
        Self::Edge(Box::new(Edge {
            start,
            end,
            middle,
            straight: edge.get("curve_kind").and_then(Value::as_str) == Some("line"),
            circle,
        }))
    }
}

fn sub(a: V3, b: V3) -> V3 {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [ax - bx, ay - by, az - bz]
}

fn apart(a: V3, b: V3) -> f64 {
    let gap = sub(a, b);
    dot(gap, gap).sqrt()
}

fn near(a: V3, b: V3) -> bool {
    apart(a, b) <= NEAR
}

/// Whether two unit directions are the same or opposite.
fn parallel(a: V3, b: V3) -> bool {
    1.0 - dot(a, b).abs() <= PARALLEL
}

impl Edge {
    fn closed(&self) -> bool {
        near(self.start, self.end)
    }

    /// Whether `other` is this edge, whichever way round and wherever a circle's seam is.
    fn is(&self, other: &ReplayedEdge) -> bool {
        if self.closed() {
            // Only a full circle is compared: another closed curve has no such proof.
            let (Some((center, axis, radius)), Some(measured)) = (self.circle, &other.circle)
            else {
                return false;
            };
            return near(other.start, other.end)
                && near(center, measured.center)
                && (radius - measured.radius).abs() <= NEAR
                && unit(measured.axis).is_some_and(|measured| parallel(axis, measured))
                && (other.length - std::f64::consts::TAU * radius).abs() <= NEAR * 10.0;
        }
        near(self.middle, other.mid)
            && ((near(self.start, other.start) && near(self.end, other.end))
                || (near(self.start, other.end) && near(self.end, other.start)))
    }
}

/// What a projection follows in SolidCraft.
struct Found {
    body: String,
    at: V3,
    name: String,
}

/// The one edge of `bodies` that is `edge`.
fn find_edge(edge: &Edge, bodies: &ReplayedBodies) -> Result<Found, String> {
    let mut found = bodies.iter().flat_map(move |(body, edges)| {
        edges
            .iter()
            .filter(move |other| edge.is(other))
            .map(move |other| (body, other))
    });
    let (body, other) = found
        .next()
        .ok_or("no edge of the model at this step is the one it was projected from")?;
    if found.next().is_some() {
        return Err("more than one edge of the model lies where it was projected from".into());
    }
    if other.name.is_empty() {
        return Err("SolidCraft gives the edge it was projected from no name".into());
    }
    Ok(Found {
        body: body.clone(),
        at: other.mid,
        name: other.name.clone(),
    })
}

/// The names of the two faces an edge joins, from its own name. A face name may hold others in
/// brackets, as in `F3:blend(F2:side:l2|F2:side:l3)`. `None` when the name ends in the number
/// SolidCraft tells edges between the same two faces apart by.
fn face_names(edge: &str) -> Option<Vec<&str>> {
    if edge.rsplit_once('#').is_some_and(|(_, number)| {
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    }) {
        return None;
    }
    let mut depth = 0usize;
    let faces: Vec<&str> = edge
        .split(|c: char| {
            match c {
                '(' | '[' => depth = depth.saturating_add(1),
                ')' | ']' => depth = depth.saturating_sub(1),
                _ => {}
            }
            c == '|' && depth == 0
        })
        .collect();
    faces.iter().all(|face| !face.is_empty()).then_some(faces)
}

/// The one corner of `bodies` at `vertex`. SolidCraft names a corner by the faces that meet
/// there, and an edge by the two it joins.
fn find_vertex(vertex: V3, bodies: &ReplayedBodies) -> Result<Found, String> {
    let unnamed = "SolidCraft gives the corner it was projected from no name of its own";
    let mut found: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (body, edges) in bodies {
        for edge in edges {
            if near(edge.start, vertex) || near(edge.end, vertex) {
                let faces = face_names(&edge.name).ok_or(unnamed)?;
                found.entry(body).or_default().extend(faces);
            }
        }
    }
    let mut found = found.into_iter();
    let (body, faces) = found
        .next()
        .ok_or("no corner of the model at this step is the one it was projected from")?;
    if found.next().is_some() {
        return Err("corners of more than one body lie where it was projected from".into());
    }
    if faces.len() < 2 {
        return Err(unnamed.into());
    }
    Ok(Found {
        body: body.to_owned(),
        at: vertex,
        name: faces.into_iter().collect::<Vec<_>>().join("|"),
    })
}

impl Pending {
    /// Where `point` lands on the sketch plane.
    fn project(&self, point: V3) -> P2 {
        let [origin, x, y, _] = self.frame;
        let from = sub(point, origin);
        [dot(from, x), dot(from, y)]
    }

    /// Whether projecting `source` gives the curve the source saved. A section, a tilted
    /// circle, or a curve saved before the last change does not.
    fn gives(&self, source: &Source, saved: &Saved) -> bool {
        let on = |point: V3, at: P2| distance(self.project(point), at) <= NEAR;
        let flat = |axis: V3| {
            let [_, _, _, normal] = self.frame;
            parallel(axis, normal)
        };
        match (source, saved) {
            (Source::Vertex(vertex), Saved::Point(at)) => on(*vertex, *at),
            (Source::Edge(edge), Saved::Point(at)) => {
                edge.straight && on(edge.start, *at) && on(edge.end, *at)
            }
            (Source::Edge(edge), Saved::Line(a, b)) => {
                edge.straight
                    && ((on(edge.start, *a) && on(edge.end, *b))
                        || (on(edge.start, *b) && on(edge.end, *a)))
            }
            (Source::Edge(edge), Saved::Circle(at, radius)) => {
                edge.closed()
                    && edge.circle.is_some_and(|(center, axis, size)| {
                        flat(axis) && on(center, *at) && (size - radius).abs() <= NEAR
                    })
            }
            (Source::Edge(edge), Saved::Arc(at, a, b)) => {
                !edge.closed()
                    && edge
                        .circle
                        .is_some_and(|(center, axis, _)| flat(axis) && on(center, *at))
                    && ((on(edge.start, *a) && on(edge.end, *b))
                        || (on(edge.start, *b) && on(edge.end, *a)))
            }
            _ => false,
        }
    }

    /// What `item` follows on the replayed `bodies`, with the source kind SolidCraft names.
    fn follow(
        &self,
        item: &Item,
        bodies: Option<&Result<ReplayedBodies, String>>,
    ) -> Result<(&'static str, Found), String> {
        if let Source::Unknown(reason) = &item.source {
            return Err(reason.clone());
        }
        if let Some(reason) = self.unsupported {
            return Err(reason.to_owned());
        }
        if !self.gives(&item.source, &item.saved) {
            return Err(
                "projecting the edge or corner it names does not give the saved curve".to_owned(),
            );
        }
        let bodies = bodies
            .ok_or("no feature before the sketch builds a body")?
            .as_ref()
            .map_err(Clone::clone)?;
        match &item.source {
            Source::Edge(edge) => find_edge(edge, bodies).map(|found| ("edge", found)),
            Source::Vertex(vertex) => find_vertex(*vertex, bodies).map(|found| ("vertex", found)),
            Source::Broken | Source::Unknown(_) => Err("it follows nothing".to_owned()),
        }
    }

    /// Whether a full circle waits for its edge, which is recognized by its measured carrier.
    fn wants_circles(&self) -> bool {
        self.items
            .iter()
            .any(|item| matches!(item.saved, Saved::Circle(..)))
    }

    fn wants_replay(&self) -> bool {
        self.unsupported.is_none()
            && self.items.iter().any(|item| {
                matches!(item.source, Source::Edge(_) | Source::Vertex(_))
                    && self.gives(&item.source, &item.saved)
            })
    }
}

/// Makes `item` of `sketch` a live projection of `found`.
fn link(sketch: &mut Value, item: &Item, kind: &str, found: &Found) -> Option<()> {
    let fields = sketch.as_object_mut()?;
    let links = fields
        .entry("links")
        .or_insert_with(|| json!([]))
        .as_array_mut()?;
    let id = format!("j{}", links.len() + 1);
    let name = if kind == "edge" {
        "edge_name"
    } else {
        "vertex_name"
    };
    links.push(json!({
        "id": id,
        "kind": "project",
        "source": {"type": kind, "at": found.at, "body": found.body},
        name: found.name,
    }));
    let count = links.len();
    if let Some(counters) = fields.get_mut("counters").and_then(Value::as_object_mut) {
        counters.insert("j".to_owned(), json!(count));
    }
    let points = fields.get_mut("points")?.as_array_mut()?;
    for index in &item.points {
        points
            .get_mut(*index)?
            .as_object_mut()?
            .insert("link".to_owned(), json!(id));
    }
    if let Some(index) = item.curve {
        let curve = fields
            .get_mut("curves")?
            .as_array_mut()?
            .get_mut(index)?
            .as_object_mut()?;
        // The link gives the curve its shape from now on.
        curve.remove("fixed");
        curve.insert("link".to_owned(), json!(id));
    }
    Some(())
}

/// Links the projected geometry of every mapped sketch to the edge or corner it follows, on the
/// bodies `replay` gives right before the sketch, and reports what stays held in place. It
/// never blocks the history: held geometry is where the source saved it.
///
/// `replay` takes the history, the ids of the features to stop after, and whether to measure
/// circular edges.
pub(crate) fn bind(mapping: &mut Mapping, replay: impl FnOnce(&History, &[u64], bool) -> Replayed) {
    let Ok(history) = &mut mapping.result else {
        // The sketches kept beside the imported shape still hold their projected geometry.
        discarded(&mapping.references, &mut mapping.notes);
        mapping.references.projections.clear();
        return;
    };
    let pending = std::mem::take(&mut history.projections);
    let at = |history: &History, id: u64| {
        history
            .features
            .iter()
            .position(|feature| feature.get("id").and_then(Value::as_u64) == Some(id))
    };
    let before = |history: &History, index: usize| {
        history
            .features
            .get(index.checked_sub(1)?)?
            .get("id")?
            .as_u64()
    };
    // A sketch the kept history no longer holds needs nothing.
    let placed: Vec<(usize, Option<u64>, Pending)> = pending
        .into_iter()
        .filter_map(|sketch| {
            let index = at(history, sketch.sketch)?;
            Some((index, before(history, index), sketch))
        })
        .collect();
    let steps: Vec<u64> = placed
        .iter()
        .filter(|(_, _, sketch)| sketch.wants_replay())
        .filter_map(|(_, before, _)| *before)
        .collect();
    let mut bodies: BTreeMap<u64, Result<ReplayedBodies, String>> = BTreeMap::new();
    let circles = placed
        .iter()
        .any(|(_, _, sketch)| sketch.wants_replay() && sketch.wants_circles());
    if !steps.is_empty() {
        let unplayed = |why: String| {
            format!("SolidCraft could not rebuild the model before the sketch: {why}")
        };
        match replay(history, &steps, circles) {
            Ok(replayed) => {
                for (step, result) in steps.iter().zip(replayed) {
                    bodies.insert(*step, result.map(|at| at.bodies).map_err(unplayed));
                }
            }
            Err(why) => {
                for step in &steps {
                    bodies.insert(*step, Err(unplayed(why.clone())));
                }
            }
        }
    }
    // What follows the model is held again if the history is discarded ([`discarded`]).
    let placed_ids: BTreeSet<u64> = placed.iter().map(|(_, _, sketch)| sketch.sketch).collect();
    let mut followed = Vec::new();
    for (index, before, sketch) in placed {
        let bodies = before.and_then(|step| bodies.get(&step));
        let mut broken = Vec::new();
        let mut held: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        let mut follows: Vec<_> = sketch
            .items
            .iter()
            .map(|item| {
                (!matches!(item.source, Source::Broken)).then(|| sketch.follow(item, bodies))
            })
            .collect();
        hold_corners(&sketch.items, &mut follows);
        let mut linked_items = Vec::new();
        for (item, follow) in sketch.items.iter().zip(follows) {
            let Some(follow) = follow else {
                broken.push(item.name.as_str());
                continue;
            };
            let linked = follow.and_then(|(kind, found)| {
                history
                    .features
                    .get_mut(index)
                    .and_then(|feature| feature.get_mut("sketch"))
                    .and_then(|drawn| link(drawn, item, kind, &found))
                    .ok_or_else(|| "its sketch could not be linked".to_owned())
            });
            match linked {
                Ok(()) => linked_items.push(item.clone()),
                Err(reason) => held.entry(reason).or_default().push(&item.name),
            }
        }
        note(&sketch.subject, &broken, held, &mut mapping.notes);
        if !linked_items.is_empty() {
            followed.push(Pending {
                items: linked_items,
                ..sketch.clone()
            });
        }
    }
    let waiting = &mut mapping.references.projections;
    waiting.retain(|sketch| !placed_ids.contains(&sketch.sketch));
    waiting.extend(followed);
}

/// Reports the projected geometry of the sketches kept beside the imported shape when the
/// history is discarded: each is written held where it was saved. Geometry [`bind`] already
/// said is held or broken is not named again.
pub(crate) fn discarded(references: &History, report: &mut Report) {
    let kept: BTreeSet<u64> = references
        .features
        .iter()
        .filter_map(|feature| feature.get("id").and_then(Value::as_u64))
        .collect();
    unbound(
        references
            .projections
            .iter()
            .filter(|sketch| kept.contains(&sketch.sketch)),
        "the model is written without the feature history it would follow",
        report,
    );
}

/// Says what became of the projected geometry of one sketch that does not follow the model: the
/// names of the broken references, and of the others by the reason they are held.
fn note(subject: &str, broken: &[&str], held: BTreeMap<String, Vec<&str>>, report: &mut Report) {
    if !broken.is_empty() {
        let many = broken.len() > 1;
        report.push_coded(
            Severity::Degraded,
            subject,
            BROKEN,
            format!(
                "{} to projected geometry {} missing in the source file ({}); the saved {} where {}, and {} not follow the model. Repair the reference in the source to have it followed",
                if many { "references" } else { "its reference" },
                if many { "are" } else { "is" },
                broken.join(", "),
                if many { "curves are kept" } else { "curve is kept" },
                if many { "they were" } else { "it was" },
                if many { "do" } else { "does" },
            ),
        );
    }
    for (reason, names) in held {
        report.push_coded(
            Severity::Degraded,
            subject,
            HELD,
            format!(
                "the geometry projected from {} is held where it was saved and does not follow later changes to the model: {reason}",
                names.join(", "),
            ),
        );
    }
}

/// Reports the projected geometry of sketches that are written where [`bind`] never links them,
/// for the reason `why` unless an entity has one of its own.
pub(crate) fn unbound<'a>(
    pending: impl IntoIterator<Item = &'a Pending>,
    why: &str,
    report: &mut Report,
) {
    for sketch in pending {
        let mut broken = Vec::new();
        let mut held: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for item in &sketch.items {
            match &item.source {
                Source::Broken => broken.push(item.name.as_str()),
                Source::Unknown(reason) => held.entry(reason.clone()).or_default().push(&item.name),
                Source::Edge(_) | Source::Vertex(_) => {
                    held.entry(why.to_owned()).or_default().push(&item.name);
                }
            }
        }
        note(&sketch.subject, &broken, held, report);
    }
}

/// Removes the projections of a sketch feature whose edge or corner name `gone` accepts. What
/// they linked stays held where it was saved. Returns how many it removed.
pub(crate) fn unlink(feature: &mut Value, gone: impl Fn(&str) -> bool) -> usize {
    let Some(sketch) = feature.get_mut("sketch").and_then(Value::as_object_mut) else {
        return 0;
    };
    let Some(links) = sketch.get_mut("links").and_then(Value::as_array_mut) else {
        return 0;
    };
    let mut removed: BTreeSet<String> = links
        .iter()
        .filter(|link| {
            link.get("edge_name")
                .or_else(|| link.get("vertex_name"))
                .and_then(Value::as_str)
                .is_some_and(&gone)
        })
        .filter_map(|link| Some(link.get("id")?.as_str()?.to_owned()))
        .collect();
    if removed.is_empty() {
        return 0;
    }
    with_corners(sketch, &mut removed);
    let Some(links) = sketch.get_mut("links").and_then(Value::as_array_mut) else {
        return 0;
    };
    links.retain(|link| {
        link.get("id")
            .and_then(Value::as_str)
            .is_none_or(|id| !removed.contains(id))
    });
    if links.is_empty() {
        sketch.remove("links");
    }
    for key in ["points", "curves"] {
        for row in sketch
            .get_mut(key)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object_mut)
        {
            let linked = row
                .get("link")
                .and_then(Value::as_str)
                .is_some_and(|id| removed.contains(id));
            if !linked {
                continue;
            }
            row.remove("link");
            // A point is fixed already; a curve with a shape of its own must be fixed again.
            if key == "curves" && row.get("type").and_then(Value::as_str) != Some("line") {
                row.insert("fixed".to_owned(), json!(true));
            }
        }
    }
    removed.len()
}

/// Adds to `removed` the links of the defining edges of `sketch` that meet a removed one, which
/// would open the profile by following the model without it.
fn with_corners(sketch: &serde_json::Map<String, Value>, removed: &mut BTreeSet<String>) {
    let at = |index: &Value| -> Option<P2> {
        let index = usize::try_from(index.as_u64()?).ok()?;
        let position = sketch.get("points")?.get(index)?.get("pos")?;
        Some([position.get(0)?.as_f64()?, position.get(1)?.as_f64()?])
    };
    let edges: Vec<(&str, [P2; 2])> = sketch
        .get("curves")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|curve| curve.get("construction").and_then(Value::as_bool) == Some(false))
        .filter_map(|curve| {
            let link = curve.get("link")?.as_str()?;
            Some((link, [at(curve.get("a")?)?, at(curve.get("b")?)?]))
        })
        .collect();
    loop {
        let more: Vec<String> = edges
            .iter()
            .filter(|(link, ends)| {
                !removed.contains(*link)
                    && edges
                        .iter()
                        .any(|(other, others)| removed.contains(*other) && meet(ends, others))
            })
            .map(|(link, _)| (*link).to_owned())
            .collect();
        if more.is_empty() {
            return;
        }
        removed.extend(more);
    }
}

/// Unlinks the projections that follow a feature `features` no longer holds, which SolidCraft
/// would fail their sketch for, and says so.
pub(super) fn unlink_removed(features: &mut [Value], report: &mut Report) {
    let kept: BTreeSet<u64> = features
        .iter()
        .filter_map(|feature| feature.get("id").and_then(Value::as_u64))
        .collect();
    for feature in features {
        let removed = unlink(feature, |name| {
            let mut gone = false;
            renumbered(name, |id| {
                gone |= !kept.contains(&id);
                id
            });
            gone
        });
        if removed == 0 {
            continue;
        }
        let name = feature
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Unnamed");
        report.push_coded(
            Severity::Degraded,
            format!("sketch \"{name}\""),
            HELD,
            format!(
                "{removed} projected {} held where {} saved: the history stops before a feature the \
                 sketch's projected geometry comes from",
                if removed == 1 { "reference is" } else { "references are" },
                if removed == 1 { "it was" } else { "they were" },
            ),
        );
    }
}

/// Moves the links of a sketch feature with its history, whose feature ids grow by `offset`:
/// the names of faces begin with the feature that made them, as in `F2:side:l2`.
pub(super) fn relocate(feature: &mut Value, offset: u64) {
    for link in links(feature) {
        for key in ["edge_name", "vertex_name"] {
            if let Some(Value::String(name)) = link.get_mut(key) {
                *name = moved(name, offset);
            }
        }
    }
}

/// Follows a renaming of bodies in the links of a sketch feature.
pub(super) fn rename_bodies(feature: &mut Value, rename: impl Fn(&str) -> String) {
    for link in links(feature) {
        if let Some(Value::String(body)) = link.pointer_mut("/source/body") {
            *body = rename(body);
        }
    }
}

fn links(feature: &mut Value) -> impl Iterator<Item = &mut Value> {
    feature
        .pointer_mut("/sketch/links")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter(|link| link.get("kind").and_then(Value::as_str) == Some("project"))
}

/// `name` with `offset` added to every feature number in it.
fn moved(name: &str, offset: u64) -> String {
    renumbered(name, |id| id.saturating_add(offset))
}

/// `name` with every feature number in it, digits between an `F` that begins a word and a colon,
/// replaced by what `number` gives for it.
fn renumbered(name: &str, mut number: impl FnMut(u64) -> u64) -> String {
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    let mut begins = true;
    while let Some(c) = rest.chars().next() {
        let (head, tail) = rest.split_at(c.len_utf8());
        if begins && c == 'F' {
            let digits = tail.len() - tail.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let (stated, after) = tail.split_at(digits);
            if let (Ok(id), true) = (stated.parse::<u64>(), after.starts_with(':')) {
                out.push_str(&format!("F{}", number(id)));
                rest = after;
                begins = false;
                continue;
            }
        }
        begins = !c.is_alphanumeric() && c != '_';
        out.push_str(head);
        rest = tail;
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
