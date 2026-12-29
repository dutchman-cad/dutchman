//! What a source file says about the volume of its own solids, apart from the faces that were
//! read: a volume written with the solids for a reader to check, or the mesh the file keeps to
//! draw them.
//!
//! Trim curves that are read or used wrongly can leave every face, edge, and vertex in place and
//! the solid closed, but with the wrong volume. Only a second statement of the shape shows that.
//! A statement that may describe something else says nothing, so each doubt refuses it here,
//! with the reason.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use cadmpeg_ir::declared_measures::{DeclaredQuantity, DeclaredTarget, MeasureBasis};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, FaceId, VertexId};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::CadIr;

use crate::{Model, Report};

/// How far, in millimeters, a corner that was read may be from the mesh's own vertex there. It
/// is the least a history check lets a corner move.
const CORNER_MM: f64 = 0.01;

/// The most triangles measured: a ceiling against a hostile file, not a measured cost.
const MAX_TRIANGLES: usize = 5_000_000;

/// The least turn, in radians, between a mesh's facets or normals that shows a curved face.
const FLAT_RAD: f64 = 1e-3;

/// SolidWorks loss codes after which the mesh may show another configuration, or a graphics
/// body that is reported on its own.
const OTHER_SHAPE: [&str; 5] = [
    "sldprt/config.active-identity-unresolved",
    "sldprt/config.active-partition-mismatch",
    "sldprt/config.active-partition-unread",
    "sldprt/config.ambiguous-partition",
    "sldprt/geometry.mesh-body-not-transferred",
];

const NO_REFERENCE: &str =
    "the file states no volume written with its solids and keeps no display mesh of them";
const OPEN_MESH: &str = "the file's display mesh is not one closed surface for each solid";
const OLD_MESH: &str = "the file's display mesh may be older than the solids";
const OTHER_FACES: &str = "the file's display mesh does not draw each face that was read once";
const COARSE_MESH: &str = "the accuracy of the file's display mesh on curved faces is not known";

/// Which statement of the source a volume comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeSource {
    /// A volume written with the solids for a reader to check a transfer against.
    StatedVolume,
    /// A closed display mesh of the solids that were read.
    DisplayMesh,
}

impl ShapeSource {
    /// Its name in the JSON reports.
    pub fn id(self) -> &'static str {
        match self {
            Self::StatedVolume => "stated_volume",
            Self::DisplayMesh => "display_mesh",
        }
    }

    /// Its name in a sentence.
    pub fn words(self) -> &'static str {
        match self {
            Self::StatedVolume => "the volume the source file states",
            Self::DisplayMesh => "the source file's display mesh",
        }
    }
}

/// One solid, or all solids together when the source states one volume for them.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceSolid {
    /// The solid's name; `None` without one, or for several solids together.
    pub name: Option<String>,
    /// Its volume, in cubic millimeters.
    pub volume: f64,
    /// How far, in cubic millimeters, the volume can be from the true one: the rounding of a
    /// stated number, or what the facets of a mesh cut off curved faces.
    pub error: f64,
    /// The area of its mesh, in square millimeters; `None` for a stated volume.
    pub area: Option<f64>,
    /// How far, in square millimeters, that area can be from the true one.
    pub area_error: f64,
    /// The sides of its box in ascending order and how far each can be off, in millimeters;
    /// `None` for a stated volume. In order of length, a solid that was turned keeps them.
    pub sides: Option<([f64; 3], f64)>,
}

/// The volumes a source gives for its solids.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceShape {
    pub source: ShapeSource,
    /// One entry for each solid, or one for all of them together.
    pub solids: Vec<SourceSolid>,
}

/// The measures of the display mesh of a part whose mesh was released after reading.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReleasedMesh {
    /// The bodies the part held.
    bodies: Vec<BodyId>,
    /// What tells its geometry from another part's with the same body ids.
    geometry: u64,
    measured: Result<SourceShape, String>,
}

