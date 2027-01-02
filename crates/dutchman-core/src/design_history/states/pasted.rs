//! What the stored states on the two sides of a paste show that it did.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::edit::state_view::ResolvedState;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::placement::{placed_curve, placed_surface};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::transform::Transform;
use serde_json::Value;

use super::motion::{covers, positions_of, POINTS};
use super::{bodies, body_records, StateIndex, StoredState};
use crate::design_history::CUT_WITHIN;

/// Why a paste of several bodies is no copy.
pub(in crate::design_history) const SEVERAL: &str =
    "copying several bodies in one paste is not supported yet";

/// How far two numbers of one curve or surface may differ, in millimeters or as a share of one.
const SAME: f64 = 1e-6;

/// What a paste of bodies did, as the stored states prove it.
pub(in crate::design_history) struct Pasted {
    /// The bodies it made.
    pub made: Vec<String>,
    /// Whether they belong to another component than the bodies they were pasted from.
    pub elsewhere: bool,
}

/// What the stored states say of a paste of bodies.
pub(in crate::design_history) struct Paste {
    /// The one component that owns the bodies it made, when the states state it for certain.
    pub owner: Option<String>,
    /// What it did, or why the states do not prove it.
    pub shown: Result<Pasted, String>,
    /// The bodies the copy made, when the states show them for certain, whichever bodies they are
    /// copies of, and give them the coordinates of the part that ends up with them. They can
    /// stand in for a copy that is not rebuilt. `None` for a cut, and in a slice.
    pub stored: Option<Vec<String>>,
}

/// The bodies that only one of the two states around a step holds, each with the component that
/// owns it, or `None` where the reader only assumed that component. A body whose faces go on in
/// one other body only changed its identity, and neither of the two is among them.
pub(crate) type ListChange = BTreeMap<String, Option<String>>;

/// A body that a step took out of the design.
pub(crate) struct Taken {
    pub body: String,
    /// The component that owned it, or `None` where the reader only assumed that component.
    pub owner: Option<String>,
    /// Whether the step made a body in the same component, so that both would be in one part.
    pub within: bool,
}

/// A body that a step took out of the design and put in again as another one, with the same shape
/// and the same coordinates.
#[derive(Clone)]
pub(crate) struct PutBack {
    pub source: String,
    pub made: String,
    /// The components that own the first and the second, when both are certain. The coordinates
    /// are each in its own.
    pub owners: Option<(String, String)>,
}

