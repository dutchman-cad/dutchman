//! The area of open surfaces with only flat faces, cylinders, and cones, which tells a merged
//! face from a lost one.
//!
//! SolidCraft shows neighboring faces as one, also where their surfaces differ by a little more
//! than our own count of mergeable faces allows. Merging keeps the area, and losing a face
//! doesn't. Only faces whose area follows from their edges are compared: flat ones with straight
//! edges and arcs, and cylinders and round cones that end in their own straight lines and in arcs
//! around the axis.

use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::analytic::{CircleCurve, ConeSurface, CylinderSurface};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Sense;

use super::{along, off_axis, parallel, sheet_shells, specks};
use crate::tolerances::{FACE_DIRECTION, FACE_POSITION_MM, STORED_AREA_RELATIVE};

/// The open surfaces of an opened design, when all their faces are flat, cylinders, or cones.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Opened {
    /// Their faces before SolidCraft merges any.
    pub held: u64,
    /// Their area, in square millimeters.
    pub area: f64,
}

/// The faces written as surface bodies.
#[derive(Clone, Copy, Debug)]
pub(super) struct Written {
    /// Their area, in square millimeters.
    area: f64,
    /// The area of the smallest one.
    smallest: f64,
    /// Whether one has an arc. SolidCraft's own area may then be less exact, so a difference alone
    /// doesn't say that a face is gone.
    round: bool,
}

/// What the area says of the faces that SolidCraft doesn't show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Area {
    /// All of it is there.
    Whole,
    /// All but less than the limit, which a tiny face may fit into.
    Close,
    /// At least one face is gone.
    Short,
    /// Too close to tell, or not comparable.
    Unknown,
}

impl Written {
    /// The same faces `times` over, together with those of `other`.
    pub(super) fn and(self, other: Self, times: usize) -> Self {
        Self {
            area: self.area + other.area * times as f64,
            smallest: self.smallest.min(other.smallest),
            round: self.round || other.round,
        }
    }

    #[cfg(test)]
    pub(super) fn area(self) -> f64 {
        self.area
    }

    #[cfg(test)]
    pub(super) fn smallest(self) -> f64 {
        self.smallest
    }

    /// No faces at all.
    pub(super) const NONE: Self = Self {
        area: 0.0,
        smallest: f64::INFINITY,
        round: false,
    };

    fn compare(self, opened: Opened) -> Area {
        let lacks = self.area - opened.area;
        let limit = STORED_AREA_RELATIVE * self.area;
        let half = self.smallest * 0.5;
        if lacks.abs() <= limit.min(half) {
            Area::Whole
        } else if lacks.abs() <= limit {
            Area::Close
        } else if lacks > limit && lacks >= half && !self.round {
            Area::Short
        } else {
            Area::Unknown
        }
    }
}

/// How many of the `faces` written are missing, by area and by the faces SolidCraft holds.
/// `merged` is how many it can merge at most, and `shown` is how many are missing by the faces it
/// shows, which is the answer where the area says nothing.
pub(super) fn missing(
    written: Option<Written>,
    opened: Option<Opened>,
    faces: u64,
    merged: u64,
    shown: u64,
) -> u64 {
    let (Some(written), Some(opened)) = (written, opened) else {
        return shown;
    };
    let fewer = faces.saturating_sub(opened.held);
    let unexplained = fewer.saturating_sub(merged);
    match written.compare(opened) {
        Area::Whole if unexplained == 0 => 0,
        // A face gone without its area missing would need another one in its place. All others
        // are held, so what SolidCraft shows as one isn't missing. This never clears a file.
        Area::Whole | Area::Close => shown.min(fewer.max(1)),
        Area::Short => unexplained.max(1),
        Area::Unknown => shown,
    }
}

