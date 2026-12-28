//! The input of a step whose stored state is too large to sample whole.
//!
//! Such a state is sampled in part: the bodies the step picks or changes, with every face and
//! edge they have. The row still lists every body the state holds, and names the ones whose faces
//! and edges it leaves out under [`UNREAD_BODIES`]. Nothing is known of those faces, so a reader
//! that needs all faces, or that finds one by its geometry or its name, has to refuse the row
//! ([`crate::state_parts::holds_every_face`]).
//!
//! A split of bodies by flat faces needs only those faces beside the list of bodies. Its bodies may
//! then be larger than a row, and all count as unread. A Combine needs only that list, which is not
//! read here ([`StateIndex::moved_input`]).

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::evaluation::{Evaluation, StateBase, StateDelta};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use serde_json::{json, Value};

use super::{identified, input_evaluation, record_count, sample_rows, StateIndex, SAMPLED_EDGES};
use crate::state_parts::UNREAD_BODIES;

/// The most faces, the most edges, the most bodies and the most names of a row read in part. The
/// readers of a row take no longer lists.
pub(super) const ROWS: usize = 10_000;

/// The most records of large states that the projections of one source look through for the bodies
/// of a step.
const WALKED_RECORDS: usize = 20_000_000;

/// The most JSON values that the rows read in part from one source hold together. What several
/// rows share counts once, and a row has to fit whole before it is shared. A flat face takes about
/// 20 of them and a straight edge 35.
const ROW_VALUES: usize = 4_000_000;

/// The least a part of an assembly gets, when it gets anything: one row with 2,000 faces and
/// 5,000 edges.
const ORDINARY_ROW: usize = 250_000;

/// The records such a part may look through at least: a state with that row's bodies some 20
/// times.
const ORDINARY_RECORDS: usize = 1_000_000;

/// How much of the two limits one document may use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Allowance {
    /// All of it: the document is the whole source.
    #[default]
    Whole,
    /// The share of a part of an assembly ([`shares`]).
    Share { records: usize, values: usize },
    /// Nothing. Reading only looks for the bodies of a step, to find out whether there is a row
    /// to read.
    Trial,
}

/// Divides the two limits among the parts of an assembly that need a row, given in the order of
/// the document by the records each stores. Every part in turn gets the least share until there
/// is none left; the parts after that get nothing. What is over goes to the parts that got one,
/// by their records. The shares never add up to more than the limits.
pub(crate) fn shares(stored: &[usize]) -> Vec<Allowance> {
    let most = (ROW_VALUES / ORDINARY_ROW).min(WALKED_RECORDS / ORDINARY_RECORDS);
    let served = stored.len().min(most);
    let total: u128 = stored.iter().take(served).map(|own| *own as u128).sum();
    let share = |limit: usize, least: usize, own: usize| {
        let over = limit.saturating_sub(least.saturating_mul(served));
        let more = (over as u128).saturating_mul(own as u128) / total.max(1);
        least.saturating_add(usize::try_from(more).unwrap_or(0))
    };
    stored
        .iter()
        .enumerate()
        .map(|(at, own)| {
            if at < served {
                Allowance::Share {
                    records: share(WALKED_RECORDS, ORDINARY_RECORDS, *own),
                    values: share(ROW_VALUES, ORDINARY_ROW, *own),
                }
            } else {
                Allowance::Share {
                    records: 0,
                    values: 0,
                }
            }
        })
        .collect()
}

/// What is left of the two limits.
pub(super) struct Room {
    records: Cell<usize>,
    pub(super) values: Cell<usize>,
    /// Whether this is an [`Allowance::Trial`].
    trial: bool,
}

impl Room {
    pub(super) fn of(allowance: Allowance) -> Self {
        let (records, values) = match allowance {
            Allowance::Whole => (WALKED_RECORDS, ROW_VALUES),
            Allowance::Share { records, values } => (records, values),
            Allowance::Trial => (ORDINARY_RECORDS, 0),
        };
        Self {
            records: Cell::new(records),
            values: Cell::new(values),
            trial: allowance == Allowance::Trial,
        }
    }

    fn is_spent(&self) -> bool {
        let left = if self.trial {
            &self.records
        } else {
            &self.values
        };
        left.get() == 0
    }

