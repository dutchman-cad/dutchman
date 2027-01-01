//! Faces the source states only by the plane they lie on.
//!
//! A design that stores no evaluation has no input state, so neither the picked face's id nor
//! its boundary is known: the pick states its plane, and sometimes curves around it and its
//! outward side. The face is found on the body SolidCraft rebuilds just before the step
//! ([`find`]): the rebuilt faces on the plane, with the stated side and curves, must be as many
//! as the picks that state exactly those faces. One pick then needs one face, and the two open
//! faces of a thin wall on one plane are both of the two faces there. Any other count refuses
//! the step; no face is ever chosen for being near or large.
//!
//! The rebuilt face then gives what an input state would have: a point inside it and its body
//! for a step that edits faces, or its whole boundary, holes included, as an extrude's profile.
//! The rest is the parent module's: the boundary reader, the plane and area checks, the interior
//! point and the profile sketch.
//!
//! A step whose faces an input state does resolve may still not know what their body is called
//! here. [`queue_owner`] finds that body the same way, by the faces' complete boundaries. So does
//! [`stored_body`] for one of several bodies a step made together.

use std::collections::BTreeSet;

use super::super::blend::Carrier;
use super::*;

const INCOMPLETE: &str = "the plane its face pick states is incomplete";

/// The faces to find, and what finding them fills in.
#[derive(Clone, Debug)]
pub(crate) struct Carried {
    faces: Vec<CarriedFace>,
    /// Faces known by their complete boundaries, when only their body is to be found.
    stored: Vec<Proof>,
    fill: Fill,
}

#[derive(Clone, Debug)]
struct CarriedFace {
    origin: V3,
    normal: V3,
    /// The outward direction, when the source states one. The plane's own normal is not one:
    /// it belongs to the surface, whichever side the material is on.
    side: Option<V3>,
    curves: Vec<Carrier>,
}

/// What a found face is written to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum Fill {
    /// The profile sketch of an extrude.
    Sketch,
    /// The step's list of face points, and its body when the step names one.
    Faces { body: bool },
    /// The one face point of a step that names its body.
    Face,
    /// Only the step's body, and why the step stops when it is not found.
    Body { unnamed: &'static str },
}

