//! A source's mirror of components, written as SolidCraft's own mirrored occurrences.
//!
//! The assembly writer has already placed every copy at its stored placement. `component.mirror`
//! keeps such a placement as a relation: the source occurrence, the plane, and a reflection of the
//! part in one of its own mid-planes. SolidCraft works that mid-plane out again from the part's box
//! whenever it places the copy, so the relation is written only when the stored placement is
//! exactly that one. Otherwise the copy stays a placed component.

use cadmpeg_ir::design::construction::PlaneValue;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

use crate::document::column_major;

type Placement = [[f64; 4]; 3];

/// How far two unit directions may differ.
const DIRECTION: f64 = 1e-6;
/// How far two positions may differ, in millimetres.
const POSITION: f64 = 1e-4;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// A mirror plane in the root component's frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Plane {
    origin: [f64; 3],
    normal: [f64; 3],
    x_axis: [f64; 3],
}

impl Plane {
    /// The stated plane, moved as `frame` moves the root's occurrences.
    pub(crate) fn new(stated: &PlaneValue, frame: &Placement) -> Self {
        let origin = stated.origin.get();
        let normal = stated.normal.as_raw();
        let x_axis = stated.x_axis.as_raw();
        let turn = |v: [f64; 3]| frame.map(|[a, b, c, _]| dot([a, b, c], v));
        let at = [origin.x, origin.y, origin.z];
        Self {
            origin: frame.map(|[a, b, c, t]| dot([a, b, c], at) + t),
            normal: turn([normal.x, normal.y, normal.z]),
            x_axis: turn([x_axis.x, x_axis.y, x_axis.z]),
        }
    }

    fn reflect_vector(&self, v: [f64; 3]) -> [f64; 3] {
        let along = 2.0 * dot(v, self.normal);
        let mut out = v;
        for (out, n) in out.iter_mut().zip(self.normal) {
            *out -= along * n;
        }
        out
    }

    fn reflect_point(&self, p: [f64; 3]) -> [f64; 3] {
        let along = 2.0
            * p.iter()
                .zip(self.origin)
                .zip(self.normal)
                .map(|((p, o), n)| (p - o) * n)
                .sum::<f64>();
        let mut out = p;
        for (out, n) in out.iter_mut().zip(self.normal) {
            *out -= along * n;
        }
        out
    }

    fn row(&self) -> Value {
        let [a, b, c] = self.normal;
        let [x, y, z] = self.x_axis;
        let y_dir = [b * z - c * y, c * x - a * z, a * y - b * x];
        json!({"type": "custom", "plane":
            {"origin": self.origin, "x_dir": self.x_axis, "y_dir": y_dir}})
    }
}

/// The reflection in the part's own frame that, after the mirror across `plane`, places the
/// `seed` as the `copy` is placed: the reversed axis and the translation along it. `None` when
/// no reflection in a plane square to one of the part's axes does.
fn own_reflection(seed: &Placement, copy: &Placement, plane: &Plane) -> Option<(usize, f64)> {
    let column = |t: &Placement, i: usize| t.map(|row| row.get(i).copied().unwrap_or(0.0));
    let axes = [column(seed, 0), column(seed, 1), column(seed, 2)];
    let in_seed = |v: [f64; 3]| axes.map(|axis| dot(axis, v));
    let mut reversed = None;
    for i in 0..3 {
        let local = in_seed(plane.reflect_vector(column(copy, i)));
        let sign = local.get(i)?.signum();
        let agrees = local.iter().enumerate().all(|(j, value)| {
            let want = if i == j { sign } else { 0.0 };
            (value - want).abs() <= DIRECTION
        });
        if !agrees || (sign < 0.0 && reversed.replace(i).is_some()) {
            return None;
        }
    }
    let axis = reversed?;
    let mut offset = plane.reflect_point(column(copy, 3));
    for (offset, at) in offset.iter_mut().zip(column(seed, 3)) {
        *offset -= at;
    }
    let offset = in_seed(offset);
    let square = offset
        .iter()
        .enumerate()
        .all(|(i, value)| i == axis || value.abs() <= POSITION);
    square.then_some((axis, *offset.get(axis)?))
}

/// The middle of the part's box along its own `axis`, when its stored topology proves it
/// exactly: planes, cylinders and cones between lines and circles. Such a part lies within its
/// vertices and whole circles, and reaches its vertices and closed circles.
fn box_middle(ir: &CadIr, axis: usize) -> Option<f64> {
    let geometry = &ir.geometry;
    let identity = dutchman_core::placement::IDENTITY;
    if geometry
        .bodies
        .iter()
        .any(|body| body.transform.is_some_and(|t| t.affine_rows() != identity))
        || geometry.faces.is_empty()
        || !geometry.surfaces.iter().all(|surface| {
            matches!(
                surface.geometry.solved(),
                Some(
                    SolvedSurfaceGeometry::Plane(_)
                        | SolvedSurfaceGeometry::Cylinder(_)
                        | SolvedSurfaceGeometry::Cone(_)
                )
            )
        })
    {
        return None;
    }
    let points: BTreeMap<_, _> = geometry.points.iter().map(|p| (&p.id, p)).collect();
    let mut reached = (f64::INFINITY, f64::NEG_INFINITY);
    for vertex in &geometry.vertices {
        let at = points.get(&vertex.point)?.position().get();
        let at = *[at.x, at.y, at.z].get(axis)?;
        reached = (reached.0.min(at), reached.1.max(at));
    }
    let mut within = reached;
    let curves: BTreeMap<_, _> = geometry.curves.iter().map(|c| (&c.id, c)).collect();
    for edge in &geometry.edges {
        match curves.get(edge.curve()?)?.geometry.solved()? {
            SolvedCurveGeometry::Line(_) => {}
            SolvedCurveGeometry::Circle(circle) => {
                let center = circle.center().get();
                let center = *[center.x, center.y, center.z].get(axis)?;
                let normal = circle.frame().axis();
                let normal = normal.as_raw();
                let along = *[normal.x, normal.y, normal.z].get(axis)?;
                let reach = circle.radius().get() * (1.0 - along * along).max(0.0).sqrt();
                let (low, high) = (center - reach, center + reach);
                within = (within.0.min(low), within.1.max(high));
                if edge.start().is_some() && edge.start() == edge.end() {
                    reached = (reached.0.min(low), reached.1.max(high));
                }
            }
            _ => return None,
        }
    }
    let exact =
        (reached.0 - within.0).abs() <= POSITION && (reached.1 - within.1).abs() <= POSITION;
    (exact && reached.0.is_finite()).then_some((reached.0 + reached.1) / 2.0)
}