impl StateIndex<'_> {
    /// The bodies the states stored around `feature` show made or taken away. `None` when there
    /// are none, or the states are not stored or rest on what the reader only assumed.
    pub(crate) fn list_change(&self, feature: &str) -> Option<ListChange> {
        let place = self.outputs.places.get(feature)?;
        if self.omits_around(place) || self.rests_on_assumed(feature) {
            return None;
        }
        let (_, before, first) = self.bodies_before(place)?;
        let (_, after, last) = bodies(self, place.scope, &place.after)?;
        let mut found = BTreeMap::new();
        for (held, other, state) in [(&before, &after, &first), (&after, &before, &last)] {
            for id in held.keys().filter(|id| !other.contains_key(*id)) {
                found.insert(id.clone(), self.owner_in(&state.state, id));
            }
        }
        // Which bodies of the other state hold a face of `body`.
        type Names = BTreeMap<String, Option<String>>;
        let shares = |body: &str, state: &StoredState, held: &Names, others: &StoredState| {
            let faces = state.faces(body);
            held.keys()
                .filter(|id| !faces.is_disjoint(&others.faces(id)))
                .cloned()
                .collect::<Vec<_>>()
        };
        for gone in before.keys().filter(|id| !after.contains_key(*id)) {
            let heirs = shares(gone, &first, &after, &last);
            let [heir] = heirs.as_slice() else { continue };
            // A split, a union, a cut, and a move to another component are changes. An owner the
            // reader only assumed doesn't show that the body stayed.
            if matches!(found.get(gone), Some(Some(_)))
                && found.get(heir) == found.get(gone)
                && first.faces(gone) == last.faces(heir)
                && shares(heir, &last, &before, &first) == std::slice::from_ref(gone)
            {
                found.remove(gone);
                found.remove(heir);
            }
        }
        (!found.is_empty()).then_some(found)
    }

    /// The bodies the states stored around `feature` show gone. One whose faces go on in another
    /// body only changed its identity, and is not among them, nor is one without faces.
    pub(crate) fn taken_by(&self, feature: &str) -> Vec<Taken> {
        let Some((change, place)) = self
            .list_change(feature)
            .zip(self.outputs.places.get(feature))
        else {
            return Vec::new();
        };
        let Some(((_, before, first), (_, after, last))) =
            self.bodies_before(place)
                .zip(bodies(self, place.scope, &place.after))
        else {
            return Vec::new();
        };
        let made: BTreeSet<&String> = change
            .iter()
            .filter(|(id, _)| after.contains_key(*id))
            .filter_map(|(_, owner)| owner.as_ref())
            .collect();
        let goes_on: BTreeSet<String> = after.keys().flat_map(|id| last.faces(id)).collect();
        change
            .iter()
            .filter(|(id, _)| before.contains_key(*id))
            .filter(|(id, _)| {
                let faces = first.faces(id);
                !faces.is_empty() && faces.is_disjoint(&goes_on)
            })
            .map(|(id, owner)| Taken {
                body: id.clone(),
                owner: owner.clone(),
                within: owner.as_ref().is_some_and(|owner| made.contains(owner)),
            })
            .collect()
    }

    /// The bodies the states stored around `feature` show it made, each with the component that
    /// owns it, where that is certain.
    pub(crate) fn brought_by(&self, feature: &str) -> BTreeMap<String, Option<String>> {
        let after = self
            .outputs
            .places
            .get(feature)
            .and_then(|place| bodies(self, place.scope, &place.after));
        self.list_change(feature)
            .zip(after)
            .map(|(change, (_, after, _))| {
                change
                    .into_iter()
                    .filter(|(id, _)| after.contains_key(id))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The body `feature` took out of the design and the one it put in, when the stored states
    /// prove that they are one shape with the same coordinates, and that the step did nothing
    /// else. The two lie in one place only when one component owns both.
    pub(crate) fn put_back(&self, feature: &str) -> Option<PutBack> {
        if self.rests_on_assumed(feature) {
            return None;
        }
        let touched = self.touched_bodies(feature).ok()?;
        let ([source], [made], []) = (
            touched.gone.as_slice(),
            touched.made.as_slice(),
            touched.changed.as_slice(),
        ) else {
            return None;
        };
        let place = self.outputs.places.get(feature)?;
        let before = self.step_state(place, false).ok()?;
        let after = self.step_state(place, true).ok()?;
        sole_shape(before.records(), source, &[], after.records(), made).ok()?;
        // cadmpeg gives a body its last owner at every earlier step.
        let owners = self
            .owner_in(&before, source)
            .zip(self.owner_in(&after, made))
            .filter(|(from, to)| from == to || !self.may_be_given_after(place));
        Some(PutBack {
            source: source.clone(),
            made: made.clone(),
            owners,
        })
    }

    /// The component that owns `body` in `state`, unless the reader only assumed it. Where a state
    /// says nothing of the owner, CADIR gives the definition that lists the body, or else the
    /// scope's own, so every body of a state has one.
    fn owner_in(&self, state: &ResolvedState, body: &str) -> Option<String> {
        if self.doubts.owner_assumed_anywhere(body) {
            return None;
        }
        state
            .owners()
            .iter()
            .find(|(id, _)| id.as_str() == body)
            .map(|(_, owner)| owner.as_str().to_owned())
    }

    /// The one component that owns all of `bodies` in `state`.
    fn sole_owner(&self, state: &ResolvedState, bodies: &[String]) -> Result<String, String> {
        let owners: Option<BTreeSet<String>> =
            bodies.iter().map(|id| self.owner_in(state, id)).collect();
        owners
            .filter(|owners| owners.len() == 1)
            .and_then(|mut owners| owners.pop_first())
            .ok_or_else(|| "the stored states do not show for certain which component each pasted body and its source belong to, which is not supported yet".into())
    }

    /// Whether a step after `place` on its timeline may move a body to another component. Such an
    /// item does not say which body it moves.
    fn may_be_given_after(&self, place: &super::Place<'_>) -> bool {
        let positions = &self.outputs.positions;
        let Some(here) = positions.get(&place.after) else {
            return true;
        };
        self.ir
            .design
            .features
            .iter()
            .filter(|feature| super::measures::gives_bodies(&feature.definition.operation))
            .filter_map(|feature| self.outputs.places.get(feature.id.as_str()))
            .filter(|other| other.scope.definition == place.scope.definition)
            .any(|other| positions.get(&other.after).is_none_or(|at| at > here))
    }

    /// Reads the states around the paste `feature`. `sources` are the bodies it states as copied,
    /// or, for a `cut`, as moved, and `picked` is how many it picks, resolved or not.
    /// A slice of one part (`sliced`) holds only copies that the whole design proved to lie in
    /// one component. Its own states name no owners, so they are not asked for any, nor whether
    /// another component's body in the same coordinates could be the source.
    pub(in crate::design_history) fn paste(
        &self,
        feature: &str,
        sources: Result<Vec<String>, String>,
        picked: Option<usize>,
        cut: bool,
        sliced: bool,
    ) -> Paste {
        let touched = if self.rests_on_assumed(feature) {
            Err("a body in the stored states around it is only assumed there".to_owned())
        } else {
            self.touched_bodies(feature)
        };
        let touched = match touched {
            Ok(touched) => touched,
            Err(reason) => {
                return Paste {
                    owner: None,
                    shown: Err(reason),
                    stored: None,
                }
            }
        };
        let owner = self
            .outputs
            .places
            .get(feature)
            .filter(|_| !sliced && !touched.made.is_empty())
            .filter(|place| !self.may_be_given_after(place))
            .and_then(|place| self.step_state(place, true).ok())
            .and_then(|state| self.sole_owner(&state, &touched.made).ok());
        let stored =
            (!cut && !sliced && self.shows_copies(feature, picked, &touched, owner.as_deref()))
                .then(|| touched.made.clone());
        Paste {
            owner,
            stored,
            shown: sources
                .and_then(|sources| self.shows_paste(feature, &sources, touched, cut, sliced)),
        }
    }

    /// Whether the bodies `touched` lists as made are the copies `feature` pasted, as many as the
    /// `picked` sources, where they are read: no body goes, and those that changed kept their
    /// shape. cadmpeg gives a body its last owner at every earlier step, so unless `owner` is
    /// certain, each has to lie in the finished design where it lay after the step.
    fn shows_copies(
        &self,
        feature: &str,
        picked: Option<usize>,
        touched: &super::Touched,
        owner: Option<&str>,
    ) -> bool {
        let made = &touched.made;
        if made.is_empty()
            || !touched.gone.is_empty()
            || touched.changed.len() > CHANGED
            || picked.is_some_and(|picked| picked != made.len())
        {
            return false;
        }
        let Some(place) = self.outputs.places.get(feature) else {
            return false;
        };
        let Ok(after) = self.step_state(place, true) else {
            return false;
        };
        let after = after.records();
        if made.iter().any(|id| super::faces(after, id).is_empty()) {
            return false;
        }
        if owner.is_none() && !stays_in_place(after, &self.ir.geometry, made) {
            return false;
        }
        touched.changed.is_empty()
            || self.step_state(place, false).is_ok_and(|before| {
                touched
                    .changed
                    .iter()
                    .all(|id| sole_shape(before.records(), id, &[], after, id).is_ok())
            })
    }

    /// Checks that `feature` made one body for each of `sources`, which its input holds, and did
    /// nothing else to the bodies but take the sources away when it is a `cut`. A body that stays
    /// in the component of its source has to lie where the source does, in the same shape: the
    /// reader finds the source of a copy by the final design's names, and only the stored shapes
    /// show that it is the right one. A cut body that lies elsewhere was moved, and the step
    /// does not say how.
    fn shows_paste(
        &self,
        feature: &str,
        sources: &[String],
        touched: super::Touched,
        cut: bool,
        sliced: bool,
    ) -> Result<Pasted, String> {
        let named: BTreeSet<&String> = sources.iter().collect();
        if named.is_empty() || named.len() != sources.len() {
            return Err("its source bodies are not one distinct body for each copy".into());
        }
        if !named.iter().all(|id| touched.held.contains(id)) {
            return Err("its source body is not in the state before it".into());
        }
        let gone: BTreeSet<&String> = touched.gone.iter().collect();
        let expected = if cut { named } else { BTreeSet::new() };
        if !touched.changed.is_empty() || gone != expected {
            return Err(
                "the stored states show it changing other bodies, which is not supported yet"
                    .into(),
            );
        }
        if touched.made.len() != sources.len() {
            return Err(format!(
                "the stored states show {} new bodies where it pastes {}",
                touched.made.len(),
                sources.len()
            ));
        }
        let place = self
            .outputs
            .places
            .get(feature)
            .ok_or("the states around this paste are not stored")?;
        let before = self.step_state(place, false)?;
        let after = self.step_state(place, true)?;
        let from = if sliced {
            None
        } else {
            Some(self.sole_owner(&before, sources)?)
        };
        let elsewhere = match &from {
            Some(from) => *from != self.sole_owner(&after, &touched.made)?,
            None => false,
        };
        // cadmpeg gives a body its last owner at every earlier step, and does not say so where a
        // later item moved it to another component.
        if elsewhere && self.may_be_given_after(place) {
            return Err("a later step can have moved the copy or its source to another component, so the component each was in here is not certain; this is not supported yet".into());
        }
        if !elsewhere && !cut {
            let ([source], [made]) = (sources, touched.made.as_slice()) else {
                return Err(SEVERAL.into());
            };
            let beside: Vec<&String> = touched
                .held
                .iter()
                .filter(|id| !sliced && *id != source)
                .filter(|id| {
                    self.doubts.owner_assumed_anywhere(id) || self.owner_in(&before, id) == from
                })
                .collect();
            sole_shape(before.records(), source, &beside, after.records(), made)?;
        }
        if !elsewhere && cut {
            let ([source], [made]) = (sources, touched.made.as_slice()) else {
                return Err(CUT_WITHIN.into());
            };
            sole_shape(before.records(), source, &[], after.records(), made)
                .map_err(|_| CUT_WITHIN)?;
        }
        Ok(Pasted {
            made: touched.made,
            elsewhere,
        })
    }
}

/// The most changed bodies whose shapes are compared to accept the copies a paste made.
const CHANGED: usize = 16;

/// Whether each of `bodies` lies in the geometry `last` where it lies in `then`: it is the same
/// there, or three of its points that are not on one line are.
fn stays_in_place(then: &Topology, last: &Topology, bodies: &[String]) -> bool {
    let Some((old, new)) = body_records(then).zip(body_records(last)) else {
        return false;
    };
    bodies.iter().all(|id| {
        let Some((was, is)) = old.get(id).zip(new.get(id)) else {
            return false;
        };
        if was == is {
            return true;
        }
        let Some((was, is)) = points_by_id(then, was, id).zip(points_by_id(last, is, id)) else {
            return false;
        };
        let kept: Vec<[f64; 3]> = was
            .iter()
            .filter(|(point, at)| is.get(*point).is_some_and(|now| apart(at, now) <= SAME))
            .map(|(_, at)| *at)
            .collect();
        span_a_plane(&kept)
    })
}

/// The points of the body `id`, which reaches `records`, where it is placed.
fn points_by_id<'t>(
    topology: &'t Topology,
    records: &BTreeMap<String, Value>,
    id: &str,
) -> Option<BTreeMap<&'t str, [f64; 3]>> {
    let by = topology
        .bodies
        .iter()
        .find(|body| body.id.as_str() == id)?
        .transform;
    topology
        .points
        .iter()
        .filter(|point| records.contains_key(point.id.as_str()))
        .map(|point| {
            let at = point.position().get();
            let at = match by {
                Some(by) => by.apply_point(at)?.get(),
                None => at,
            };
            Some((point.id.as_str(), [at.x, at.y, at.z]))
        })
        .collect()
}

