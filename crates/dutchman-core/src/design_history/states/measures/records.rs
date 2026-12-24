//! Which body holds a record of a state, and the records some of its bodies need to be measured.
//!
//! A state is a whole copy of the model and a step changes little of it, so both questions are
//! answered for the records asked about, without an index of the whole state.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::{DecodeArena, DecodeContext};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::topology::{BodyKind, Edge, EdgeCarrier};

use super::super::record_count;

/// The body that holds each record, by the record's id. `None` for a record several share. A
/// record no body holds directly is absent.
pub(super) type Holders<'i> = BTreeMap<&'i str, Option<String>>;

/// The bodies of `records` that hold the records `wanted`.
pub(super) fn holders<'i>(records: &Topology, wanted: &BTreeSet<&'i str>) -> Holders<'i> {
    if wanted.is_empty() {
        return Holders::new();
    }
    // From the records asked about up to the bodies: only what lies on the way is looked at.
    let mut near: HashSet<&str> = wanted.iter().copied().collect();
    for curve in &records.curves {
        if let Some(made) = curve.geometry.procedural_construction() {
            if near.contains(made.as_str()) {
                near.insert(curve.id.as_str());
            }
        }
    }
    for surface in &records.surfaces {
        if let Some(made) = surface.geometry.procedural_construction() {
            if near.contains(made.as_str()) {
                near.insert(surface.id.as_str());
            }
        }
    }
    for vertex in &records.vertices {
        if near.contains(vertex.point.as_str()) {
            near.insert(vertex.id.as_str());
        }
    }
    for edge in &records.edges {
        if edge
            .curve()
            .is_some_and(|curve| near.contains(curve.as_str()))
            || edge.vertices().any(|vertex| near.contains(vertex.as_str()))
        {
            near.insert(edge.id.as_str());
        }
    }
    for coedge in &records.coedges {
        if near.contains(coedge.id.as_str())
            || near.contains(coedge.edge.as_str())
            || coedge
                .pcurves
                .iter()
                .any(|used| near.contains(used.pcurve.as_str()))
            || coedge
                .use_curve
                .as_ref()
                .is_some_and(|own| near.contains(own.curve.as_str()))
        {
            near.insert(coedge.owner_loop.as_str());
        }
    }
    for boundary in &records.loops {
        if near.contains(boundary.id.as_str()) {
            near.insert(boundary.face.as_str());
        }
    }
    for face in &records.faces {
        if near.contains(face.id.as_str()) || near.contains(face.surface.as_str()) {
            near.insert(face.shell.as_str());
        }
    }
    for shell in &records.shells {
        if near.contains(shell.id.as_str()) {
            near.insert(shell.region.as_str());
        }
    }
    for region in &records.regions {
        if near.contains(region.id.as_str()) {
            near.insert(region.body.as_str());
        }
    }
    // And back down, giving each of them the body above it.
    let mut held = Held {
        near,
        bodies: BTreeMap::new(),
    };
    for body in &records.bodies {
        if held.near.contains(body.id.as_str()) {
            held.bodies
                .insert(body.id.as_str(), Some(body.id.as_str()));
        }
    }
    for region in &records.regions {
        held.hold(region.id.as_str(), region.body.as_str());
    }
    for shell in &records.shells {
        held.hold(shell.id.as_str(), shell.region.as_str());
    }
    for face in &records.faces {
        held.hold(face.id.as_str(), face.shell.as_str());
        held.hold(face.surface.as_str(), face.shell.as_str());
    }
    for boundary in &records.loops {
        held.hold(boundary.id.as_str(), boundary.face.as_str());
    }
    for coedge in &records.coedges {
        let by = coedge.owner_loop.as_str();
        held.hold(coedge.id.as_str(), by);
        held.hold(coedge.edge.as_str(), by);
        for used in &coedge.pcurves {
            held.hold(used.pcurve.as_str(), by);
        }
        if let Some(own) = &coedge.use_curve {
            held.hold(own.curve.as_str(), by);
        }
    }
    for edge in &records.edges {
        if let Some(curve) = edge.curve() {
            held.hold(curve.as_str(), edge.id.as_str());
        }
        for vertex in edge.vertices() {
            held.hold(vertex.as_str(), edge.id.as_str());
        }
    }
    for vertex in &records.vertices {
        held.hold(vertex.point.as_str(), vertex.id.as_str());
    }
    for surface in &records.surfaces {
        if let Some(made) = surface.geometry.procedural_construction() {
            held.hold(made.as_str(), surface.id.as_str());
        }
    }
    for curve in &records.curves {
        if let Some(made) = curve.geometry.procedural_construction() {
            held.hold(made.as_str(), curve.id.as_str());
        }
    }
    wanted
        .iter()
        .filter_map(|id| Some((*id, held.bodies.get(*id)?.map(str::to_owned))))
        .collect()
}

