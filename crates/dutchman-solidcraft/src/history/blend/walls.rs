//! One fillet that rounds both sides of a thin wall, written as two.
//!
//! A source can round the inner and the outer edge of a wall's corner in one step. SolidCraft
//! checks each edge against the wall as it was before the step, and refuses the outer one when
//! its round alone would cut through to the hollow, although the inner round fills that corner.
//! Rounding the inner edge first builds the same shape. [`apart`] says which picked edges may be
//! rounded in separate steps without changing the result, and [`Order`] puts the edges SolidCraft
//! refuses last.

use std::collections::BTreeSet;

use serde_json::Value;

use super::super::sketch::V3;
use super::{edge_faces, near, on_segment, parallel, straight, sub};
use crate::verify::{ReplayedBodies, ReplayedEdge, ReplayedFace};

/// SolidCraft's words for a round that would cut through a wall.
const HOLLOW: &str = "would break through a wall into the hollow behind it";
/// SolidCraft gives the refused edge's midpoint to three decimals.
const SHOWN: f64 = 1e-3;
/// Most picked edges looked at.
const PICKS: usize = 64;

/// The midpoint of the edge SolidCraft names when it refuses a round that would cut through a
/// wall; `None` for every other refusal.
pub(crate) fn refused_edge(why: &str) -> Option<V3> {
    if !why.contains(HOLLOW) {
        return None;
    }
    let (_, rest) = why.split_once("at the edge at (")?;
    let (point, _) = rest.split_once(')')?;
    let mut numbers = point.split(',').map(|n| n.trim().parse::<f64>());
    let mut next = || numbers.next()?.ok().filter(|n| n.is_finite());
    let point = [next()?, next()?, next()?];
    numbers.next().is_none().then_some(point)
}

/// The picks of `fillet` in groups that share nothing a round touches, or `None` when it has no
/// two such groups or that cannot be shown. Rounding the groups one after another, in any order
/// SolidCraft builds, then gives the shape of rounding them all at once:
///
/// - it is a constant-radius fillet, and every pick is a whole straight edge that no other edge
///   continues, so no tangent chain leads from one group to another;
/// - no face beside an edge of one group lies beside or at the end of an edge of another. Two
///   groups may end on the same face, where each trims its own corner.
pub(crate) fn apart(
    fillet: &Value,
    bodies: &ReplayedBodies,
    faces: &[Vec<ReplayedFace>],
) -> Option<Vec<Vec<V3>>> {
    if fillet.get("type").and_then(Value::as_str) != Some("fillet")
        || fillet.pointer("/style/type").and_then(Value::as_str) != Some("constant")
    {
        return None;
    }
    let name = fillet.get("body").and_then(Value::as_str)?;
    let mut named = bodies.iter().zip(faces).filter(|((n, _), _)| n == name);
    let ((_, edges), faces) = named.next()?;
    if named.next().is_some() {
        return None;
    }
    let picks: Vec<V3> = fillet
        .get("edges")?
        .as_array()?
        .iter()
        .map(point)
        .collect::<Option<_>>()?;
    if picks.len() < 2 || picks.len() > PICKS {
        return None;
    }
    let mut groups: Vec<Group> = Vec::new();
    for pick in picks {
        let mut group = Group::of(pick, edges, faces)?;
        let (touching, rest): (Vec<Group>, Vec<Group>) =
            groups.into_iter().partition(|other| other.touches(&group));
        for other in touching {
            group.points.splice(0..0, other.points);
            group.beside.extend(other.beside);
            group.ends.extend(other.ends);
        }
        groups = rest;
        groups.push(group);
    }
    (groups.len() > 1).then(|| groups.into_iter().map(|group| group.points).collect())
}

/// A written pick, `[x, y, z]`.
fn point(pick: &Value) -> Option<V3> {
    let [x, y, z] = pick.as_array()?.as_slice() else {
        return None;
    };
    Some([x.as_f64()?, y.as_f64()?, z.as_f64()?])
}

/// Picked edges that have to be rounded together.
struct Group {
    points: Vec<V3>,
    /// The faces its rounds roll on.
    beside: BTreeSet<String>,
    /// The other faces at the ends of its edges.
    ends: BTreeSet<String>,
}