impl SourceShape {
    /// The volumes the source of `model` gives for the solids that were read, or why there are
    /// none to compare with. `report` is the one the model was read with.
    pub fn of(model: &Model, report: &Report) -> Result<Self, String> {
        if let Some(found) = Self::held(model, report) {
            return found;
        }
        // Parts of different files can use the same body ids: then neither is certain.
        let mut released = report.released_meshes().iter().filter(|released| {
            released
                .bodies
                .iter()
                .eq(model.ir.geometry.bodies.iter().map(|body| &body.id))
        });
        match (released.next(), released.next()) {
            (Some(released), None) => released.measured.clone(),
            _ => Err(NO_REFERENCE.to_owned()),
        }
    }

    /// [`Self::of`] for one part of an assembly, whose `report` holds the meshes released of
    /// every part: one is this part's only when its geometry is, not just its body ids, which
    /// parts of different files share.
    pub fn of_part(model: &Model, report: &Report) -> Result<Self, String> {
        if let Some(found) = Self::held(model, report) {
            return found;
        }
        let geometry = fingerprint(&model.ir);
        let mut released = report
            .released_meshes()
            .iter()
            .filter(|released| {
                released.geometry == geometry
                    && released.bodies.iter().eq(model
                        .ir
                        .geometry
                        .bodies
                        .iter()
                        .map(|body| &body.id))
            })
            .map(|released| &released.measured);
        match released.next() {
            Some(first) if released.all(|other| other == first) => first.clone(),
            _ => Err(NO_REFERENCE.to_owned()),
        }
    }

    /// The volume of the display mesh in `model`, whose solids were rebuilt and not read with it.
    ///
    /// The point a full circle starts at is the choice of whoever wrote the solid, so here the
    /// mesh may have its corners elsewhere on that circle.
    pub fn of_rebuilt(model: &Model) -> Result<Self, &'static str> {
        measure(&model.ir, &Report::default(), Starts::OnTheirCircle)
    }

    /// What the model itself still holds to answer from: `None` when only a released mesh can.
    fn held(model: &Model, report: &Report) -> Option<Result<Self, String>> {
        let solids = match visible_solids(&model.ir) {
            Ok(solids) => solids,
            Err(why) => return Some(Err(why.to_owned())),
        };
        if let Some(stated) = stated(&model.ir, &solids) {
            return Some(Ok(stated));
        }
        (!model.ir.model.tessellations.is_empty())
            .then(|| measure(&model.ir, report, Starts::AtACorner).map_err(str::to_owned))
    }
}

/// A hash of how many faces the geometry has and where its points are.
fn fingerprint(ir: &CadIr) -> u64 {
    let mut hasher = DefaultHasher::new();
    ir.geometry.faces.len().hash(&mut hasher);
    for point in &ir.geometry.points {
        let at = point.position().get();
        [at.x, at.y, at.z].map(f64::to_bits).hash(&mut hasher);
    }
    hasher.finish()
}

/// Measures the display mesh of `model`, which is about to be released, and keeps the result in
/// `report`. Nothing is kept for a model without one, or whose mesh was released before.
pub(crate) fn keep_released(model: &Model, report: &mut Report) {
    if model.ir.model.tessellations.is_empty() {
        return;
    }
    let released = ReleasedMesh {
        bodies: model
            .ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect(),
        geometry: fingerprint(&model.ir),
        measured: measure(&model.ir, report, Starts::AtACorner).map_err(str::to_owned),
    };
    report.keep_released_mesh(released);
}

/// The solids of a part whose bodies are all visible solids, where they were modeled.
fn visible_solids(ir: &CadIr) -> Result<Vec<&cadmpeg_ir::topology::Body>, &'static str> {
    let bodies: Vec<_> = ir.geometry.bodies.iter().collect();
    if bodies.is_empty() {
        return Err("the file holds no solid");
    }
    if bodies.iter().any(|body| body.kind != BodyKind::Solid) {
        return Err("the part has surface or wire bodies, which have no volume");
    }
    if bodies.iter().any(|body| body.visible == Some(false)) {
        return Err("the part has hidden bodies, which its own volume and mesh may leave out");
    }
    Ok(bodies)
}

