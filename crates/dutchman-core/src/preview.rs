//! The mesh a file keeps to draw a part on the screen, measured.
//!
//! It is a second witness of the part: a reader can miss a whole body without noticing, and
//! then everything it read is there, but the mesh still shows the body. Only its size and area
//! are kept, since a SolidWorks part releases the mesh itself right after it is read.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::BodyKind;

use crate::{Model, Report};

/// How far, in millimeters, a corner of the part may be from the mesh's own vertex there. A
/// mesh goes through the corners of the faces it shows; files keep it in single precision,
/// which is 0.001 mm at 10 m from the origin.
pub const PREVIEW_CORNER_MM: f64 = 0.01;

/// The most corners looked up in the mesh; a part with more is sampled evenly.
const MAX_CORNERS: usize = 20_000;

/// SolidWorks loss codes after which the mesh can't be compared with the bodies that were read:
/// it may show another configuration, or a graphics body that is reported on its own.
const NOT_COMPARABLE: [&str; 5] = [
    "sldprt/config.active-identity-unresolved",
    "sldprt/config.active-partition-mismatch",
    "sldprt/config.active-partition-unread",
    "sldprt/config.ambiguous-partition",
    "sldprt/geometry.mesh-body-not-transferred",
];

/// The size and area of a part's display mesh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preview {
    /// The sides of the box around the mesh, in millimeters.
    pub size: [f64; 3],
    /// The area of the mesh, in square millimeters. A mesh lies on or inside the curves it
    /// follows, so this is at most a little under the area of the faces it shows.
    pub area: f64,
    /// The sides of the box around the corners of the bodies that were read. A round face
    /// reaches past its corners, so this is a lower limit.
    pub corners: [f64; 3],
    /// The area of the mesh that belongs to no body that was read and touches none of their
    /// corners.
    pub apart: f64,
}

impl Preview {
    /// Measures the display mesh of `model`; `None` without one, or when the mesh can't be told
    /// to show the bodies that were read, in place: another configuration, hidden or surface
    /// bodies, an assembly, a part turned or moved against its mesh, or a mesh older than the
    /// bodies.
    pub fn of(model: &Model) -> Option<Self> {
        let ir = &model.ir;
        let geometry = &ir.geometry;
        let configurations = &ir.design.configurations;
        if model.assembly.is_some()
            || ir.model.tessellations.is_empty()
            || ir.model.product_definitions.len() > 1
            || (configurations.len() > 1 && crate::decode::active_configuration(ir).is_none())
            || geometry.bodies.is_empty()
            || geometry.bodies.iter().any(|body| {
                body.kind != BodyKind::Solid
                    || body.visible == Some(false)
                    || body
                        .transform
                        .is_some_and(|at| at != cadmpeg_ir::transform::Transform::identity())
            })
        {
            return None;
        }
        let positions: HashMap<_, _> = geometry
            .points
            .iter()
            .map(|point| {
                let at = point.position().get();
                (&point.id, [at.x, at.y, at.z])
            })
            .collect();
        let mut corners = Corners::new(
            geometry
                .vertices
                .iter()
                .filter_map(|vertex| positions.get(&vertex.point).copied()),
        )?;
        let bodies: HashSet<&BodyId> = geometry.bodies.iter().map(|body| &body.id).collect();

        let planes = planes(model);

        let mut bounds = Bounds::default();
        let mut seen = HashSet::new();
        // A face drawn by several meshes counts once, with the largest.
        let mut owned: HashMap<&BodyId, HashMap<&[FaceId], f64>> = HashMap::new();
        let (mut unowned, mut apart) = (0.0, 0.0);
        for mesh in &ir.model.tessellations {
            // A mesh of an earlier state shows another shape.
            if mesh.state.is_some() {
                continue;
            }
            let owner = match &mesh.of {
                Meshed::Display { .. } => None,
                Meshed::Body { body, faces } if bodies.contains(body) => Some((body, faces)),
                // A mesh that is a body of its own is not a picture of the solids.
                _ => continue,
            };
            let vertices: Vec<[f64; 3]> = mesh
                .vertices()
                .iter()
                .map(|vertex| {
                    let at = vertex.get();
                    [at.x, at.y, at.z]
                })
                .collect();
            // A mesh that left its own flat face was drawn before the face moved there.
            if let Some((_, [face])) = owner.map(|(body, faces)| (body, faces.as_slice())) {
                if planes
                    .get(face)
                    .is_some_and(|plane| vertices.iter().any(|at| plane.is_off(*at)))
                {
                    return None;
                }
            }
            let triangles = mesh.triangles();
            let mut own = Bounds::default();
            let mut touches = false;
            for vertex in &vertices {
                own.add(*vertex);
                touches |= corners.meet(*vertex);
            }
            let Some((low, high)) = own.0 else {
                continue;
            };
            let area = area(&vertices, &triangles)?;
            let bits = |at: [f64; 3]| at.map(f64::to_bits);
            // The same mesh stored twice counts once.
            if !seen.insert((triangles.len(), bits(low), bits(high), area.to_bits())) {
                continue;
            }
            bounds.add(low);
            bounds.add(high);
            match owner {
                Some((body, faces)) => {
                    let known = owned
                        .entry(body)
                        .or_default()
                        .entry(faces.as_slice())
                        .or_default();
                    *known = area.max(*known);
                }
                None => {
                    unowned += area;
                    if !touches {
                        apart += area;
                    }
                }
            }
        }
        // A mesh of a whole body beside meshes of its faces would count the faces twice.
        if owned
            .values()
            .any(|meshes| meshes.len() > 1 && meshes.keys().any(|faces| faces.len() != 1))
        {
            return None;
        }
        let area = unowned + owned.values().flat_map(HashMap::values).sum::<f64>();
        let (low, high) = bounds.0?;
        if !corners.in_place(low, high) || !area.is_finite() {
            return None;
        }
        Some(Self {
            size: sides(low, high)?,
            area,
            corners: corners.size,
            apart,
        })
    }
}

