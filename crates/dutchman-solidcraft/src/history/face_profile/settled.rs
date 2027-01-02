//! Assumed face picks that the shapes stored around the step settle.
//!
//! The decoder can give its likeliest reading of a pick and say that it assumed it. The shapes
//! stored right before and right after the step were not used for that reading, so they can
//! confirm it:
//!
//! - An extrude moves the outline of its face along the face's normal. The shape after it has a
//!   new flat face with that outline, as far away as the extrude states. A join or a cut also
//!   uses the face up.
//! - Deleting or moving faces takes exactly the picked ones off their surfaces, and every other
//!   face stays on its own.
//!
//! Every face of the shape before is tried, not only the picked one. The pick stands only when
//! the picked faces fit and no other face does. Otherwise the reason says whether the shapes
//! contradict the pick, fit several faces, or show nothing.
//!
//! A face next to a deleted or moved one can vanish with it, and a loft leaves no such trace of
//! its picks at all. Where the shapes only leave such a pick open, the step's own result can
//! still confirm it ([`Doubt::Open`]).

use super::super::extrude;
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// The most flat faces of a shape that are compared.
const FLATS: usize = 2048;
/// The most faces of a shape whose surfaces are compared.
const SURFACES: usize = 4096;

const CONTRADICTED: &str =
    "the shapes stored right before and after the step point to another face";
const SEVERAL: &str =
    "the shapes stored right before and after the step fit other faces as well as the picked one";
const NOT_SHOWN: &str =
    "the shapes stored right before and after the step do not show which face it uses";
const UNREAD: &str = "its picked face is not a face of the shape stored right before the step";
const UNTRACED: &str = "only the picks of an extrude, a deleted face, and a moved face can be checked against the stored shapes";
const TOO_MANY: &str = "the shapes stored around the step have too many faces to compare";

/// Why the shapes stored around a step do not prove its assumed face picks.
#[derive(Clone, Debug, PartialEq)]
pub(in super::super) enum Doubt {
    /// The pick is wrong, can't be compared, or belongs to a step whose result says nothing of it.
    Refused(String),
    /// Nothing speaks against the pick. The step may be written if its result has to match the
    /// bodies the file stores right after it ([`super::super::late_join`]).
    Open(String),
}

impl Doubt {
    pub(in super::super) fn why(&self) -> &str {
        match self {
            Self::Refused(why) | Self::Open(why) => why,
        }
    }
}

/// Whether the shapes stored around `feature` prove its assumed face picks. The error says why
/// they do not.
pub(in super::super) fn check(feature: &Value, ctx: &Context) -> Result<(), Doubt> {
    let kind = super::super::operation_kind(feature).unwrap_or_default();
    // Its sections leave no trace to compare, but its whole effect is in the body it makes.
    if kind == "loft" {
        return Err(Doubt::Open(UNTRACED.to_owned()));
    }
    if !matches!(kind, "extrude" | "delete_face" | "move_face") {
        return Err(Doubt::Refused(UNTRACED.to_owned()));
    }
    around(kind, feature, ctx).map_err(|why| doubt(kind, why))
}

/// `feature` with every face that left its surface among the deleted ones, when the stored shapes
/// show more of them than it picks. Deleting one face of a pocket or a round can take others
/// with it, which SolidCraft wants to be told. Only for a pick whose result is compared with the
/// stored body: that shows whether the others belong to the step. The note says how many faces
/// that makes. `None` where the pick says it all.
pub(in super::super) fn with_vanished(feature: &Value, ctx: &Context) -> Option<(Value, String)> {
    if super::super::operation_kind(feature) != Some("delete_face") {
        return None;
    }
    let picked = picked("delete_face", super::super::operation(feature)).ok()?;
    let id = feature.get("id").and_then(Value::as_str)?;
    let (before, after) = ctx.states()?.shapes_around(id).ok()?;
    let mut all = left(&before, &after).ok()?;
    all.extend(picked.iter().copied());
    if all.len() == picked.len() || all.len() > FACES {
        return None;
    }
    let note = format!(
        "it is written with {} deleted faces where the file picks {}, because the shapes stored \
         around the step show that the others went too",
        all.len(),
        picked.len()
    );
    let all: Vec<Value> = all.into_iter().map(Value::from).collect();
    let mut wider = feature.clone();
    *wider.pointer_mut("/definition/value/value/faces/value/faces")? = Value::Array(all);
    Some((wider, note))
}