/// The one volume the source states for exactly these solids as they are now.
///
/// Only a volume written for checking a transfer counts. A saved mass property is the source
/// program's last computation: an edit after it leaves it behind, and nothing in the file says
/// so. A statement of another state or configuration has its own target, which is no list of
/// the current bodies.
fn stated(ir: &CadIr, solids: &[&cadmpeg_ir::topology::Body]) -> Option<SourceShape> {
    let all: HashSet<&BodyId> = solids.iter().map(|body| &body.id).collect();
    let mut volumes = ir.model.declared_measures.iter().filter_map(|measure| {
        let DeclaredQuantity::Volume { value } = &measure.quantity else {
            return None;
        };
        if measure.basis != Some(MeasureBasis::Validation) {
            return None;
        }
        let bodies = match &measure.target {
            DeclaredTarget::Bodies { bodies } => bodies,
            DeclaredTarget::Definition { definition } => {
                &ir.model
                    .product_definitions
                    .iter()
                    .find(|known| known.id == *definition)
                    .filter(|known| known.occurrences.is_empty())?
                    .bodies
            }
            _ => return None,
        };
        (bodies.iter().collect::<HashSet<_>>() == all).then(|| {
            (
                value.get(),
                measure.precision.map_or(0.0, |precision| precision.get()),
            )
        })
    });
    let (volume, error) = volumes.next()?;
    if volumes.next().is_some() || volume <= 0.0 {
        return None;
    }
    Some(SourceShape {
        source: ShapeSource::StatedVolume,
        solids: vec![SourceSolid {
            name: one_name(solids),
            volume,
            error,
            area: None,
            area_error: 0.0,
            sides: None,
        }],
    })
}

fn one_name(solids: &[&cadmpeg_ir::topology::Body]) -> Option<String> {
    match solids {
        [only] => only.name.clone(),
        _ => None,
    }
}

/// Where a mesh of the same solid has the point that a full circle starts at.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Starts {
    /// At a corner of its own, like every other vertex.
    AtACorner,
    /// Somewhere on the circle, which corners of the mesh follow.
    OnTheirCircle,
}