    /// Ends the reading, so that no further state is composed for it.
    fn spend(&self) -> Unread {
        self.records.set(0);
        self.values.set(0);
        Unread::Spent
    }
}

/// Takes `count` from `room`. `false`, and nothing taken, when less is left.
fn take(room: &Cell<usize>, count: usize) -> bool {
    let left = room.get().checked_sub(count);
    if let Some(left) = left {
        room.set(left);
    }
    left.is_some()
}

/// How many values `value` is made of.
fn values(value: &Value) -> usize {
    let mut count = 0_usize;
    let mut open = vec![value];
    while let Some(value) = open.pop() {
        count = count.saturating_add(1);
        match value {
            Value::Object(fields) => open.extend(fields.values()),
            Value::Array(rows) => open.extend(rows),
            _ => {}
        }
    }
    count
}

/// Why a large state gives a step no input row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::design_history) enum Unread {
    /// The step names no body, face or edge of the state, and the states don't show what it
    /// changed, or one of its bodies shares an edge with another body, or a face of the state
    /// belongs to no body.
    Unknown,
    /// The bodies the step works on are too large themselves.
    Large,
    /// The state has too many bodies or names, which every row lists.
    Crowded,
    /// The state may lack a body or a change.
    Hidden,
    /// The state doesn't hold a face that splits the step's body.
    Absent,
    /// A face that splits the step's body is not stored as a plane.
    Curved,
    /// A face of the state belongs to no body, or a face that splits the step's body has an edge
    /// that another body has too.
    Mixed,
    /// The pick of the body that is split states more than the body, which only its faces can
    /// confirm.
    Unchecked,
    /// The limits of the conversion are used up.
    Spent,
}

impl Unread {
    pub(in crate::design_history) fn reason(self) -> &'static str {
        match self {
            Self::Unknown => "the model before it is too large to read whole, and which of its bodies the step works on is not known; this is not supported yet",
            Self::Large => "the bodies it works on are too large to read as they were before it; this is not supported yet",
            Self::Crowded => "the model before it has more than 10,000 bodies or named faces and edges, too many to read; this is not supported yet",
            Self::Hidden => "the model stored before it is too large to read whole, and may lack a body or a change; this is not supported yet",
            Self::Absent => "the model before it doesn't hold the face that splits its body; this is not supported yet",
            Self::Curved => "the model before it is too large to read whole, and a face that splits its body is not stored as a plane there, which is not supported yet; split it by a construction plane in Fusion and convert again",
            Self::Mixed => "the model before it is too large to read whole, and the faces of its bodies can't be told apart there; this is not supported yet",
            Self::Unchecked => "its pick of the body also states a face or an edge, which can't be checked because the model before it is too large to read whole; this is not supported yet",
            Self::Spent => "the model before it is too large to read whole, and the limit on what one conversion reads of such models (4 million values, given to the parts of a design in order) is reached; this is not supported yet",
        }
    }
}

/// Some whole bodies of a state, or some of its faces.
pub(super) struct Part<'a> {
    /// The ids of the bodies, their regions, shells, faces, loops and coedges, and the edges
    /// around their faces. A body that is not there with all its faces is left out.
    held: BTreeSet<&'a str>,
    faces: usize,
    edges: usize,
}

impl<'a> Part<'a> {
    /// The bodies `wanted` of `records`. `None` when one of their edges also bounds a face of
    /// another body: the faces beside it would not all be there. `None` too when some face of
    /// `records` belongs to no body: it could be one of theirs.
    fn of(records: &'a Topology, wanted: BTreeSet<&'a str>) -> Option<Self> {
        if !every_face_has_a_body(records) {
            return None;
        }
        let mut held = wanted;
        for region in &records.regions {
            if held.contains(region.body.as_str()) {
                held.insert(region.id.as_str());
            }
        }
        for shell in &records.shells {
            if held.contains(shell.region.as_str()) {
                held.insert(shell.id.as_str());
            }
        }
        let mut faces = 0_usize;
        for face in &records.faces {
            if held.contains(face.shell.as_str()) && held.insert(face.id.as_str()) {
                faces = faces.saturating_add(1);
            }
        }
        let edges = hold_boundaries(records, &mut held);
        if records.coedges.iter().any(|coedge| {
            !held.contains(coedge.id.as_str()) && edges.contains(coedge.edge.as_str())
        }) {
            return None;
        }
        let count = edges.len();
        held.extend(edges);
        Some(Self {
            held,
            faces,
            edges: count,
        })
    }

