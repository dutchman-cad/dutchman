//! Selected sketch regions, drawn as a copy of the sketch that holds only the curves bounding
//! them, so that the macro's features can take every closed region of that copy.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::curves;
use crate::generate::text;
use crate::splines;

/// Sketches with more curves than this are not split into regions.
const MAX_CURVES: usize = 2_000;
/// Straight pieces standing for an arc or circle when loops are compared.
const PIECES: usize = 32;
/// Ends this close are one corner, as SolidCraft joins them (mm).
const JOIN_MM: f64 = 1e-4;
/// Sketches with more points than this are not split into regions.
const MAX_POINTS: usize = 10_000;

fn refused() -> String {
    "extrusions of selected sketch regions are not supported yet in SolidWorks output".to_owned()
}

/// A curve's id as its row and a selection spell it.
pub(crate) fn id_text(id: &Value) -> String {
    id.as_str().map_or_else(|| id.to_string(), str::to_owned)
}

struct Loop {
    curves: Vec<usize>,
    ids: BTreeSet<String>,
    outline: Vec<(f64, f64)>,
}

impl Loop {
    fn area(&self) -> f64 {
        edges(&self.outline)
            .map(|((ax, ay), (bx, by))| ax * by - bx * ay)
            .sum::<f64>()
            .abs()
            / 2.0
    }

    fn holds(&self, (x, y): (f64, f64)) -> bool {
        edges(&self.outline)
            .filter(|((ax, ay), (bx, by))| {
                (*ay > y) != (*by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax
            })
            .count()
            % 2
            == 1
    }
}

fn edges(outline: &[(f64, f64)]) -> impl Iterator<Item = ((f64, f64), (f64, f64))> + '_ {
    outline
        .iter()
        .copied()
        .zip(outline.iter().copied().cycle().skip(1))
}

/// Whether two straight pieces cross strictly inside both.
fn cross_inside((a, b): ((f64, f64), (f64, f64)), (c, d): ((f64, f64), (f64, f64))) -> bool {
    let side = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    };
    side(a, b, c) * side(a, b, d) < -1e-12 && side(c, d, a) * side(c, d, b) < -1e-12
}

struct Curve {
    index: usize,
    id: String,
    /// End point indices; `None` for a curve that closes on itself.
    ends: Option<(usize, usize)>,
    /// From its first end to its second.
    outline: Vec<(f64, f64)>,
}

fn position(point: &Value) -> Option<(f64, f64)> {
    let pos = point.get("pos")?.as_array()?;
    Some((pos.first()?.as_f64()?, pos.get(1)?.as_f64()?))
}

/// For each point, the first point within the join distance of it, or itself.
fn joints(points: &[(f64, f64)]) -> Option<Vec<usize>> {
    if points.len() > MAX_POINTS {
        return None;
    }
    let mut joints: Vec<usize> = Vec::with_capacity(points.len());
    for (index, &(x, y)) in points.iter().enumerate() {
        let near = points
            .iter()
            .take(index)
            .position(|&(u, v)| (u - x).hypot(v - y) <= JOIN_MM);
        let joint = near.and_then(|near| joints.get(near).copied());
        joints.push(joint.unwrap_or(index));
    }
    Some(joints)
}