/// The volume of each solid by its display mesh, or why the mesh is no reference.
fn measure(ir: &CadIr, report: &Report, starts: Starts) -> Result<SourceShape, &'static str> {
    let solids = visible_solids(ir)?;
    if solids.iter().any(|body| {
        body.transform
            .is_some_and(|at| at != cadmpeg_ir::transform::Transform::identity())
    }) {
        return Err("the solids were moved against the file's display mesh");
    }
    if (ir.design.configurations.len() > 1 && crate::decode::active_configuration(ir).is_none())
        || report.losses().iter().any(|loss| {
            loss.code
                .as_deref()
                .is_some_and(|code| OTHER_SHAPE.contains(&code))
        })
    {
        return Err("the file's display mesh may show another configuration");
    }
    // The source flags its current state as needing a rebuild.
    if ir
        .design
        .scopes
        .iter()
        .flat_map(|scope| &scope.current)
        .any(|state| state.status != EvaluationStatus::Current)
    {
        return Err(OLD_MESH);
    }
    let owners = Owners::of(ir);
    let noise = match starts {
        Starts::AtACorner => 0.0,
        Starts::OnTheirCircle => rounding(ir),
    };
    let mut drawn: HashMap<&BodyId, Drawn> = HashMap::new();
    let mut triangles = 0_usize;
    for mesh in &ir.model.tessellations {
        // A mesh of an earlier state shows another shape.
        if mesh.state.is_some() {
            continue;
        }
        let (body, face) = match &mesh.of {
            Meshed::Body { body, faces } => match faces.as_slice() {
                [] => (body, None),
                [face] => (body, Some(face)),
                // Its facets do not say which of them follow one face.
                _ => return Err(COARSE_MESH),
            },
            // Without an owner it can only be told to show the part's one solid.
            Meshed::Display { .. } | Meshed::Unresolved => match solids.as_slice() {
                [only] => (&only.id, None),
                _ => return Err(OPEN_MESH),
            },
            // A body of its own, or an annotation: no picture of the solids.
            _ => continue,
        };
        triangles = triangles.saturating_add(mesh.triangle_count());
        if triangles > MAX_TRIANGLES {
            return Err("the file's display mesh is too large to measure");
        }
        drawn.entry(body).or_default().add(
            face,
            mesh.vertices()
                .iter()
                .map(|vertex| {
                    let at = vertex.get();
                    [at.x, at.y, at.z].map(|value| if value.abs() <= noise { 0.0 } else { value })
                })
                .collect(),
            &mesh.triangles(),
            mesh.vertex_normals()
                .iter()
                .map(|normal| {
                    let normal = normal.get();
                    [normal.x, normal.y, normal.z]
                })
                .collect(),
            mesh.chordal_deflection().map(|deflection| deflection.get()),
        )?;
    }
    if drawn.is_empty() {
        return Err(NO_REFERENCE);
    }
    // Every corner that was read is a corner of the mesh, and the mesh draws as many faces as
    // were read: an edit after the mesh was saved moves a corner or changes the faces.
    let corners = || drawn.values().flat_map(|drawn| &drawn.points);
    let free = match starts {
        Starts::AtACorner => HashSet::new(),
        Starts::OnTheirCircle => circle_starts(ir, corners),
    };
    if !corners_met(ir, corners(), &free) {
        return Err(OLD_MESH);
    }
    let mut measured = Vec::with_capacity(solids.len());
    for solid in &solids {
        let drawn = drawn.get(&solid.id).ok_or(OPEN_MESH)?;
        let (faces, planes) = owners.faces.get(&solid.id).copied().unwrap_or_default();
        if drawn.meshes != faces || drawn.named.len() != drawn.named_meshes {
            return Err(OTHER_FACES);
        }
        let mut shape = drawn.measure(planes)?;
        shape.name.clone_from(&solid.name);
        measured.push(shape);
    }
    Ok(SourceShape {
        source: ShapeSource::DisplayMesh,
        solids: measured,
    })
}

/// The rounding, in millimeters, of the single-precision coordinates in the current meshes.
///
/// Where a corner lies on a coordinate plane, one face can store zero and its neighbor what is
/// left of a sine, such as 1e-15. Below this rounding both are zero, and the corner is the same.
fn rounding(ir: &CadIr) -> f64 {
    let largest = ir
        .model
        .tessellations
        .iter()
        .filter(|mesh| mesh.state.is_none())
        .flat_map(|mesh| mesh.vertices())
        .map(|vertex| {
            let at = vertex.get();
            at.x.abs().max(at.y.abs()).max(at.z.abs())
        })
        .fold(0.0, f64::max);
    largest * f64::from(f32::EPSILON)
}

/// How many faces each body has, and how many of those are planes.
struct Owners<'a> {
    faces: HashMap<&'a BodyId, (usize, usize)>,
}

impl<'a> Owners<'a> {
    fn of(ir: &'a CadIr) -> Self {
        let geometry = &ir.geometry;
        let regions: HashMap<_, _> = geometry
            .regions
            .iter()
            .map(|region| (&region.id, &region.body))
            .collect();
        let shells: HashMap<_, _> = geometry
            .shells
            .iter()
            .map(|shell| (&shell.id, &shell.region))
            .collect();
        let planes: HashSet<_> = geometry
            .surfaces
            .iter()
            .filter(|surface| {
                matches!(
                    surface.geometry.solved(),
                    Some(SolvedSurfaceGeometry::Plane(_))
                )
            })
            .map(|surface| &surface.id)
            .collect();
        let mut faces: HashMap<&BodyId, (usize, usize)> = HashMap::new();
        for face in &geometry.faces {
            let body = shells
                .get(&face.shell)
                .and_then(|region| regions.get(region).copied());
            if let Some(body) = body {
                let count = faces.entry(body).or_default();
                count.0 += 1;
                count.1 += usize::from(planes.contains(&face.surface));
            }
        }
        Self { faces }
    }
}

