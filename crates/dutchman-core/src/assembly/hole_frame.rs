//! What the walls a hole left say of the sketch whose points it was drilled at.
//!
//! The stored state after the hole holds the body in its own coordinates. A new cylinder as wide
//! as the bore shows the line a point of the sketch was on. It doesn't show how far along that line
//! the point was: that takes the edge where the bore starts, or the bottom of a blind hole at
//! the stated depth. Neither shows how the sketch was turned about the axis of a single bore.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::document::{Design, Topology};
use cadmpeg_ir::geometry::{SolvedCurveGeometry as Curve, SolvedSurfaceGeometry as Surface};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Body, Coedge, Edge, Face, Sense};
use cadmpeg_ir::transform::Transform;
use serde_json::Value;

use super::primitive_frame::{cross, dot, field, length, minus, parallel, unit, Vector, NEAR};
use super::profile_frame::{amount, moved, turned};
use crate::placement::Placement3x4;

/// The most faces a body can have for a hole in it to be read.
const MAX_FACES: usize = 20_000;

/// The most walls a hole can have left.
const MAX_WALLS: usize = 2_000;

/// What shows how far along its axis a hole starts.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Along {
    /// The edge where the bore starts, at the sketch's plane. A sketch above the body drills the
    /// same bore, so this shows a place for the hole and not for other steps.
    Start,
    /// A bottom of its own, this far from the sketch's plane, and with `start` that edge as well.
    Bottom { depth: f64, start: bool },
    /// Nothing that is known.
    Open,
}

/// A circular edge of a wall, square to its axis.
struct Rim {
    center: Vector,
    /// Whether a bottom the hole made lies on its other side.
    bottom: bool,
}

/// A cylinder the hole made, as wide as its bore.
struct Wall {
    origin: Vector,
    axis: Vector,
    /// Its circular edges. `None` when it has an edge of another shape or one that isn't known.
    rims: Option<Vec<Rim>>,
}

/// The bores of one hole as its sketch and the hole state them, and the walls it left.
pub(super) struct Bores {
    /// Where it is drilled, in the coordinates the sketch states.
    points: Vec<Vector>,
    /// The normal of the sketch.
    normal: Vector,
    radius: f64,
    /// The direction the hole states, in the coordinates of the body.
    direction: Option<Vector>,
    along: Along,
    walls: Vec<Wall>,
}

impl Bores {
    /// The bores of `hole` at `points` of `sketch`, a plane with the normal `normal`, and the walls
    /// that `body` has in `records`, right after the step, and didn't have in `before`.
    pub fn of(
        hole: &Value,
        design: &Design,
        (sketch, normal, points): (&str, Vector, Vec<Vector>),
        body: &str,
        (before, records): (&Topology, &Topology),
    ) -> Option<Self> {
        let radius = amount(hole.pointer("/shape/diameter")?, design)? / 2.0;
        if !radius.is_finite() || radius <= NEAR {
            return None;
        }
        let direction = hole
            .get("direction")
            .filter(|stated| {
                stated
                    .get("resolved_in")
                    .and_then(Value::as_object)
                    .is_none_or(serde_json::Map::is_empty)
            })
            .and_then(|stated| unit(field(stated, "resolved")?));
        Some(Self {
            points,
            normal,
            radius,
            direction,
            along: along(hole, design, sketch),
            walls: walls(body, before, records, radius)?,
        })
    }

    /// Each point, moved by `by`, with the walls about it. `None` when one of them has no wall, and
    /// when the sketch then isn't square to the direction the hole states.
    ///
    /// The walls are parallel to the sketch's normal, so two points apart never share one.
    fn standing(&self, by: &Placement3x4) -> Option<Vec<(Vector, Vec<&Wall>)>> {
        let normal = unit(turned(self.normal, by))?;
        if self
            .direction
            .is_some_and(|direction| !parallel(direction, normal))
        {
            return None;
        }
        self.points
            .iter()
            .map(|point| {
                let at = moved(*point, by);
                let about: Vec<&Wall> = self
                    .walls
                    .iter()
                    .filter(|wall| {
                        parallel(wall.axis, normal)
                            && length(cross(minus(at, wall.origin), wall.axis)) <= NEAR
                    })
                    .collect();
                (!about.is_empty()).then_some((at, about))
            })
            .collect()
    }