/// The faces of the surface bodies that are written, without those `omitted`. `None` when the
/// area of one doesn't follow from its edges, or its edges can't be followed.
pub(super) fn written(geometry: &Topology, omitted: &HashSet<FaceId>) -> Option<Written> {
    let surfaces: HashMap<_, _> = geometry
        .surfaces
        .iter()
        .map(|row| (&row.id, &row.geometry))
        .collect();
    let curves: HashMap<_, _> = geometry
        .curves
        .iter()
        .map(|row| (&row.id, &row.geometry))
        .collect();
    let loops: HashMap<_, _> = geometry.loops.iter().map(|row| (&row.id, row)).collect();
    let coedges: HashMap<_, _> = geometry.coedges.iter().map(|row| (&row.id, row)).collect();
    let edges: HashMap<_, _> = geometry.edges.iter().map(|row| (&row.id, row)).collect();
    let vertices: HashMap<_, _> = geometry.vertices.iter().map(|row| (&row.id, row)).collect();
    let points: HashMap<_, _> = geometry.points.iter().map(|row| (&row.id, row)).collect();
    let shells = sheet_shells(geometry, &specks(geometry));
    let mut all = Written::NONE;
    for face in &geometry.faces {
        if !shells.contains(&face.shell) || omitted.contains(&face.id) {
            continue;
        }
        let mut rings = Vec::new();
        for id in face.loops.stated() {
            let mut ring = Vec::new();
            for coedge in loops.get(id)?.coedges() {
                let coedge = coedges.get(coedge)?;
                if coedge.use_curve.is_some() {
                    return None;
                }
                let edge = edges.get(&coedge.edge)?;
                let at = |vertex| -> Option<Point3> {
                    Some(points.get(&vertices.get(vertex)?.point)?.position().get())
                };
                let ends = match &edge.ends {
                    Some(ends) => Some((at(&ends.start)?, at(&ends.end)?)),
                    None => None,
                };
                let piece = match curves.get(edge.curve()?)?.solved()? {
                    SolvedCurveGeometry::Line(_) => Piece::line(ends?),
                    SolvedCurveGeometry::Circle(circle) => {
                        let closed = edge.ends.as_ref().is_none_or(|ends| ends.start == ends.end);
                        let range = edge.param_range().map(|range| range.get());
                        Piece::arc(circle, ends, closed, range)?
                    }
                    _ => return None,
                };
                ring.push(match coedge.sense {
                    Sense::Forward => piece,
                    Sense::Reversed => piece.reversed(),
                });
            }
            rings.push(ring);
        }
        let area = match surfaces.get(&face.surface)?.solved()? {
            SolvedSurfaceGeometry::Plane(_) => flat_area(&rings)?,
            SolvedSurfaceGeometry::Cylinder(cylinder) => Round::cylinder(cylinder).area(&rings)?,
            SolvedSurfaceGeometry::Cone(cone) => Round::cone(cone)?.area(&rings)?,
            _ => return None,
        };
        if !area.is_finite() || area <= 0.0 {
            return None;
        }
        all = all.and(
            Written {
                area,
                smallest: area,
                round: rings.iter().flatten().any(|piece| piece.turn.is_some()),
            },
            1,
        );
    }
    Some(all)
}

/// One edge of a face, in the direction the face follows it.
#[derive(Clone, Copy, Debug)]
struct Piece {
    start: [f64; 3],
    end: [f64; 3],
    /// The circle it runs along, when it isn't straight.
    turn: Option<Turn>,
}

/// An arc, by its circle and its angle around the axis, in radians. A negative one runs backward.
#[derive(Clone, Copy, Debug)]
struct Turn {
    center: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    angle: f64,
}

impl Piece {
    fn line((start, end): (Point3, Point3)) -> Self {
        Self {
            start: array(start),
            end: array(end),
            turn: None,
        }
    }

    /// The arc of `circle` between its `ends`, or all of it when it is `closed`. `None` when the
    /// stated `range` is of another angle, or the ends are too close to tell one from the other.
    fn arc(
        circle: &CircleCurve,
        ends: Option<(Point3, Point3)>,
        closed: bool,
        range: Option<[f64; 2]>,
    ) -> Option<Self> {
        let axis = circle.frame().axis().as_raw();
        let (center, axis) = (array(circle.center().get()), [axis.x, axis.y, axis.z]);
        // Without ends, any point will do: the sums over a full circle don't depend on it.
        let (start, end) = ends.map_or((center, center), |(start, end)| (array(start), array(end)));
        let angle = if closed {
            TAU
        } else {
            let (from, to) = (difference(start, center), difference(end, center));
            let angle = dot(axis, cross(from, to)).atan2(dot(from, to));
            if angle.abs() <= FACE_DIRECTION {
                return None;
            }
            angle.rem_euclid(TAU)
        };
        if range.is_some_and(|[from, to]| (to - from - angle).abs() > FACE_DIRECTION) {
            return None;
        }
        Some(Self {
            start,
            end,
            turn: Some(Turn {
                center,
                axis,
                radius: circle.radius().get(),
                angle,
            }),
        })
    }

    fn reversed(self) -> Self {
        Self {
            start: self.end,
            end: self.start,
            turn: self.turn.map(|turn| Turn {
                angle: -turn.angle,
                ..turn
            }),
        }
    }
}