/// The vertices that full circles start at, where at least three of `points` lie on each circle
/// that starts there: no other circle passes through three points.
fn circle_starts<'i, 'p, P: Iterator<Item = &'p [f64; 3]>>(
    ir: &'i CadIr,
    points: impl Fn() -> P,
) -> HashSet<&'i VertexId> {
    let circles: HashMap<_, _> = ir
        .geometry
        .curves
        .iter()
        .filter_map(|curve| match curve.geometry.solved() {
            Some(SolvedCurveGeometry::Circle(circle)) => Some((&curve.id, circle)),
            _ => None,
        })
        .collect();
    let mut followed: HashMap<&VertexId, bool> = HashMap::new();
    for edge in &ir.geometry.edges {
        let (Some(start), Some(end)) = (edge.start(), edge.end()) else {
            continue;
        };
        if start != end {
            continue;
        }
        let circle = edge.carrier.curve().and_then(|curve| circles.get(curve));
        let follows = circle.is_some_and(|circle| {
            let (center, axis) = (circle.center().get(), *circle.frame().axis().as_raw());
            let center = [center.x, center.y, center.z];
            let axis = [axis.x, axis.y, axis.z];
            points()
                .filter(|point| {
                    let from = minus(**point, center);
                    let high = dot(from, axis);
                    let out = length(cross(from, axis));
                    high.hypot(out - circle.radius().get()) <= CORNER_MM
                })
                .map(|point| point.map(f64::to_bits))
                .collect::<HashSet<_>>()
                .len()
                >= 3
        });
        let all = followed.entry(start).or_insert(true);
        *all = *all && follows;
    }
    followed
        .into_iter()
        .filter_map(|(vertex, follows)| follows.then_some(vertex))
        .collect()
}

/// Whether each vertex that was read, but for those in `free`, lies on one of `points`.
fn corners_met<'p>(
    ir: &CadIr,
    points: impl Iterator<Item = &'p [f64; 3]>,
    free: &HashSet<&VertexId>,
) -> bool {
    let cell = |at: [f64; 3]| at.map(|value| (value / CORNER_MM).floor() as i64);
    let mut cells: HashMap<[i64; 3], Vec<[f64; 3]>> = HashMap::new();
    for point in points {
        cells.entry(cell(*point)).or_default().push(*point);
    }
    let positions: HashMap<_, _> = ir
        .geometry
        .points
        .iter()
        .map(|point| {
            let at = point.position().get();
            (&point.id, [at.x, at.y, at.z])
        })
        .collect();
    ir.geometry.vertices.iter().all(|vertex| {
        if free.contains(&vertex.id) {
            return true;
        }
        let Some(at) = positions.get(&vertex.point).copied() else {
            return false;
        };
        let [x, y, z] = cell(at);
        (0..27_i64).any(|step| {
            let near = [
                x.saturating_add(step % 3 - 1),
                y.saturating_add(step / 3 % 3 - 1),
                z.saturating_add(step / 9 - 1),
            ];
            cells
                .get(&near)
                .into_iter()
                .flatten()
                .any(|point| length(minus(*point, at)) <= CORNER_MM)
        })
    })
}

/// One triangle of a solid's mesh, over points that are each counted once.
struct Facet {
    /// The mesh it is in: one face of the solid.
    mesh: usize,
    corners: [usize; 3],
    /// How far the face can be from the facet by the shading normals at its corners.
    bulge: f64,
    curved: bool,
}

/// The meshes that draw one solid, joined where their points coincide.
#[derive(Default)]
struct Drawn {
    meshes: usize,
    named_meshes: usize,
    named: HashSet<FaceId>,
    points: Vec<[f64; 3]>,
    index: HashMap<[u64; 3], usize>,
    facets: Vec<Facet>,
    /// The deflection the source states for each mesh, in millimeters.
    stated: Vec<Option<f64>>,
}