fn doubt(kind: &str, why: String) -> Doubt {
    // An extrude has its own check of the face it starts from.
    if kind != "extrude" && [SEVERAL, NOT_SHOWN, TOO_MANY].contains(&why.as_str()) {
        Doubt::Open(why)
    } else {
        Doubt::Refused(why)
    }
}

fn around(kind: &str, feature: &Value, ctx: &Context) -> Result<(), String> {
    let definition = super::super::operation(feature);
    // Read the picks first: composing the stored shapes is the expensive part.
    let picked = picked(kind, definition)?;
    let id = feature
        .get("id")
        .and_then(Value::as_str)
        .ok_or("the step has no identity")?;
    let (before, after) = ctx
        .states()
        .ok_or("the file stores no shapes around the step")?
        .shapes_around(id)?;
    judge(kind, definition, &picked, &before, &after)
}

/// The faces the step picks, as faces of its own input state.
fn picked<'v>(kind: &str, definition: &'v Value) -> Result<BTreeSet<&'v str>, String> {
    // The design projection calls faces of the input state `historical`, for a profile too. The
    // extrude mapper renames those to `historical_faces`, but only after this check.
    let (selection, stated): (_, &[&str]) = if kind == "extrude" {
        (
            definition.get("profile").map(super::super::profile::planar),
            &["historical", "historical_faces"],
        )
    } else {
        (definition.get("faces"), &["historical"])
    };
    selection
        .filter(|selection| {
            (selection.get("kind").and_then(Value::as_str))
                .is_some_and(|kind| stated.contains(&kind))
        })
        .and_then(|selection| selection.pointer("/value/faces"))
        .and_then(Value::as_array)
        .filter(|faces| !faces.is_empty() && faces.len() <= FACES)
        .and_then(|faces| faces.iter().map(Value::as_str).collect())
        .ok_or_else(|| UNREAD.to_owned())
}

fn judge(
    kind: &str,
    definition: &Value,
    picked: &BTreeSet<&str>,
    before: &Value,
    after: &Value,
) -> Result<(), String> {
    let members = before
        .get("faces")
        .and_then(Value::as_array)
        .ok_or(UNREAD)?;
    if !picked
        .iter()
        .all(|id| members.iter().any(|member| member.as_str() == Some(*id)))
    {
        return Err(UNREAD.to_owned());
    }
    let fitting = if kind == "extrude" {
        extruded(definition, before, after)?
    } else {
        left(before, after)?
    };
    if fitting == *picked {
        return Ok(());
    }
    Err(if picked.is_subset(&fitting) {
        SEVERAL
    } else if !fitting.is_empty() && picked.is_disjoint(&fitting) {
        CONTRADICTED
    } else {
        NOT_SHOWN
    }
    .to_owned())
}

/// A flat face whose whole outline is lines, arcs and circles.
struct Flat<'v> {
    id: &'v str,
    edges: Vec<Edge>,
    normal: V3,
    /// The mean of one point of each edge, which does not depend on the order of the edges.
    middle: V3,
}

/// The flat faces of `shape`. One with another curve in its outline is left out: it never
/// equals one that is read.
fn flats(shape: &Value) -> Result<Vec<Flat<'_>>, String> {
    let rows = |key: &str| shape.get(key).and_then(Value::as_array).ok_or(NOT_SHOWN);
    let mut around: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for row in rows("edge_geometry")? {
        let beside: BTreeSet<&str> = row
            .get("faces")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        for face in beside {
            around.entry(face).or_default().push(row);
        }
    }
    let mut flats = Vec::new();
    for row in rows("face_geometry")? {
        if row.pointer("/surface/kind").and_then(Value::as_str) != Some("plane") {
            continue;
        }
        let Some(id) = row.get("face").and_then(Value::as_str) else {
            continue;
        };
        let Some(edges) = around.get(id).filter(|edges| edges.len() <= EDGES) else {
            continue;
        };
        let Ok(edges) = edges
            .iter()
            .copied()
            .map(edge)
            .collect::<Result<Vec<_>, _>>()
        else {
            continue;
        };
        if flats.len() >= FLATS {
            return Err(TOO_MANY.to_owned());
        }
        flats.extend(flat(id, edges));
    }
    Ok(flats)
}