/// What the replay found, ready to write.
#[derive(Debug)]
pub(crate) enum Found {
    /// The profile sketch, and which of its regions the face covers.
    Sketch {
        sketch: Value,
        profiles: Value,
    },
    Fields(Vec<(&'static str, Value)>),
}

impl Proof {
    /// The id of the profile sketch that waits for its face. It has no curves until the face is
    /// found, so [`super::super::shorten`] drops it when the history stops before that.
    pub(crate) fn unfound_sketch(&self) -> Option<u64> {
        self.carried
            .as_ref()
            .filter(|carried| carried.fill == Fill::Sketch)
            .map(|_| self.sketch)
    }
}

/// Queues the faces of a `carrier_face` selection to be found once SolidCraft has rebuilt the
/// body before the step.
pub(in super::super) fn queue(
    selection: &Value,
    ctx: &mut Context,
    fill: Fill,
) -> Result<(), String> {
    let faces = read(selection, ctx)?;
    if fill == Fill::Face && faces.len() != 1 {
        return Err("transforming several faces is not supported yet".to_owned());
    }
    push(ctx, faces, fill, 0, String::new())
}

/// Queues the body that owns the stored faces of a `historical` selection `value`: the one
/// rebuilt body that has every one of them, each by its complete boundary.
pub(in super::super) fn queue_owner(
    feature: &Value,
    value: &Value,
    unnamed: &'static str,
    ctx: &mut Context,
) -> Result<(), String> {
    let mut stored = Vec::new();
    for id in value
        .get("faces")
        .and_then(Value::as_array)
        .filter(|ids| !ids.is_empty() && ids.len() <= FACES)
        .ok_or("its face selection is empty or exceeds the face limit")?
    {
        // Picked faces may meet at an edge, so each boundary is read on its own.
        let one = json!({"state": value.get("state"), "faces": [id]});
        let mut faces = boundaries(feature, &one, ctx)?;
        let (Some(face), true) = (faces.pop(), faces.is_empty()) else {
            return Err(BAD.to_owned());
        };
        stored.push(stored_proof(face)?);
    }
    let first = stored.first().ok_or(INCOMPLETE)?;
    let at = (first.origin, first.x, first.y);
    let carried = Carried {
        faces: Vec::new(),
        stored,
        fill: Fill::Body { unnamed },
    };
    queue_at(ctx, at, carried, 0, String::new())
}

/// Maps the one face of a `carrier_face` profile to a sketch without curves, and returns its
/// key in `ctx.sketches` and the profile selection. The sketch gets the found face's boundary.
pub(in super::super) fn profile(
    feature: &Value,
    selection: &Value,
    ctx: &mut Context,
) -> Result<(String, Value), String> {
    let faces = read(selection, ctx)?;
    let [face] = faces.as_slice() else {
        return Err("an extrude of several faces the source states only by their planes is not supported yet".to_owned());
    };
    let (x, y) = frame(face.normal)?;
    let id = ctx.id();
    let name = format!("Face Sketch{id}");
    let (sketch, mapped) = synthesized(id, &name, (face.origin, x, y), &[])?;
    let key = format!(
        "carried-face:{}",
        feature.get("id").and_then(Value::as_str).unwrap_or("?")
    );
    ctx.sketches.insert(key.clone(), mapped);
    ctx.extra.push(sketch);
    push(ctx, faces, Fill::Sketch, id, name)?;
    Ok((key, json!({"type": "all"})))
}

fn push(
    ctx: &mut Context,
    faces: Vec<CarriedFace>,
    fill: Fill,
    sketch: u64,
    name: String,
) -> Result<(), String> {
    let first = faces.first().ok_or(INCOMPLETE)?;
    let (x, y) = frame(first.normal)?;
    let at = (first.origin, x, y);
    let carried = Carried {
        faces,
        stored: Vec::new(),
        fill,
    };
    queue_at(ctx, at, carried, sketch, name)
}

/// Queues `carried`, with the origin and axes of its first face.
fn queue_at(
    ctx: &mut Context,
    (origin, x, y): (V3, V3, V3),
    carried: Carried,
    sketch: u64,
    name: String,
) -> Result<(), String> {
    let normal = unit(cross(x, y)).ok_or(INCOMPLETE)?;
    ctx.blends.push(
        EntryFace {
            point: origin,
            normal,
            rings: Vec::new(),
            sagitta: 0.0,
            proof: Proof {
                sketch,
                name,
                origin,
                x,
                y,
                faces: Vec::new(),
                entry: None,
                placements: Vec::new(),
                cylindrical_terminal: false,
                transform_refusal: None,
                mirrored_start: None,
                world_side: false,
                input_faces: Vec::new(),
                inferred_target: false,
                inferred_body: false,
                inferred_point_side: false,
                datum_entry: false,
                carried: Some(carried),
            },
        }
        .existing(),
    );
    Ok(())
}

fn read(selection: &Value, ctx: &Context) -> Result<Vec<CarriedFace>, String> {
    if ctx.target_version < crate::SolidCraftVersion::V0_69_0 {
        return Err("a face the source states only by its plane needs SolidCraft 0.69 or newer; choose a newer target to keep this feature editable".to_owned());
    }
    selection
        .pointer("/value/faces")
        .and_then(Value::as_array)
        .filter(|rows| !rows.is_empty() && rows.len() <= FACES)
        .ok_or("its face selection is empty or exceeds the face limit")?
        .iter()
        .map(|row| {
            if let Some(producer) = row.get("feature").and_then(Value::as_str) {
                if !ctx.feature_ids.contains_key(producer) {
                    return Err(
                        "the feature that generated its face is not replayed before it".to_owned(),
                    );
                }
            }
            let normal = v3(row.pointer("/plane/normal"))
                .and_then(unit)
                .ok_or(INCOMPLETE)?;
            let side = match row.get("side") {
                None => None,
                Some(side) => Some(
                    v3(Some(side))
                        .and_then(unit)
                        .filter(|side| (dot(*side, normal).abs() - 1.0).abs() <= ANGLE)
                        .ok_or("the side its face pick states is not square to its plane")?,
                ),
            };
            let curves = match row.get("curves") {
                None => Vec::new(),
                Some(curves) => curves
                    .as_array()
                    .filter(|curves| curves.len() <= EDGES)
                    .ok_or("the boundary its face pick states exceeds the edge limit")?
                    .iter()
                    .map(Carrier::read)
                    .collect::<Result<_, _>>()
                    .map_err(|_| "the boundary its face pick states is incomplete")?,
            };
            Ok(CarriedFace {
                origin: v3(row.pointer("/plane/origin")).ok_or(INCOMPLETE)?,
                normal,
                side,
                curves,
            })
        })
        .collect()
}

/// Two unit axes that make a right-handed frame with `normal`.
fn frame(normal: V3) -> Result<(V3, V3), String> {
    let helper = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .into_iter()
        .min_by(|a, b| dot(*a, normal).abs().total_cmp(&dot(*b, normal).abs()))
        .ok_or(INCOMPLETE)?;
    let x = unit(cross(helper, normal)).ok_or(INCOMPLETE)?;
    let y = unit(cross(normal, x)).ok_or(INCOMPLETE)?;
    Ok((x, y))
}

/// Finds every face `carried` states on the rebuilt bodies, or says why one is not proven.
pub(crate) fn find(proof: &Proof, carried: &Carried, replay: &Replay) -> Result<Found, String> {
    if replay.faces.len() != replay.bodies.len() {
        return Err("SolidCraft's replay of the history before it has no faces".to_owned());
    }
    let mut chosen = std::collections::BTreeSet::new();
    let mut owner = match carried.fill {
        Fill::Body { unnamed } => {
            Some(stored_owner(&carried.stored, replay).map_err(|why| format!("{unnamed}: {why}"))?)
        }
        _ => None,
    };
    let mut points = Vec::new();
    let mut sketch = None;
    let stated = carried
        .faces
        .iter()
        .map(|face| matching(face, replay, carried.fill))
        .collect::<Result<Vec<_>, _>>()?;
    for faces in &stated {
        // Picks that state the same faces take one each, so there must be as many of them.
        if stated.iter().filter(|other| *other == faces).count() < faces.len() {
            return Err(
                "more than one rebuilt face lies on the plane its face pick states".to_owned(),
            );
        }
        let (body, index) = *faces
            .iter()
            .find(|face| !chosen.contains(*face))
            .ok_or("its face selection repeats a rebuilt face")?;
        chosen.insert((body, index));
        if owner.is_some_and(|known| known != body) {
            return Err(
                "its faces belong to several bodies; a step on faces of several bodies is not supported yet"
                    .to_owned(),
            );
        }
        owner = Some(body);
        let candidate = replay
            .faces
            .get(body)
            .and_then(|faces| faces.get(index))
            .ok_or(INCOMPLETE)?;
        let edges = replay
            .bodies
            .get(body)
            .map_or(&[][..], |(_, edges)| edges.as_slice());
        let (boundary, outward) = whole_boundary(candidate, edges)?;
        if carried.fill == Fill::Sketch {
            let origin = *samples(&boundary).first().ok_or(BAD)?;
            let (x, y) = frame(outward)?;
            let mut found = proof.clone();
            (found.origin, found.x, found.y) = (origin, x, y);
            found.faces = vec![boundary];
            let (drawn, mapped) = found.sketch(false)?;
            let profiles = super::selection(&found.faces, origin, x, y, &mapped)?;
            sketch = Some((drawn, profiles));
        } else {
            points.push(point_in(&boundary, true, true)?);
        }
    }
    let name = owner
        .and_then(|body| replay.bodies.get(body))
        .map(|(name, _)| name)
        .ok_or(INCOMPLETE)?;
    Ok(match carried.fill {
        Fill::Sketch => {
            let (sketch, profiles) = sketch.ok_or(INCOMPLETE)?;
            Found::Sketch { sketch, profiles }
        }
        Fill::Faces { body } => {
            let mut fields = vec![("faces", json!(points))];
            if body {
                fields.push(("body", json!(name)));
            }
            Found::Fields(fields)
        }
        Fill::Face => Found::Fields(vec![
            ("face", json!(points.first().ok_or(INCOMPLETE)?)),
            ("body", json!(name)),
        ]),
        Fill::Body { .. } => Found::Fields(vec![("body", json!(name))]),
    })
}

/// Most flat faces of one stored body that are looked for.
const BODY_FACES: usize = 8;

/// How many of those faces have to be found for each one that is not. SolidCraft can leave a flat
/// face divided that the source has in one, on a body that is otherwise the same.
const FOUND_FOR_EACH_LOST: usize = 3;

/// The name of the rebuilt body that the body `id` of the stored `state` is: the only one with
/// each of its flat faces that is rebuilt at all, of those whose whole boundary can be read.
/// `None` when there is no such face, too many of them are not rebuilt
/// ([`FOUND_FOR_EACH_LOST`]), or another body has them all too.
pub(in super::super) fn stored_body<'r>(
    state: &Value,
    id: &str,
    replay: &'r Replay,
) -> Option<&'r String> {
    match look_up(state, id, replay) {
        Lookup::Found(body) => replay.bodies.get(body).map(|(name, _)| name),
        Lookup::Lost | Lookup::Unclear => None,
    }
}