impl Drawn {
    fn add(
        &mut self,
        face: Option<&FaceId>,
        vertices: Vec<[f64; 3]>,
        triangles: &[[u32; 3]],
        normals: Vec<[f64; 3]>,
        deflection: Option<f64>,
    ) -> Result<(), &'static str> {
        if triangles.is_empty() {
            return Ok(());
        }
        let mesh = self.meshes;
        self.meshes += 1;
        self.stated.push(deflection);
        if let Some(face) = face {
            self.named_meshes += 1;
            self.named.insert(face.clone());
        }
        let map: Vec<usize> = vertices
            .iter()
            .map(|at| {
                // Adding zero gives both zeros the same bits.
                let key = at.map(|value| (value + 0.0).to_bits());
                *self.index.entry(key).or_insert_with(|| {
                    self.points.push(*at);
                    self.points.len() - 1
                })
            })
            .collect();
        for triangle in triangles {
            let mut corners = [0; 3];
            let mut at = [[0.0; 3]; 3];
            let mut shading = [None; 3];
            for (((corner, at), shading), index) in corners
                .iter_mut()
                .zip(&mut at)
                .zip(&mut shading)
                .zip(triangle)
            {
                let index = usize::try_from(*index).map_err(|_| OPEN_MESH)?;
                *corner = *map.get(index).ok_or(OPEN_MESH)?;
                *at = *vertices.get(index).ok_or(OPEN_MESH)?;
                *shading = normals.get(index).copied();
            }
            let [a, b, c] = corners;
            // A strip repeats a corner to turn or jump: that triangle covers nothing.
            if a == b || b == c || c == a {
                continue;
            }
            let (bulge, turn) = shaded_bulge(at, shading);
            self.facets.push(Facet {
                mesh,
                corners,
                bulge,
                curved: turn > FLAT_RAD,
            });
        }
        Ok(())
    }

    fn at(&self, facet: &Facet) -> Option<[[f64; 3]; 3]> {
        let [a, b, c] = facet.corners;
        Some([
            *self.points.get(a)?,
            *self.points.get(b)?,
            *self.points.get(c)?,
        ])
    }

    /// The solid this closed mesh bounds. `planes` is how many of its faces are planes.
    fn measure(&self, planes: usize) -> Result<SourceSolid, &'static str> {
        let origin = *self.points.first().ok_or(OPEN_MESH)?;
        // The two facets at each side, by the side's ends in ascending order.
        let mut sides: HashMap<(usize, usize), (usize, Option<usize>)> = HashMap::new();
        for (index, facet) in self.facets.iter().enumerate() {
            for (from, to) in ring(facet.corners) {
                match sides.entry((from.min(to), from.max(to))) {
                    std::collections::hash_map::Entry::Vacant(side) => {
                        side.insert((index, None));
                    }
                    std::collections::hash_map::Entry::Occupied(mut side) => {
                        let (_, second) = side.get_mut();
                        if second.replace(index).is_some() {
                            return Err(OPEN_MESH);
                        }
                    }
                }
            }
        }
        // Walk from the first facet over every side. Facets of one surface face the same way
        // when they run along the side between them in opposite directions.
        let mut flipped: Vec<Option<bool>> = vec![None; self.facets.len()];
        *flipped.first_mut().ok_or(OPEN_MESH)? = Some(false);
        let mut open = vec![0_usize];
        while let Some(index) = open.pop() {
            let facet = self.facets.get(index).ok_or(OPEN_MESH)?;
            let own = flipped.get(index).copied().flatten().ok_or(OPEN_MESH)?;
            for (from, to) in ring(facet.corners) {
                let (first, second) = *sides.get(&(from.min(to), from.max(to))).ok_or(OPEN_MESH)?;
                let other = if first == index {
                    second.ok_or(OPEN_MESH)?
                } else {
                    first
                };
                let along =
                    ring(self.facets.get(other).ok_or(OPEN_MESH)?.corners).contains(&(from, to));
                let wanted = own != along;
                let known = flipped.get_mut(other).ok_or(OPEN_MESH)?;
                if known.is_none() {
                    *known = Some(wanted);
                    open.push(other);
                } else if *known != Some(wanted) {
                    return Err(OPEN_MESH);
                }
            }
        }
        // Several surfaces are a void or separate pieces, and nothing says which.
        if flipped.iter().any(Option::is_none) {
            return Err(OPEN_MESH);
        }

        let mut bulges: Vec<(f64, bool)> = self
            .facets
            .iter()
            .map(|facet| (facet.bulge, facet.curved))
            .collect();
        // A flat face loses, along an edge it shares with a curved one, what the chords cut off.
        let mut rims: Vec<(f64, usize, usize)> = Vec::new();
        let mut turns = vec![0.0_f64; self.facets.len()];
        for (&(from, to), &(first, second)) in &sides {
            let (Some(one), Some(other)) = (
                self.facets.get(first),
                second.and_then(|second| self.facets.get(second)),
            ) else {
                return Err(OPEN_MESH);
            };
            // Between two faces the solid has an edge, not a curved face.
            if one.mesh != other.mesh {
                if let (Some(from), Some(to), Some(second)) =
                    (self.points.get(from), self.points.get(to), second)
                {
                    rims.push((length(minus(*to, *from)), first, second));
                }
                continue;
            }
            let (Some(from), Some(to)) = (self.points.get(from), self.points.get(to)) else {
                return Err(OPEN_MESH);
            };
            let side = length(minus(*to, *from));
            let mut normals = [[0.0; 3]; 2];
            for (normal, (facet, index)) in normals
                .iter_mut()
                .zip([(one, Some(first)), (other, second)])
            {
                let flip = index
                    .and_then(|index| flipped.get(index).copied().flatten())
                    .unwrap_or(false);
                *normal = cross_of(self.at(facet).ok_or(OPEN_MESH)?);
                if flip {
                    *normal = normal.map(|value| -value);
                }
            }
            let [u, v] = normals;
            let turn = angle(u, v);
            if side <= 0.0 || !turn.is_finite() {
                continue;
            }
            for (index, normal) in [(Some(first), u), (second, v)] {
                let height = length(normal) / side;
                // An arc over a chord as long as the facet is high, that turns as much as the
                // facets do, rises half of this. A facet curved both ways can rise twice.
                let bulge = height * (turn * 0.25).tan();
                if let Some(known) = index.and_then(|index| bulges.get_mut(index)) {
                    known.0 = known.0.max(bulge);
                    known.1 |= turn > FLAT_RAD;
                }
                if let Some(most) = index.and_then(|index| turns.get_mut(index)) {
                    *most = most.max(turn);
                }
            }
        }

        let mut curved = vec![false; self.meshes];
        let (mut volume, mut area, mut error, mut deepest) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
        let (mut low, mut high) = (origin, origin);
        // A corner that moves changes a facet by less than this times how far it moves.
        let mut around = 0.0_f64;
        let mut area_error: f64 = rims
            .iter()
            .map(|(side, first, second)| {
                let of = |index: &usize| bulges.get(*index).map_or(0.0, |(bulge, _)| *bulge);
                // On both faces at the edge.
                2.0 * side * of(first).max(of(second))
            })
            .sum();
        for (((facet, flip), (bulge, is_curved)), turn) in
            self.facets.iter().zip(&flipped).zip(&bulges).zip(&turns)
        {
            let at = self.at(facet).ok_or(OPEN_MESH)?;
            let [a, b, c] = at.map(|point| minus(point, origin));
            let six = dot(a, cross(b, c));
            let sign = if *flip == Some(true) { -1.0 } else { 1.0 };
            volume += sign * six / 6.0;
            let own = 0.5 * length(cross_of(at));
            area += own;
            around += [minus(b, a), minus(c, b), minus(a, c)]
                .map(length)
                .iter()
                .sum::<f64>();
            // An arc is longer than its chord by this much, and a face can curve both ways.
            let half = (0.5 * turn).min(1.0);
            if half > 0.0 {
                area_error += 2.0 * own * (half / half.sin() - 1.0);
            }
            let stated = if *is_curved {
                self.stated.get(facet.mesh).copied().flatten()
            } else {
                None
            };
            let depth = bulge.max(stated.unwrap_or(0.0));
            error += own * depth;
            deepest = deepest.max(depth);
            if *is_curved {
                if let Some(mesh) = curved.get_mut(facet.mesh) {
                    *mesh = true;
                }
            }
            for point in at {
                for ((low, high), value) in low.iter_mut().zip(&mut high).zip(point) {
                    *low = low.min(value);
                    *high = high.max(value);
                }
            }
        }
        // More flat meshes than planes: a curved face drawn flat hides how far off it is.
        if curved.iter().filter(|curved| !**curved).count() > planes {
            return Err(COARSE_MESH);
        }
        // Files keep these meshes in single precision.
        let farthest = low
            .iter()
            .chain(&high)
            .fold(0.0_f64, |far, value| far.max(value.abs()));
        let rounding = farthest * f64::from(f32::EPSILON);
        error += area * rounding;
        area_error += around * rounding;
        let volume = volume.abs();
        let mut size = minus(high, low);
        size.sort_by(f64::total_cmp);
        if !(volume.is_finite() && error.is_finite() && deepest.is_finite()) || volume <= 0.0 {
            return Err(OPEN_MESH);
        }
        Ok(SourceSolid {
            name: None,
            volume,
            error,
            area: Some(area),
            area_error,
            // A curved face can reach past the mesh on both ends of a side.
            sides: Some((size, 2.0 * (deepest + rounding))),
        })
    }
}