fn flat(id: &str, edges: Vec<Edge>) -> Option<Flat<'_>> {
    let sum = edges.iter().fold([0.0; 3], |sum, edge| {
        add(
            sum,
            match edge {
                Edge::Line { start, end } => scale(add(*start, *end), 0.5),
                Edge::Arc { mid, .. } => *mid,
                // Where a circle starts is not part of its shape.
                Edge::Circle { center, .. } => *center,
            },
        )
    });
    let middle = scale(sum, 1.0 / edges.len() as f64);
    let boundary = Boundary {
        source_id: None,
        edges,
        area: 0.0,
    };
    let points = samples(&boundary);
    let (_, normal) = plane(std::slice::from_ref(&boundary), &points).ok()?;
    Some(Flat {
        id,
        edges: boundary.edges,
        normal,
        middle,
    })
}

/// How far along its normal the outline of `from` has to move to be the outline of `to`.
/// `None` when it is another outline.
fn travel(from: &Flat<'_>, to: &Flat<'_>) -> Option<f64> {
    if from.edges.len() != to.edges.len() || norm(cross(from.normal, to.normal)) > ANGLE {
        return None;
    }
    let by = sub(to.middle, from.middle);
    let along = dot(by, from.normal);
    if norm(sub(by, scale(from.normal, along))) > NEAR {
        return None;
    }
    from.edges
        .iter()
        .all(|edge| {
            let there = moved(edge, by);
            to.edges.iter().any(|other| same_edge(&there, other))
        })
        .then_some(along)
}

/// How far from its face an extrude states that it ends.
enum Reach {
    /// At one of these distances.
    At(Vec<f64>),
    /// At something else in the model, or past all of it.
    Open,
}

impl Reach {
    fn holds(&self, travel: f64) -> bool {
        travel.abs() > NEAR
            && match self {
                Reach::At(ends) => ends.iter().any(|end| (end - travel.abs()).abs() <= NEAR),
                Reach::Open => true,
            }
    }
}

fn reach(definition: &Value) -> Result<Reach, String> {
    if !matches!(
        definition.pointer("/start/kind").and_then(Value::as_str),
        None | Some("profile_plane")
    ) && !extrude::coincident_face_start(definition)
    {
        return Err("it starts away from its picked face, so the stored shapes can't be compared with that face".to_owned());
    }
    let extent = definition.get("extent").ok_or("it has no extent")?;
    let (sides, share): (&[&str], f64) = match extent.get("kind").and_then(Value::as_str) {
        Some("one_sided") => (&["side"], 1.0),
        // The stated length is the whole one.
        Some("symmetric") => (&["side"], 0.5),
        Some("two_sided") => (&["first", "second"], 1.0),
        _ => return Err(NOT_SHOWN.to_owned()),
    };
    let mut ends = Vec::new();
    let mut open = false;
    for side in sides {
        let side = extent.get(side).ok_or(NOT_SHOWN)?;
        let draft = side.get("draft").filter(|draft| !draft.is_null());
        if draft.is_some_and(|draft| number(Some(draft)) != Some(0.0)) {
            return Err(
                "it is drafted, so no face stored after the step repeats its picked face"
                    .to_owned(),
            );
        }
        if side.pointer("/termination/kind").and_then(Value::as_str) == Some("blind") {
            let length = number(side.pointer("/termination/length")).ok_or(NOT_SHOWN)?;
            ends.push(length.abs() * share);
        } else {
            open = true;
        }
    }
    Ok(if open { Reach::Open } else { Reach::At(ends) })
}