/// What the first flat faces of a stored body say of where it is on a replay.
enum Lookup {
    /// It is the rebuilt body at this index.
    Found(usize),
    /// Too many of the faces are not rebuilt to say.
    Lost,
    /// It has no such face, or they are on several bodies.
    Unclear,
}

fn look_up(state: &Value, id: &str, replay: &Replay) -> Lookup {
    if replay.faces.len() != replay.bodies.len() {
        return Lookup::Unclear;
    }
    match seek(&flat_faces(state, id, BODY_FACES, &|_| true), replay) {
        Some(sought) if !sought.enough() => Lookup::Lost,
        Some(sought) => sought.only().map_or(Lookup::Unclear, Lookup::Found),
        None => Lookup::Unclear,
    }
}

/// Whether [`stored_body`] does not find the body `id` because too many of its faces are lost.
pub(in super::super) fn faces_lost(state: &Value, id: &str, replay: &Replay) -> bool {
    matches!(look_up(state, id, replay), Lookup::Lost)
}

/// What looking for some faces of one stored body on a replay found.
struct Sought {
    /// The rebuilt bodies that have every face that is found. `None` when none is.
    bodies: Option<BTreeSet<usize>>,
    kept: usize,
    lost: usize,
}

impl Sought {
    /// Whether enough of the faces are found for those that are not.
    fn enough(&self) -> bool {
        self.kept >= self.lost.saturating_mul(FOUND_FOR_EACH_LOST)
    }

