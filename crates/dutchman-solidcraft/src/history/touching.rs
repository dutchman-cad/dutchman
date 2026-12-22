//! Group proven straight-sided source regions before a new-body extrusion.
use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::Context;
type Point = [f64; 2];

fn cross([ax, ay]: Point, [bx, by]: Point, [cx, cy]: Point) -> f64 {
    (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
}
fn edges(ring: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    ring.iter()
        .copied()
        .zip(ring.iter().copied().cycle().skip(1))
        .take(ring.len())
}
/// Distance (mm) within which two boundary points are the same.
const TOUCH: f64 = 1e-7;

fn distance([px, py]: Point, [ax, ay]: Point, [bx, by]: Point) -> f64 {
    let (dx, dy) = (bx - ax, by - ay);
    let squared = dx * dx + dy * dy;
    let t = if squared > 0.0 {
        (((px - ax) * dx + (py - ay) * dy) / squared).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (px - ax - t * dx).hypot(py - ay - t * dy)
}
fn on_ring(p: Point, ring: &[Point]) -> bool {
    edges(ring).any(|(a, b)| distance(p, a, b) <= TOUCH)
}
/// Even-odd membership of a point that is not on the boundary.
fn inside([px, py]: Point, ring: &[Point]) -> bool {
    edges(ring)
        .filter(|&([ax, ay], [bx, by])| {
            (ay > py) != (by > py) && px < ax + (py - ay) * (bx - ax) / (by - ay)
        })
        .count()
        % 2
        == 1
}
/// Which side of the line through `a` and `b` holds `p`; zero on the line.
fn side(a: Point, b: Point, p: Point) -> i8 {
    let length = (b[0] - a[0]).hypot(b[1] - a[1]);
    let offset = cross(a, b, p) / length;
    if offset > TOUCH {
        1
    } else if offset < -TOUCH {
        -1
    } else {
        0
    }
}
fn crosses(a: &[Point], b: &[Point]) -> bool {
    edges(a).any(|(p, q)| {
        edges(b)
            .any(|(r, s)| side(p, q, r) * side(p, q, s) < 0 && side(r, s, p) * side(r, s, q) < 0)
    })
}
/// Where the boundary of one ring runs, relative to another.
#[derive(Default)]
struct Reach {
    on: bool,
    within: bool,
    outside: bool,
}
/// Cut every edge of `a` at the vertices of `b` lying on it, and place each piece.
fn reach(a: &[Point], b: &[Point]) -> Reach {
    let mut found = Reach::default();
    for ([px, py], [qx, qy]) in edges(a) {
        let (dx, dy) = (qx - px, qy - py);
        let length = dx.hypot(dy);
        if length <= TOUCH {
            continue;
        }
        let mut cuts = vec![0.0, 1.0];
        for &[x, y] in b {
            if distance([x, y], [px, py], [qx, qy]) <= TOUCH {
                let t = ((x - px) * dx + (y - py) * dy) / (length * length);
                if t > 0.0 && t < 1.0 {
                    cuts.push(t);
                }
            }
        }
        cuts.sort_by(f64::total_cmp);
        for (from, to) in cuts.iter().zip(cuts.iter().skip(1)) {
            if (to - from) * length <= 10.0 * TOUCH {
                continue;
            }
            let t = (from + to) / 2.0;
            let middle = [px + t * dx, py + t * dy];
            if on_ring(middle, b) {
                found.on = true;
            } else if inside(middle, b) {
                found.within = true;
            } else {
                found.outside = true;
            }
        }
    }
    found
}
/// How two regions meet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Meeting {
    /// Nothing shared but isolated points.
    Apart,
    /// Disjoint insides and a shared boundary of positive length.
    Edge,
    /// Some area in common, neither holding the other.
    Overlap,
    /// One ring within the other, touching it or not: it can fill the outer region or
    /// lie in a hole of it.
    Nested,
}
fn meeting(a: &[Point], b: &[Point]) -> Meeting {
    if crosses(a, b) {
        return Meeting::Overlap;
    }
    let (first, second) = (reach(a, b), reach(b, a));
    if !first.outside || !second.outside {
        Meeting::Nested
    } else if first.within || second.within {
        Meeting::Overlap
    } else if first.on || second.on {
        Meeting::Edge
    } else {
        Meeting::Apart
    }
}
/// Connected groups of regions. Each member after the first shares an edge with an earlier
/// member of its group, so every join meets the body. The reason when separate extrusions
/// cannot state the selection.
fn groups(rings: &[Vec<Point>]) -> Result<Vec<Vec<usize>>, &'static str> {
    const LOST: &str = "the selected regions could not be grouped";
    let mut neighbours = vec![Vec::new(); rings.len()];
    for (index, ring) in rings.iter().enumerate() {
        for (other, previous) in rings.iter().enumerate().take(index) {
            match meeting(ring, previous) {
                Meeting::Apart => {}
                Meeting::Nested => return Err("one selected region lies inside another"),
                // SolidCraft divides two overlapping outlines into regions that neither
                // outline bounds alone.
                Meeting::Overlap => return Err("selected regions overlap"),
                Meeting::Edge => {
                    neighbours.get_mut(index).ok_or(LOST)?.push(other);
                    neighbours.get_mut(other).ok_or(LOST)?.push(index);
                }
            }
        }
    }
    let mut grouped = vec![false; rings.len()];
    let mut groups = Vec::new();
    for start in 0..rings.len() {
        if std::mem::replace(grouped.get_mut(start).ok_or(LOST)?, true) {
            continue;
        }
        let mut group = vec![start];
        let mut next = 0;
        while let Some(member) = group.get(next).copied() {
            next += 1;
            for neighbour in neighbours.get(member).ok_or(LOST)? {
                if !std::mem::replace(grouped.get_mut(*neighbour).ok_or(LOST)?, true) {
                    group.push(*neighbour);
                }
            }
        }
        groups.push(group);
    }
    Ok(groups)
}

