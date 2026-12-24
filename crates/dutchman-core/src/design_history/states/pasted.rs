//! What the stored states on the two sides of a paste show that it did.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::edit::state_view::ResolvedState;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::placement::{placed_curve, placed_surface};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::transform::Transform;
use serde_json::Value;

use super::motion::{covers, positions_of, POINTS};
use super::{bodies, body_records, StateIndex};

/// How far two numbers of one curve or surface may differ, in millimetres or as a share of one.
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
}

/// The bodies that only one of the two states around a step holds, each with the component that
/// owns it, where that is certain.
pub(crate) struct ListChange {
    pub bodies: BTreeMap<String, Option<String>>,
    /// Whether the states state no owners at all, as in a design of one part.
    pub ownerless: bool,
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
        (!found.is_empty()).then(|| ListChange {
            bodies: found,
            ownerless: first.state.owners().is_empty() && last.state.owners().is_empty(),
        })
    }

    /// The component that owns `body` in `state`, unless the reader only assumed it.
    fn owner_in(&self, state: &ResolvedState, body: &str) -> Option<String> {
        if self.doubts.owner_assumed(body) {
            return None;
        }
        state
            .owners()
            .iter()
            .find(|(id, _)| id.as_str() == body)
            .map(|(_, owner)| owner.as_str().to_owned())
    }

    /// The one component that owns all of `bodies` in `state`, or `None` where none is stated.
    fn sole_owner(
        &self,
        state: &ResolvedState,
        bodies: &[String],
    ) -> Result<Option<String>, String> {
        const OWNERS: &str = "the stored states do not show for certain which component each pasted body and its source belong to, which is not supported yet";
        if bodies.iter().any(|id| self.doubts.owner_assumed(id)) {
            return Err(OWNERS.into());
        }
        let mut found: BTreeSet<Option<String>> =
            bodies.iter().map(|id| self.owner_in(state, id)).collect();
        match (found.pop_first(), found.is_empty()) {
            (Some(owner), true) => Ok(owner),
            _ => Err(OWNERS.into()),
        }
    }

    /// Reads the states around the paste `feature`. `sources` are the bodies it states as copied.
    pub(in crate::design_history) fn paste(
        &self,
        feature: &str,
        sources: Result<Vec<String>, String>,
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
                }
            }
        };
        let owner = self
            .outputs
            .places
            .get(feature)
            .filter(|_| !touched.made.is_empty())
            .and_then(|place| self.step_state(place, true).ok())
            .and_then(|state| self.sole_owner(&state, &touched.made).ok().flatten());
        Paste {
            owner,
            shown: sources.and_then(|sources| self.shows_paste(feature, &sources, touched)),
        }
    }

    /// Checks that `feature` made one body for each of `sources`, which its input holds, and did
    /// nothing else to the bodies. A copy beside its source has to lie where the source does, in
    /// the same shape: the reader finds the source by the final design's names, and only the
    /// stored shapes show that it is the right one.
    fn shows_paste(
        &self,
        feature: &str,
        sources: &[String],
        touched: super::Touched,
    ) -> Result<Pasted, String> {
        let named: BTreeSet<&String> = sources.iter().collect();
        if named.is_empty() || named.len() != sources.len() {
            return Err("its source bodies are not one distinct body for each copy".into());
        }
        if !named.iter().all(|id| touched.held.contains(id)) {
            return Err("its source body is not in the state before it".into());
        }
        if !touched.changed.is_empty() || !touched.gone.is_empty() {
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
        let from = self.sole_owner(&before, sources)?;
        let to = self.sole_owner(&after, &touched.made)?;
        if from.is_some() != to.is_some() {
            return Err("the stored states state the component of only one of the pasted body and its source, which is not supported yet".into());
        }
        // A design of one part, and the part's slice of a design, state no owners.
        let elsewhere = from != to;
        if !elsewhere {
            let ([source], [made]) = (sources, touched.made.as_slice()) else {
                return Err("copying several bodies in one paste is not supported yet".into());
            };
            let beside: Vec<&String> = touched
                .held
                .iter()
                .filter(|id| *id != source)
                .filter(|id| self.doubts.owner_assumed(id) || self.owner_in(&before, id) == from)
                .collect();
            sole_shape(before.records(), source, &beside, after.records(), made)?;
        }
        Ok(Pasted {
            made: touched.made,
            elsewhere,
        })
    }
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
    if !carriers(before, &old, source)
        .ok_or(UNREAD)?
        .matches(&shape)
    {
        return Err(OTHER.into());
    }
    // One whose curves and surfaces are not read can be the same shape.
    if beside.iter().any(|id| {
        coincides(id) && carriers(before, &old, id).is_none_or(|held| held.matches(&shape))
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
    fn matches(&self, other: &Self) -> bool {
        same_members(&self.faces, &other.faces) && same_members(&self.edges, &other.edges)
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

/// Whether the two lists hold the same values, in any order.
fn same_members(first: &[Value], second: &[Value]) -> bool {
    if first.len() != second.len() {
        return false;
    }
    let mut left: Vec<&Value> = second.iter().collect();
    first.iter().all(|value| {
        // A copy keeps the order of its source, so the match is almost always the first one left.
        let found = left.iter().position(|other| same_value(value, other));
        found.map(|at| left.remove(at)).is_some()
    })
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