/// The records on the way from the bodies to those asked about, with the bodies found so far.
struct Held<'t> {
    near: HashSet<&'t str>,
    bodies: BTreeMap<&'t str, Option<&'t str>>,
}

impl<'t> Held<'t> {
    /// `id` is held by whatever holds `by`.
    fn hold(&mut self, id: &'t str, by: &str) {
        if !self.near.contains(id) {
            return;
        }
        let Some(body) = self.bodies.get(by).copied() else {
            return;
        };
        self.bodies
            .entry(id)
            .and_modify(|before| {
                if *before != body {
                    *before = None;
                }
            })
            .or_insert(body);
    }
}

/// The records of some bodies of a state, to be measured without the rest of it.
#[derive(Debug)]
pub(super) struct Excerpt {
    records: Topology,
    /// How many edges of the state were left out. The work cadmpeg allows a measuring pass grows
    /// with the faces and edges of its document, and a body has to get the same as in its state.
    left_out: usize,
}

impl Excerpt {
    /// The bodies `wanted` of `records` that are no saved edges, with their topology, all it
    /// refers to, and what else says something of a curve or surface among that.
    pub(super) fn of(records: &Topology, wanted: &BTreeSet<&str>) -> Self {
        // A record whose references can't be read may need any other: then all of them stay.
        let kept = reached(records, wanted).unwrap_or_else(|| {
            let mut kept = owned(records, wanted);
            for rows in [
                ids(&records.edges),
                ids(&records.vertices),
                ids(&records.points),
                ids(&records.surfaces),
                ids(&records.curves),
                ids(&records.subds),
                ids(&records.pcurves),
                ids(&records.procedural_surfaces),
                ids(&records.procedural_curves),
            ] {
                kept.extend(rows);
            }
            kept
        });
        let picked = crate::ir_retain::geometry(records, &|id| kept.contains(id));
        Self {
            left_out: records.edges.len().saturating_sub(picked.edges.len()),
            records: picked,
        }
    }

    pub(super) fn faces(&self) -> usize {
        self.records.faces.len()
    }

    /// The number of records it holds.
    pub(super) fn len(&self) -> usize {
        record_count(&self.records)
    }

    /// The records, with an empty edge for each one left out.
    pub(super) fn into_records(mut self) -> Topology {
        self.records.edges.extend((0..self.left_out).filter_map(|n| {
            Some(Edge {
                id: EdgeId::mint(format!("dutchman:measures:edge#{n}")).ok()?,
                carrier: EdgeCarrier::Free,
                ends: None,
                tolerance: None,
            })
        }));
        self.records
    }
}

fn ids<T: EntitySchema>(rows: &[T]) -> Vec<&str> {
    rows.iter().map(EntitySchema::identity).collect()
}