fn apart([ax, ay, az]: &[f64; 3], [bx, by, bz]: &[f64; 3]) -> f64 {
    (ax - bx).hypot(ay - by).hypot(az - bz)
}

/// Whether three of `points` lie clearly off one line, so that no motion but none at all keeps
/// them where they are.
fn span_a_plane(points: &[[f64; 3]]) -> bool {
    /// In millimeters, far above [`SAME`].
    const CLEAR: f64 = 0.01;
    let Some(first) = points.first() else {
        return false;
    };
    let Some(far) = points
        .iter()
        .max_by(|a, b| apart(first, a).total_cmp(&apart(first, b)))
    else {
        return false;
    };
    let length = apart(first, far);
    if length.is_nan() || length <= CLEAR {
        return false;
    }
    let [ox, oy, oz] = *first;
    let [fx, fy, fz] = *far;
    let [ux, uy, uz] = [fx - ox, fy - oy, fz - oz].map(|side| side / length);
    points.iter().any(|[x, y, z]| {
        let [x, y, z] = [x - ox, y - oy, z - oz];
        let off = (uy * z - uz * y)
            .hypot(uz * x - ux * z)
            .hypot(ux * y - uy * x);
        off > CLEAR
    })
}

/// The records each body of a state reaches, as [`body_records`] reads them.
type Reached = BTreeMap<String, BTreeMap<String, Value>>;

