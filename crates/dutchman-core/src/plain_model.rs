//! Models that are only shapes, placements, and colors, as SketchUp files give them.
//!
//! The steps that place components and collect names read a design as JSON, where a name can be
//! anywhere and a feature can refer to anything. For a model with nothing of the kind that is a
//! copy of every face, edge, and corner, many times larger than the model, read only to find the
//! same few records of its structure. [`outline`] gives those steps the structure alone, and
//! [`Split`] says in one pass which records each body has, instead of asking every record for
//! every part.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::document::{Model, Topology};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::schema::ArenaRecord;
use cadmpeg_ir::topology::{Face, LoopBoundary};
use cadmpeg_ir::CadIr;

#[cfg(test)]
thread_local! { static ORDINARY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

#[cfg(all(test, feature = "import-skp"))]
pub(crate) fn ordinary<T>(work: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            ORDINARY.with(|value| value.set(self.0));
        }
    }
    let _reset = Reset(ORDINARY.with(|value| value.replace(true)));
    work()
}

/// The body namespace of SketchUp models and their extracted parts.
const BODIES: &str = "skp:model:body#";

/// Whether `ir` holds only bodies of flat and round faces, their placements, and the colors of
/// faces: no name on any shape, and nothing that refers to a shape except its neighbors and the
/// color bindings.
fn is_plain(ir: &CadIr) -> bool {
    #[cfg(test)]
    if ORDINARY.with(std::cell::Cell::get) {
        return false;
    }
    let mut ids = ir.geometry.bodies.iter().map(|row| row.id.as_str());
    if ir.geometry.bodies.is_empty() || !ids.all(|id| id.starts_with(BODIES)) {
        return false;
    }
    let shapes = &ir.geometry;
    let model = &ir.model;
    // Every record there is, so that one of any other kind makes the two counts differ.
    let known = [
        shapes.bodies.len(),
        shapes.regions.len(),
        shapes.shells.len(),
        shapes.faces.len(),
        shapes.loops.len(),
        shapes.coedges.len(),
        shapes.edges.len(),
        shapes.vertices.len(),
        shapes.points.len(),
        shapes.surfaces.len(),
        shapes.curves.len(),
        model.product_definitions.len(),
        model.occurrences.len(),
        model.appearances.len(),
        model.appearance_bindings.len(),
        model.presentation_layers.len(),
    ];
    known
        .iter()
        .try_fold(0_usize, |sum, count| sum.checked_add(*count))
        == Some(ir.entity_count())
        && ir.native.0.is_empty()
        && empty_design(&ir.design)
        && plain_shapes(shapes)
        && model.appearance_bindings.iter().all(|binding| {
            matches!(binding.target.entity, AppearanceTarget::Face(_))
                && binding.target.path.is_none()
                && binding.target.state.is_none()
                && binding.source_entity_id.is_none()
                && binding.channels.is_empty()
                && binding.native_ref.is_none()
        })
}

fn empty_design(design: &cadmpeg_ir::document::Design) -> bool {
    // Decline large histories and drawn-line sketches before serializing any design records.
    if !design.sketches.is_empty()
        || !design.sketch_entities.is_empty()
        || !design.features.is_empty()
        || !design.parameters.is_empty()
        || !design.scopes.is_empty()
    {
        return false;
    }
    match (
        serde_json::to_value(design),
        serde_json::to_value(cadmpeg_ir::document::Design::default()),
    ) {
        (Ok(design), Ok(empty)) => design == empty,
        _ => false,
    }
}

fn plain_shapes(shapes: &Topology) -> bool {
    shapes.regions.iter().all(|row| row.unstated.is_none())
        && shapes
            .shells
            .iter()
            .all(|row| row.members.is_empty() && row.unstated.is_none())
        && shapes.faces.iter().all(|row| row.name.is_none())
        && shapes.loops.iter().all(|row| match &row.boundary {
            LoopBoundary::Ring(ring) => ring.vertex_uses().is_empty(),
            LoopBoundary::Vertex { .. } => false,
        })
        && shapes
            .coedges
            .iter()
            .all(|row| row.pcurves.is_empty() && row.use_curve.is_none())
        && shapes.points.iter().all(|row| row.source_object.is_none())
        && shapes.surfaces.iter().all(|row| {
            use SolvedSurfaceGeometry::{Cylinder, Plane};
            row.source_object.is_none()
                && matches!(
                    row.geometry,
                    SurfaceGeometry::Solved(Plane(_) | Cylinder(_))
                )
        })
        && shapes.curves.iter().all(|row| {
            use SolvedCurveGeometry::{Circle, Line};
            row.source_object.is_none()
                && matches!(row.geometry, CurveGeometry::Solved(Line(_) | Circle(_)))
        })
}