/// One placed occurrence: its id, component, placement and the part it places.
pub(crate) struct Placed<'a> {
    pub id: u64,
    pub component: u64,
    pub transform: Placement,
    pub part: &'a CadIr,
}

/// The relation that keeps `copy` at the mirror image of `seed`, where it already stands.
pub(crate) fn relation(
    seed: &Placed<'_>,
    copy: &Placed<'_>,
    plane: &Plane,
    stated_axis: Option<usize>,
) -> Result<Value, &'static str> {
    if seed.component != copy.component {
        return Err("a copy shows another part than its source");
    }
    let (axis, offset) = own_reflection(&seed.transform, &copy.transform, plane)
        .ok_or("a copy's placement is not its source's mirrored in one of the part's own planes")?;
    if stated_axis.is_some_and(|stated| stated != axis) {
        return Err("a copy's placement reverses another axis than the source states");
    }
    let middle = box_middle(seed.part, axis)
        .ok_or("the middle of the part's box is not proven from its stored shape")?;
    if (offset - 2.0 * middle).abs() > 2.0 * POSITION {
        return Err(
            "a copy is not mirrored about the middle of the part, where SolidCraft would move it",
        );
    }
    let mut local = dutchman_core::placement::IDENTITY;
    let row = local
        .get_mut(axis)
        .ok_or("the reversed axis is not known")?;
    *row = [0.0; 4];
    *row.get_mut(axis).ok_or("the reversed axis is not known")? = -1.0;
    *row.get_mut(3).ok_or("the reversed axis is not known")? = offset;
    Ok(json!({
        "occurrence": copy.id,
        "source": seed.id,
        "plane": plane.row(),
        "frame": 0,
        "local": column_major(&local),
    }))
}

/// The occurrence ids a selection of seeds names, in its order.
pub(crate) fn named(value: &Value, known: &BTreeSet<&str>, out: &mut Vec<String>) {
    match value {
        Value::String(id) if known.contains(id.as_str()) => out.push(id.clone()),
        Value::Array(values) => values.iter().for_each(|v| named(v, known, out)),
        Value::Object(fields) => fields.values().for_each(|v| named(v, known, out)),
        _ => {}
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const IDENTITY: Placement = dutchman_core::placement::IDENTITY;

    fn yz_at(x: f64) -> Plane {
        Plane {
            origin: [x, 0.0, 0.0],
            normal: [1.0, 0.0, 0.0],
            x_axis: [0.0, 1.0, 0.0],
        }
    }

    #[test]
    fn a_copy_reversed_along_one_axis_gives_that_axis_and_offset() {
        // x -> 10 - x in the part, then x -> 40 - x: the copy is moved by 30.
        let mut copy = IDENTITY;
        copy[0][3] = 30.0;
        assert_eq!(
            own_reflection(&IDENTITY, &copy, &yz_at(20.0)),
            Some((0, 10.0))
        );
    }

    #[test]
    fn a_copy_moved_off_the_mirror_or_turned_is_not_a_relation() {
        let mut copy = IDENTITY;
        copy[0][3] = 30.0;
        copy[1][3] = 1.0;
        assert_eq!(own_reflection(&IDENTITY, &copy, &yz_at(20.0)), None);
        let turned = [
            [0.0, -1.0, 0.0, 30.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        assert_eq!(own_reflection(&IDENTITY, &turned, &yz_at(20.0)), None);
    }

    #[test]
    fn a_copy_of_another_part_stays_placed() {
        // An opposite-hand document is a component of its own.
        let ir = CadIr::empty();
        let placed = |id, component| Placed {
            id,
            component,
            transform: IDENTITY,
            part: &ir,
        };
        assert_eq!(
            relation(&placed(1, 1), &placed(2, 2), &yz_at(0.0), None),
            Err("a copy shows another part than its source")
        );
    }

    #[test]
    fn a_part_whose_box_is_not_proven_stays_placed() {
        let ir = CadIr::empty();
        let placed = |id| Placed {
            id,
            component: 1,
            transform: IDENTITY,
            part: &ir,
        };
        let mut copy = placed(2);
        copy.transform[0][3] = 30.0;
        assert_eq!(
            relation(&placed(1), &copy, &yz_at(20.0), Some(0)),
            Err("the middle of the part's box is not proven from its stored shape")
        );
        assert_eq!(
            relation(&placed(1), &copy, &yz_at(20.0), Some(1)),
            Err("a copy's placement reverses another axis than the source states")
        );
    }
}