    /// The one rebuilt body that has every face that is found.
    fn only(&self) -> Option<usize> {
        let mut bodies = self.bodies.iter().flatten();
        match (bodies.next(), bodies.next()) {
            (Some(body), None) => Some(*body),
            _ => None,
        }
    }
}

/// Looks for each of `faces` on `replay`. `None` when one can't be compared.
fn seek(faces: &[Proof], replay: &Replay) -> Option<Sought> {
    let mut sought = Sought {
        bodies: None,
        kept: 0,
        lost: 0,
    };
    for proof in faces {
        let normal = unit(cross(proof.x, proof.y))?;
        let (found, _) = found_faces(proof, proof.faces.first()?, normal, replay).ok()?;
        // Bodies that touch can have the same face, so one face may leave several.
        let with: BTreeSet<usize> = found.iter().map(|(_, (body, _))| *body).collect();
        if with.is_empty() {
            sought.lost = sought.lost.saturating_add(1);
            continue;
        }
        sought.kept = sought.kept.saturating_add(1);
        sought.bodies = Some(match sought.bodies {
            Some(known) => known.intersection(&with).copied().collect(),
            None => with,
        });
    }
    Some(sought)
}

/// Most flat faces of one stored body that are compared with the state before its cut.
const COMPARED_FACES: usize = 64;