/// The area of a flat face: the largest ring is the outline, and the others are holes in it.
fn flat_area(rings: &[Vec<Piece>]) -> Option<f64> {
    let (mut outline, mut all) = (0.0f64, 0.0f64);
    for ring in rings {
        let ring = ring_area(ring)?;
        outline = outline.max(ring);
        all += ring;
    }
    Some(2.0 * outline - all)
}

/// The area inside a flat ring, or `None` when its edges don't close.
fn ring_area(ring: &[Piece]) -> Option<f64> {
    let base = ring.first()?.start;
    let (mut open, mut twice) = ([0.0f64; 3], [0.0f64; 3]);
    for piece in ring {
        open = sum(open, difference(piece.end, piece.start));
        twice = sum(
            twice,
            cross(difference(piece.start, base), difference(piece.end, base)),
        );
        // What lies between an arc and its chord.
        if let Some(turn) = piece.turn {
            let more = turn.radius * turn.radius * (turn.angle - turn.angle.sin());
            twice = sum(twice, turn.axis.map(|part| part * more));
        }
    }
    (length(open) <= FACE_POSITION_MM).then(|| length(twice) * 0.5)
}

/// A cylinder or a round cone: what it takes to measure a face on it.
struct Round {
    origin: Point3,
    axis: Vector3,
    /// The radius at the origin.
    radius: f64,
    /// How the radius grows along the axis: none for a cylinder.
    slope: f64,
}

impl Round {
    fn cylinder(cylinder: &CylinderSurface) -> Self {
        Self {
            origin: cylinder.origin().get(),
            axis: *cylinder.frame().axis().as_raw(),
            radius: cylinder.radius().get(),
            slope: 0.0,
        }
    }

    /// `None` for an elliptical cone, and for one too steep or too flat to measure.
    fn cone(cone: &ConeSurface) -> Option<Self> {
        let (sin, cos) = cone.half_angle().get().sin_cos();
        let round = (cone.ratio().get() - 1.0).abs() <= FACE_DIRECTION;
        (round && sin.abs() > FACE_DIRECTION && cos.abs() > FACE_DIRECTION).then(|| Self {
            origin: cone.origin().get(),
            axis: *cone.frame().axis().as_raw(),
            radius: cone.radius().get(),
            slope: sin / cos,
        })
    }

    /// The area of a face, from the place of each arc around the axis. `None` when an edge runs
    /// neither around the axis nor straight along the surface, or the edges don't close.
    fn area(&self, rings: &[Vec<Piece>]) -> Option<f64> {
        let point = |[x, y, z]: [f64; 3]| Point3 { x, y, z };
        let (mut around, mut area, mut tip) = (0.0f64, 0.0f64, false);
        for ring in rings {
            let mut open = [0.0f64; 3];
            for piece in ring {
                open = sum(open, difference(piece.end, piece.start));
                let Some(turn) = piece.turn else {
                    let (from, to) = (self.out(piece.start), self.out(piece.end));
                    let axis = [self.axis.x, self.axis.y, self.axis.z];
                    if length(from).min(length(to)) <= FACE_POSITION_MM {
                        tip = true;
                    } else if dot(axis, cross(from, to)).atan2(dot(from, to)).abs() > FACE_DIRECTION
                    {
                        return None;
                    }
                    continue;
                };
                let [x, y, z] = turn.axis;
                let sense = x * self.axis.x + y * self.axis.y + z * self.axis.z;
                let center = point(turn.center);
                let height = along(self.origin, center, &self.axis);
                if !parallel(&Vector3 { x, y, z }, &self.axis)
                    || off_axis(self.origin, center, &self.axis) > FACE_POSITION_MM
                    || (turn.radius - self.radius - height * self.slope).abs() > FACE_POSITION_MM
                {
                    return None;
                }
                let angle = turn.angle * sense.signum();
                around += angle;
                // The area from a fixed height, or from the tip of a cone, for each radian.
                area += angle
                    * if self.slope == 0.0 {
                        height * self.radius
                    } else {
                        turn.radius * turn.radius * (self.slope.powi(-2) + 1.0).sqrt() * 0.5
                    };
            }
            if length(open) > FACE_POSITION_MM {
                return None;
            }
        }
        // The turns cancel out, except around the tip of a cone.
        let whole = around.abs() <= FACE_DIRECTION
            || (self.slope != 0.0 && (tip || (around.abs() - TAU).abs() <= FACE_DIRECTION));
        whole.then(|| area.abs())
    }

    /// The way from the axis straight out to a point.
    fn out(&self, [x, y, z]: [f64; 3]) -> [f64; 3] {
        let height = along(self.origin, Point3 { x, y, z }, &self.axis);
        let (origin, axis) = (self.origin, self.axis);
        [
            x - origin.x - height * axis.x,
            y - origin.y - height * axis.y,
            z - origin.z - height * axis.z,
        ]
    }
}

