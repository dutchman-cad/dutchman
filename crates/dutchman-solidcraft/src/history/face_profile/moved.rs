//! Points on the faces one step offsets or shifts, when it takes round faces or several faces.
//!
//! An offset takes all its faces at once, so they may be neighbors. A round one is a whole
//! cylinder, or a band of a cylinder or a cone between two circular edges ([`super::stated`]). A
//! boundary alone fits other surfaces too, so the source has to name the surface. Only a plain
//! cylindrical wall does without: the replay has to have a cylinder of its size in its place.
//!
//! A shift is written as one step for each face. That gives the shape of the one source step only
//! where no face changes another one's boundary, so the faces must be [`separate`].

use super::super::faces::historical_surface;
use super::MOVE_NOT_FLAT as NOT_PLANAR;
use super::*;
use std::collections::BTreeSet;

/// The picks of an offset, and what the replay has to confirm about them.
#[derive(Debug)]
pub(in super::super) struct Offset {
    /// One point on each face, in the order of the selection.
    pub(in super::super) points: Vec<V3>,
    /// The cylindrical faces to find with their whole boundary on the body before the step.
    pub(in super::super) proofs: Vec<Proof>,
    /// Whether the step needs its result compared: a face is round, or only its boundary is flat
    /// and the source doesn't state a plane.
    pub(in super::super) compared: bool,
}

fn picked(value: &Value) -> Result<&[Value], String> {
    value
        .get("faces")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .filter(|ids| !ids.is_empty() && ids.len() <= FACES)
        .ok_or_else(|| "its face selection is empty or exceeds the face limit".to_owned())
}

/// The selection `value` with only its face `id`.
fn alone(value: &Value, id: &Value) -> Value {
    json!({"state": value.get("state"), "faces": [id]})
}

/// The face at `at` of `count` picked ones, as a reason names it.
fn which(at: usize, count: usize) -> String {
    if count == 1 {
        "the picked face".to_owned()
    } else {
        format!("picked face {} of {count}", at.saturating_add(1))
    }
}

/// A point on every face `value` selects for an offset. `edges_of` gives every edge around a face
/// of the input, by the states the source stores.
pub(in super::super) fn offset(
    feature: &Value,
    value: &Value,
    edges_of: &dyn Fn(&str) -> Option<BTreeSet<String>>,
    ctx: &Context,
) -> Result<Offset, String> {
    let supported = crate::VersionGate::SeveralFaceMoves.supported(ctx.target_version);
    if !supported {
        return planar_points(feature, value, ctx).map(|points| Offset {
            points,
            proofs: Vec::new(),
            compared: false,
        });
    }
    let ids = picked(value)?;
    let mut out = Offset {
        points: Vec::new(),
        proofs: Vec::new(),
        compared: false,
    };
    for (at, id) in ids.iter().enumerate() {
        let one = alone(value, id);
        let surface = historical_surface(ctx, feature, Some(&one));
        if let Some(kind @ ("cylinder" | "cone")) = surface {
            let (point, proof) = round_face(feature, &one, id, kind, edges_of, ctx)
                .map_err(|why| format!("{NOT_PLANAR}: {} {why}", which(at, ids.len())))?;
            out.points.push(point);
            out.proofs.extend(proof);
            out.compared = true;
            continue;
        }
        let free = matches!(surface, Some("nurbs" | "polygonal" | "transformed"));
        let reason = match planar_points(feature, &one, ctx) {
            // One circle can bound a dome as well, and then its middle is not on the face.
            Ok(_) if matches!(surface, Some("sphere" | "torus")) => NOT_PLANAR.to_owned(),
            Ok(points) => {
                out.points.extend(points);
                // A bulge can have a flat boundary too, and then the point is not on it.
                out.compared |= surface != Some("plane");
                continue;
            }
            Err(reason) => reason,
        };
        if matches!(surface, None | Some("unknown")) {
            if let Some((point, proof)) = plain_wall(feature, &one, ctx) {
                out.points.push(point);
                out.proofs.push(proof);
                out.compared = true;
                continue;
            }
        }
        let shape = match surface {
            Some("sphere") => "part of a sphere",
            Some("torus") => "part of a torus",
            _ if free => "a free-form face",
            _ => return Err(reason),
        };
        return Err(format!(
            "{NOT_PLANAR}: {} is {shape}; only flat faces and bands of a cylinder or a cone can be offset",
            which(at, ids.len())
        ));
    }
    Ok(out)
}

/// A point on the plain cylindrical wall `one` selects, as its boundary has it, and the proof that
/// finds it on a cylinder of the replay. `None` for any other boundary.
fn plain_wall(feature: &Value, one: &Value, ctx: &Context) -> Option<(V3, Proof)> {
    let faces = boundaries(feature, one, ctx).ok()?;
    let [face] = faces.as_slice() else {
        return None;
    };
    let cylinder = cylinder_carrier(face, false).ok()?;
    let proof = cylinder_proof(face.clone(), &cylinder).ok()?;
    Some((cylinder_pick(cylinder).ok()?, proof))
}