impl Group {
    /// The group of the one edge through `pick`.
    fn of(pick: V3, edges: &[ReplayedEdge], faces: &[ReplayedFace]) -> Option<Group> {
        let mut on = edges.iter().filter(|edge| {
            if straight(edge) {
                on_segment(pick, (edge.start, edge.end))
            } else {
                near(pick, edge.mid)
            }
        });
        let edge = on.next()?;
        if on.next().is_some() || !straight(edge) {
            return None;
        }
        let along = super::unit(sub(edge.end, edge.start))?;
        let beside: BTreeSet<String> = edge_faces(edge, faces)?
            .iter()
            .map(|face| face.name.clone())
            .collect();
        let mut ends = BTreeSet::new();
        for corner in [edge.start, edge.end] {
            let mut meets = false;
            for other in edges.iter().filter(|other| !std::ptr::eq(*other, edge)) {
                if !near(other.start, corner) && !near(other.end, corner) {
                    continue;
                }
                if !straight(other) || parallel(sub(other.end, other.start), along) {
                    return None;
                }
                meets = true;
                ends.extend(
                    edge_faces(other, faces)?
                        .iter()
                        .map(|face| face.name.clone()),
                );
            }
            if !meets {
                return None;
            }
        }
        ends.retain(|face| !beside.contains(face));
        Some(Group {
            points: vec![pick],
            beside,
            ends,
        })
    }

    fn touches(&self, other: &Group) -> bool {
        !self.beside.is_disjoint(&other.beside)
            || !self.beside.is_disjoint(&other.ends)
            || !self.ends.is_disjoint(&other.beside)
    }
}

/// The groups of [`apart`] in two steps: the edges SolidCraft has refused go last.
pub(crate) struct Order {
    first: Vec<Vec<V3>>,
    last: Vec<Vec<V3>>,
}

impl Order {
    pub(crate) fn new(groups: Vec<Vec<V3>>) -> Order {
        Order {
            first: groups,
            last: Vec::new(),
        }
    }