/// `ir` without the records that no name and no placement is in: everything below its bodies, and
/// the color bindings. `None` when it is not a plain model, and each record may matter.
pub(crate) fn outline(ir: &CadIr) -> Option<CadIr> {
    if !is_plain(ir) {
        return None;
    }
    let mut outline = CadIr::empty();
    outline.fragment = ir.fragment;
    outline.source.clone_from(&ir.source);
    outline.tolerances = ir.tolerances;
    outline.up_axis = ir.up_axis;
    outline.set_scope(ir.scope());
    outline.geometry.bodies.clone_from(&ir.geometry.bodies);
    let (from, to) = (&ir.model, &mut outline.model);
    to.product_definitions.clone_from(&from.product_definitions);
    to.occurrences.clone_from(&from.occurrences);
    to.appearances.clone_from(&from.appearances);
    to.presentation_layers.clone_from(&from.presentation_layers);
    Some(outline)
}

/// `ir` without the shapes of the faces of each body that is in one color, or in none: its bodies
/// down to their faces, the colors, and what bounds the faces of the other bodies. `None` when it
/// is not a plain model, or when a face is in no body.
pub(crate) fn colors(ir: &CadIr) -> Option<CadIr> {
    let mut colors = outline(ir)?;
    let (from, to) = (&ir.geometry, &mut colors.geometry);
    to.regions.clone_from(&from.regions);
    to.shells.clone_from(&from.shells);
    to.faces.clone_from(&from.faces);
    let bindings = &ir.model.appearance_bindings;
    colors.model.appearance_bindings.clone_from(bindings);

    let mixed = mixed_faces(ir)?;
    if mixed.is_empty() {
        return Some(colors);
    }
    let mut surfaces = HashSet::new();
    let mut loops = HashSet::new();
    for face in &mixed {
        surfaces.insert(face.surface.as_str());
        loops.extend(face.loops.stated().map(|id| id.as_str()));
    }
    to.surfaces = with_ids(&from.surfaces, &surfaces);
    to.loops = with_ids(&from.loops, &loops);
    let coedges = to.loops.iter().flat_map(|row| row.coedges());
    let coedges = coedges.map(|id| id.as_str()).collect();
    to.coedges = with_ids(&from.coedges, &coedges);
    let edges = to.coedges.iter().map(|row| row.edge.as_str()).collect();
    to.edges = with_ids(&from.edges, &edges);
    let curves = to.edges.iter().filter_map(|row| row.carrier.curve());
    let curves = curves.map(|id| id.as_str()).collect();
    to.curves = with_ids(&from.curves, &curves);
    let vertices = to.edges.iter().filter_map(|row| row.ends.as_ref());
    let vertices = vertices.flat_map(|ends| [ends.start.as_str(), ends.end.as_str()]);
    let vertices = vertices.collect();
    to.vertices = with_ids(&from.vertices, &vertices);
    let points = to.vertices.iter().map(|row| row.point.as_str()).collect();
    to.points = with_ids(&from.points, &points);
    Some(colors)
}

/// Copies of the records of `rows` whose ID is one of `ids`, in the order of the list.
fn with_ids<T: ArenaRecord + Clone>(rows: &[T], ids: &HashSet<&str>) -> Vec<T> {
    let rows = rows.iter();
    rows.filter(|row| ids.contains(row.record_identity()))
        .cloned()
        .collect()
}

