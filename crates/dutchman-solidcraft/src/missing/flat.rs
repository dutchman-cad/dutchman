//! The area of open surfaces with only flat faces, which tells a merged face from a lost one.
//!
//! SolidCraft shows neighboring flat faces as one, also where their planes differ by a little
//! more than our own count of mergeable faces allows. Merging keeps the area, and losing a face
//! doesn't. Only flat faces with straight edges are compared: their area follows from their
//! corners alone, and the kernel never splits them.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::topology::Sense;

use super::{sheet_shells, specks};
use crate::tolerances::{FACE_POSITION_MM, STORED_AREA_RELATIVE};

/// The open surfaces of an opened design, when all their faces are flat.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Opened {
    /// Their faces before SolidCraft merges any.
    pub held: u64,
    /// Their area, in square millimeters.
    pub area: f64,
}

/// The flat faces written as surface bodies.
#[derive(Clone, Copy, Debug)]
pub(super) struct Written {
    /// Their area, in square millimeters.
    area: f64,
    /// The area of the smallest one.
    smallest: f64,
}

/// What the area says of the faces that SolidCraft doesn't show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Area {
    /// All of it is there.
    Whole,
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
    };

    fn compare(self, opened: Opened) -> Area {
        let lacks = self.area - opened.area;
        let limit = STORED_AREA_RELATIVE * self.area;
        let half = self.smallest * 0.5;
        if lacks.abs() <= limit.min(half) {
            Area::Whole
        } else if lacks > limit && lacks >= half {
            Area::Short
        } else {
            Area::Unknown
        }
    }
}

/// How many of the `faces` written are missing, by area and by the faces SolidCraft holds.
/// `merged` is how many it can merge at most, and `None` leaves the answer to the faces it shows.
pub(super) fn missing(
    written: Option<Written>,
    opened: Option<Opened>,
    faces: u64,
    merged: u64,
) -> Option<u64> {
    let (written, opened) = (written?, opened?);
    let unexplained = faces.saturating_sub(opened.held).saturating_sub(merged);
    match written.compare(opened) {
        // A face gone without its area missing would need another one in its place.
        Area::Whole => (unexplained == 0).then_some(0),
        Area::Short => Some(unexplained.max(1)),
        Area::Unknown => None,
    }
}

/// The flat faces of the surface bodies that are written, without those `omitted`. `None` when
/// one is not flat, has an edge that isn't straight, or can't be followed.
pub(super) fn written(geometry: &Topology, omitted: &HashSet<FaceId>) -> Option<Written> {
    let flat: HashSet<_> = geometry
        .surfaces
        .iter()
        .filter(|row| matches!(row.geometry.solved(), Some(SolvedSurfaceGeometry::Plane(_))))
        .map(|row| &row.id)
        .collect();
    let straight: HashSet<_> = geometry
        .curves
        .iter()
        .filter(|row| matches!(row.geometry.solved(), Some(SolvedCurveGeometry::Line(_))))
        .map(|row| &row.id)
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
        if !flat.contains(&face.surface) {
            return None;
        }
        // The largest ring is the outline, and the others are holes in it.
        let (mut outline, mut rings) = (0.0f64, 0.0f64);
        for id in face.loops.stated() {
            let mut ends = Vec::new();
            for coedge in loops.get(id)?.coedges() {
                let coedge = coedges.get(coedge)?;
                let edge = edges.get(&coedge.edge)?;
                if coedge.use_curve.is_some()
                    || !edge.curve().is_some_and(|curve| straight.contains(curve))
                {
                    return None;
                }
                let at = |vertex| -> Option<[f64; 3]> {
                    let at = points.get(&vertices.get(vertex)?.point)?.position().get();
                    Some([at.x, at.y, at.z])
                };
                let (start, end) = (at(edge.start()?)?, at(edge.end()?)?);
                ends.push(match coedge.sense {
                    Sense::Forward => (start, end),
                    Sense::Reversed => (end, start),
                });
            }
            let ring = ring_area(&ends)?;
            outline = outline.max(ring);
            rings += ring;
        }
        let area = 2.0 * outline - rings;
        if !area.is_finite() || area <= 0.0 {
            return None;
        }
        all = all.and(
            Written {
                area,
                smallest: area,
            },
            1,
        );
    }
    Some(all)
}

/// The area inside the straight edges `ends`, each from its start to its end, or `None` when they
/// don't close.
fn ring_area(ends: &[([f64; 3], [f64; 3])]) -> Option<f64> {
    let (base, _) = *ends.first()?;
    let (mut open, mut twice) = ([0.0f64; 3], [0.0f64; 3]);
    for (start, end) in ends {
        let [ax, ay, az] = difference(*start, base);
        let [bx, by, bz] = difference(*end, base);
        open = sum(open, difference(*end, *start));
        twice = sum(
            twice,
            [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx],
        );
    }
    (length(open) <= FACE_POSITION_MM).then(|| length(twice) * 0.5)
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
        assert_eq!(ring_area(&[(a, b), (b, c), (c, d), (d, a)]), Some(6.0));
        assert_eq!(ring_area(&[(c, d), (a, b), (d, a), (b, c)]), Some(6.0));
        assert_eq!(ring_area(&[(a, b), (b, c), (c, d)]), None);
        assert_eq!(ring_area(&[]), None);
    }

    #[test]
    fn only_a_clear_difference_counts_as_a_lost_face() {
        let written = Written {
            area: 1000.0,
            smallest: 0.01,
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
        assert_eq!(tiny.compare(near), Area::Unknown);
        assert_eq!(said(1000.1), Area::Unknown);
    }
}