    /// The flat faces `wanted` of `records`, found by their ids alone, with the edges around them.
    fn of_faces(records: &'a Topology, wanted: &BTreeSet<&str>) -> Result<Self, Unread> {
        if !every_face_has_a_body(records) {
            return Err(Unread::Mixed);
        }
        let mut flat = BTreeSet::new();
        let mut other = BTreeSet::new();
        for surface in &records.surfaces {
            let plane = matches!(
                surface.geometry.solved(),
                Some(SolvedSurfaceGeometry::Plane(_))
            );
            // Two surfaces of one id leave open which one the face has.
            if !plane || !flat.insert(surface.id.as_str()) {
                other.insert(surface.id.as_str());
            }
        }
        let mut held = BTreeSet::new();
        let mut shells = BTreeSet::new();
        for face in &records.faces {
            if !wanted.contains(face.id.as_str()) {
                continue;
            }
            let surface = face.surface.as_str();
            if !flat.contains(surface) || other.contains(surface) {
                return Err(Unread::Curved);
            }
            held.insert(face.id.as_str());
            shells.insert(face.shell.as_str());
        }
        let faces = held.len();
        if faces != wanted.len() {
            return Err(Unread::Absent);
        }
        let edges = hold_boundaries(records, &mut held);
        // Who owns such an edge would depend on faces that are not in the row.
        if bodies_of(records, &edges) != bodies_of(records, wanted) {
            return Err(Unread::Mixed);
        }
        // The way from the faces to their bodies.
        let mut regions = BTreeSet::new();
        for shell in &records.shells {
            if shells.contains(shell.id.as_str()) {
                held.insert(shell.id.as_str());
                regions.insert(shell.region.as_str());
            }
        }
        held.extend(regions);
        let count = edges.len();
        held.extend(edges);
        Ok(Self {
            held,
            faces,
            edges: count,
        })
    }

    /// The faces of `records` beside each edge of the part, also those that are not in it.
    fn beside(&self, records: &'a Topology) -> BTreeMap<&'a str, Vec<&'a str>> {
        let rings: BTreeMap<&str, &str> = records
            .loops
            .iter()
            .map(|ring| (ring.id.as_str(), ring.face.as_str()))
            .collect();
        let mut found: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for coedge in &records.coedges {
            let edge = coedge.edge.as_str();
            if let Some(face) = rings
                .get(coedge.owner_loop.as_str())
                .filter(|_| self.holds(edge))
            {
                found.entry(edge).or_default().push(*face);
            }
        }
        // In the order of a row that is read whole.
        found.values_mut().for_each(|faces| faces.sort_unstable());
        found
    }

    pub(super) fn holds(&self, id: &str) -> bool {
        self.held.contains(id)
    }

    /// How many faces there are in the part.
    pub(super) fn faces(&self) -> usize {
        self.faces
    }
}

/// Adds the loops and coedges of the faces in `held`, and returns the edges around them.
fn hold_boundaries<'a>(records: &'a Topology, held: &mut BTreeSet<&'a str>) -> BTreeSet<&'a str> {
    for ring in &records.loops {
        if held.contains(ring.face.as_str()) {
            held.insert(ring.id.as_str());
        }
    }
    let mut edges = BTreeSet::new();
    for coedge in &records.coedges {
        if held.contains(coedge.owner_loop.as_str()) {
            held.insert(coedge.id.as_str());
            edges.insert(coedge.edge.as_str());
        }
    }
    edges
}

/// Whether every face of `records` is in a shell of one of its bodies.
fn every_face_has_a_body(records: &Topology) -> bool {
    let bodies: BTreeSet<&str> = records.bodies.iter().map(|body| body.id.as_str()).collect();
    let regions: BTreeSet<&str> = records
        .regions
        .iter()
        .filter(|region| bodies.contains(region.body.as_str()))
        .map(|region| region.id.as_str())
        .collect();
    let shells: BTreeSet<&str> = records
        .shells
        .iter()
        .filter(|shell| regions.contains(shell.region.as_str()))
        .map(|shell| shell.id.as_str())
        .collect();
    records
        .faces
        .iter()
        .all(|face| shells.contains(face.shell.as_str()))
}

