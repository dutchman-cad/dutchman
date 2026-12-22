//! Group proven straight-sided source regions before a new-body extrusion.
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
fn inside(p: Point, ring: &[Point]) -> bool {
    let [px, py] = p;
    let mut result = false;
    for (a, b) in edges(ring) {
        let [ax, ay] = a;
        let [bx, by] = b;
        if cross(a, b, p) == 0.0
            && px >= ax.min(bx)
            && px <= ax.max(bx)
            && py >= ay.min(by)
            && py <= ay.max(by)
        {
            return false;
        }
        if (ay > py) != (by > py) && px < ax + (py - ay) * (bx - ax) / (by - ay) {
            result = !result;
        }
    }
    result
}
/// How two regions meet. `Nested` is one outline wholly inside the other without
/// boundary contact: it can fill the outer region or lie in a hole of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Meeting {
    Apart,
    Contact,
    Nested,
}
fn meeting(a: &[Point], b: &[Point]) -> Meeting {
    for (p, q) in edges(a) {
        for (r, s) in edges(b) {
            let u = cross(p, q, r);
            let v = cross(p, q, s);
            let w = cross(r, s, p);
            let z = cross(r, s, q);
            if ((u < 0.0 && v > 0.0) || (u > 0.0 && v < 0.0))
                && ((w < 0.0 && z > 0.0) || (w > 0.0 && z < 0.0))
            {
                return Meeting::Contact;
            }
            if u == 0.0 && v == 0.0 {
                let [px, py] = p;
                let [qx, qy] = q;
                let [rx, ry] = r;
                let [sx, sy] = s;
                let overlap = if px != qx {
                    px.max(qx).min(rx.max(sx)) - px.min(qx).max(rx.min(sx))
                } else {
                    py.max(qy).min(ry.max(sy)) - py.min(qy).max(ry.min(sy))
                };
                if overlap > 0.0 {
                    return Meeting::Contact;
                }
            }
        }
    }
    if a.iter().all(|p| inside(*p, b)) || b.iter().all(|p| inside(*p, a)) {
        return Meeting::Nested;
    }
    if a.iter().any(|p| inside(*p, b)) || b.iter().any(|p| inside(*p, a)) {
        return Meeting::Contact;
    }
    Meeting::Apart
}
/// Connected groups of regions. Each member after the first touches an earlier member
/// of its group, so every join meets the body. `None` when a region is nested.
fn groups(rings: &[Vec<Point>]) -> Option<Vec<Vec<usize>>> {
    let mut neighbours = vec![Vec::new(); rings.len()];
    for (index, ring) in rings.iter().enumerate() {
        for (other, previous) in rings.iter().enumerate().take(index) {
            match meeting(ring, previous) {
                Meeting::Apart => {}
                Meeting::Nested => return None,
                Meeting::Contact => {
                    neighbours.get_mut(index)?.push(other);
                    neighbours.get_mut(other)?.push(index);
                }
            }
        }
    }
    let mut grouped = vec![false; rings.len()];
    let mut groups = Vec::new();
    for start in 0..rings.len() {
        if std::mem::replace(grouped.get_mut(start)?, true) {
            continue;
        }
        let mut group = vec![start];
        let mut next = 0;
        while let Some(member) = group.get(next).copied() {
            next += 1;
            for neighbour in neighbours.get(member)? {
                if !std::mem::replace(grouped.get_mut(*neighbour)?, true) {
                    group.push(*neighbour);
                }
            }
        }
        groups.push(group);
    }
    Some(groups)
}

fn selected(
    reference: &Value,
    sketch: &str,
    ctx: &Context,
) -> Option<(Vec<usize>, Vec<Vec<Point>>)> {
    let source = ctx.row("sketches", sketch)?;
    let profiles = source.get("profiles")?.as_array()?;
    let indices = match reference.get("kind")?.as_str()? {
        "sketch_profiles" => reference
            .pointer("/value/profiles")?
            .as_array()?
            .iter()
            .map(|i| usize::try_from(i.as_u64()?).ok())
            .collect::<Option<Vec<_>>>()?,
        "sketch" => (0..profiles.len()).collect(),
        _ => return None,
    };
    if indices.len() < 2 || indices.len() > 64 {
        return None;
    }
    let entities: Vec<_> = ctx
        .arena("sketch_entities")
        .iter()
        .filter(|e| e.get("sketch").and_then(Value::as_str) == Some(sketch))
        .collect();
    if entities.len() > 4096 {
        return None;
    }
    let rings = indices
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
            super::crossing::loop_ring(members, &entities)
        })
        .collect::<Option<Vec<_>>>()?;
    Some((indices, rings))
}