/// The ids of features that a live feature's operation names: a pattern or mirror seed, or
/// the maker of a generated face or edge.
pub(super) fn named_features<'a>(features: &[&'a Value]) -> BTreeSet<&'a str> {
    let ids: BTreeSet<&str> = features
        .iter()
        .filter_map(|feature| feature.get("id").and_then(Value::as_str))
        .collect();
    let mut pending: Vec<&'a Value> = features
        .iter()
        .filter(|feature| feature.get("suppressed").and_then(Value::as_bool) != Some(true))
        .map(|feature| super::operation(feature))
        .collect();
    let mut named = BTreeSet::new();
    while let Some(value) = pending.pop() {
        match value {
            Value::String(text) if ids.contains(text.as_str()) => {
                named.insert(text.as_str());
            }
            Value::Array(items) => pending.extend(items),
            Value::Object(fields) => pending.extend(fields.values()),
            _ => {}
        }
    }
    named
}

/// The source loops an extrusion selects, when it selects two or more.
fn selected(reference: &Value, sketch: &str, ctx: &Context) -> Option<Vec<usize>> {
    let indices: Vec<usize> = match reference.get("kind")?.as_str()? {
        "sketch_profiles" => reference
            .pointer("/value/profiles")?
            .as_array()?
            .iter()
            .map(|i| usize::try_from(i.as_u64()?).ok())
            .collect::<Option<_>>()?,
        "sketch" => (0..super::profile::profile_count(ctx, sketch)).collect(),
        _ => return None,
    };
    (indices.len() > 1).then_some(indices)
}

fn rings(indices: &[usize], sketch: &str, ctx: &Context) -> Option<Vec<Vec<Point>>> {
    let profiles = ctx.row("sketches", sketch)?.get("profiles")?.as_array()?;
    let entities = ctx.children("sketch_entities", "sketch", sketch);
    if indices.len() > 64 || entities.len() > 4096 {
        return None;
    }
    indices
        .iter()
        .map(|i| {
            let members = profiles.get(*i)?.as_array()?;
            if members.len() > 256 {
                return None;
            }
            for member in members {
                let entity = entities
                    .iter()
                    .find(|e| e.get("id") == member.get("entity"))?;
                if entity.pointer("/geometry/kind")?.as_str()? != "line" {
                    return None;
                }
            }
            super::crossing::loop_ring(members, entities)
        })
        .collect()
}