/// The bodies `wanted` of `records` that are no saved edges, and the topology under them.
fn owned<'t>(records: &'t Topology, wanted: &BTreeSet<&str>) -> HashSet<&'t str> {
    let mut kept: HashSet<&str> = records
        .bodies
        .iter()
        .filter(|body| body.kind != BodyKind::Wire && wanted.contains(body.id.as_str()))
        .map(|body| body.id.as_str())
        .collect();
    for region in &records.regions {
        if kept.contains(region.body.as_str()) {
            kept.insert(region.id.as_str());
        }
    }
    for shell in &records.shells {
        if kept.contains(shell.region.as_str()) {
            kept.insert(shell.id.as_str());
        }
    }
    for face in &records.faces {
        if kept.contains(face.shell.as_str()) {
            kept.insert(face.id.as_str());
        }
    }
    for boundary in &records.loops {
        if kept.contains(boundary.face.as_str()) {
            kept.insert(boundary.id.as_str());
        }
    }
    for coedge in &records.coedges {
        if kept.contains(coedge.owner_loop.as_str()) {
            kept.insert(coedge.id.as_str());
        }
    }
    kept
}

/// Everything the bodies `wanted` need. `None` when the references of a record can't be read.
fn reached<'t>(records: &'t Topology, wanted: &BTreeSet<&str>) -> Option<HashSet<&'t str>> {
    let arena = DecodeArena::new();
    let policy = crate::decode::policy();
    let context = DecodeContext::for_loaded_input(&arena, &policy, 0).ok()?;
    let mut reach = Reach {
        context: &context,
        kept: owned(records, wanted),
        named: HashSet::new(),
    };
    reach.names_of_kept(&records.bodies)?;
    reach.names_of_kept(&records.regions)?;
    reach.names_of_kept(&records.shells)?;
    reach.names_of_kept(&records.faces)?;
    reach.names_of_kept(&records.loops)?;
    reach.names_of_kept(&records.coedges)?;
    loop {
        let before = reach.kept.len();
        // The range and the ends of every edge on a curve say where the curve is used.
        reach.take(&records.edges, |edge| edge.curve().map(|id| id.as_str()))?;
        reach.take(&records.pcurves, |_| None)?;
        reach.take(&records.vertices, |_| None)?;
        reach.take(&records.points, |_| None)?;
        // Carriers can share one construction.
        reach.take(&records.surfaces, |surface| {
            let made = surface.geometry.procedural_construction();
            made.map(|id| id.as_str())
        })?;
        reach.take(&records.curves, |curve| {
            let made = curve.geometry.procedural_construction();
            made.map(|id| id.as_str())
        })?;
        reach.take(&records.procedural_surfaces, |_| None)?;
        reach.take(&records.procedural_curves, |_| None)?;
        if reach.kept.len() == before {
            break;
        }
    }
    // No body is stated to hold one, so none of them can be told to be of no use.
    reach.kept.extend(ids(&records.subds));
    Some(reach.kept)
}

struct Reach<'c, 'a, 't> {
    context: &'c DecodeContext<'a>,
    kept: HashSet<&'t str>,
    /// The ids the kept records name.
    named: HashSet<String>,
}

impl<'t> Reach<'_, '_, 't> {
    fn names_of_kept<T: EntitySchema>(&mut self, rows: &'t [T]) -> Option<()> {
        for row in rows {
            if self.kept.contains(row.identity()) {
                self.names(row)?;
            }
        }
        Some(())
    }

    fn names<T: EntitySchema>(&mut self, row: &T) -> Option<()> {
        let named = &mut self.named;
        row.visit_references(self.context, &mut |target| {
            if !named.contains(target) {
                named.insert(target.to_owned());
            }
            Ok(())
        })
        .ok()
    }

    /// Keeps the rows a kept record names, and those whose `other` is named: a record that says
    /// something of one that is kept.
    fn take<T: EntitySchema>(
        &mut self,
        rows: &'t [T],
        other: impl Fn(&'t T) -> Option<&'t str>,
    ) -> Option<()> {
        for row in rows {
            let id = row.identity();
            if self.kept.contains(id)
                || !(self.named.contains(id)
                    || other(row).is_some_and(|other| self.named.contains(other)))
            {
                continue;
            }
            self.kept.insert(id);
            self.names(row)?;
        }
        Some(())
    }
}