/// A point on the round face `id`, which `one` selects, and the proof that finds it again. A band
/// without such a proof rests on the comparison of the step's result alone.
fn round_face(
    feature: &Value,
    one: &Value,
    id: &Value,
    kind: &str,
    edges_of: &dyn Fn(&str) -> Option<BTreeSet<String>>,
    ctx: &Context,
) -> Result<(V3, Option<Proof>), String> {
    if kind == "cylinder" {
        if let Some((point, proof)) = plain_wall(feature, one, ctx) {
            return Ok((point, Some(proof)));
        }
    }
    let state = input_state(feature, one, ctx)?;
    let name = id.as_str().ok_or(BAD)?;
    // Without the full list, an edge that is not known could bound a hole at the picked point.
    let edges = edges_of(name).ok_or_else(|| {
        format!("is part of a {kind}, and the file doesn't list every edge around it")
    })?;
    let point = band_point(feature, one, &state, name, &edges, ctx).ok_or_else(|| {
        format!("is part of a {kind} that isn't one band between two circular edges")
    })?;
    Ok((point, None))
}

/// Adapts a fully listed round band to this base's stated-surface reader. The two rims give
/// the radii and slope only after the source has identified a cylinder or a circular cone;
/// the mandatory result comparison still checks the rebuilt body.
fn band_point(
    feature: &Value,
    one: &Value,
    state: &Value,
    name: &str,
    expected: &BTreeSet<String>,
    ctx: &Context,
) -> Option<V3> {
    let rows = state.get("edge_geometry")?.as_array()?;
    let mut seen = BTreeSet::new();
    let mut count = 0usize;
    for row in rows.iter().filter(|row| {
        row.get("faces")
            .and_then(Value::as_array)
            .is_some_and(|faces| faces.iter().any(|face| face.as_str() == Some(name)))
    }) {
        seen.insert(row.get("edge")?.as_str()?.to_owned());
        count = count.checked_add(1)?;
    }
    if seen != *expected || count != expected.len() {
        return None;
    }
    let faces = boundaries(feature, one, ctx).ok()?;
    let [face] = faces.as_slice() else {
        return None;
    };
    let carrier = super::super::faces::historical_carrier(ctx, feature, Some(one))?;
    let mut surface = carrier.get("surface")?.clone();
    let kind = surface.get("kind")?.as_str()?.to_owned();
    if !matches!(kind.as_str(), "cylinder" | "cone") {
        return None;
    }
    if kind == "cone"
        && surface
            .get("ratio")
            .is_some_and(|v| number(Some(v)) != Some(1.0))
    {
        return None;
    }
    let axis = unit(v3(surface.get("axis"))?)?;
    let origin = v3(surface.get("origin"))?;
    let rims: Vec<(V3, f64)> = face
        .edges
        .iter()
        .filter_map(|edge| match edge {
            Edge::Circle { center, radius, .. } | Edge::Arc { center, radius, .. } => {
                Some((*center, *radius))
            }
            _ => None,
        })
        .collect();
    let [(a, ra), (b, rb)] = rims.as_slice() else {
        return None;
    };
    let height = dot(sub(*b, *a), axis);
    if height.abs() <= NEAR
        || norm(cross(sub(*a, origin), axis)) > NEAR
        || norm(cross(sub(*b, origin), axis)) > NEAR
    {
        return None;
    }
    let growth = (rb - ra) / height;
    if kind == "cylinder" && growth.abs() > ANGLE {
        return None;
    }
    // Existing surface values remain authoritative; fill only values the input leaves out.
    if surface.get("radius").is_none() {
        let radius = ra - growth * dot(sub(*a, origin), axis);
        if !radius.is_finite() || radius < 0.0 {
            return None;
        }
        surface
            .as_object_mut()?
            .insert("radius".to_owned(), json!(radius));
    }
    if kind == "cone" && surface.get("half_angle").is_none() {
        surface
            .as_object_mut()?
            .insert("half_angle".to_owned(), json!(growth.atan()));
    }
    stated::point(face, &surface)
}

/// A picked face with what lies around it.
struct Surrounded<'a> {
    name: &'a str,
    boundary: Boundary,
    beside: BTreeSet<&'a str>,
}