/// The extrusions that replace `out`, one per selected region, or `None` when no two regions
/// share an edge. The reason when they do but must stay one extrusion.
fn steps(
    feature: &Value,
    sketch: &str,
    indices: &[usize],
    out: &Value,
    ctx: &Context,
) -> Result<Option<Vec<Value>>, &'static str> {
    let rings = rings(indices, sketch, ctx).ok_or(
        "the selected regions are not all complete straight-line loops within the size limit",
    )?;
    let groups = groups(&rings)?;
    if groups.len() == rings.len() {
        return Ok(None);
    }
    if ctx.target_version < crate::SolidCraftVersion::V0_59_0 {
        return Err("it needs SolidCraft 0.59 or newer");
    }
    if ["taper", "taper2", "draft"]
        .iter()
        .any(|key| out.get("extent").and_then(|e| e.get(key)).is_some())
    {
        return Err("a draft on separate extrusions does not taper their joined outline");
    }
    if out.get(super::extrude::SHAPE_RESULT).is_some() {
        return Err("its end is checked against the source result as one feature");
    }
    if feature
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| ctx.named_features.contains(id))
    {
        return Err("a later feature names this extrusion and would reach only one of its steps");
    }
    if feature
        .get("outputs")
        .and_then(Value::as_array)
        .is_some_and(|outputs| outputs.len() > 1 && outputs.len() != groups.len())
    {
        return Err("the stated result bodies disagree with the connected region groups");
    }
    let names = out
        .get("body_names")
        .and_then(Value::as_array)
        .filter(|names| names.len() == groups.len())
        .ok_or("each connected region group needs its own named result body")?;
    let mut steps = Vec::new();
    for (group, name) in groups.iter().zip(names) {
        for (position, index) in group.iter().enumerate() {
            let source_index = indices.get(*index).ok_or("a selected region is missing")?;
            let (_, selection) = super::profile::profile(
                Some(
                    &json!({"kind":"sketch_profiles","value":{"sketch":sketch,"profiles":[source_index]}}),
                ),
                ctx,
            )
            .map_err(|_| "a selected region cannot be picked on its own")?;
            let mut step = out.clone();
            let fields = step
                .as_object_mut()
                .ok_or("the extrusion could not be written")?;
            fields.insert("profiles".to_owned(), selection);
            if position == 0 {
                fields.insert("body_names".to_owned(), json!([name]));
            } else {
                fields.remove("body_names");
                fields.insert("operation".to_owned(), json!("join"));
                fields.insert("targets".to_owned(), json!([name]));
            }
            steps.push(step);
        }
    }
    Ok(Some(steps))
}

/// Replace the new-body extrusion `out` by one extrusion per region when selected regions
/// share edges. Otherwise `out` keeps its representation; the reason is noted when contact
/// could not be decided or acted on.
pub(super) fn split(
    feature: &Value,
    reference: Option<&Value>,
    sketch: &str,
    out: &mut Value,
    ctx: &mut Context,
) {
    let Some(indices) = reference.and_then(|r| selected(r, sketch, ctx)) else {
        return;
    };
    let note = match steps(feature, sketch, &indices, out, ctx) {
        Ok(None) => return,
        Ok(Some(mut steps)) => {
            for step in &mut steps {
                if let Some(fields) = step.as_object_mut() {
                    fields.insert("id".to_owned(), json!(ctx.id()));
                }
            }
            let Some(last) = steps.pop() else {
                return;
            };
            let count = steps.len() + 1;
            ctx.extra.extend(steps);
            *out = last;
            format!("One source extrusion becomes {count} target extrusions for connected sketch regions")
        }
        Err(reason) => format!(
            "Kept one extrusion: joining its touching sketch regions is not supported yet here ({reason})"
        ),
    };
    if let Some(fields) = out.as_object_mut() {
        fields.insert("_region_steps".to_owned(), json!(note));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rectangle(x: f64, y: f64, w: f64, h: f64) -> Vec<Point> {
        vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
    }
    #[test]
    fn only_a_shared_edge_connects_regions() {
        let a = rectangle(0., 0., 4., 3.);
        for b in [rectangle(4., 1., 2., 4.), rectangle(4., 0., 2., 3.)] {
            assert_eq!(meeting(&a, &b), Meeting::Edge);
        }
        for b in [rectangle(4., 3., 2., 2.), rectangle(7., 0., 2., 2.)] {
            assert_eq!(meeting(&a, &b), Meeting::Apart);
        }
        assert_eq!(
            groups(&[a, rectangle(4., 1., 2., 4.), rectangle(9., 0., 2., 2.)]),
            Ok(vec![vec![0, 1], vec![2]])
        );
    }

    #[test]
    fn overlapping_regions_are_not_grouped() {
        let a = rectangle(0., 0., 4., 3.);
        // Crossing outlines, and outlines overlapping along two collinear edges.
        for b in [rectangle(2., 1., 4., 3.), rectangle(2., 0., 4., 3.)] {
            assert_eq!(meeting(&a, &b), Meeting::Overlap);
            assert_eq!(groups(&[a.clone(), b]), Err("selected regions overlap"));
        }
    }

    #[test]
    fn each_join_touches_an_earlier_region_of_its_group() {
        let left = rectangle(0., 0., 2., 2.);
        let right = rectangle(4., 0., 2., 2.);
        let bridge = rectangle(2., 0., 2., 2.);
        assert_eq!(groups(&[left, right, bridge]), Ok(vec![vec![0, 2, 1]]));
    }

    #[test]
    fn a_region_within_another_leaves_the_grouping_undecided() {
        let outer = rectangle(0., 0., 8., 8.);
        for inner in [
            // Clear of the boundary, along one edge, the whole ring, and at four points.
            rectangle(3., 3., 2., 2.),
            rectangle(0., 3., 2., 2.),
            outer.clone(),
            vec![[4., 0.], [8., 4.], [4., 8.], [0., 4.]],
        ] {
            assert_eq!(meeting(&outer, &inner), Meeting::Nested);
            assert_eq!(meeting(&inner, &outer), Meeting::Nested);
        }
    }
}