/// The ids of the bodies, faces and edges that `operation` names.
fn picked(operation: &Value) -> BTreeSet<&str> {
    let mut found = BTreeSet::new();
    let mut open = vec![operation];
    while let Some(value) = open.pop() {
        match value {
            Value::Object(fields) => {
                if let (Some("body" | "face" | "edge"), Some(id)) = (
                    fields.get("kind").and_then(Value::as_str),
                    fields.get("value").and_then(Value::as_str),
                ) {
                    found.insert(id);
                }
                open.extend(fields.values());
            }
            Value::Array(rows) => open.extend(rows),
            _ => {}
        }
    }
    found
}

/// The faces that split whole bodies in `operation`, by the ids the source resolves its picks to.
/// `None` for any other step, for a split that doesn't state what its pieces are (it may be one of
/// faces), and where a pick is not resolved to faces.
pub(in crate::design_history) fn splitting_faces(operation: &Value) -> Option<BTreeSet<&str>> {
    let stated = |path: &str| operation.pointer(path).and_then(Value::as_str);
    if stated("/kind") != Some("split")
        || stated("/value/mode/kept/value/form") != Some("bodies")
        || stated("/value/mode/tools/kind") != Some("geometry")
    {
        return None;
    }
    let picks = operation
        .pointer("/value/mode/tools/tools/picks/value")?
        .as_array()?;
    let mut faces = BTreeSet::new();
    for pick in picks {
        for face in pick.get("resolved")?.as_array()? {
            if face.get("kind").and_then(Value::as_str) != Some("face") {
                return None;
            }
            faces.insert(face.get("value")?.as_str()?);
        }
    }
    (!faces.is_empty()).then_some(faces)
}

/// Whether a split states geometry beside a body it splits. Such a pick can contradict itself, and
/// only the faces of the bodies show that.
fn witnessed_target(operation: &Value) -> bool {
    operation
        .pointer("/value/mode/targets/picks/value")
        .and_then(Value::as_array)
        .is_some_and(|picks| {
            picks.iter().any(|pick| {
                pick.get("witness")
                    .is_some_and(|witness| !witness.is_null())
            })
        })
}

/// How the states `a` and `b` differ, when one is stored as a change of the other.
fn difference<'e>(a: &'e Evaluation, b: &'e Evaluation) -> Option<&'e StateDelta> {
    [(a, b), (b, a)].into_iter().find_map(|(state, base)| {
        let content = state.content.as_ref()?;
        match &content.base {
            StateBase::Evaluation(id) if *id == base.id => Some(&content.delta),
            _ => None,
        }
    })
}

/// The bodies of `records` that `ids` names, or that have a face or an edge it names.
fn bodies_of<'r>(records: &'r Topology, ids: &BTreeSet<&str>) -> BTreeSet<&'r str> {
    let regions: BTreeMap<&str, &str> = records
        .regions
        .iter()
        .map(|region| (region.id.as_str(), region.body.as_str()))
        .collect();
    let shells: BTreeMap<&str, &str> = records
        .shells
        .iter()
        .filter_map(|shell| {
            let body = regions.get(shell.region.as_str())?;
            Some((shell.id.as_str(), *body))
        })
        .collect();
    let rings: BTreeSet<&str> = records
        .coedges
        .iter()
        .filter(|coedge| ids.contains(coedge.edge.as_str()))
        .map(|coedge| coedge.owner_loop.as_str())
        .collect();
    let bounded: BTreeSet<&str> = records
        .loops
        .iter()
        .filter(|ring| rings.contains(ring.id.as_str()))
        .map(|ring| ring.face.as_str())
        .collect();
    let mut found: BTreeSet<&str> = records
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .filter(|body| ids.contains(body))
        .collect();
    for face in &records.faces {
        let id = face.id.as_str();
        if ids.contains(id) || bounded.contains(id) {
            found.extend(shells.get(face.shell.as_str()).copied());
        }
    }
    found
}