/// Checks that `made` is a copy of `source` at the same place, and that none of `beside`, the
/// other bodies `made` could be a copy of, is the same shape there too.
fn sole_shape(
    before: &Topology,
    source: &str,
    beside: &[&String],
    after: &Topology,
    made: &str,
) -> Result<(), String> {
    const UNREAD: &str = "the shapes of this copy and its source are not stored whole";
    const OTHER: &str =
        "the stored shape of this copy is not the shape of the source body it states";
    let old = body_records(before).ok_or(UNREAD)?;
    let new = body_records(after).ok_or(UNREAD)?;
    let points = |records: &Topology, reached: &Reached, id: &str| {
        positions_of(records, reached, std::iter::once(id))
    };
    let copied = points(after, &new, made).ok_or(UNREAD)?;
    if copied.len() > POINTS {
        return Err("this copy has too many points to compare with its source".into());
    }
    let coincides = |id: &str| {
        points(before, &old, id).is_some_and(|held| {
            held.len() == copied.len() && covers(&held, &copied) && covers(&copied, &held)
        })
    };
    if !coincides(source) {
        return Err(OTHER.into());
    }
    let shape = carriers(after, &new, made).ok_or(UNREAD)?;
    let same = carriers(before, &old, source)
        .ok_or(UNREAD)?
        .matches(&shape)
        .ok_or("this copy has too many faces and edges alike to compare with its source")?;
    if !same {
        return Err(OTHER.into());
    }
    // One whose curves and surfaces are not read or compared can be the same shape.
    if beside.iter().any(|id| {
        coincides(id)
            && carriers(before, &old, id)
                .and_then(|held| held.matches(&shape))
                .unwrap_or(true)
    }) {
        return Err("another body with the same shape lies where its source does, so the source is not certain; this is not supported yet".into());
    }
    Ok(())
}