impl Model {
    /// The size and area of the part's display mesh, when it can be compared with the part: as
    /// measured before the mesh was released, else of the mesh the model still holds.
    pub fn display_preview(&self) -> Option<Preview> {
        self.preview.or_else(|| Preview::of(self))
    }

    /// Keeps the measures of a mesh that is about to be released.
    pub(crate) fn keep_preview(&mut self, report: &Report) {
        // The meshes are released more than once on the way; only the first time has any.
        if self.ir.model.tessellations.is_empty() {
            return;
        }
        let comparable = !report.losses().iter().any(|loss| {
            loss.code
                .as_deref()
                .is_some_and(|code| NOT_COMPARABLE.contains(&code))
        });
        self.preview = comparable.then(|| Preview::of(self)).flatten();
    }
}

/// The plane of a flat face.
struct Plane {
    origin: [f64; 3],
    normal: [f64; 3],
}

impl Plane {
    /// Whether `at` is farther from the plane than a mesh vertex can be.
    fn is_off(&self, at: [f64; 3]) -> bool {
        let height: f64 = at
            .iter()
            .zip(self.origin)
            .zip(self.normal)
            .map(|((at, origin), normal)| (at - origin) * normal)
            .sum();
        height.abs() > PREVIEW_CORNER_MM
    }
}

/// The planes of the flat faces that were read.
fn planes(model: &Model) -> HashMap<&FaceId, Plane> {
    let geometry = &model.ir.geometry;
    let surfaces: HashMap<_, _> = geometry
        .surfaces
        .iter()
        .filter_map(|surface| match surface.geometry.solved()? {
            SolvedSurfaceGeometry::Plane(plane) => Some((&surface.id, plane)),
            _ => None,
        })
        .collect();
    geometry
        .faces
        .iter()
        .filter_map(|face| {
            let plane = surfaces.get(&face.surface)?;
            let origin = plane.origin().get();
            let normal = *plane.frame().axis().as_raw();
            Some((
                &face.id,
                Plane {
                    origin: [origin.x, origin.y, origin.z],
                    normal: [normal.x, normal.y, normal.z],
                },
            ))
        })
        .collect()
}

/// The box around points added one by one.
#[derive(Clone, Copy, Default)]
struct Bounds(Option<([f64; 3], [f64; 3])>);

impl Bounds {
    fn add(&mut self, at: [f64; 3]) {
        let (low, high) = self.0.get_or_insert((at, at));
        for ((low, high), at) in low.iter_mut().zip(high).zip(at) {
            *low = low.min(at);
            *high = high.max(at);
        }
    }
}