fn loops(geometry: &Value) -> Option<Vec<Loop>> {
    let list = |key: &str| geometry.get(key).and_then(Value::as_array);
    let points: Vec<(f64, f64)> = list("points")?
        .iter()
        .map(position)
        .collect::<Option<_>>()?;
    let joints = joints(&points)?;
    let mut found = Vec::new();
    for (index, curve) in list("curves")?.iter().enumerate() {
        if curve.get("construction").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let at = |key: &str| -> Option<(usize, (f64, f64))> {
            let point = usize::try_from(curve.get(key)?.as_u64()?).ok()?;
            Some((*joints.get(point)?, *points.get(point)?))
        };
        let id = id_text(curve.get("id")?);
        let round = |center: (f64, f64), radius: f64, from: f64, sweep: f64| {
            (0..=PIECES)
                .map(|step| {
                    let angle = from + sweep * step as f64 / PIECES as f64;
                    (
                        center.0 + radius * angle.cos(),
                        center.1 + radius * angle.sin(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let (ends, outline) = match text(curve, "type")? {
            "line" => {
                let ((a, p), (b, q)) = (at("a")?, at("b")?);
                // A line shorter than the join distance bounds nothing.
                if a == b {
                    continue;
                }
                (Some((a, b)), vec![p, q])
            }
            "circle" => {
                let (_, center) = at("c")?;
                let radius = curve.get("r")?.as_f64()?;
                (None, round(center, radius, 0.0, std::f64::consts::TAU))
            }
            "arc" => {
                let ((_, center), (a, p), (b, q)) = (at("c")?, at("a")?, at("b")?);
                let radius = (p.0 - center.0).hypot(p.1 - center.1);
                let from = (p.1 - center.1).atan2(p.0 - center.0);
                let to = (q.1 - center.1).atan2(q.0 - center.0);
                let mut sweep = (to - from).rem_euclid(std::f64::consts::TAU);
                if a == b {
                    sweep = std::f64::consts::TAU;
                }
                let ends = (a != b).then_some((a, b));
                (ends, round(center, radius, from, sweep))
            }
            "ellipse" => {
                let ((_, center), (_, major)) = (at("c")?, at("m")?);
                let minor = curves::minor_end(center, major, curve.get("r")?.as_f64()?).ok()?;
                let outline = (0..=PIECES)
                    .map(|step| {
                        let angle = std::f64::consts::TAU * step as f64 / PIECES as f64;
                        let (cos, sin) = (angle.cos(), angle.sin());
                        (
                            center.0 + (major.0 - center.0) * cos + (minor.0 - center.0) * sin,
                            center.1 + (major.1 - center.1) * cos + (minor.1 - center.1) * sin,
                        )
                    })
                    .collect();
                (None, outline)
            }
            "spline" | "conic" => {
                let spans = splines::spans(curve, &points).ok()?;
                let ends = match splines::ends(curve) {
                    Some((a, b)) => {
                        let (a, b) = (*joints.get(a)?, *joints.get(b)?);
                        (a != b).then_some((a, b))
                    }
                    None => None,
                };
                (ends, splines::outline(&spans, 16))
            }
            _ => return None,
        };
        found.push(Curve {
            index,
            id,
            ends,
            outline,
        });
    }
    if found.len() > MAX_CURVES {
        return None;
    }
    let mut at_point: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (number, curve) in found.iter().enumerate() {
        if let Some((a, b)) = curve.ends {
            at_point.entry(a).or_default().push(number);
            at_point.entry(b).or_default().push(number);
        }
    }
    if at_point.values().any(|there| there.len() != 2) {
        return None;
    }
    let mut used = BTreeSet::new();
    let mut out = Vec::new();
    for (start, curve) in found.iter().enumerate() {
        if !used.insert(start) {
            continue;
        }
        let mut one = Loop {
            curves: vec![curve.index],
            ids: BTreeSet::from([curve.id.clone()]),
            outline: curve.outline.clone(),
        };
        if let Some((first, mut end)) = curve.ends {
            let mut current = start;
            while end != first {
                let next = *at_point.get(&end)?.iter().find(|n| **n != current)?;
                if !used.insert(next) {
                    return None;
                }
                let curve = found.get(next)?;
                let (a, b) = curve.ends?;
                let mut outline = curve.outline.clone();
                if a == end {
                    end = b;
                } else {
                    end = a;
                    outline.reverse();
                }
                one.curves.push(curve.index);
                one.ids.insert(curve.id.clone());
                one.outline.extend(outline);
                current = next;
            }
        }
        // Repeated joints add nothing to the outline.
        one.outline
            .dedup_by(|a, b| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
        out.push(one);
    }
    (!any_cross(&out)).then_some(out)
}

/// Whether the outlines of two loops cross.
fn any_cross(loops: &[Loop]) -> bool {
    loops.iter().enumerate().any(|(number, one)| {
        loops.iter().skip(number + 1).any(|other| {
            edges(&one.outline).any(|a| edges(&other.outline).any(|b| cross_inside(a, b)))
        })
    })
}

/// The curves of the loops no other loop holds, or `None` when no loop is inside another, so
/// that the sketch can be taken as it is.
fn outer_boundaries(geometry: &Value) -> Result<Option<BTreeSet<usize>>, String> {
    let why = || {
        "extrusions of all regions of a sketch whose curves cross or branch are not supported yet in SolidWorks output"
            .to_owned()
    };
    let geometry = without_dangling(geometry);
    let (loops, branched) = match loops(&geometry) {
        Some(loops) => (loops, false),
        None => (shared_outlines(&geometry).ok_or_else(why)?, true),
    };
    let outer: Vec<bool> = (0..loops.len())
        .map(|number| parent(&loops, number).is_none())
        .collect();
    // Curves shared between outlines are never kept, so a branched sketch is always copied.
    if !branched && outer.iter().all(|outer| *outer) {
        return Ok(None);
    }
    Ok(Some(
        loops
            .iter()
            .zip(outer)
            .filter(|(_, outer)| *outer)
            .flat_map(|(one, _)| one.curves.iter().copied())
            .collect(),
    ))
}

/// The outline around each group of lines that share corners, for a sketch of lines and
/// circles whose lines branch, such as two rectangles with a common side: every region is
/// extruded, so what is left is that outline. `None` for arcs, lines that cross or end on one
/// another's middle, lines drawn twice, and groups joined by a single line.
fn shared_outlines(geometry: &Value) -> Option<Vec<Loop>> {
    let points: Vec<(f64, f64)> = geometry
        .get("points")?
        .as_array()?
        .iter()
        .map(position)
        .collect::<Option<_>>()?;
    let joints = joints(&points)?;
    let at = |index: usize| points.get(index).copied();
    let mut lines: Vec<(usize, usize, usize, String)> = Vec::new();
    let mut circles = Vec::new();
    for (index, curve) in geometry.get("curves")?.as_array()?.iter().enumerate() {
        if curve.get("construction").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let end = |key: &str| {
            let point = usize::try_from(curve.get(key)?.as_u64()?).ok()?;
            joints.get(point).copied()
        };
        match text(curve, "type")? {
            "line" => {
                let (a, b) = (end("a")?, end("b")?);
                if a != b {
                    lines.push((index, a, b, id_text(curve.get("id")?)));
                }
            }
            "circle" => circles.push(curve.clone()),
            _ => return None,
        }
    }
    if lines.len() > MAX_CURVES {
        return None;
    }
    // The circles are loops of their own, found as in any sketch.
    let mut out = if circles.is_empty() {
        Vec::new()
    } else {
        let numbers: Vec<usize> = geometry
            .get("curves")?
            .as_array()?
            .iter()
            .enumerate()
            .filter(|(_, curve)| {
                text(curve, "type") == Some("circle")
                    && curve.get("construction").and_then(Value::as_bool) != Some(true)
            })
            .map(|(index, _)| index)
            .collect();
        let mut alone = geometry.clone();
        alone
            .as_object_mut()?
            .insert("curves".to_owned(), Value::Array(circles));
        let mut found = loops(&alone)?;
        for one in &mut found {
            for curve in &mut one.curves {
                *curve = *numbers.get(*curve)?;
            }
        }
        found
    };
    for (number, &(_, a, b, _)) in lines.iter().enumerate() {
        let (p, q) = (at(a)?, at(b)?);
        let twice = lines
            .iter()
            .skip(number + 1)
            .any(|&(_, c, d, _)| (c, d) == (a, b) || (c, d) == (b, a));
        let crossed = lines.iter().skip(number + 1).any(|&(_, c, d, _)| {
            at(c)
                .zip(at(d))
                .is_some_and(|other| cross_inside((p, q), other))
        });
        let touched = lines
            .iter()
            .flat_map(|&(_, c, d, _)| [c, d])
            .filter(|&c| c != a && c != b)
            .any(|c| {
                at(c).is_some_and(|r| {
                    let via = (r.0 - p.0).hypot(r.1 - p.1) + (q.0 - r.0).hypot(q.1 - r.1);
                    via - (q.0 - p.0).hypot(q.1 - p.1) < 1e-9
                })
            });
        if twice || crossed || touched {
            return None;
        }
    }
    let angle = |from: usize, to: usize| -> Option<f64> {
        let (p, q) = (at(from)?, at(to)?);
        Some((q.1 - p.1).atan2(q.0 - p.0))
    };
    let neighbors = |of: usize| {
        lines
            .iter()
            .enumerate()
            .filter_map(move |(line, &(_, a, b, _))| {
                (a == of)
                    .then_some((line, b))
                    .or_else(|| (b == of).then_some((line, a)))
            })
    };
    let mut corners: Vec<usize> = lines.iter().flat_map(|&(_, a, b, _)| [a, b]).collect();
    corners.sort_by(|&a, &b| {
        let key = |corner| at(corner).unwrap_or_default();
        key(a)
            .0
            .total_cmp(&key(b).0)
            .then(key(a).1.total_cmp(&key(b).1))
    });
    let mut seen = BTreeSet::new();
    for start in corners {
        if seen.contains(&start) {
            continue;
        }
        // Walk around the outside, counterclockwise from the leftmost corner: at each corner,
        // take the first line counterclockwise from the one walked in on.
        let first = neighbors(start)
            .min_by(|a, b| {
                let key = |to| angle(start, to).unwrap_or_default();
                key(a.1).total_cmp(&key(b.1))
            })?
            .1;
        let mut one = Loop {
            curves: Vec::new(),
            ids: BTreeSet::new(),
            outline: Vec::new(),
        };
        let (mut from, mut to) = (start, first);
        loop {
            let (curve, _, _, id) = lines
                .iter()
                .find(|&&(_, a, b, _)| (a, b) == (from, to) || (a, b) == (to, from))?;
            if !one.ids.insert(id.clone()) {
                return None;
            }
            one.curves.push(*curve);
            one.outline.push(at(from)?);
            let back = angle(to, from)?;
            let turn = |next: usize| {
                let turned =
                    (angle(to, next).unwrap_or(back) - back).rem_euclid(std::f64::consts::TAU);
                if turned < 1e-9 {
                    std::f64::consts::TAU
                } else {
                    turned
                }
            };
            let next = neighbors(to)
                .min_by(|a, b| turn(a.1).total_cmp(&turn(b.1)))?
                .1;
            (from, to) = (to, next);
            if (from, to) == (start, first) {
                break;
            }
        }
        // Everything connected to this outline belongs to it.
        let mut waiting = vec![start];
        while let Some(corner) = waiting.pop() {
            if seen.insert(corner) {
                waiting.extend(neighbors(corner).map(|(_, next)| next));
            }
        }
        out.push(one);
    }
    (!any_cross(&out)).then_some(out)
}

/// `geometry` with the lines and arcs that bound nothing marked as construction: an end of
/// theirs meets no other curve. Indices stay as they are.
fn without_dangling(geometry: &Value) -> Value {
    let mut geometry = geometry.clone();
    let points: Option<Vec<(f64, f64)>> = geometry
        .get("points")
        .and_then(Value::as_array)
        .and_then(|list| list.iter().map(position).collect());
    let Some(joints) = points.and_then(|points| joints(&points)) else {
        return geometry;
    };
    let Some(curves) = geometry.get_mut("curves").and_then(Value::as_array_mut) else {
        return geometry;
    };
    let solid = |curve: &Value| curve.get("construction").and_then(Value::as_bool) != Some(true);
    let ends = |curve: &Value| -> Option<[usize; 2]> {
        let end = |key: &str| {
            let index = usize::try_from(curve.get(key)?.as_u64()?).ok()?;
            joints.get(index).copied()
        };
        let (a, b) = (end("a")?, end("b")?);
        (a != b).then_some([a, b])
    };
    loop {
        let mut uses: BTreeMap<usize, usize> = BTreeMap::new();
        for curve in curves.iter().filter(|curve| solid(curve)) {
            for end in ends(curve).into_iter().flatten() {
                *uses.entry(end).or_default() += 1;
            }
        }
        let mut removed = false;
        for curve in curves.iter_mut().filter(|curve| solid(curve)) {
            let dangles =
                ends(curve).is_some_and(|ends| ends.iter().any(|end| uses.get(end) == Some(&1)));
            if let Some(curve) = curve.as_object_mut().filter(|_| dangles) {
                curve.insert("construction".to_owned(), Value::Bool(true));
                removed = true;
            }
        }
        if !removed {
            break;
        }
    }
    geometry
}

/// The smallest loop holding loop `number`.
fn parent(loops: &[Loop], number: usize) -> Option<usize> {
    let inner = loops.get(number)?;
    let &point = inner.outline.first()?;
    loops
        .iter()
        .enumerate()
        .filter(|(other, outer)| {
            *other != number && outer.area() > inner.area() && outer.holds(point)
        })
        .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
        .map(|(other, _)| other)
}

/// The indices of the curves that bound the selection, or `None` when the selection takes
/// every closed region.
pub(crate) fn boundary(
    profiles: Option<&Value>,
    geometry: &Value,
) -> Result<Option<BTreeSet<usize>>, String> {
    let Some(profiles) = profiles.filter(|p| !p.is_null()) else {
        return Ok(None);
    };
    let ids = |value: &Value| -> Option<BTreeSet<String>> {
        Some(value.as_array()?.iter().map(id_text).collect())
    };
    // The loops the selection lists, and whether they are region outlines (`curves`) or whole
    // boundaries (outlines and holes).
    let (listed, outlines): (Vec<BTreeSet<String>>, bool) = match text(profiles, "type") {
        // Every contour, a loop inside another staying its hole.
        Some("drawn_material") => return Ok(None),
        // Every profile, a loop inside another filled: only the outer boundaries.
        Some("all") => return outer_boundaries(geometry),
        Some("curves") => {
            if profiles
                .get("sides")
                .and_then(Value::as_array)
                .is_some_and(|sides| !sides.is_empty())
            {
                return Err(refused());
            }
            let listed = profiles
                .get("loops")
                .and_then(Value::as_array)
                .and_then(|loops| loops.iter().map(ids).collect::<Option<_>>())
                .ok_or_else(refused)?;
            (listed, true)
        }
        Some("whole_boundaries") => {
            let mut listed = Vec::new();
            for profile in profiles
                .get("profiles")
                .and_then(Value::as_array)
                .ok_or_else(refused)?
            {
                listed.push(profile.get("outer").and_then(ids).ok_or_else(refused)?);
                for hole in profile
                    .get("holes")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                {
                    listed.push(ids(hole).ok_or_else(refused)?);
                }
            }
            (listed, false)
        }
        _ => return Err(refused()),
    };
    let loops = loops(geometry).ok_or_else(refused)?;
    let mut times = vec![0_usize; loops.len()];
    for wanted in &listed {
        let found = loops
            .iter()
            .position(|one| &one.ids == wanted)
            .ok_or_else(refused)?;
        if let Some(count) = times.get_mut(found) {
            *count += 1;
        }
    }
    let selected = |number: usize| times.get(number).is_some_and(|count| *count > 0);
    let mut curves = BTreeSet::new();
    for (number, one) in loops.iter().enumerate() {
        let bounds = if outlines {
            selected(number) != parent(&loops, number).is_some_and(selected)
        } else {
            times.get(number).is_some_and(|count| count % 2 == 1)
        };
        if bounds {
            curves.extend(one.curves.iter().copied());
        }
    }
    if curves.is_empty() {
        return Err(refused());
    }
    Ok(Some(curves))
}