fn array(point: Point3) -> [f64; 3] {
    [point.x, point.y, point.z]
}

fn cross([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> [f64; 3] {
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

fn dot([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> f64 {
    ax * bx + ay * by + az * bz
}

fn difference([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> [f64; 3] {
    [ax - bx, ay - by, az - bz]
}

fn sum([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> [f64; 3] {
    [ax + bx, ay + by, az + bz]
}

fn length([x, y, z]: [f64; 3]) -> f64 {
    (x * x + y * y + z * z).sqrt()
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;

    #[test]
    fn a_ring_has_its_area_in_any_order_and_none_when_it_is_open() {
        let corners = [
            [5.0, 5.0, 1.0],
            [8.0, 5.0, 1.0],
            [8.0, 7.0, 1.0],
            [5.0, 7.0, 1.0],
        ];
        let [a, b, c, d] = corners;
        let ring = |ends: &[([f64; 3], [f64; 3])]| {
            let pieces: Vec<_> = ends.iter().map(|&(from, to)| straight(from, to)).collect();
            ring_area(&pieces)
        };
        assert_eq!(ring(&[(a, b), (b, c), (c, d), (d, a)]), Some(6.0));
        assert_eq!(ring(&[(c, d), (a, b), (d, a), (b, c)]), Some(6.0));
        assert_eq!(ring(&[(a, b), (b, c), (c, d)]), None);
        assert_eq!(ring(&[]), None);
    }

    fn straight(start: [f64; 3], end: [f64; 3]) -> Piece {
        Piece {
            start,
            end,
            turn: None,
        }
    }

    /// A circle of radius 2 around the z axis, at the height `z`.
    fn circle(z: f64) -> CircleCurve {
        let (up, side) = (
            Vector3 {
                x: 0.0,
                y: 0.0,
                z: 1.0,
            },
            Vector3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            },
        );
        CircleCurve::try_new(Point3 { x: 0.0, y: 0.0, z }, up, side, 2.0).unwrap()
    }

    fn arc(from: [f64; 3], to: [f64; 3]) -> Piece {
        let point = |[x, y, z]: [f64; 3]| Point3 { x, y, z };
        Piece::arc(
            &circle(from[2]),
            Some((point(from), point(to))),
            false,
            None,
        )
        .unwrap()
    }

    fn near(area: Option<f64>, wanted: f64) {
        let area = area.unwrap();
        assert!((area - wanted).abs() < 1e-12, "{area} instead of {wanted}");
    }

    #[test]
    fn a_flat_ring_with_arcs_has_its_area() {
        let (right, top) = ([2.0, 0.0, 3.0], [0.0, 2.0, 3.0]);
        let middle = [0.0, 0.0, 3.0];
        // A quarter of the disk, the other three quarters, and all of it.
        let quarter = [
            straight(middle, right),
            arc(right, top),
            straight(top, middle),
        ];
        near(ring_area(&quarter), PI);
        let rest = [
            straight(middle, top),
            arc(top, right),
            straight(right, middle),
        ];
        near(ring_area(&rest), 3.0 * PI);
        let whole = Piece::arc(&circle(3.0), None, true, Some([0.0, TAU])).unwrap();
        near(ring_area(&[whole]), 4.0 * PI);
        near(ring_area(&[whole.reversed()]), 4.0 * PI);
        // An arc that is a bite out of its chord's side.
        let bite = [
            straight(middle, right),
            arc(top, right).reversed(),
            straight(top, middle),
        ];
        near(ring_area(&bite), 3.0 * PI);
        // A stated range of another angle can't be told from a wrong one.
        let stated = |range| Piece::arc(&circle(3.0), None, true, Some(range)).is_some();
        assert!(!stated([0.0, 1.0]));
        assert!(!stated([TAU, 0.0]));
    }

    #[test]
    fn a_cylinder_has_its_area_from_its_arcs() {
        let circled = circle(0.0);
        let cylinder = CylinderSurface::new(circled.center(), *circled.frame(), circled.radius());
        let corner = |z| ([2.0, 0.0, z], [0.0, 2.0, z]);
        let ((a, b), (c, d)) = (corner(1.0), corner(6.0));
        let side = vec![
            arc(a, b),
            straight(b, d),
            arc(c, d).reversed(),
            straight(c, a),
        ];
        near(
            Round::cylinder(&cylinder).area(std::slice::from_ref(&side)),
            5.0 * PI,
        );
        // All around, as two rings without a seam.
        let whole = |z| Piece::arc(&circle(z), None, true, None).unwrap();
        let (low, high) = (vec![whole(1.0)], vec![whole(6.0).reversed()]);
        near(
            Round::cylinder(&cylinder).area(&[low.clone(), high]),
            20.0 * PI,
        );
        // One ring alone ends nothing, an edge across the axis isn't followed, and another
        // cylinder isn't this one.
        assert_eq!(Round::cylinder(&cylinder).area(&[low]), None);
        assert_eq!(Round::cylinder(&cylinder).area(&[side[..3].to_vec()]), None);
        let slanted = vec![arc(a, b), straight(b, c), arc(c, d), straight(d, a)];
        assert_eq!(Round::cylinder(&cylinder).area(&[slanted]), None);
        let wider = CylinderSurface::new(
            circled.center(),
            *circled.frame(),
            cadmpeg_ir::scalar::PositiveLength::new(2.1).unwrap(),
        );
        assert_eq!(Round::cylinder(&wider).area(&[side]), None);
    }

    #[test]
    fn a_cone_has_its_area_from_its_arcs() {
        // Its radius grows by 3 on a height of 4, so it is 1.25 times as long as it is high, and
        // its tip is at the height 1/3.
        let base = circle(3.0);
        let (center, axis) = (base.center().get(), *base.frame().axis().as_raw());
        let side = *base.frame().reference().as_raw();
        let cone = |ratio, angle| ConeSurface::try_new(center, axis, side, 2.0, ratio, angle);
        let angle = 0.75f64.atan();
        let round = Round::cone(&cone(1.0, angle).unwrap()).unwrap();
        let arc = |z: f64, radius: f64| {
            let circle = CircleCurve::try_new(Point3 { x: 0.0, y: 0.0, z }, axis, side, radius);
            let (from, to) = ([radius, 0.0, z], [0.0, radius, z]);
            let ends = [from, to].map(|[x, y, z]| Point3 { x, y, z });
            Piece::arc(&circle.unwrap(), Some((ends[0], ends[1])), false, None).unwrap()
        };
        let (low, high) = (arc(3.0, 2.0), arc(7.0, 5.0));
        // A quarter of the side between both circles: pi * (2 + 5) * 5 / 4.
        let band = vec![
            low,
            straight(low.end, high.end),
            high.reversed(),
            straight(high.start, low.start),
        ];
        near(round.area(&[band]), 8.75 * PI);
        // A quarter up to the tip: pi * 2 * (10 / 3) / 4.
        let tip = [0.0, 0.0, 1.0 / 3.0];
        let point = vec![low, straight(low.end, tip), straight(tip, low.start)];
        near(round.area(&[point]), 5.0 / 3.0 * PI);
        // All around the tip.
        let whole = Piece::arc(&base, None, true, None).unwrap();
        near(round.area(&[vec![whole]]), 20.0 / 3.0 * PI);
        // A circle that isn't on the cone, an arc that ends nothing, and an elliptical cone.
        assert_eq!(round.area(&[vec![arc(4.0, 2.0)]]), None);
        assert_eq!(round.area(&[vec![low, straight(low.end, low.start)]]), None);
        assert!(Round::cone(&cone(1.5, angle).unwrap()).is_none());
    }

    #[test]
    fn only_a_clear_difference_counts_as_a_lost_face() {
        let written = Written {
            area: 1000.0,
            smallest: 0.01,
            round: false,
        };
        let said = |area| written.compare(Opened { held: 5, area });
        assert_eq!(said(1000.0), Area::Whole);
        assert_eq!(said(999.99), Area::Short);
        // Less than the limit in all, but more than the smallest face.
        let tiny = Written {
            smallest: 1e-5,
            ..written
        };
        let near = Opened {
            held: 5,
            area: 999.9995,
        };
        assert_eq!(tiny.compare(near), Area::Close);
        assert_eq!(said(1000.1), Area::Unknown);
        // One tiny face may be gone, but not the seven that SolidCraft shows as others.
        let missing = |held, shown| {
            let opened = Opened { held, ..near };
            super::missing(Some(tiny), Some(opened), 6, 1, shown)
        };
        assert_eq!(missing(5, 7), 1);
        assert_eq!(missing(6, 7), 1);
        assert_eq!(missing(3, 7), 3);
        assert_eq!(missing(5, 0), 0);
        // With an arc, only the whole area proves something.
        let round = Written {
            round: true,
            ..written
        };
        let opened = |area| round.compare(Opened { held: 5, area });
        assert_eq!(opened(1000.0), Area::Whole);
        assert_eq!(opened(999.9), Area::Unknown);
    }
}