/// The ids of the first flat faces of the body `id` of the stored `state`.
pub(in super::super) fn flat_face_ids<'s>(state: &'s Value, id: &str) -> Vec<&'s str> {
    flat_ids(state, id).take(COMPARED_FACES).collect()
}

/// A body that a cut divided, as a stored state and a replay hold its pieces.
pub(in super::super) struct Divided<'a> {
    /// The state right after the cut.
    pub(in super::super) state: &'a Value,
    /// The ids of all of its pieces there.
    pub(in super::super) pieces: &'a [&'a str],
    /// The faces of these pieces that the cut left as they were.
    pub(in super::super) untouched: &'a BTreeSet<String>,
    /// The names its pieces can have on the replay.
    pub(in super::super) names: &'a [&'a String],
}

impl Divided<'_> {
    /// The name of the rebuilt body that the piece `id` is, by the faces the cut left as they were.
    /// The faces a cut makes or trims can come back divided where several areas of its sketch meet,
    /// and a small piece can have little else. The others were there before it, whole.
    ///
    /// A body the cut did not reach can have the same faces, where it touches the piece or stands at
    /// the same place. So every piece has to be found, each on a rebuilt body of its own that has a
    /// name only these pieces can have. That also fails where the rebuilt cut divided nothing.
    pub(in super::super) fn piece<'r>(&self, id: &str, replay: &'r Replay) -> Option<&'r String> {
        let name = |at: usize| {
            let (name, _) = replay.bodies.get(at)?;
            self.names.contains(&name).then_some(name)
        };
        let own = self.by_untouched(id, replay)?;
        let found = name(own)?;
        let mut taken = BTreeSet::from([own]);
        for other in self.pieces.iter().filter(|piece| **piece != id) {
            let at = match look_up(self.state, other, replay) {
                Lookup::Found(at) => at,
                Lookup::Lost => self.by_untouched(other, replay)?,
                Lookup::Unclear => return None,
            };
            name(at)?;
            if !taken.insert(at) {
                return None;
            }
        }
        Some(found)
    }

    /// The one rebuilt body that has the untouched flat faces of the piece `id`: at least
    /// [`FOUND_FOR_EACH_LOST`] of them, and that many for each that is not rebuilt.
    fn by_untouched(&self, id: &str, replay: &Replay) -> Option<usize> {
        if replay.faces.len() != replay.bodies.len() {
            return None;
        }
        let left = |face: &str| self.untouched.contains(face);
        let sought = seek(&flat_faces(self.state, id, BODY_FACES, &left), replay)?;
        if sought.kept < FOUND_FOR_EACH_LOST || !sought.enough() {
            return None;
        }
        let at = sought.only()?;
        // None of its other faces may be found on another body.
        let first = seek(&flat_faces(self.state, id, BODY_FACES, &|_| true), replay)?;
        first
            .bodies
            .is_none_or(|bodies| bodies.contains(&at))
            .then_some(at)
    }
}

/// Whether [`stored_body`] has a face to find the body `id` of the stored `state` by.
pub(in super::super) fn can_be_found(state: &Value, id: &str) -> bool {
    !flat_faces(state, id, 1, &|_| true).is_empty()
}

/// The first flat faces of the body `id` of the stored `state` whose whole boundary can be read,
/// `most` at most, and only those that are `wanted`.
fn flat_faces(state: &Value, id: &str, most: usize, wanted: &dyn Fn(&str) -> bool) -> Vec<Proof> {
    let edges = state.get("edge_geometry").and_then(Value::as_array);
    let edges = edges.map_or(&[][..], Vec::as_slice);
    flat_ids(state, id)
        .filter(|face| wanted(face))
        .filter_map(|face| whole_face(face, edges))
        .take(most)
        .collect()
}