/// The faces of the bodies that are not in one color. A color that a face or a body has without a
/// binding, or more than one binding of a face, counts as more than one. `None` when a face is in
/// no body.
fn mixed_faces(ir: &CadIr) -> Option<Vec<&Face>> {
    let shapes = &ir.geometry;
    let mut bound: HashMap<&str, &str> = HashMap::new();
    let mut twice = HashSet::new();
    for binding in &ir.model.appearance_bindings {
        let AppearanceTarget::Face(face) = &binding.target.entity else {
            return None;
        };
        let appearance = binding.appearance.as_str();
        if bound.insert(face.as_str(), appearance).is_some() {
            twice.insert(face.as_str());
        }
    }
    let regions = shapes.regions.iter();
    let regions: HashMap<&str, &str> = regions
        .map(|row| (row.id.as_str(), row.body.as_str()))
        .collect();
    let shells = shapes.shells.iter();
    let shells: HashMap<&str, &str> = shells
        .filter_map(|row| Some((row.id.as_str(), *regions.get(row.region.as_str())?)))
        .collect();

    let colored = shapes.bodies.iter().filter(|body| body.color.is_some());
    let mut mixed: HashSet<&str> = colored.map(|body| body.id.as_str()).collect();
    // The color of the first face of each body.
    let mut first: HashMap<&str, Option<&str>> = HashMap::new();
    for face in &shapes.faces {
        let body = *shells.get(face.shell.as_str())?;
        let id = face.id.as_str();
        let color = bound.get(id).copied();
        let same = *first.entry(body).or_insert(color) == color;
        if !same || face.color.is_some() || twice.contains(id) {
            mixed.insert(body);
        }
    }
    let faces = shapes.faces.iter().filter(|face| {
        let body = shells.get(face.shell.as_str());
        body.is_some_and(|body| mixed.contains(body))
    });
    Some(faces.collect())
}

/// The number of no body, for a record that none reaches.
const NONE: u32 = u32::MAX;

/// The records of one list while their bodies are looked for.
struct Arena<'a> {
    /// The place of each record, by its ID.
    places: HashMap<&'a str, u32>,
    /// The body of each record.
    bodies: Vec<u32>,
}

impl<'a> Arena<'a> {
    /// The records of `rows`, each with the body that `body` gives it. `None` when it gives none,
    /// or when two records have one ID.
    fn of<T: ArenaRecord>(rows: &'a [T], body: impl Fn(&T) -> Option<u32>) -> Option<Self> {
        let mut arena = Self {
            places: HashMap::with_capacity(rows.len()),
            bodies: Vec::with_capacity(rows.len()),
        };
        for (at, row) in rows.iter().enumerate() {
            let at = u32::try_from(at).ok().filter(|&at| at != NONE)?;
            if arena.places.insert(row.record_identity(), at).is_some() {
                return None;
            }
            arena.bodies.push(body(row)?);
        }
        Some(arena)
    }

    /// The records of `rows`, whose bodies are to be claimed.
    fn unclaimed<T: ArenaRecord>(rows: &'a [T]) -> Option<Self> {
        Self::of(rows, |_| Some(NONE))
    }

    /// The body of the record with this ID, `None` when there is no such record.
    fn body(&self, id: &str) -> Option<u32> {
        let at = usize::try_from(*self.places.get(id)?).ok()?;
        self.bodies.get(at).copied()
    }

    /// Whether the record with this ID is there and has this body.
    fn is(&self, id: &str, body: u32) -> bool {
        self.body(id) == Some(body)
    }

    /// Gives the record with this ID to `body`. `None` when there is no such record, or when
    /// another body has it.
    fn claim(&mut self, id: &str, body: u32) -> Option<()> {
        let at = usize::try_from(*self.places.get(id)?).ok()?;
        let held = self.bodies.get_mut(at)?;
        if *held == NONE {
            *held = body;
        }
        (*held == body).then_some(())
    }
}

/// The places of the records of one list, by body, in the order of the list within each.
struct Rows {
    /// Where the records of each body start in `places`, and the end of the last ones.
    starts: Vec<usize>,
    places: Vec<u32>,
}

impl Rows {
    /// `of` has the body of each record of the list, out of `count`.
    fn new(of: &[u32], count: usize) -> Option<Self> {
        // How many records each body has, one place further on, and then the sums up to there.
        let mut starts = vec![0_usize; count.checked_add(1)?];
        for &body in of.iter().filter(|&&body| body != NONE) {
            let after = usize::try_from(body).ok()?.checked_add(1)?;
            *starts.get_mut(after)? += 1;
        }
        let mut sum = 0;
        for start in &mut starts {
            sum += *start;
            *start = sum;
        }
        let mut next = starts.clone();
        let mut places = vec![0; sum];
        for (at, &body) in of.iter().enumerate().filter(|(_, &body)| body != NONE) {
            let next = next.get_mut(usize::try_from(body).ok()?)?;
            *places.get_mut(*next)? = u32::try_from(at).ok()?;
            *next += 1;
        }
        Some(Self { starts, places })
    }