/// How far a face can be from a facet whose corners carry the face's own normals, and the
/// largest turn between such a normal and the facet's. Zero where there are no normals.
fn shaded_bulge(at: [[f64; 3]; 3], shading: [Option<[f64; 3]>; 3]) -> (f64, f64) {
    let facet = cross_of(at);
    let size = length(facet);
    let (mut bulge, mut most) = (0.0_f64, 0.0_f64);
    for normal in shading.into_iter().flatten() {
        let scale = length(normal);
        if size <= 0.0 || scale <= 0.0 {
            continue;
        }
        // Either may point into the solid.
        let turn = angle(facet, normal);
        let turn = turn.min(std::f64::consts::PI - turn);
        // The way the face falls off, and how wide the facet is that way.
        let along = dot(normal, facet) / (size * size);
        let fall = [0_usize, 1, 2].map(|axis| {
            let of = |vector: [f64; 3]| vector.get(axis).copied().unwrap_or(0.0);
            of(normal) - along * of(facet)
        });
        let steep = length(fall);
        if steep <= 0.0 || !turn.is_finite() {
            continue;
        }
        let reach = at.map(|point| dot(point, fall) / steep);
        let wide = reach.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            - reach.iter().copied().fold(f64::INFINITY, f64::min);
        // The arc over that width; over a facet curved both ways it is up to a third higher.
        bulge = bulge.max(1.5 * 0.5 * wide * (turn * 0.5).tan());
        most = most.max(turn);
    }
    (bulge, most)
}

fn ring([a, b, c]: [usize; 3]) -> [(usize, usize); 3] {
    [(a, b), (b, c), (c, a)]
}

fn minus([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> [f64; 3] {
    [ax - bx, ay - by, az - bz]
}

fn dot([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> f64 {
    ax * bx + ay * by + az * bz
}

fn cross([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> [f64; 3] {
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

/// The normal of a triangle, twice as long as its area.
fn cross_of([a, b, c]: [[f64; 3]; 3]) -> [f64; 3] {
    cross(minus(b, a), minus(c, a))
}

fn length(vector: [f64; 3]) -> f64 {
    dot(vector, vector).sqrt()
}

/// The angle between two vectors, exact for small ones too.
fn angle(a: [f64; 3], b: [f64; 3]) -> f64 {
    length(cross(a, b)).atan2(dot(a, b))
}

#[cfg(test)]
#[path = "source_shape_tests.rs"]
mod tests;