/// The ids of the flat faces of the body `id` of the stored `state`, in its order.
fn flat_ids<'s>(state: &'s Value, id: &str) -> impl Iterator<Item = &'s str> {
    let rows = |key: &str| {
        state
            .get(key)
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
    };
    let flat: BTreeSet<&str> = rows("face_geometry")
        .iter()
        .filter(|row| row.pointer("/surface/kind").and_then(Value::as_str) == Some("plane"))
        .filter_map(|row| row.get("face")?.as_str())
        .collect();
    let owned: Vec<&str> = rows("face_owners")
        .iter()
        .filter(|row| row.get("body").and_then(Value::as_str) == Some(id))
        .filter_map(|row| row.get("face")?.as_str())
        .filter(|face| flat.contains(face))
        .collect();
    owned.into_iter()
}

/// The stored flat face `id` with its whole boundary, or `None` when an edge of it can't be read.
fn whole_face(id: &str, edges: &[Value]) -> Option<Proof> {
    let edges = edges
        .iter()
        .filter(|row| {
            row.get("faces")
                .and_then(Value::as_array)
                .is_some_and(|faces| faces.iter().any(|face| face.as_str() == Some(id)))
        })
        .take(EDGES)
        .map(edge)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    stored_proof(Boundary {
        // The caller looks for the body itself, so no body decides between two equal faces.
        source_id: Some(super::SourceFace {
            id: id.to_owned(),
            body: None,
        }),
        edges,
        area: 0.0,
    })
    .ok()
    .filter(|proof| !proof.cylindrical_terminal)
}

/// The index of the one rebuilt body that has every face of `stored`. A face that two bodies
/// share names one only where the source's own body for it has a name here, and faces found on
/// different bodies name none.
fn stored_owner(stored: &[Proof], replay: &Replay) -> Result<usize, String> {
    let mut owner = None;
    for face in stored {
        let (_, found) = prove_selected(face, replay, &mut Vec::new())?;
        for (body, _) in found {
            if owner.is_some_and(|known| known != body) {
                return Err("its faces are found on several rebuilt bodies".to_owned());
            }
            owner = Some(body);
        }
    }
    owner.ok_or_else(|| INCOMPLETE.to_owned())
}

/// The body and index of every rebuilt face that is what `face` states: at least one.
fn matching(
    face: &CarriedFace,
    replay: &Replay,
    fill: Fill,
) -> Result<Vec<(usize, usize)>, String> {
    let on = |point: V3| {
        dot(sub(point, face.origin), face.normal).abs() <= crate::tolerances::FACE_PLANE_MM
    };
    let mut on_plane = Vec::new();
    for (body, ((_, edges), faces)) in replay.bodies.iter().zip(&replay.faces).enumerate() {
        for (index, candidate) in faces.iter().enumerate() {
            let Some(outward) = candidate.normal.and_then(unit) else {
                // A flat face held as some other surface would be left out of the count.
                if candidate.cylinder.is_none()
                    && on(candidate.point)
                    && flat_on(candidate, edges, on)
                {
                    return Err(
                        "a rebuilt face that SolidCraft does not give as a plane may lie on the plane its face pick states"
                            .to_owned(),
                    );
                }
                continue;
            };
            if (dot(outward, face.normal).abs() - 1.0).abs() <= ANGLE && on(candidate.point) {
                on_plane.push((body, index, outward, candidate, edges));
            }
        }
    }
    if on_plane.is_empty() {
        return Err("no rebuilt face lies on the plane its face pick states".to_owned());
    }
    let first = on_plane.first().map(|found| found.0);
    let several_bodies = on_plane.iter().any(|found| Some(found.0) != first);
    let mut found = on_plane;
    if let Some(side) = face.side {
        found.retain(|(_, _, outward, _, _)| dot(*outward, side) > 0.0);
        if found.is_empty() {
            return Err(
                "the rebuilt face on the plane its face pick states faces the other way".to_owned(),
            );
        }
    }
    if !face.curves.is_empty() {
        found.retain(|(_, _, _, candidate, edges)| surrounds(&face.curves, candidate, edges));
        if found.is_empty() {
            return Err(
                "no rebuilt face on the plane its face pick states has the boundary the pick states"
                    .to_owned(),
            );
        }
    }
    // The point written for the face would lie on the other body's face as well.
    if several_bodies && fill == (Fill::Faces { body: false }) {
        return Err(
            "faces of several rebuilt bodies lie on the plane its face pick states, and this step cannot name its body yet"
                .to_owned(),
        );
    }
    Ok(found
        .iter()
        .map(|(body, index, ..)| (*body, *index))
        .collect())
}