    fn body(&self, body: usize) -> &[u32] {
        let start = self.starts.get(body).copied();
        let end = self.starts.get(body.saturating_add(1)).copied();
        let range = start.zip(end).map(|(start, end)| start..end);
        range
            .and_then(|range| self.places.get(range))
            .unwrap_or_default()
    }

    /// The places of the records of `bodies`, in the order of the list.
    fn places(&self, bodies: &[usize]) -> Vec<u32> {
        let count = bodies.iter().map(|&body| self.body(body).len()).sum();
        let mut places = Vec::with_capacity(count);
        for &body in bodies {
            places.extend_from_slice(self.body(body));
        }
        if bodies.len() > 1 {
            places.sort_unstable();
        }
        places
    }

    /// Copies of the records of `bodies`, in the order of the list.
    fn pick<T: Clone>(&self, rows: &[T], bodies: &[usize]) -> Vec<T> {
        copies(rows, &self.places(bodies))
    }
}

fn copies<T: Clone>(rows: &[T], places: &[u32]) -> Vec<T> {
    let mut copies = Vec::with_capacity(places.len());
    let places = places.iter().filter_map(|&at| usize::try_from(at).ok());
    copies.extend(places.filter_map(|at| rows.get(at)).cloned());
    copies
}

/// The records of a plain model by the body they belong to, for taking out a part at the cost of
/// the part, not of the model.
pub(crate) struct Split {
    /// The number of each body, by its ID.
    bodies: HashMap<String, usize>,
    regions: Rows,
    shells: Rows,
    faces: Rows,
    loops: Rows,
    coedges: Rows,
    edges: Rows,
    vertices: Rows,
    points: Rows,
    surfaces: Rows,
    curves: Rows,
    bindings: Rows,
    /// The place of the appearance of each binding.
    painted: Vec<u32>,
}