fn sides(low: [f64; 3], high: [f64; 3]) -> Option<[f64; 3]> {
    let size = [high[0] - low[0], high[1] - low[1], high[2] - low[2]];
    size.iter().all(|side| side.is_finite()).then_some(size)
}

/// The area of a mesh; `None` when a triangle names a vertex that is not there.
fn area(vertices: &[[f64; 3]], triangles: &[[u32; 3]]) -> Option<f64> {
    let mut total = 0.0;
    for triangle in triangles {
        let at = |index: u32| vertices.get(usize::try_from(index).ok()?).copied();
        let (a, b, c) = (at(triangle[0])?, at(triangle[1])?, at(triangle[2])?);
        let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let cross = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        total += 0.5 * cross.iter().map(|side| side * side).sum::<f64>().sqrt();
    }
    Some(total)
}

/// The corners of the bodies that were read, and which of them the mesh goes through.
struct Corners {
    low: [f64; 3],
    high: [f64; 3],
    size: [f64; 3],
    sampled: Vec<[f64; 3]>,
    met: Vec<bool>,
    /// The sampled corners that a point in each cell can meet.
    cells: HashMap<[i64; 3], Vec<usize>>,
}

/// The side of a cell: a corner's reach on both sides.
const CELL_MM: f64 = 2.0 * PREVIEW_CORNER_MM;

impl Corners {
    fn new(corners: impl Iterator<Item = [f64; 3]>) -> Option<Self> {
        let all: Vec<_> = corners.collect();
        let mut bounds = Bounds::default();
        for corner in &all {
            bounds.add(*corner);
        }
        let (low, high) = bounds.0?;
        let step = all.len().div_ceil(MAX_CORNERS).max(1);
        let sampled: Vec<_> = all.into_iter().step_by(step).collect();
        let mut cells: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
        for (index, corner) in sampled.iter().enumerate() {
            // The two cells along each axis that the corner reaches into.
            let first = corner.map(|at| (at / CELL_MM - 0.5).floor() as i64);
            for step in 0..8_i64 {
                let cell = [
                    first[0].saturating_add(step & 1),
                    first[1].saturating_add((step >> 1) & 1),
                    first[2].saturating_add((step >> 2) & 1),
                ];
                cells.entry(cell).or_default().push(index);
            }
        }
        Some(Self {
            low,
            high,
            size: sides(low, high)?,
            met: vec![false; sampled.len()],
            sampled,
            cells,
        })
    }

    /// Marks the corners at `vertex`, and says whether there are any.
    fn meet(&mut self, vertex: [f64; 3]) -> bool {
        let cell = vertex.map(|at| (at / CELL_MM).floor() as i64);
        let mut any = false;
        for index in self.cells.get(&cell).into_iter().flatten() {
            let (Some(corner), Some(met)) = (self.sampled.get(*index), self.met.get_mut(*index))
            else {
                continue;
            };
            if corner
                .iter()
                .zip(vertex)
                .all(|(corner, at)| (corner - at).abs() <= PREVIEW_CORNER_MM)
            {
                *met = true;
                any = true;
            }
        }
        any
    }

    /// Whether the mesh, in the box from `low` to `high`, shows the bodies where they are: it
    /// goes through most of their corners, and none is outside it. The start of a full circle
    /// is a corner that a mesh may step over.
    fn in_place(&self, low: [f64; 3], high: [f64; 3]) -> bool {
        let met = self.met.iter().filter(|met| **met).count();
        met > self.met.len() / 2
            && self
                .low
                .iter()
                .zip(low)
                .all(|(corner, mesh)| *corner >= mesh - PREVIEW_CORNER_MM)
            && self
                .high
                .iter()
                .zip(high)
                .all(|(corner, mesh)| *corner <= mesh + PREVIEW_CORNER_MM)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh};
    use std::path::Path;

    fn cube() -> Model {
        let mut model = crate::read(
            crate::Format::SolidWorksPart,
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/solidworks_cube.sldprt"),
            &mut Report::default(),
        )
        .unwrap();
        model.preview = None;
        model.ir.model.tessellations.clear();
        model
    }