    /// Whether a wall stands about each of the points, moved by `by`. How far along the walls the
    /// sketch was stays open.
    pub fn fit(&self, by: &Placement3x4) -> bool {
        self.standing(by).is_some()
    }

    /// Whether the walls also start, or end at a bottom, where the hole does with its sketch moved by
    /// `by`. Every bore is then where the hole states it.
    pub fn prove(&self, by: &Placement3x4) -> bool {
        let (Some(direction), Some(standing)) = (self.direction, self.standing(by)) else {
            return false;
        };
        standing.iter().all(|(at, about)| {
            // How deep each circular edge lies, and whether it is that of a bottom.
            let mut rims: Vec<(f64, bool)> = Vec::new();
            for wall in about {
                let Some(held) = &wall.rims else {
                    return false;
                };
                rims.extend(
                    held.iter()
                        .map(|rim| (dot(minus(rim.center, *at), direction), rim.bottom)),
                );
            }
            let first = rims.iter().map(|(depth, _)| *depth).reduce(f64::min);
            let last = rims.iter().map(|(depth, _)| *depth).reduce(f64::max);
            let (Some(first), Some(last)) = (first, last) else {
                return false;
            };
            let starts = first.abs() <= NEAR;
            match self.along {
                Along::Start => starts,
                Along::Bottom { depth, start } => {
                    (last - depth).abs() <= NEAR
                        && rims
                            .iter()
                            .any(|(at, bottom)| *bottom && (at - last).abs() <= NEAR)
                        && (starts || !start)
                }
                Along::Open => false,
            }
        })
    }

    /// Whether bores that [`Self::prove`] a place show it for other steps on the sketch too. The
    /// sketch can turn about the axis of a single bore, so that takes two beside each other. And
    /// it takes a bottom at a depth counted from the sketch's plane: without one, the walls start
    /// where the body does, also when the sketch lay above it.
    pub fn hold_the_sketch(&self) -> bool {
        if !matches!(self.along, Along::Bottom { start: false, .. }) {
            return false;
        }
        let Some(first) = self.points.first() else {
            return false;
        };
        self.points
            .iter()
            .any(|point| length(cross(minus(*point, *first), self.normal)) > self.radius)
    }

    /// Bores of 4 mm at `points` of the plane z = 0, drilled down through a body. Each wall is given
    /// by a point of its axis and the heights it starts and ends at.
    #[cfg(test)]
    pub fn down(points: &[Vector], walls: &[(Vector, [f64; 2])]) -> Self {
        let walls = walls.iter().map(|(origin, heights)| {
            let [x, y, _] = *origin;
            let rims = heights.iter().map(|z| Rim {
                center: [x, y, *z],
                bottom: false,
            });
            Wall {
                origin: *origin,
                axis: [0.0, 0.0, 1.0],
                rims: Some(rims.collect()),
            }
        });
        Self {
            points: points.to_vec(),
            normal: [0.0, 0.0, 1.0],
            radius: 2.0,
            direction: Some([0.0, 0.0, -1.0]),
            along: Along::Start,
            walls: walls.collect(),
        }
    }
}

/// What shows how far along its axis the bore of `hole`, at points of `sketch`, starts.
fn along(hole: &Value, design: &Design, sketch: &str) -> Along {
    let kind = |path: &str| hole.pointer(path).and_then(Value::as_str);
    let stated = |path: &str| hole.pointer(path).is_some_and(|value| !value.is_null());
    let head = kind("/shape/head/kind");
    // A recess or a chamfer takes the edge at the sketch's plane away from the bore.
    let plain = head == Some("plain") && !stated("/shape/near_chamfer");
    match kind("/extent/kind") {
        Some("amount") => {
            let depth = hole
                .pointer("/extent/value")
                .and_then(|stated| amount(stated, design))
                .filter(|depth| depth.is_finite() && *depth > NEAR);
            // From the floor of a spotface or to the tip of the drill, the depth isn't the one
            // from the sketch to the end of the wall.
            let to_the_wall = matches!(head, Some("plain" | "counterbore" | "countersink"))
                && !stated("/shape/far_chamfer")
                && kind("/shape/bottom/value/depth_to") != Some("tip");
            // The depth counts from the face the hole starts on, which can be another plane.
            let start = hole.get("start").is_some_and(|start| {
                let mut named = Vec::new();
                super::strings(start, &mut named);
                !start.is_null() && !named.contains(&sketch)
            });
            match depth {
                Some(depth) if to_the_wall && (plain || !start) => Along::Bottom { depth, start },
                _ => Along::Open,
            }
        }
        Some("through_all" | "next" | "last" | "to_geometry" | "to_plane" | "to_point")
            if plain =>
        {
            Along::Start
        }
        _ => Along::Open,
    }
}