/// The surface of each face and the curve of each edge of a body, where the body is placed.
struct Carriers {
    faces: Vec<Value>,
    edges: Vec<Value>,
}

impl Carriers {
    /// `None` when that takes too long to say.
    fn matches(&self, other: &Self) -> Option<bool> {
        Some(same_members(&self.faces, &other.faces)? && same_members(&self.edges, &other.edges)?)
    }
}

/// `None` when the state does not give the shape of one of them.
fn carriers(records: &Topology, reached: &Reached, body: &str) -> Option<Carriers> {
    let own = reached.get(body)?;
    let by = records
        .bodies
        .iter()
        .find(|row| row.id.as_str() == body)?
        .transform;
    let surfaces: BTreeMap<&str, _> = records
        .surfaces
        .iter()
        .map(|surface| (surface.id.as_str(), &surface.geometry))
        .collect();
    let curves: BTreeMap<&str, _> = records
        .curves
        .iter()
        .map(|curve| (curve.id.as_str(), &curve.geometry))
        .collect();
    let faces = records
        .faces
        .iter()
        .filter(|face| own.contains_key(face.id.as_str()))
        .map(|face| surface(surfaces.get(face.surface.as_str())?.solved()?, by))
        .collect::<Option<Vec<_>>>()?;
    let edges = records
        .edges
        .iter()
        .filter(|edge| own.contains_key(edge.id.as_str()))
        .map(|edge| match edge.curve() {
            // An edge that is a point, as at the tip of a cone.
            None => Some(Value::Null),
            Some(id) => curve(curves.get(id.as_str())?.solved()?, by),
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Carriers { faces, edges })
}

fn surface(geometry: &SolvedSurfaceGeometry, by: Option<Transform>) -> Option<Value> {
    if matches!(geometry, SolvedSurfaceGeometry::Unknown { .. }) {
        return None;
    }
    match by {
        Some(by) => serde_json::to_value(placed_surface(by, geometry)?).ok(),
        None => serde_json::to_value(geometry).ok(),
    }
}

fn curve(geometry: &SolvedCurveGeometry, by: Option<Transform>) -> Option<Value> {
    if matches!(geometry, SolvedCurveGeometry::Unknown { .. }) {
        return None;
    }
    match by {
        Some(by) => serde_json::to_value(placed_curve(by, geometry)?).ok(),
        None => serde_json::to_value(geometry).ok(),
    }
}

/// The most pairs of values [`same_members`] looks at.
const PAIRS: usize = 20_000_000;

/// Whether the two lists hold the same values, in any order. `None` when too many of them are
/// too much alike to say.
fn same_members(first: &[Value], second: &[Value]) -> Option<bool> {
    if first.len() != second.len() {
        return Some(false);
    }
    let mut others: Vec<(Mark, &Value, bool)> = second
        .iter()
        .map(|value| (Mark::of(value), value, false))
        .collect();
    others.sort_by(|(a, ..), (b, ..)| a.sum.total_cmp(&b.sum));
    let mut pairs = 0_usize;
    for value in first {
        let mark = Mark::of(value);
        let slack = mark.slack();
        let from = others.partition_point(|(other, ..)| other.sum < mark.sum - slack);
        let mut found = false;
        for (other, against, used) in others.iter_mut().skip(from) {
            if other.sum > mark.sum + slack {
                break;
            }
            pairs = pairs.saturating_add(1);
            if pairs > PAIRS {
                return None;
            }
            if !*used && same_value(value, against) {
                *used = true;
                found = true;
                break;
            }
        }
        if !found {
            return Some(false);
        }
    }
    Some(true)
}

/// A sum over the numbers of a value, by which equal values lie next to each other.
#[derive(Default)]
struct Mark {
    sum: f64,
    numbers: usize,
    size: f64,
}

impl Mark {
    fn of(value: &Value) -> Self {
        let mut mark = Self::default();
        mark.add(value);
        mark
    }

    fn add(&mut self, value: &Value) {
        // None is above one, so the sums of equal values differ by no more than their numbers do.
        const SHARES: [f64; 3] = [0.67, 0.54, 0.41];
        match value {
            Value::Number(number) => {
                let share = SHARES.iter().cycle().nth(self.numbers % 3).unwrap_or(&1.0);
                let part = number.as_f64().unwrap_or(0.0) * share;
                self.sum += part;
                self.size += part.abs();
                self.numbers = self.numbers.saturating_add(1);
            }
            Value::Array(values) => values.iter().for_each(|value| self.add(value)),
            Value::Object(fields) => fields.values().for_each(|value| self.add(value)),
            _ => {}
        }
    }

    /// How far the sum of an equal value can lie from this one, rounding included.
    fn slack(&self) -> f64 {
        SAME * self.numbers as f64 + self.size * 1e-9 + SAME
    }
}

/// Whether two stated values agree, their numbers to [`SAME`].
fn same_value(first: &Value, second: &Value) -> bool {
    match (first, second) {
        (Value::Number(a), Value::Number(b)) => a
            .as_f64()
            .zip(b.as_f64())
            .is_some_and(|(a, b)| (a - b).abs() <= SAME),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_value(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.get(key).is_some_and(|b| same_value(a, b)))
        }
        _ => first == second,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_points_off_one_line_hold_a_body_in_place() {
        let line = [[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [9.0, 0.0, 0.0]];
        assert!(!span_a_plane(&[]));
        assert!(!span_a_plane(&line[..1]));
        assert!(!span_a_plane(&line));
        assert!(span_a_plane(&[line[0], line[2], [5.0, 0.0, 1.0]]));
    }

    #[test]
    fn a_body_stays_in_place_only_where_its_points_do() {
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::units::FinitePoint3;
        let cube = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
        let ids = [cube.bodies[0].id.as_str().to_owned()];
        // The cube with each corner that `moves` 5 mm further along X.
        let shifted = |moves: fn(&Point3) -> bool| {
            let mut other = cube.clone();
            for point in &mut other.points {
                let at = point.position().get();
                if moves(&at) {
                    let to = Point3::new(at.x + 5.0, at.y, at.z);
                    point.set_position(FinitePoint3::new(to).unwrap());
                }
            }
            other
        };
        let far = shifted(|_| true);
        assert!(stays_in_place(&cube, &cube, &ids));
        assert!(!stays_in_place(&cube, &far, &ids));
        // A later step changed one side of it: the corners of the others are where they were.
        assert!(stays_in_place(&cube, &shifted(|at| at.x > 1.0), &ids));
        // Two corners that stay do not hold it.
        assert!(!stays_in_place(
            &cube,
            &shifted(|at| at.x > 1.0 || at.y > 1.0),
            &ids
        ));
        // The placement of the body counts, not only its points.
        let mut placed = cube.clone();
        placed.bodies[0].transform = Transform::affine([
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]);
        assert!(!stays_in_place(&placed, &cube, &ids));
        assert!(stays_in_place(&placed, &far, &ids));
        // One the design does not end with shows nothing.
        let gone = ["synthetic:gone:body#0".to_owned()];
        assert!(!stays_in_place(&cube, &cube, &gone));
    }

    #[test]
    fn members_are_matched_in_any_order_and_each_once() {
        let line = |x: f64| json!({"kind": "line", "origin": {"x": x, "y": 0.0}});
        let many = |shift: f64| -> Vec<Value> {
            (0..30_000_u32)
                .map(|n| line(f64::from(n) + shift))
                .collect()
        };
        let mut turned = many(1e-7);
        turned.reverse();
        assert_eq!(same_members(&many(0.0), &turned), Some(true));
        assert_eq!(same_members(&many(0.0), &many(1e-3)), Some(false));
        // One value cannot stand for two.
        let twice = [line(1.0), line(1.0)];
        assert_eq!(same_members(&twice, &[line(1.0), line(2.0)]), Some(false));
        assert_eq!(same_members(&twice, &twice), Some(true));
        // The sums are alike; the values are not.
        let other = json!({"kind": "circle", "origin": {"x": 1.0, "y": 0.0}});
        assert_eq!(same_members(&[line(1.0)], &[other]), Some(false));
        // Too many of one value are not compared to the end.
        let same = vec![line(1.0); 30_000];
        assert_eq!(same_members(&same, &same), None);
    }
}