    /// Moves the group of the one edge at `refused` to the second step and gives the picks of
    /// both steps. `None` when no single waiting group has that edge, or none would be left.
    pub(crate) fn after(&mut self, refused: V3) -> Option<[Vec<V3>; 2]> {
        let shown = |point: &V3| {
            point
                .iter()
                .zip(refused)
                .all(|(a, b)| (a - b).abs() <= SHOWN)
        };
        let mut found = self
            .first
            .iter()
            .enumerate()
            .filter(|(_, points)| points.iter().any(shown));
        let (at, _) = found.next()?;
        if found.next().is_some() || self.first.len() < 2 {
            return None;
        }
        self.last.push(self.first.remove(at));
        Some([self.first.concat(), self.last.concat()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn face(name: &str) -> ReplayedFace {
        ReplayedFace {
            name: name.to_owned(),
            area: 1.0,
            normal: None,
            cylinder: None,
            point: [0.0; 3],
        }
    }

    fn line(start: V3, end: V3, name: &str) -> ReplayedEdge {
        ReplayedEdge {
            start,
            end,
            mid: [0, 1, 2].map(|k| (start[k] + end[k]) / 2.0),
            length: super::super::distance(start, end),
            name: name.to_owned(),
            index: None,
            circle: None,
        }
    }

    /// A square tube 10 high, 20 wide outside and 18 inside: outer sides `o0..o3`, inner sides
    /// `i0..i3`, side `k` running from corner `k` to corner `k + 1`.
    fn tube() -> (ReplayedBodies, Vec<Vec<ReplayedFace>>) {
        let mut edges = Vec::new();
        let mut faces = vec![face("top"), face("bottom")];
        for (side, half) in [("o", 10.0), ("i", 9.0)] {
            let corner = |k: usize, z: f64| {
                let (x, y) = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)][k % 4];
                [x * half, y * half, z]
            };
            for k in 0..4 {
                faces.push(face(&format!("{side}{k}")));
                edges.push(line(
                    corner(k, 0.0),
                    corner(k, 10.0),
                    &format!("{side}{}|{side}{k}", (k + 3) % 4),
                ));
                for (z, cap) in [(0.0, "bottom"), (10.0, "top")] {
                    edges.push(line(
                        corner(k, z),
                        corner(k + 1, z),
                        &format!("{cap}|{side}{k}"),
                    ));
                }
            }
        }
        (vec![("Tube".to_owned(), edges)], vec![faces])
    }

    fn fillet(edges: &[V3]) -> Value {
        json!({"type": "fillet", "style": {"type": "constant"}, "radius": "6 mm",
            "body": "Tube", "edges": edges})
    }

    const OUTER: V3 = [-10.0, -10.0, 5.0];
    const INNER: V3 = [-9.0, -9.0, 5.0];

    #[test]
    fn the_two_sides_of_a_wall_are_rounded_apart_and_the_refused_one_last() {
        let (bodies, faces) = tube();
        let groups = apart(&fillet(&[OUTER, INNER]), &bodies, &faces).unwrap();
        assert_eq!(groups, [vec![OUTER], vec![INNER]]);
        let mut order = Order::new(groups);
        assert_eq!(order.after(OUTER), Some([vec![INNER], vec![OUTER]]));
        assert_eq!(
            order.after(INNER),
            None,
            "nothing would be left to go first"
        );
    }

    #[test]
    fn edges_that_share_a_side_stay_in_one_step() {
        let (bodies, faces) = tube();
        // Two neighboring outer corners share an outer side, so they move together.
        let next = [10.0, -10.0, 5.0];
        let groups = apart(&fillet(&[OUTER, INNER, next]), &bodies, &faces).unwrap();
        assert_eq!(groups, [vec![INNER], vec![OUTER, next]]);
        assert_eq!(apart(&fillet(&[OUTER, next]), &bodies, &faces), None);
        // A side that one round rolls on and another ends on ties them too.
        let rim = [0.0, -10.0, 10.0];
        assert_eq!(apart(&fillet(&[OUTER, rim]), &bodies, &faces), None);
        let inner_rim = [0.0, -9.0, 10.0];
        assert_eq!(apart(&fillet(&[OUTER, inner_rim]), &bodies, &faces), None);
    }

    #[test]
    fn what_cannot_be_shown_apart_is_left_alone() {
        let (bodies, faces) = tube();
        let picks = [OUTER, INNER];
        for (key, value) in [
            ("type", json!("chamfer")),
            ("style", json!({"type": "chord"})),
            ("body", json!("Other")),
            ("edges", json!([OUTER, [0.0, 0.0, 5.0]])),
            ("edges", json!([OUTER])),
        ] {
            let mut other = fillet(&picks);
            other[key] = value;
            assert_eq!(apart(&other, &bodies, &faces), None, "{key}");
        }
        // A face name that two faces carry proves nothing.
        let mut twice = faces.clone();
        twice[0].push(face("i0"));
        assert_eq!(apart(&fillet(&picks), &bodies, &twice), None);
        // An edge that runs on past the pick's end would be rounded with it.
        let mut on = bodies.clone();
        on[0]
            .1
            .push(line([-10.0, -10.0, 10.0], [-10.0, -10.0, 15.0], "o3|o0"));
        assert_eq!(apart(&fillet(&picks), &on, &faces), None);
        // So might a curve that leaves its end.
        let mut curved = bodies;
        let mut arc = line([-10.0, -10.0, 10.0], [-12.0, -10.0, 12.0], "o3|top");
        arc.length += 0.5;
        curved[0].1.push(arc);
        assert_eq!(apart(&fillet(&picks), &curved, &faces), None);
    }

    #[test]
    fn only_a_round_that_would_cut_through_a_wall_names_its_edge() {
        let why = "feature \"Round\" failed: not supported yet: the fillet is larger than the \
             faces beside its edges allow, at the edge at (-10.000, -10.000, 5.000): the blend \
             would break through a wall into the hollow behind it; it builds at a radius of 2 mm";
        assert_eq!(refused_edge(why), Some(OUTER));
        assert_eq!(
            refused_edge(&why.replace(HOLLOW, "runs off a face into the material")),
            None
        );
        assert_eq!(refused_edge(&why.replace("-10.000, 5.000", "5.000")), None);
        assert_eq!(refused_edge(&why.replace("5.000)", "x)")), None);
    }

    #[test]
    fn a_refused_edge_has_to_be_one_of_the_waiting_ones() {
        let mut order = Order::new(vec![vec![OUTER], vec![INNER], vec![[9.0, 9.0, 5.0]]]);
        assert_eq!(order.after([1.0, 2.0, 3.0]), None);
        // SolidCraft rounds the point it shows.
        let near = [-10.0004, -9.9996, 5.0];
        assert_eq!(
            order.after(near),
            Some([vec![INNER, [9.0, 9.0, 5.0]], vec![OUTER]])
        );
        assert_eq!(order.after(OUTER), None, "it already goes last");
    }
}