fn point(Point3 { x, y, z }: Point3) -> Vector {
    [x, y, z]
}

fn direction(Vector3 { x, y, z }: Vector3) -> Option<Vector> {
    unit([x, y, z])
}

/// Whether the faces of `body` are where its records state them.
fn unmoved(body: &Body) -> bool {
    body.transform
        .is_none_or(|placed| placed == Transform::identity())
}

/// The faces of the body `id`.
fn faces<'a>(id: &str, records: &'a Topology) -> Vec<&'a Face> {
    let regions: BTreeSet<&str> = records
        .regions
        .iter()
        .filter(|region| region.body.as_str() == id)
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
        .filter(|face| shells.contains(face.shell.as_str()))
        .collect()
}

/// The solved surfaces of `records` by their ids.
fn surfaces(records: &Topology) -> HashMap<&str, &Surface> {
    records
        .surfaces
        .iter()
        .filter_map(|surface| Some((surface.id.as_str(), surface.geometry.solved()?)))
        .collect()
}

/// The cylinders with `radius` that `body` has in `records` and not in `before`. A step can give a
/// face that was there a new id, so a wall only counts where the body had none on the same axis and
/// as wide. `None` when a new face isn't solved, and when the body is placed away from its
/// own records.
fn walls(body: &str, before: &Topology, records: &Topology, radius: f64) -> Option<Vec<Wall>> {
    fn held<'a>(body: &str, records: &'a Topology) -> Option<&'a Body> {
        records.bodies.iter().find(|row| row.id.as_str() == body)
    }
    if !held(body, records).is_some_and(unmoved) {
        return None;
    }
    let old: BTreeSet<&str> = before.faces.iter().map(|face| face.id.as_str()).collect();
    let made: Vec<&Face> = faces(body, records)
        .into_iter()
        .filter(|face| !old.contains(face.id.as_str()))
        .collect();
    if made.len() > MAX_FACES {
        return None;
    }
    // A body the state before doesn't name can be any of those it holds.
    let earlier: Vec<&Face> = match held(body, before) {
        Some(row) if unmoved(row) => faces(body, before),
        Some(_) => return None,
        None => before.faces.iter().collect(),
    };
    let solved = surfaces(before);
    let earlier: Vec<&Surface> = earlier
        .into_iter()
        .filter_map(|face| solved.get(face.surface.as_str()).copied())
        .filter(|surface| match surface {
            Surface::Cylinder(wall) => (wall.radius().get() - radius).abs() <= NEAR,
            Surface::Cone(_) => true,
            _ => false,
        })
        .collect();
    let solved = surfaces(records);
    let mut found: Vec<(&Face, Vector, Vector)> = Vec::new();
    let mut flat: BTreeMap<&str, Vector> = BTreeMap::new();
    let mut round: BTreeMap<&str, (Vector, Vector)> = BTreeMap::new();
    for face in made {
        let surface = *solved.get(face.surface.as_str())?;
        match surface {
            Surface::Cylinder(wall) if (wall.radius().get() - radius).abs() <= NEAR => {
                let origin = point(wall.origin().get());
                let axis = direction(*wall.frame().axis().as_raw())?;
                let was = earlier.iter().any(|surface| {
                    matches!(surface, Surface::Cylinder(other)
                        if direction(*other.frame().axis().as_raw())
                            .is_some_and(|other| parallel(other, axis))
                            && length(cross(minus(point(other.origin().get()), origin), axis))
                                <= NEAR)
                });
                if was {
                    continue;
                }
                if found.len() >= MAX_WALLS {
                    return None;
                }
                found.push((face, origin, axis));
            }
            Surface::Plane(plane) => {
                let normal = direction(*plane.frame().axis().as_raw())?;
                let out = match face.sense {
                    Sense::Reversed => normal.map(|n| -n),
                    Sense::Forward => normal,
                };
                flat.insert(face.id.as_str(), out);
            }
            Surface::Cone(cone) if !earlier.contains(&surface) => {
                round.insert(
                    face.id.as_str(),
                    (
                        point(cone.origin().get()),
                        direction(*cone.frame().axis().as_raw())?,
                    ),
                );
            }
            _ => {}
        }
    }
    let edges = Edges::of(records);
    Some(
        found
            .into_iter()
            .map(|(face, origin, axis)| {
                let on_axis = |at: Vector| length(cross(minus(at, origin), axis)) <= NEAR;
                let rims = edges.circles(face).and_then(|circles| {
                    let centers: Vec<Vector> = circles.iter().map(|(_, at, ..)| *at).collect();
                    circles
                        .into_iter()
                        .map(|(edge, center, up, size)| {
                            if !on_axis(center)
                                || !parallel(up, axis)
                                || (size - radius).abs() > NEAR
                            {
                                return None;
                            }
                            // A bottom looks back into the bore. The face where a bore leaves the
                            // body looks away from it.
                            let back = centers
                                .iter()
                                .map(|other| minus(*other, center))
                                .find(|back| length(*back) > NEAR);
                            let bottom = edges.beside(edge).any(|id| {
                                flat.get(id).is_some_and(|out| {
                                    parallel(*out, axis)
                                        && back.is_some_and(|back| dot(*out, back) > 0.0)
                                }) || round.get(id).is_some_and(|(apex, way)| {
                                    on_axis(*apex) && parallel(*way, axis)
                                })
                            });
                            Some(Rim { center, bottom })
                        })
                        .collect::<Option<Vec<Rim>>>()
                });
                Wall { origin, axis, rims }
            })
            .collect(),
    )
}