impl Split {
    /// `None` when `ir` is not a plain model, or when a record is missing or belongs to two
    /// bodies: following every reference then decides what a part has.
    pub(crate) fn of(ir: &CadIr) -> Option<Self> {
        if !is_plain(ir) {
            return None;
        }
        let shapes = &ir.geometry;
        let count = shapes.bodies.len();
        let rows = |arena: Arena<'_>| Rows::new(&arena.bodies, count);

        let mut bodies = Arena::unclaimed(&shapes.bodies)?;
        for (number, body) in (0..NONE).zip(&mut bodies.bodies) {
            *body = number;
        }
        let regions = Arena::of(&shapes.regions, |row| bodies.body(row.body.as_str()))?;
        let shells = Arena::of(&shapes.shells, |row| regions.body(row.region.as_str()))?;
        for (region, &body) in shapes.regions.iter().zip(&regions.bodies) {
            let mut stated = region.stated_shells();
            if !stated.all(|shell| shells.is(shell.as_str(), body)) {
                return None;
            }
        }
        let regions = rows(regions)?;
        let faces = Arena::of(&shapes.faces, |row| shells.body(row.shell.as_str()))?;
        let shells = rows(shells)?;

        let mut surfaces = Arena::unclaimed(&shapes.surfaces)?;
        let mut loops = Arena::unclaimed(&shapes.loops)?;
        for (face, &body) in shapes.faces.iter().zip(&faces.bodies) {
            surfaces.claim(face.surface.as_str(), body)?;
            for id in face.loops.stated() {
                loops.claim(id.as_str(), body)?;
            }
        }
        let surfaces = rows(surfaces)?;

        // The other way around, each record has to name one of its own body too. One that no face
        // reaches is in no part, and its neighbors are not followed.
        let mut coedges = Arena::unclaimed(&shapes.coedges)?;
        for (row, &body) in shapes.loops.iter().zip(&loops.bodies) {
            if body == NONE {
                continue;
            }
            let LoopBoundary::Ring(ring) = &row.boundary else {
                return None;
            };
            if !faces.is(row.face.as_str(), body) {
                return None;
            }
            for id in ring.coedges() {
                coedges.claim(id.as_str(), body)?;
            }
        }
        let mut bindings = Vec::with_capacity(ir.model.appearance_bindings.len());
        for binding in &ir.model.appearance_bindings {
            let AppearanceTarget::Face(face) = &binding.target.entity else {
                return None;
            };
            bindings.push(faces.body(face.as_str())?);
        }
        let faces = rows(faces)?;

        let mut edges = Arena::unclaimed(&shapes.edges)?;
        for (row, &body) in shapes.coedges.iter().zip(&coedges.bodies) {
            if body == NONE {
                continue;
            }
            let own = loops.is(row.owner_loop.as_str(), body)
                && coedges.is(row.radial_next.as_str(), body);
            if !own {
                return None;
            }
            edges.claim(row.edge.as_str(), body)?;
        }
        let loops = rows(loops)?;
        let coedges = rows(coedges)?;

        let mut curves = Arena::unclaimed(&shapes.curves)?;
        let mut vertices = Arena::unclaimed(&shapes.vertices)?;
        for (row, &body) in shapes.edges.iter().zip(&edges.bodies) {
            if body == NONE {
                continue;
            }
            if let Some(curve) = row.carrier.curve() {
                curves.claim(curve.as_str(), body)?;
            }
            if let Some(ends) = &row.ends {
                vertices.claim(ends.start.as_str(), body)?;
                vertices.claim(ends.end.as_str(), body)?;
            }
        }
        let edges = rows(edges)?;
        let curves = rows(curves)?;

        let mut points = Arena::unclaimed(&shapes.points)?;
        for (row, &body) in shapes.vertices.iter().zip(&vertices.bodies) {
            if body != NONE {
                points.claim(row.point.as_str(), body)?;
            }
        }
        let vertices = rows(vertices)?;
        let points = rows(points)?;

        let appearances = Arena::unclaimed(&ir.model.appearances)?;
        let painted = ir.model.appearance_bindings.iter();
        let painted = painted.map(|row| appearances.places.get(row.appearance.as_str()).copied());
        Some(Self {
            painted: painted.collect::<Option<_>>()?,
            bodies: shapes
                .bodies
                .iter()
                .enumerate()
                .map(|(number, body)| (body.id.as_str().to_owned(), number))
                .collect(),
            regions,
            shells,
            faces,
            loops,
            coedges,
            edges,
            vertices,
            points,
            surfaces,
            curves,
            bindings: Rows::new(&bindings, count)?,
        })
    }

    /// The shapes of `bodies` in `ir`, the model this was made from, and their colors, each list
    /// in the order it has there.
    pub(crate) fn part(&self, ir: &CadIr, bodies: &[&str]) -> (Topology, Model) {
        let own = bodies.iter().filter_map(|id| self.bodies.get(*id).copied());
        let mut own: Vec<usize> = own.collect();
        own.sort_unstable();
        own.dedup();

        let from = &ir.geometry;
        let held = own.iter().filter_map(|&at| from.bodies.get(at));
        let shapes = Topology {
            bodies: held.cloned().collect(),
            regions: self.regions.pick(&from.regions, &own),
            shells: self.shells.pick(&from.shells, &own),
            faces: self.faces.pick(&from.faces, &own),
            loops: self.loops.pick(&from.loops, &own),
            coedges: self.coedges.pick(&from.coedges, &own),
            edges: self.edges.pick(&from.edges, &own),
            vertices: self.vertices.pick(&from.vertices, &own),
            points: self.points.pick(&from.points, &own),
            surfaces: self.surfaces.pick(&from.surfaces, &own),
            curves: self.curves.pick(&from.curves, &own),
            ..Topology::default()
        };

        let from = &ir.model;
        let bindings = self.bindings.places(&own);
        let painted = bindings.iter().filter_map(|&at| usize::try_from(at).ok());
        let mut painted: Vec<u32> = painted
            .filter_map(|at| self.painted.get(at).copied())
            .collect();
        painted.sort_unstable();
        painted.dedup();
        let model = Model {
            appearances: copies(&from.appearances, &painted),
            appearance_bindings: copies(&from.appearance_bindings, &bindings),
            ..Model::default()
        };
        (shapes, model)
    }
}