    /// The box around the cube, from its corners.
    fn extent(model: &Model) -> ([f64; 3], [f64; 3]) {
        let mut bounds = Bounds::default();
        for point in &model.ir.geometry.points {
            let at = point.position().get();
            bounds.add([at.x, at.y, at.z]);
        }
        bounds.0.unwrap()
    }

    /// A closed box as a display mesh that names no body, its corners moved by `place`.
    fn show(
        model: &mut Model,
        key: &str,
        (low, high): ([f64; 3], [f64; 3]),
        place: impl Fn([f64; 3]) -> [f64; 3],
    ) {
        let vertices = (0..8)
            .map(|corner| {
                let pick = |axis: usize| {
                    if (corner >> axis) & 1 == 0 {
                        low[axis]
                    } else {
                        high[axis]
                    }
                };
                let [x, y, z] = place([pick(0), pick(1), pick(2)]);
                Point3::new(x, y, z)
            })
            .collect();
        let quads = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let triangles = quads
            .iter()
            .flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
            .collect();
        let definition = model.ir.model.product_definitions[0].id.clone();
        model.ir.model.tessellations.push(
            Tessellation::new(
                format!("synthetic:display:tessellation#{key}")
                    .as_str()
                    .try_into()
                    .unwrap(),
                TessellationMesh::List {
                    vertices,
                    triangles,
                },
                Vec::new(),
            )
            .unwrap()
            .with_of(Meshed::Display { definition }),
        );
    }

    fn close(found: f64, expected: f64) {
        assert!(
            (found - expected).abs() <= 1e-9 * expected.abs().max(1.0),
            "{found} is not {expected}"
        );
    }

    fn surface(side: f64) -> f64 {
        6.0 * side * side
    }

    #[test]
    fn the_mesh_of_a_part_gives_its_size_and_area() {
        let mut model = cube();
        assert_eq!(Preview::of(&model), None);
        let (low, high) = extent(&model);
        let side = high[0] - low[0];
        show(&mut model, "part", (low, high), |at| at);
        let found = Preview::of(&model).unwrap();
        assert_eq!(found.size, found.corners);
        close(found.area, surface(side));
        assert_eq!(found.apart, 0.0);

        // The same mesh stored twice is one mesh.
        show(&mut model, "repeat", (low, high), |at| at);
        close(Preview::of(&model).unwrap().area, surface(side));

        // A body inside that was not read adds area, but no size.
        let inner = (
            low.map(|at| at + side * 0.25),
            high.map(|at| at - side * 0.25),
        );
        show(&mut model, "inner", inner, |at| at);
        let found = Preview::of(&model).unwrap();
        assert_eq!(found.size, found.corners);
        close(found.area, surface(side) + surface(side * 0.5));
        close(found.apart, surface(side * 0.5));

        // One beside it adds size too.
        let beside = |at: [f64; 3]| [at[0] + side * 3.0, at[1], at[2]];
        show(&mut model, "beside", (low, high), beside);
        close(Preview::of(&model).unwrap().size[0], side * 4.0);
    }

    #[test]
    fn releasing_the_mesh_keeps_its_measures() {
        let mut model = cube();
        let extent = extent(&model);
        show(&mut model, "part", extent, |at| at);
        let expected = Preview::of(&model);
        assert!(expected.is_some());
        let mut report = Report::default();
        crate::assembly::release_solidworks_display(&mut model, &mut report);
        assert!(model.ir.model.tessellations.is_empty());
        assert_eq!(model.display_preview(), expected);
        // Released again on the way through an assembly.
        crate::assembly::release_solidworks_display(&mut model, &mut report);
        assert_eq!(model.display_preview(), expected);
    }