/// The edges of a state by what uses them.
struct Edges<'a> {
    curves: HashMap<&'a str, &'a Curve>,
    edges: HashMap<&'a str, &'a Edge>,
    /// The coedges of each loop.
    rings: HashMap<&'a str, Vec<&'a Coedge>>,
    /// The faces on each edge.
    faces: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> Edges<'a> {
    fn of(records: &'a Topology) -> Self {
        let owners: HashMap<&str, &str> = records
            .loops
            .iter()
            .map(|ring| (ring.id.as_str(), ring.face.as_str()))
            .collect();
        let mut rings: HashMap<&str, Vec<&Coedge>> = HashMap::new();
        let mut faces: HashMap<&str, Vec<&str>> = HashMap::new();
        for coedge in &records.coedges {
            let ring = coedge.owner_loop.as_str();
            rings.entry(ring).or_default().push(coedge);
            if let Some(face) = owners.get(ring) {
                faces.entry(coedge.edge.as_str()).or_default().push(*face);
            }
        }
        Self {
            curves: records
                .curves
                .iter()
                .filter_map(|curve| Some((curve.id.as_str(), curve.geometry.solved()?)))
                .collect(),
            edges: records
                .edges
                .iter()
                .map(|edge| (edge.id.as_str(), edge))
                .collect(),
            rings,
            faces,
        }
    }

    /// The circles that bound `face`, each with its edge, center, axis and radius. Straight edges,
    /// as of a seam, are left out. `None` when another curve bounds the face, when one isn't known,
    /// and when there is no circle.
    fn circles(&self, face: &Face) -> Option<Vec<(&'a str, Vector, Vector, f64)>> {
        let mut found = Vec::new();
        for ring in face.loops.boundary()?.iter() {
            for coedge in self.rings.get(ring.as_str())? {
                if coedge.use_curve.is_some() {
                    return None;
                }
                let edge = self.edges.get(coedge.edge.as_str())?;
                match *self.curves.get(edge.curve()?.as_str())? {
                    Curve::Line(_) => {}
                    Curve::Circle(circle) => found.push((
                        coedge.edge.as_str(),
                        point(circle.center().get()),
                        direction(*circle.frame().axis().as_raw())?,
                        circle.radius().get(),
                    )),
                    _ => return None,
                }
            }
        }
        (!found.is_empty()).then_some(found)
    }

    /// The faces on `edge`.
    fn beside(&self, edge: &str) -> impl Iterator<Item = &'a str> + '_ {
        self.faces.get(edge).into_iter().flatten().copied()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::json;

    use super::super::profile_frame::Evidence;
    use super::*;
    use crate::design_history::tests::xyz;
    use crate::placement::IDENTITY;

    const UP: Vector = [0.0, 0.0, 1.0];

    /// Turns the face with the `n`th surface of the cube in `records` into the wall of a 4 mm bore
    /// about the line through `at` along `axis`. With `heights`, two of its edges are circles about
    /// the point of that line at those heights, and a flat face at the second looks up. Returns the
    /// surface of that face.
    pub fn bore(
        records: &mut Value,
        n: usize,
        (at, axis): (Vector, Vector),
        heights: Option<[f64; 2]>,
    ) -> Value {
        fn rows(records: &Value, arena: &str, key: &str, id: &Value) -> Vec<Value> {
            let rows = records[arena].as_array().unwrap().iter();
            rows.filter(|row| row[key] == *id).cloned().collect()
        }
        fn set(records: &mut Value, arena: &str, id: &Value, geometry: Value) {
            let mut rows = records[arena].as_array_mut().unwrap().iter_mut();
            let row = rows.find(|row| row["id"] == *id).unwrap();
            row["geometry"] = json!({"kind": "solved", "value": geometry});
        }
        let [x, y, z] = axis;
        let across = xyz([y, z, x]);
        let surface = records["surfaces"][n]["id"].clone();
        let round = json!({"kind": "cylinder", "origin": xyz(at), "axis": xyz(axis),
            "ref_direction": across, "radius": 2.0});
        set(records, "surfaces", &surface, round);
        let Some(heights) = heights else {
            return Value::Null;
        };
        let wall = rows(records, "faces", "surface", &surface)[0]["id"].clone();
        let ring = rows(records, "loops", "face", &wall)[0]["id"].clone();
        let sides = rows(records, "coedges", "owner_loop", &ring);
        for (side, height) in sides.iter().zip(heights) {
            let edge = rows(records, "edges", "id", &side["edge"])[0].clone();
            let circle = json!({"kind": "circle", "center": xyz([at[0], at[1], height]),
                "axis": xyz(axis), "ref_direction": across, "radius": 2.0});
            set(records, "curves", &edge["carrier"]["curve"], circle);
        }
        let other = rows(records, "coedges", "edge", &sides[1]["edge"])
            .into_iter()
            .find(|side| side["owner_loop"] != ring)
            .unwrap();
        let face = rows(records, "loops", "id", &other["owner_loop"])[0]["face"].clone();
        let bottom = rows(records, "faces", "id", &face)[0]["surface"].clone();
        set(records, "surfaces", &bottom, flat(heights[1], 1.0));
        bottom
    }

    /// The plane at `height` that looks up, or down for -1.
    fn flat(height: f64, up: f64) -> Value {
        json!({"kind": "plane", "origin": xyz([0.0, 0.0, height]),
            "normal": xyz([0.0, 0.0, up]), "u_axis": xyz([1.0, 0.0, 0.0])})
    }

    fn cube() -> Value {
        serde_json::to_value(&cadmpeg_ir::examples::unit_cube().unwrap().geometry).unwrap()
    }

    fn read(records: &Value) -> Topology {
        serde_json::from_value(records.clone()).unwrap()
    }

    fn blind() -> Value {
        json!({"kind": "amount", "value": {"kind": "literal", "value": 4.0}})
    }

    /// A hole of 4 mm drilled down.
    fn hole(extent: Value) -> Value {
        json!({"direction": {"inputs": [], "after": [], "resolved_in": {},
                "resolved": xyz([0.0, 0.0, -1.0])},
            "shape": {"kind": "bore", "diameter": {"kind": "literal", "value": 4.0},
                "head": {"kind": "plain"}},
            "extent": extent})
    }

    /// The bores of `hole` at `points` of the plane z = 0.
    fn bores(hole: &Value, points: &[Vector], before: &Value, after: &Value) -> Bores {
        let sketch = ("sketch", UP, points.to_vec());
        let states = (&read(before), &read(after));
        Bores::of(
            hole,
            &Design::default(),
            sketch,
            "synthetic:cube:body#0",
            states,
        )
        .unwrap()
    }

    fn nothing() -> Value {
        serde_json::to_value(Topology::default()).unwrap()
    }

    fn up(z: f64) -> Placement3x4 {
        let mut by = IDENTITY;
        by[2][3] = z;
        by
    }

    /// A point of the sketch.
    const POINT: Vector = [3.0, 4.0, 0.0];

    /// The cube with a bore about the point between two heights, and the surface of its bottom.
    fn bored(heights: [f64; 2]) -> (Value, Value) {
        let mut records = cube();
        let bottom = bore(&mut records, 0, ([3.0, 4.0, 9.0], UP), Some(heights));
        (records, bottom)
    }

    #[test]
    fn a_wall_alone_does_not_show_how_far_along_it_the_sketch_was() {
        let (records, bottom) = bored([10.0, 6.0]);
        let blind_hole = bores(&hole(blind()), &[POINT], &nothing(), &records);
        assert!(blind_hole.fit(&IDENTITY) && !blind_hole.prove(&IDENTITY));
        assert!(blind_hole.fit(&up(10.0)) && blind_hole.prove(&up(10.0)));
        let mut aside = up(10.0);
        aside[0][3] = 0.5;
        assert!(!blind_hole.fit(&aside) && !blind_hole.prove(&aside));
        // A hole that leaves the body 4 mm deep has no bottom there.
        let mut open = records.clone();
        let rows = open["surfaces"].as_array_mut().unwrap();
        let row = rows.iter_mut().find(|row| row["id"] == bottom).unwrap();
        row["geometry"]["value"] = flat(6.0, -1.0);
        let left = bores(&hole(blind()), &[POINT], &nothing(), &open);
        assert!(left.fit(&up(10.0)) && !left.prove(&up(10.0)));
        // No circles, so nothing shows where the wall starts or ends.
        let mut bare = cube();
        bore(&mut bare, 0, (POINT, UP), None);
        let bare = bores(&hole(blind()), &[POINT], &nothing(), &bare);
        assert!(bare.fit(&IDENTITY) && !bare.prove(&IDENTITY));
    }

    #[test]
    fn a_through_hole_starts_at_the_sketch_and_does_not_end_there() {
        let (records, _) = bored([10.0, 0.0]);
        let through = || json!({"kind": "through_all"});
        let found = bores(&hole(through()), &[POINT], &nothing(), &records);
        assert!(found.prove(&up(10.0)));
        // The sketch as drawn lies where the hole leaves the body.
        assert!(found.fit(&IDENTITY) && !found.prove(&IDENTITY));
        // Without its direction, or below a recess, the edge doesn't say that the bore starts there.
        let mut undirected = hole(through());
        undirected["direction"] = Value::Null;
        let mut recessed = hole(through());
        recessed["shape"]["head"] = json!({"kind": "counterbore", "value": {}});
        for hole in [undirected, recessed, hole(json!({"kind": "unread"}))] {
            let found = bores(&hole, &[POINT], &nothing(), &records);
            assert!(found.fit(&up(10.0)) && !found.prove(&up(10.0)), "{hole}");
        }
    }

    #[test]
    fn a_depth_from_another_face_or_to_the_tip_is_not_taken_from_the_sketch() {
        // 4 mm deep from z = 10, where the wall starts at 9.
        let (low, _) = bored([9.0, 6.0]);
        let (level, _) = bored([10.0, 6.0]);
        let mut elsewhere = hole(blind());
        elsewhere["start"] = json!({"picks": "another face"});
        let mut here = hole(blind());
        here["start"] = json!({"picks": "sketch"});
        let mut tip = hole(blind());
        tip["shape"]["bottom"] = json!({"kind": "drill_point", "value": {"depth_to": "tip"}});
        for (hole, records, proven) in [
            (&here, &low, true),
            (&elsewhere, &low, false),
            (&elsewhere, &level, true),
            (&tip, &level, false),
        ] {
            let found = bores(hole, &[POINT], &nothing(), records);
            assert_eq!(found.prove(&up(10.0)), proven, "{hole}");
        }
    }

    #[test]
    fn a_wall_that_was_there_under_another_id_does_not_count() {
        let (after, _) = bored([0.0, -4.0]);
        let renamed = after
            .to_string()
            .replace("synthetic:cube:face#back", "synthetic:cube:face#older");
        let before: Value = serde_json::from_str(&renamed).unwrap();
        assert_ne!(before, after);
        let found = bores(&hole(blind()), &[POINT], &before, &after);
        assert!(!found.fit(&IDENTITY));
        // The same with a narrower wall before, which the hole widened.
        let mut narrow = before;
        narrow["surfaces"][0]["geometry"]["value"]["radius"] = json!(1.5);
        let found = bores(&hole(blind()), &[POINT], &narrow, &after);
        assert!(found.fit(&IDENTITY));
        // A face that kept its id isn't new.
        let found = bores(&hole(blind()), &[POINT], &after, &after);
        assert!(!found.fit(&IDENTITY));
    }

    #[test]
    fn a_wall_has_to_stand_along_the_hole() {
        // One wall lies in the sketch's plane, along a line through both points.
        let mut lying = cube();
        bore(&mut lying, 0, ([0.0, 4.0, 0.0], [1.0, 0.0, 0.0]), None);
        let two = [POINT, [7.0, 4.0, 0.0]];
        assert!(!bores(&hole(blind()), &two, &nothing(), &lying).fit(&IDENTITY));
        // An upright wall stands about one of the two points.
        let (records, _) = bored([0.0, -4.0]);
        assert!(!bores(&hole(blind()), &two, &nothing(), &records).fit(&IDENTITY));
        // The hole states another direction than the wall has.
        let mut slanted = hole(blind());
        slanted["direction"]["resolved"] = xyz([1.0, 0.0, 0.0]);
        assert!(!bores(&slanted, &[POINT], &nothing(), &records).fit(&IDENTITY));
    }

    #[test]
    fn a_step_settles_a_place_only_with_proof_along_the_hole() {
        let step = |points: &[Vector], start: f64| {
            let walls: Vec<_> = points
                .iter()
                .map(|point| (*point, [start, start - 4.0]))
                .collect();
            Evidence::drilled("sketch", [0.0; 3], UP, Bores::down(points, &walls))
        };
        let low = step(&[POINT], 10.0);
        let level = step(&[POINT], 0.0);
        // The components are at one place now, or one of them has several places.
        for now in [Some(&IDENTITY), None] {
            assert!(low.fits(&IDENTITY) && !low.settles(&IDENTITY, now));
            assert!(level.settles(&IDENTITY, now));
        }
        // A quarter turn about the only bore leaves it where it is.
        let turn = [
            [0.0, -1.0, 0.0, 7.0],
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        assert!(level.proves(&turn) && !level.settles(&IDENTITY, Some(&turn)));
        let both = step(&[POINT, [8.0, 4.0, 0.0]], 0.0);
        assert!(!both.proves(&turn) && both.settles(&IDENTITY, Some(&turn)));
        // They are through holes, whose walls start where the body does.
        assert!(!both.vouches() && !level.vouches());
    }

    #[test]
    fn only_two_bottoms_at_a_depth_from_the_sketch_show_it_for_other_steps() {
        const BESIDE: Vector = [8.0, 4.0, 0.0];
        let mut records = cube();
        // Two faces of the cube that share no edge.
        for (face, [x, y, _]) in [(0, POINT), (2, BESIDE)] {
            bore(&mut records, face, ([x, y, 9.0], UP), Some([0.0, -4.0]));
        }
        let mut elsewhere = hole(blind());
        elsewhere["start"] = json!({"picks": "another face"});
        let through = hole(json!({"kind": "through_all"}));
        for (hole, points, vouches) in [
            (&hole(blind()), &[POINT, BESIDE][..], true),
            (&hole(blind()), &[POINT][..], false),
            (&elsewhere, &[POINT, BESIDE][..], false),
            (&through, &[POINT, BESIDE][..], false),
        ] {
            let found = bores(hole, points, &nothing(), &records);
            let step = Evidence::drilled("sketch", [0.0; 3], UP, found);
            assert!(step.settles(&IDENTITY, None), "{hole}");
            assert_eq!(step.vouches(), vouches, "{hole} {points:?}");
        }
    }
}