impl StateIndex<'_> {
    /// Whether the state before `feature` is stored and too large to sample whole.
    pub(in crate::design_history) fn large_input(&self, feature: &str) -> bool {
        input_evaluation(self, feature, None)
            .and_then(|evaluation| self.resolve(evaluation))
            .is_some_and(|state| {
                let records = state.state.records();
                [
                    records.faces.len(),
                    records.edges.len(),
                    records.bodies.len(),
                    state.state.names().len(),
                ]
                .into_iter()
                .any(|count| count > SAMPLED_EDGES)
            })
    }

    /// The input of `feature`, whose state is too large to sample whole, with the faces and edges
    /// of only the bodies that `operation` picks or that the step changes. A split by faces gets
    /// only those faces.
    pub(in crate::design_history) fn picked_input(
        &self,
        feature: &str,
        operation: &Value,
    ) -> Result<Value, Unread> {
        if self.partial.is_spent() {
            return Err(Unread::Spent);
        }
        let place = self.outputs.places.get(feature).ok_or(Unread::Unknown)?;
        let evaluation = input_evaluation(self, feature, None).ok_or(Unread::Unknown)?;
        let state = self.resolve(evaluation).ok_or(Unread::Unknown)?;
        let records = state.state.records();
        if records.bodies.len() > ROWS || state.state.names().len() > ROWS {
            return Err(Unread::Crowded);
        }
        if !take(&self.partial.records, record_count(records)) {
            return Err(self.partial.spend());
        }
        if self.hides(evaluation, &state) {
            return Err(Unread::Hidden);
        }
        let splitting = splitting_faces(operation);
        let part = if let Some(faces) = &splitting {
            if witnessed_target(operation) {
                return Err(Unread::Unchecked);
            }
            Part::of_faces(records, faces)?
        } else {
            let mut ids = picked(operation);
            let after = self.evaluations.at(place.scope, &place.after);
            if let Some(delta) = after.and_then(|after| difference(evaluation, after)) {
                ids.extend(delta.records.bodies.iter().map(|body| body.id.as_str()));
                ids.extend(delta.records.faces.iter().map(|face| face.id.as_str()));
                ids.extend(delta.removed.iter().map(super::measures::record_id));
            }
            Part::of(records, bodies_of(records, &ids))
                .filter(|part| part.faces > 0)
                .ok_or(Unread::Unknown)?
        };
        if part.faces > ROWS || part.edges > ROWS {
            return Err(Unread::Large);
        }
        if self.partial.trial {
            // The first row that can be read is enough to know.
            return Err(self.partial.spend());
        }
        let mut row = sample_rows(&state, Some(&part)).ok_or(Unread::Unknown)?;
        // One picked body can be the whole model. Its row then leaves nothing out.
        if part.faces < records.faces.len() || part.edges < records.edges.len() {
            let unread: Vec<&str> = records
                .bodies
                .iter()
                .map(|body| body.id.as_str())
                .filter(|body| !part.holds(body))
                .collect();
            if let Some(fields) = row.as_object_mut() {
                fields.insert(UNREAD_BODIES.to_owned(), json!(unread));
            }
            // An edge around a face that is read alone still has its other face beside it.
            let beside = splitting.map(|_| part.beside(records)).unwrap_or_default();
            let edges = row.get_mut("edge_geometry").and_then(Value::as_array_mut);
            for edge in edges.into_iter().flatten().filter_map(Value::as_object_mut) {
                let id = edge.get("edge").and_then(Value::as_str);
                if let Some(faces) = id.and_then(|id| beside.get(id)) {
                    edge.insert("faces".to_owned(), json!(faces));
                }
            }
        }
        // Nothing proves that the state is the one right before the step.
        let row = identified(self, feature, evaluation, None, false, row).ok_or(Unread::Unknown)?;
        // The size of a row is known once it is there: a spline alone can be most of it.
        if !take(&self.partial.values, values(&row)) {
            return Err(self.partial.spend());
        }
        Ok(row)
    }

    /// Gives back what `row` took from the limit, when nothing keeps it.
    pub(in crate::design_history) fn give_back(&self, row: &Value) {
        let left = self.partial.values.get();
        self.partial.values.set(left.saturating_add(values(row)));
    }

    /// Takes what a row that is kept holds: its own lists, and the entries it `added` to those
    /// that the rows share. That can't be more than the row took when it was read whole, but for
    /// the numbers that name the entries.
    pub(in crate::design_history) fn charge(&self, row: &Value, added: &[Value]) {
        let held = added
            .iter()
            .map(values)
            .fold(values(row), usize::saturating_add);
        let left = self.partial.values.get();
        self.partial.values.set(left.saturating_sub(held));
    }
}