/// Whether `candidate` is bounded by straight edges that all lie where `on` says.
fn flat_on(candidate: &ReplayedFace, edges: &[ReplayedEdge], on: impl Fn(V3) -> bool) -> bool {
    let mut named = edges
        .iter()
        .filter(|edge| edge.name.split('|').any(|name| name == candidate.name))
        .peekable();
    named.peek().is_some()
        && named.all(|edge| is_straight(edge) && on(edge.start) && on(edge.mid) && on(edge.end))
}

/// Whether the edges of `candidate` are the stated curves: each edge on one of them, and each of
/// them along an edge.
fn surrounds(curves: &[Carrier], candidate: &ReplayedFace, edges: &[ReplayedEdge]) -> bool {
    let named: Vec<&ReplayedEdge> = edges
        .iter()
        .filter(|edge| edge.name.split('|').any(|name| name == candidate.name))
        .collect();
    !named.is_empty()
        && named
            .iter()
            .all(|edge| curves.iter().any(|curve| curve.holds(edge)))
        && curves
            .iter()
            .all(|curve| named.iter().any(|edge| curve.holds(edge)))
}

/// The whole boundary of a rebuilt planar face and its outward normal: every edge in the
/// face's plane, closed into loops, and around exactly the area SolidCraft reports for the face.
fn whole_boundary(
    candidate: &ReplayedFace,
    edges: &[ReplayedEdge],
) -> Result<(Boundary, V3), String> {
    const UNREAD: &str = "the boundary of the rebuilt face its pick states can't be read as lines, arcs, and circles, which is not supported yet";
    let outward = candidate.normal.and_then(unit).ok_or(UNREAD)?;
    let mut boundary = inferred_boundary(candidate, edges).map_err(|_| UNREAD)?;
    if boundary.edges.is_empty() || boundary.edges.len() > EDGES {
        return Err(UNREAD.to_owned());
    }
    let mut kept: Vec<Edge> = Vec::new();
    for mut edge in std::mem::take(&mut boundary.edges) {
        let sweep = edge_sweep(&edge);
        match &mut edge {
            // An arc's axis is the one its points run counter-clockwise about.
            Edge::Arc { axis, .. } if sweep < 0.0 => *axis = scale(*axis, -1.0),
            // Pieces of one full circle each measure as the whole of it.
            Edge::Circle { center, radius, .. }
                if kept.iter().any(|other| {
                    matches!(other, Edge::Circle { center: c, radius: r, .. }
                        if close(*c, *center) && (r - *radius).abs() <= NEAR)
                }) =>
            {
                continue
            }
            _ => {}
        }
        kept.push(edge);
    }
    boundary.edges = kept;
    let points = samples(&boundary);
    let (origin, normal) = plane(std::slice::from_ref(&boundary), &points).map_err(|_| UNREAD)?;
    if (dot(normal, outward).abs() - 1.0).abs() > ANGLE
        || dot(sub(origin, candidate.point), outward).abs() > crate::tolerances::FACE_PLANE_MM
    {
        return Err(UNREAD.to_owned());
    }
    let (x, y) = frame(outward)?;
    let measured = area(&boundary, origin, x, y).map_err(|_| UNREAD)?;
    let slack = if boundary
        .edges
        .iter()
        .all(|edge| matches!(edge, Edge::Line { .. }))
    {
        crate::tolerances::FACE_AREA_STRAIGHT
    } else {
        crate::tolerances::FACE_AREA_CURVED
    };
    if (measured - candidate.area).abs() > slack * measured.max(1.0) {
        return Err(UNREAD.to_owned());
    }
    boundary.area = measured;
    Ok((boundary, outward))
}

#[cfg(test)]
pub(in crate::history) mod tests;
