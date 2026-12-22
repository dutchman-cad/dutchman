//! Selected sketch regions, drawn as a copy of the sketch that holds only the curves bounding
//! them, so that the macro's features can take every closed region of that copy.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::generate::text;

/// Sketches with more curves than this are not split into regions.
const MAX_CURVES: usize = 2_000;
/// Straight pieces standing for an arc or circle when loops are compared.
const PIECES: usize = 32;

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

fn loops(geometry: &Value) -> Option<Vec<Loop>> {
    let list = |key: &str| geometry.get(key).and_then(Value::as_array);
    let points: Vec<(f64, f64)> = list("points")?
        .iter()
        .map(|point| -> Option<(f64, f64)> {
            let pos = point.get("pos")?.as_array()?;
            Some((pos.first()?.as_f64()?, pos.get(1)?.as_f64()?))
        })
        .collect::<Option<_>>()?;
    let mut curves = Vec::new();
    for (index, curve) in list("curves")?.iter().enumerate() {
        if curve.get("construction").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let at = |key: &str| -> Option<(usize, (f64, f64))> {
            let point = usize::try_from(curve.get(key)?.as_u64()?).ok()?;
            Some((point, *points.get(point)?))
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
            _ => return None,
        };
        curves.push(Curve {
            index,
            id,
            ends,
            outline,
        });
    }
    if curves.len() > MAX_CURVES {
        return None;
    }
    let mut at_point: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (number, curve) in curves.iter().enumerate() {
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
    for (start, curve) in curves.iter().enumerate() {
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
                let curve = curves.get(next)?;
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
    for (number, one) in out.iter().enumerate() {
        for other in out.iter().skip(number + 1) {
            if edges(&one.outline).any(|a| edges(&other.outline).any(|b| cross_inside(a, b))) {
                return None;
            }
        }
    }
    Some(out)
}

/// The curves of the loops no other loop holds, or `None` when no loop is inside another, so
/// that the sketch can be taken as it is.
fn outer_boundaries(geometry: &Value) -> Result<Option<BTreeSet<usize>>, String> {
    let why = || {
        "extrusions of all regions of a sketch whose curves cross or branch are not supported yet in SolidWorks output"
            .to_owned()
    };
    let loops = loops(&without_dangling(geometry)).ok_or_else(why)?;
    let outer: Vec<bool> = (0..loops.len())
        .map(|number| parent(&loops, number).is_none())
        .collect();
    if outer.iter().all(|outer| *outer) {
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

/// `geometry` with the lines and arcs that bound nothing marked as construction: an end of
/// theirs meets no other curve. Indices stay as they are.
fn without_dangling(geometry: &Value) -> Value {
    let mut geometry = geometry.clone();
    let Some(curves) = geometry.get_mut("curves").and_then(Value::as_array_mut) else {
        return geometry;
    };
    let solid = |curve: &Value| curve.get("construction").and_then(Value::as_bool) != Some(true);
    let ends = |curve: &Value| -> Option<[u64; 2]> {
        let (a, b) = (curve.get("a")?.as_u64()?, curve.get("b")?.as_u64()?);
        (a != b).then_some([a, b])
    };
    loop {
        let mut uses: BTreeMap<u64, usize> = BTreeMap::new();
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