/// The faces of `before` that the extrude `definition` can have taken to give `after`.
fn extruded<'v>(
    definition: &Value,
    before: &'v Value,
    after: &Value,
) -> Result<BTreeSet<&'v str>, String> {
    let reach = reach(definition)?;
    // The material on one side of the face is added or taken away, so the face is gone.
    let uses_up = matches!(
        definition.get("op").and_then(Value::as_str),
        Some("join" | "cut")
    );
    let before = flats(before)?;
    let after = flats(after)?;
    let stays =
        |from: &Flat<'_>, to: &Flat<'_>| travel(from, to).is_some_and(|by| by.abs() <= NEAR);
    let new: Vec<&Flat<'_>> = after
        .iter()
        .filter(|face| !before.iter().any(|old| stays(old, face)))
        .collect();
    Ok(before
        .iter()
        .filter(|face| {
            new.iter()
                .any(|end| travel(face, end).is_some_and(|by| reach.holds(by)))
                && !(uses_up && after.iter().any(|kept| stays(face, kept)))
        })
        .map(|face| face.id)
        .collect())
}

/// The faces of `before` whose surface carries no face of `after`.
fn left<'v>(before: &'v Value, after: &Value) -> Result<BTreeSet<&'v str>, String> {
    // The surfaces are where the model has them only in solids that are not placed elsewhere.
    let in_place = |shape: &Value| {
        let list = |key: &str| shape.get(key).and_then(Value::as_array);
        list("bodies")
            .zip(list("solid_bodies"))
            .is_some_and(|(bodies, solids)| bodies.iter().all(|body| solids.contains(body)))
    };
    if !in_place(before) || !in_place(after) {
        return Err(NOT_SHOWN.to_owned());
    }
    let (old, new) = (surfaces(before)?, surfaces(after)?);
    // A face whose surface is not read could be any of them.
    let count = |shape: &Value| shape.get("faces").and_then(Value::as_array).map(Vec::len);
    if count(before) != Some(old.len()) || count(after) != Some(new.len()) {
        return Err(NOT_SHOWN.to_owned());
    }
    Ok(old
        .iter()
        .filter(|(_, surface)| !new.iter().any(|(_, other)| same_carrier(surface, other)))
        .map(|(face, _)| *face)
        .collect())
}

fn surfaces(shape: &Value) -> Result<Vec<(&str, &Value)>, String> {
    let rows = shape
        .get("face_geometry")
        .and_then(Value::as_array)
        .ok_or(NOT_SHOWN)?;
    if rows.len() > SURFACES {
        return Err(TOO_MANY.to_owned());
    }
    Ok(rows
        .iter()
        .filter_map(|row| Some((row.get("face")?.as_str()?, row.get("surface")?)))
        .collect())
}

/// Whether two surfaces are the same one: equal as stored, or one plane or one round cylinder
/// stated from different points.
fn same_carrier(a: &Value, b: &Value) -> bool {
    if a == b {
        return true;
    }
    let frame = |surface: &Value, axis: &str| {
        Some((
            v3(surface.get("origin"))?,
            v3(surface.get(axis)).and_then(unit)?,
        ))
    };
    let kinds = [a, b].map(|surface| surface.get("kind").and_then(Value::as_str));
    match kinds {
        [Some("plane"), Some("plane")] => {
            frame(a, "normal")
                .zip(frame(b, "normal"))
                .is_some_and(|((p, n), (q, m))| {
                    norm(cross(n, m)) <= ANGLE && dot(sub(q, p), n).abs() <= NEAR
                })
        }
        [Some("cylinder"), Some("cylinder")] => {
            let radius = |surface: &Value| number(surface.get("radius"));
            frame(a, "axis")
                .zip(frame(b, "axis"))
                .is_some_and(|((p, n), (q, m))| {
                    norm(cross(n, m)) <= ANGLE && norm(cross(sub(q, p), n)) <= NEAR
                })
                && radius(a)
                    .zip(radius(b))
                    .is_some_and(|(a, b)| (a - b).abs() <= NEAR)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