impl Surrounded<'_> {
    /// How this face and `other` are neighbors, if they are.
    fn meets(&self, other: &Self) -> Option<&'static str> {
        let corner = |a: &Edge, b: &Edge| {
            let ((a, b), (c, d)) = (a.ends(), b.ends());
            close(a, c) || close(a, d) || close(b, c) || close(b, d)
        };
        if self.beside.contains(other.name)
            || other.beside.contains(self.name)
            || meet_along_an_edge(&[self.boundary.clone(), other.boundary.clone()])
        {
            Some("share an edge")
        } else if self
            .boundary
            .edges
            .iter()
            .any(|a| other.boundary.edges.iter().any(|b| corner(a, b)))
        {
            Some("meet at a corner")
        } else if !self.beside.is_disjoint(&other.beside) {
            Some("border the same face")
        } else {
            None
        }
    }
}

/// One face of a shift.
#[derive(Debug)]
pub(in super::super) struct Shifted {
    /// The selection of this face alone.
    pub(in super::super) one: Value,
    /// A point on it.
    pub(in super::super) point: V3,
    /// Whether it is a cone. SolidCraft's replay doesn't describe one, so the face can't be found
    /// there again and rests on the comparison of the step's result alone.
    pub(in super::super) cone: bool,
}

/// A point on the whole conical face that `one` selects as `id`, between two full circles.
fn whole_cone(
    feature: &Value,
    one: &Value,
    id: &Value,
    edges_of: &dyn Fn(&str) -> Option<BTreeSet<String>>,
    ctx: &Context,
) -> Result<V3, String> {
    let (point, _) = round_face(feature, one, id, "cone", edges_of, ctx)?;
    let whole = boundaries(feature, one, ctx)?
        .iter()
        .flat_map(|face| &face.edges)
        .all(|edge| !matches!(edge, Edge::Arc { .. }));
    if whole {
        Ok(point)
    } else {
        Err("is part of a cone that doesn't go all the way around".to_owned())
    }
}

/// Every face `value` selects, with a point on it, when no two of them share an edge, a corner, or
/// a neighbor. Then shifting one leaves the surfaces around every other one alone, and so its
/// boundary, and the order of the shifts doesn't matter. `edges_of` is as for [`offset`].
pub(in super::super) fn separate(
    feature: &Value,
    value: &Value,
    edges_of: &dyn Fn(&str) -> Option<BTreeSet<String>>,
    ctx: &Context,
) -> Result<Vec<Shifted>, String> {
    let ids = picked(value)?;
    let state = input_state(feature, value, ctx)?;
    let rows = state
        .get("edge_geometry")
        .and_then(Value::as_array)
        .filter(|rows| rows.len() <= 10_000)
        .ok_or(NO_EDGE_GEOMETRY)?;
    let mut total = 0usize;
    let mut faces: Vec<Surrounded<'_>> = Vec::new();
    let mut out = Vec::new();
    for (at, id) in ids.iter().enumerate() {
        let name = id.as_str().ok_or(BAD)?;
        let this = which(at, ids.len());
        if faces.iter().any(|face| face.name == name) {
            return Err(format!("{this} is picked more than once"));
        }
        let one = alone(value, id);
        let cone = historical_surface(ctx, feature, Some(&one)) == Some("cone");
        let point = if cone {
            whole_cone(feature, &one, id, edges_of, ctx)
                .map_err(|why| format!("{this} cannot be moved yet: it {why}"))?
        } else {
            transform_points(feature, &one, ctx)
                .map_err(|why| format!("{this} cannot be moved: {why}"))?
                .pop()
                .ok_or(BAD)?
        };
        let boundary = boundaries(feature, &one, ctx)?.pop().ok_or(BAD)?;
        total = total.saturating_add(boundary.edges.len());
        if total > EDGES {
            return Err("its faces have more boundary edges than the face limit".to_owned());
        }
        let flat = plane(std::slice::from_ref(&boundary), &samples(&boundary)).is_ok();
        let mut beside = BTreeSet::new();
        for row in rows {
            let Some(listed) = row.get("faces").and_then(Value::as_array) else {
                continue;
            };
            if !listed.contains(id) {
                continue;
            }
            let others: Vec<&str> = listed
                .iter()
                .filter(|other| *other != id)
                .filter_map(Value::as_str)
                .collect();
            // Only the seam of a whole cylinder or cone has the same face on both sides.
            if ids.len() > 1
                && others.is_empty()
                && (flat || !matches!(edge(row)?, Edge::Line { .. }))
            {
                return Err(format!(
                    "the file doesn't say which face is beside an edge of {this}, so whether its faces are neighbors is not known"
                ));
            }
            beside.extend(others);
        }
        let face = Surrounded {
            name,
            boundary,
            beside,
        };
        for (earlier, other) in faces.iter().enumerate() {
            if let Some(how) = other.meets(&face) {
                return Err(format!(
                    "picked faces {} and {} of {} {how}, so moving them one after the other could give another shape than moving them together; this is not supported yet",
                    earlier.saturating_add(1),
                    at.saturating_add(1),
                    ids.len()
                ));
            }
        }
        faces.push(face);
        out.push(Shifted { one, point, cone });
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