    #[test]
    fn a_mesh_that_may_show_something_else_is_not_used() {
        let shown = |place: &dyn Fn([f64; 3]) -> [f64; 3]| {
            let mut model = cube();
            let extent = extent(&model);
            show(&mut model, "part", extent, place);
            model
        };
        let (low, high) = extent(&cube());
        let side = high[0] - low[0];
        let middle = [0, 1, 2].map(|axis| (low[axis] + high[axis]) * 0.5);
        // Turned by 45 degrees about its own middle: the box is larger, the part is the same.
        let turned = shown(&|at| {
            let (x, y) = (at[0] - middle[0], at[1] - middle[1]);
            let turn = std::f64::consts::FRAC_1_SQRT_2;
            [
                middle[0] + (x - y) * turn,
                middle[1] + (x + y) * turn,
                at[2],
            ]
        });
        assert_eq!(Preview::of(&turned), None);
        // Moved, so that some corners are outside.
        let moved = shown(&|at| [at[0] + side, at[1], at[2]]);
        assert_eq!(Preview::of(&moved), None);

        let whole = shown(&|at| at);
        assert!(Preview::of(&whole).is_some());
        let mut hidden = whole.clone();
        hidden.ir.geometry.bodies[0].visible = Some(false);
        assert_eq!(Preview::of(&hidden), None);
        let mut surface = whole.clone();
        surface.ir.geometry.bodies[0].kind = BodyKind::Sheet;
        assert_eq!(Preview::of(&surface), None);
        let mut placed = whole.clone();
        placed.ir.geometry.bodies[0].transform = cadmpeg_ir::transform::Transform::affine([
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]);
        assert!(placed.ir.geometry.bodies[0].transform.is_some());
        assert_eq!(Preview::of(&placed), None);
        // A mesh that is a body of its own shows no solid.
        let mut own = whole.clone();
        let definition = own.ir.model.product_definitions[0].id.clone();
        own.ir.model.tessellations[0].of = Meshed::definition(definition);
        assert_eq!(Preview::of(&own), None);
    }

    #[test]
    fn a_doubt_about_the_configuration_drops_the_mesh() {
        for code in NOT_COMPARABLE {
            let mut model = cube();
            let extent = extent(&model);
            show(&mut model, "part", extent, |at| at);
            let mut report = Report::default();
            report.push_coded(crate::Severity::Info, "configurations", code, "synthetic");
            model.keep_preview(&report);
            assert_eq!(model.preview, None, "{code}");
        }
    }

    /// Adds a mesh of the first face: the box flattened onto its plane, `off` away from it.
    fn show_face(model: &mut Model, key: &str, extent: ([f64; 3], [f64; 3]), off: f64) {
        let body = model.ir.geometry.bodies[0].id.clone();
        let face = model.ir.geometry.faces[0].id.clone();
        let Plane { origin, normal } = planes(model).remove(&face).unwrap();
        show(model, key, extent, |at| {
            let height: f64 = (0..3)
                .map(|axis| (at[axis] - origin[axis]) * normal[axis])
                .sum();
            [0, 1, 2].map(|axis| at[axis] - (height - off) * normal[axis])
        });
        model.ir.model.tessellations.last_mut().unwrap().of = Meshed::Body {
            body,
            faces: vec![face],
        };
    }

    #[test]
    fn a_face_drawn_twice_counts_once() {
        let mut model = cube();
        let (low, high) = extent(&model);
        let side = high[0] - low[0];
        show(&mut model, "part", (low, high), |at| at);
        show_face(&mut model, "face", (low, high), 0.0);
        let inner = (
            low.map(|at| at + side * 0.25),
            high.map(|at| at - side * 0.25),
        );
        show_face(&mut model, "again", inner, 0.0);
        // The flattened box covers the face twice, from its top and its bottom.
        close(
            Preview::of(&model).unwrap().area,
            surface(side) + 2.0 * side * side,
        );
        // One mesh for the whole body and one for a face of it can't be added up.
        let body = model.ir.geometry.bodies[0].id.clone();
        model.ir.model.tessellations[0].of = Meshed::Body {
            body,
            faces: Vec::new(),
        };
        assert_eq!(Preview::of(&model), None);
    }

    #[test]
    fn a_mesh_older_than_its_face_is_not_used() {
        let shown = |off: f64| {
            let mut model = cube();
            let extent = extent(&model);
            show(&mut model, "part", extent, |at| at);
            show_face(&mut model, "face", extent, off);
            Preview::of(&model)
        };
        assert!(shown(0.0).is_some());
        assert!(shown(PREVIEW_CORNER_MM * 0.5).is_some());
        let (low, high) = extent(&cube());
        let quarter = (high[0] - low[0]) * 0.25;
        assert_eq!(shown(quarter), None);
        assert_eq!(shown(-quarter), None);
    }
}