#[cfg(all(test, feature = "import-skp"))]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    #[test]
    fn colors_have_the_shapes_of_bodies_in_more_than_one_color_only() {
        let ir = groups();
        let colors = colors(&ir).unwrap();
        assert_eq!(colors.geometry.bodies, ir.geometry.bodies);
        assert_eq!(colors.geometry.regions, ir.geometry.regions);
        assert_eq!(colors.geometry.shells, ir.geometry.shells);
        assert_eq!(colors.geometry.faces, ir.geometry.faces);
        assert_eq!(colors.model, ir.model);

        // The same shapes as those that following every reference from those bodies gives.
        let mixed = mixed_faces(&ir).unwrap();
        assert!(!mixed.is_empty() && mixed.len() < ir.geometry.faces.len());
        let shells: HashSet<&str> = mixed.iter().map(|face| face.shell.as_str()).collect();
        let regions = ir.geometry.shells.iter();
        let regions: HashSet<&str> = regions
            .filter(|row| shells.contains(row.id.as_str()))
            .map(|row| row.region.as_str())
            .collect();
        let bodies = ir.geometry.regions.iter();
        let bodies: Vec<&str> = bodies
            .filter(|row| regions.contains(row.id.as_str()))
            .map(|row| row.body.as_str())
            .collect();
        let (wanted, _) = Split::of(&ir).unwrap().part(&ir, &bodies);
        assert_eq!(colors.geometry.loops, wanted.loops);
        assert_eq!(colors.geometry.coedges, wanted.coedges);
        assert_eq!(colors.geometry.edges, wanted.edges);
        assert_eq!(colors.geometry.vertices, wanted.vertices);
        assert_eq!(colors.geometry.points, wanted.points);
        assert_eq!(colors.geometry.surfaces, wanted.surfaces);
        assert_eq!(colors.geometry.curves, wanted.curves);
    }

    #[test]
    fn a_body_is_mixed_when_its_faces_do_not_all_have_one_binding() {
        let mixed = |change: &dyn Fn(&mut CadIr)| {
            let mut ir = groups();
            // One body, with each face in one color.
            let first = ir.model.appearance_bindings[0].clone();
            let only = ir.geometry.bodies[0].id.as_str().to_owned();
            let split = Split::of(&ir).unwrap();
            (ir.geometry, ir.model) = split.part(&ir, &[&only]);
            let faces = ir.geometry.faces.iter();
            ir.model.appearance_bindings = faces
                .map(|face| {
                    let mut binding = first.clone();
                    binding.target.entity = AppearanceTarget::Face(face.id.clone());
                    binding
                })
                .collect();
            change(&mut ir);
            mixed_faces(&ir).map(|faces| faces.len() == ir.geometry.faces.len())
        };
        assert_eq!(mixed(&|_| {}), Some(false));
        assert_eq!(
            mixed(&|ir| ir.model.appearance_bindings.clear()),
            Some(false)
        );
        // One face without a color, and one with two.
        assert_eq!(
            mixed(&|ir| {
                ir.model.appearance_bindings.pop();
            }),
            Some(true)
        );
        assert_eq!(
            mixed(&|ir| {
                let twice = ir.model.appearance_bindings[0].clone();
                ir.model.appearance_bindings.push(twice);
            }),
            Some(true)
        );
        assert_eq!(mixed(&|ir| ir.geometry.shells.clear()), None);
    }

    #[test]
    fn a_part_can_be_split_again_body_by_body() {
        let design = design(groups());
        let parts = body_by_body(&design);
        assert_eq!(parts.len(), design.ir.geometry.bodies.len());
        for (part, body) in parts.iter().zip(&design.ir.geometry.bodies) {
            let id = [body.id.as_str()];
            let document = crate::ir_wire::to_value(&design.ir).unwrap();
            let name = design.name.clone();
            let wanted = crate::assembly::geometry_only(&design, &document, &id, name).unwrap();
            assert_eq!(part.ir, wanted.ir);
            assert_eq!(part.name, wanted.name);
            // It is a plain model again.
            assert!(Split::of(&part.ir).is_some());
        }
    }

    use cadmpeg_ir::ids::BodyId;
    use serde_json::Value;

    use super::*;
    use crate::assembly::{local_assembly, only, HistoryOwner};
    use crate::sketchup::tests::groups;
    use crate::Model as Design;

    /// Each body of `design` as a design of its own.
    fn body_by_body(design: &Design) -> Vec<Design> {
        crate::with_body_parts(design, |take| {
            let bodies = design.ir.geometry.bodies.iter();
            bodies
                .map(|body| take(&[body.id.as_str()], design.name.clone()).unwrap())
                .collect()
        })
        .unwrap()
    }

    fn design(ir: CadIr) -> Design {
        Design {
            ir: ir.into(),
            fidelity: None,
            name: "House".to_owned(),
            source_file: Some("House.skp".to_owned()),
            assembly: None,
            source_step: None,
            configuration_geometry: Default::default(),
            preview: None,
            linked_copies: Default::default(),
            merge_bodies: false,
            openscad: None,
        }
    }

    fn ids(bodies: &[BodyId]) -> Vec<&str> {
        bodies.iter().map(BodyId::as_str).collect()
    }

    #[test]
    fn a_part_is_what_following_every_reference_gives() {
        let design = design(groups());
        let split = Split::of(&design.ir).unwrap();
        let document = crate::ir_wire::to_value(&design.ir).unwrap();
        let all = design.ir.geometry.bodies.iter();
        let all: Vec<&str> = all.map(|body| body.id.as_str()).collect();
        let definitions = design.ir.model.product_definitions.iter();
        let mut selections: Vec<Vec<&str>> = definitions.map(|row| ids(&row.bodies)).collect();
        selections.extend(all.iter().map(|&body| vec![body]));
        // In another order than that of the model, one of them twice, and one it does not have.
        let mut turned: Vec<&str> = all.iter().rev().copied().collect();
        turned.extend([all[0], "skp:model:body#none"]);
        selections.extend([turned, all, Vec::new()]);
        for bodies in selections {
            let owner = HistoryOwner::Unknown;
            let wanted = only(&design, &document, &bodies, owner, "Part".to_owned()).unwrap();
            let mut part = CadIr::empty();
            part.fragment = true;
            (part.geometry, part.model) = split.part(&design.ir, &bodies);
            let [part, wanted] = [&part, &*wanted.ir].map(crate::ir_wire::to_value);
            let (part, wanted) = (part.unwrap(), wanted.unwrap());
            for home in ["geometry", "model"] {
                assert_eq!(part[home], wanted[home], "{bodies:?}");
            }
        }
    }

    #[test]
    fn components_are_placed_as_from_the_whole_model() {
        let plain = design(groups());
        assert!(outline(&plain.ir).is_some());
        // The same model with a name on one face, which has to go the long way.
        let mut named = groups();
        named.geometry.faces[0].name = Some("Marked".to_owned());
        let named = design(named);
        assert!(outline(&named.ir).is_none() && Split::of(&named.ir).is_none());
        let [plain, named] = [plain, named].map(|design| {
            let assembly = local_assembly(&design).unwrap().unwrap();
            format!("{assembly:?}")
        });
        assert_eq!(named.matches("Some(\"Marked\")").count(), 1);
        assert_eq!(plain, named.replace("Some(\"Marked\")", "None"));
    }

    #[test]
    fn fast_and_ordinary_paths_have_identical_bytes() {
        use cadmpeg_ir::geometry::analytic::{
            ConeSurface, CylinderSurface, SphereSurface, TorusSurface,
        };
        use cadmpeg_ir::math::{Point3, Vector3};
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let start = Vector3::new(1.0, 0.0, 0.0);
        let surfaces = [
            None,
            Some(SolvedSurfaceGeometry::Cylinder(
                CylinderSurface::try_new(origin, axis, start, 4.0).unwrap(),
            )),
            Some(SolvedSurfaceGeometry::Cone(
                ConeSurface::try_new(origin, axis, start, 4.0, 1.0, 0.3).unwrap(),
            )),
            Some(SolvedSurfaceGeometry::Sphere(
                SphereSurface::try_new(origin, axis, start, 4.0).unwrap(),
            )),
            Some(SolvedSurfaceGeometry::Torus(
                TorusSurface::try_new(origin, axis, start, 8.0, 2.0).unwrap(),
            )),
        ];
        for (number, surface) in surfaces.into_iter().enumerate() {
            let mut ir = groups();
            if let Some(surface) = surface {
                ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(surface);
            }
            assert_eq!(is_plain(&ir), number < 2);
            let model = design(ir);
            let read = || {
                let assembly = local_assembly(&model).unwrap().unwrap();
                let parts = body_by_body(&model);
                let parts = parts
                    .iter()
                    .map(|part| crate::ir_wire::to_string(&part.ir).unwrap());
                let parts: Vec<_> = parts.collect();
                let mut report = crate::Report::default();
                crate::names::saw_model(&model, &mut report);
                (format!("{assembly:?}"), parts, report.names().clone())
            };
            assert_eq!(read(), ordinary(read));
            if number >= 2 {
                assert_eq!(
                    crate::ir_wire::colors_to_value(&model.ir).unwrap(),
                    crate::ir_wire::shapes_to_value(&model.ir).unwrap()
                );
            }
        }
    }

    #[test]
    fn parts_with_drawn_lines_keep_the_ordinary_path_and_sketch_bytes() {
        let ir = crate::sketchup::tests::drawn_model();
        assert!(!ir.design.sketches.is_empty());
        assert!(outline(&ir).is_none() && Split::of(&ir).is_none() && colors(&ir).is_none());
        let model = design(ir);
        let read = || {
            let assembly = local_assembly(&model).unwrap().unwrap();
            let parts = body_by_body(&model);
            let parts = parts
                .iter()
                .map(|part| crate::ir_wire::to_string(&part.ir).unwrap());
            let parts: Vec<_> = parts.collect();
            (format!("{assembly:?}"), parts)
        };
        assert_eq!(read(), ordinary(read));
    }

    /// Every text in `value` that is not in the shapes or the color bindings.
    fn texts(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::String(text) => found.push(text.clone()),
            Value::Array(rows) => rows.iter().for_each(|row| texts(row, found)),
            Value::Object(fields) => {
                for (key, row) in fields {
                    let shapes = key == "geometry" || key == "appearance_bindings";
                    if !shapes {
                        texts(row, found);
                    }
                }
            }
            _ => {}
        }
    }

    #[test]
    fn an_outline_has_every_text_except_those_of_shapes() {
        let ir = groups();
        let outline = outline(&ir).unwrap();
        assert!(outline.geometry.faces.is_empty());
        assert!(outline.model.appearance_bindings.is_empty());
        assert_eq!(outline.geometry.bodies, ir.geometry.bodies);
        let [outline, whole] = [&outline, &ir].map(|ir| {
            let mut found = Vec::new();
            texts(&serde_json::to_value(ir).unwrap(), &mut found);
            found
        });
        assert!(whole.contains(&"Walls".to_owned()));
        assert_eq!(outline, whole);
    }

    #[test]
    fn a_model_with_anything_else_is_not_plain() {
        let changed = |change: &dyn Fn(&mut CadIr)| {
            let mut ir = groups();
            change(&mut ir);
            Split::of(&ir).is_some()
        };
        assert!(changed(&|_| {}));
        assert!(!changed(&|ir| ir.geometry.bodies.clear()));
        assert!(!changed(&|ir| {
            let body = ir.geometry.bodies[0].id.clone();
            ir.model.appearance_bindings[0].target.entity = AppearanceTarget::Body(body);
        }));
        // A corner that is missing, one that is there twice, and one of another body.
        assert!(!changed(&|ir| {
            ir.geometry.points.pop();
        }));
        assert!(!changed(&|ir| {
            let twice = ir.geometry.points[0].clone();
            ir.geometry.points.push(twice);
        }));
        assert!(!changed(&|ir| {
            let other = ir.geometry.vertices.last().unwrap().point.clone();
            ir.geometry.vertices[0].point = other;
        }));
    }

    #[test]
    fn records_are_sorted_by_body_and_stay_in_order() {
        let rows = Rows::new(&[2, 0, NONE, 2, 0, 2], 4).unwrap();
        let bodies: Vec<_> = (0..5).map(|body| rows.body(body).to_vec()).collect();
        assert_eq!(bodies, [vec![1, 4], vec![], vec![0, 3, 5], vec![], vec![]]);
        assert_eq!(rows.places(&[0, 2]), [0, 1, 3, 4, 5]);
        // A body that is not there.
        assert!(Rows::new(&[4], 4).is_none());
    }
}