pub(super) fn has_contact(reference: Option<&Value>, sketch: &str, ctx: &Context) -> bool {
    reference
        .and_then(|r| selected(r, sketch, ctx))
        .is_some_and(|(_, rings)| groups(&rings).is_some_and(|groups| groups.len() < rings.len()))
}

pub(super) fn split(
    feature: &Value,
    reference: Option<&Value>,
    sketch: &str,
    out: &mut Value,
    ctx: &mut Context,
) -> Result<(), String> {
    if ctx.target_version < crate::SolidCraftVersion::V0_44_0 {
        return Ok(());
    }
    let Some((indices, rings, groups)) =
        reference
            .and_then(|r| selected(r, sketch, ctx))
            .and_then(|(indices, rings)| {
                let groups = groups(&rings)?;
                Some((indices, rings, groups))
            })
    else {
        let multiple = reference
            .and_then(|r| r.pointer("/value/profiles"))
            .and_then(Value::as_array)
            .is_some_and(|p| p.len() > 1);
        if multiple {
            if let Some(fields) = out.as_object_mut() {
                fields.insert("_region_steps".to_owned(), json!("Region contact could not be decided from complete straight boundaries; kept the existing extrusion representation"));
            }
        }
        return Ok(());
    };
    if groups.len() == rings.len() {
        return Ok(());
    }
    if feature
        .get("outputs")
        .and_then(Value::as_array)
        .is_some_and(|outputs| outputs.len() > 1 && outputs.len() != groups.len())
    {
        return Err("the stated result bodies disagree with the connected sketch region groups; not supported yet".to_owned());
    }
    let Some(names) = out
        .get("body_names")
        .and_then(Value::as_array)
        .filter(|names| names.len() == groups.len())
        .cloned()
    else {
        return Err(
            "touching sketch regions need uniquely named result bodies; not supported yet"
                .to_owned(),
        );
    };
    let mut steps = Vec::new();
    for (group, name) in groups.iter().zip(names) {
        for (position, index) in group.iter().enumerate() {
            let source_index = indices
                .get(*index)
                .ok_or("the selected region is unavailable")?;
            let (_, selection) = super::profile::profile(
                Some(
                    &json!({"kind":"sketch_profiles","value":{"sketch":sketch,"profiles":[source_index]}}),
                ),
                ctx,
            )?;
            let mut step = out.clone();
            let fields = step
                .as_object_mut()
                .ok_or("the extrusion could not be written")?;
            fields.insert("id".to_owned(), json!(ctx.id()));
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
    let mut last = steps.pop().ok_or("the extrusion selects no regions")?;
    if let Some(fields) = last.as_object_mut() {
        fields.insert(
            "_region_steps".to_owned(),
            json!(format!(
                "One source extrusion becomes {} target extrusions for connected sketch regions",
                rings.len()
            )),
        );
    }
    ctx.extra.extend(steps);
    *out = last;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rectangle(x: f64, y: f64, w: f64, h: f64) -> Vec<Point> {
        vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
    }
    #[test]
    fn positive_length_and_area_contact_only() {
        let a = rectangle(0., 0., 4., 3.);
        for b in [
            rectangle(4., 1., 2., 4.),
            rectangle(4., 0., 2., 3.),
            rectangle(2., 1., 4., 3.),
        ] {
            assert_eq!(meeting(&a, &b), Meeting::Contact);
        }
        for b in [rectangle(4., 3., 2., 2.), rectangle(7., 0., 2., 2.)] {
            assert_eq!(meeting(&a, &b), Meeting::Apart);
        }
        assert_eq!(
            groups(&[a, rectangle(4., 1., 2., 4.), rectangle(9., 0., 2., 2.)]),
            Some(vec![vec![0, 1], vec![2]])
        );
    }

    #[test]
    fn each_join_touches_an_earlier_region_of_its_group() {
        let left = rectangle(0., 0., 2., 2.);
        let right = rectangle(4., 0., 2., 2.);
        let bridge = rectangle(2., 0., 2., 2.);
        assert_eq!(groups(&[left, right, bridge]), Some(vec![vec![0, 2, 1]]));
    }

    #[test]
    fn a_nested_region_leaves_the_grouping_undecided() {
        let outer = rectangle(0., 0., 9., 9.);
        let inner = rectangle(3., 3., 2., 2.);
        assert_eq!(meeting(&outer, &inner), Meeting::Nested);
        assert_eq!(groups(&[outer, inner]), None);
    }
}
