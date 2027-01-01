//! Extrusions that end at a plane at a slant to their sketch.
//!
//! SolidCraft's To Object and From Object take a construction plane and follow its slope, so the
//! material is what lies between the two planes, or between the sketch and one plane.
//!
//! For an open profile the planes are measured over the whole closed region, not the drawn curves.

use serde_json::{json, Map, Value};

use super::super::open_region;
use super::super::sketch::{along, dot, minus, number, p2, unit, v3, V3};
use super::ALONG_NORMAL;

/// The smallest absolute cosine between a limiting plane's normal and the sketch normal. SolidCraft
/// starts an extrusion at a level, not on the plane, when it runs closer than this along it.
const LEAST_SLOPE: f64 = 0.1;

/// A distance in millimeters below which two heights are the same.
const SAME: f64 = 1e-6;

/// A limiting plane of the design, with a unit normal.
struct Limit {
    origin: V3,
    normal: V3,
    x: V3,
}

/// What the sketch gives the planes to be measured against.
pub(super) struct Base {
    pub normal: V3,
    pub forward: bool,
    /// Why the rest of the feature cannot take a slanted end, when it cannot.
    pub unfit: Option<&'static str>,
}

/// The slanted plane ends of one extrusion.
pub(super) struct Ends {
    /// Where the first side ends.
    to: Limit,
    /// Where a second side ends; without it the material starts on the sketch.
    from: Option<Limit>,
    normal: V3,
    forward: bool,
}

/// The ends of an extrusion whose plane ends include a slanted one, or `None` when the ordinary
/// mapping reads it.
pub(super) fn ends(
    extent: Option<&Value>,
    base: &Base,
    target: crate::SolidCraftVersion,
) -> Result<Option<Ends>, String> {
    let Some(extent) = extent else {
        return Ok(None);
    };
    let sides: &[&str] = match extent.get("kind").and_then(Value::as_str) {
        Some("one_sided") => &["side"],
        Some("two_sided") => &["first", "second"],
        _ => return Ok(None),
    };
    let mut stated = Vec::new();
    for side in sides {
        let Some(termination) = extent
            .get(side)
            .and_then(|side| side.get("termination"))
            .filter(|end| end.get("kind").and_then(Value::as_str) == Some("to_plane"))
        else {
            return Ok(None);
        };
        stated.push(termination.get("plane"));
    }
    // The ordinary mapping reads a level plane by its height and needs no axis on it.
    let level = |plane: &Option<&Value>| {
        plane
            .and_then(|plane| v3(plane.get("normal")))
            .and_then(unit)
            .is_some_and(|normal| dot(normal, base.normal).abs() >= ALONG_NORMAL)
    };
    if stated.iter().all(level) {
        return Ok(None);
    }
    let planes = stated
        .into_iter()
        .map(limit)
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(why) = base.unfit {
        return Err(format!(
            "an extrude to a plane at a slant to its sketch is not supported yet {why}"
        ));
    }
    if sides.iter().any(|side| {
        extent
            .get(side)
            .and_then(|side| number(side.get("draft")))
            .is_some_and(|draft| draft != 0.0)
    }) {
        return Err("a taper to a plane at a slant to the sketch is not supported yet".to_owned());
    }
    // The plane is written where it is stored, so an offset from it would be lost.
    if sides.iter().any(|side| {
        extent
            .get(side)
            .and_then(|side| side.get("termination"))
            .and_then(|end| number(end.get("offset")))
            .is_some_and(|offset| offset != 0.0)
    }) {
        return Err(
            "an offset from an end plane at a slant to the sketch is not supported yet".to_owned(),
        );
    }
    if planes
        .iter()
        .any(|plane| dot(plane.normal, base.normal).abs() < LEAST_SLOPE)
    {
        return Err(
            "its limiting plane runs almost along the extrusion, which is not supported yet"
                .to_owned(),
        );
    }
    if !crate::VersionGate::SlantedPlaneExtent.supported(target) {
        return Err("an extrude to a plane at a slant to its sketch needs SolidCraft 0.69 or newer; choose a newer target to keep this feature editable".to_owned());
    }
    // The first side ends along the direction, so it is To Object; a second one is From Object.
    let mut planes = planes.into_iter();
    let to = planes.next().ok_or("its extent has no side")?;
    Ok(Some(Ends {
        to,
        from: planes.next(),
        normal: base.normal,
        forward: base.forward,
    }))
}

/// The height above a sketch plane with normal `normal`, along it, of `plane` over `point`.
fn height(plane: &Limit, normal: V3, point: &V3) -> f64 {
    dot(minus(plane.origin, *point), plane.normal) / dot(normal, plane.normal)
}

/// Points of the model whose convex hull holds the curves of `rows`, which are stated in the
/// sketch coordinates of `frame`: origin, x and y. `None` for a curve with no such points.
pub(super) fn outline([origin, x, y]: [V3; 3], rows: &[Value]) -> Option<Vec<V3>> {
    // The control points of splines and elliptical arcs.
    let mut points = open_region::spline_poles(rows);
    for row in rows {
        if row.get("construction").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let g = row.get("geometry")?;
        match g.get("kind").and_then(Value::as_str)? {
            "line" => points.extend([p2(g.get("start"))?, p2(g.get("end"))?]),
            "arc" | "circle" => {
                let [u, v] = p2(g.get("center"))?;
                let r = number(g.get("radius"))?;
                points.extend([
                    [u - r, v - r],
                    [u + r, v - r],
                    [u + r, v + r],
                    [u - r, v + r],
                ]);
            }
            "nurbs" | "ellipse" | "point" => {}
            _ => return None,
        }
    }
    (!points.is_empty()).then(|| {
        points
            .into_iter()
            .map(|[u, v]| along(along(origin, u, x), v, y))
            .collect()
    })
}

impl Ends {
    /// The lowest and highest height the material reaches over `point` of a sketch plane with
    /// normal `normal`.
    pub(super) fn span(&self, normal: V3, point: &V3) -> (f64, f64) {
        let start = self
            .from
            .as_ref()
            .map_or(0.0, |plane| height(plane, normal, point));
        let end = height(&self.to, normal, point);
        (start.min(end), start.max(end))
    }

    /// The heights the material reaches over the convex hull of the curves of `rows`, in the
    /// sketch frame origin, x, y and normal. The planes are linear, so the hull's points give it.
    pub(super) fn range(
        &self,
        [origin, x, y, normal]: [V3; 4],
        rows: &[Value],
    ) -> Option<(f64, f64)> {
        let points = outline([origin, x, y], rows)?;
        let (low, high) = points
            .iter()
            .map(|point| self.span(normal, point))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), (a, b)| {
                (low.min(a), high.max(b))
            });
        (low.is_finite() && high.is_finite()).then_some((low, high))
    }

    /// The SolidCraft extent. `samples` gives points on the boundary of the region that is
    /// extruded, on the sketch.
    pub(super) fn extent(&self, samples: &[V3]) -> Result<Map<String, Value>, String> {
        let (to, from) = (&self.to, self.from.as_ref());
        let travel = if self.forward { 1.0 } else { -1.0 };
        let (mut ahead, mut behind) = (false, false);
        for point in samples {
            let start = from.map_or(0.0, |plane| height(plane, self.normal, point));
            let gap = height(to, self.normal, point) - start;
            if !gap.is_finite() {
                return Err("the position of its limiting plane is not usable".to_owned());
            }
            ahead |= gap > SAME;
            behind |= gap < -SAME;
        }
        if ahead && behind {
            return Err(if from.is_some() {
                "its limiting planes cross over the profile, so part of it would have no extent"
            } else {
                "its limiting plane crosses the sketch inside the profile, so part of it would have no extent"
            }
            .to_owned());
        }
        if !ahead && !behind {
            return Err(
                "both ends of its span are at the same place, so it has no length".to_owned(),
            );
        }
        // With two planes the material lies between them, whichever way the source runs.
        if from.is_none() && (if ahead { 1.0 } else { -1.0 }) != travel {
            return Err("its terminating plane is not along the selected extrude side".to_owned());
        }
        let mut out = Map::new();
        out.insert(
            "direction".to_owned(),
            json!(if self.forward { "positive" } else { "negative" }),
        );
        out.insert("distance".to_owned(), json!("0 mm"));
        out.insert("to".to_owned(), json!(to.origin));
        out.insert("to_ref".to_owned(), reference(to));
        if let Some(from) = from {
            out.insert("from".to_owned(), json!(from.origin));
            out.insert("from_ref".to_owned(), reference(from));
        }
        Ok(out)
    }
}

fn limit(plane: Option<&Value>) -> Result<Limit, String> {
    let plane = plane.ok_or("its terminating plane is missing")?;
    let origin = v3(plane.get("origin")).ok_or("its terminating plane origin is malformed")?;
    let normal = v3(plane.get("normal"))
        .and_then(unit)
        .ok_or("its terminating plane normal is malformed")?;
    let stated = v3(plane.get("u_axis")).ok_or("its terminating plane axes are malformed")?;
    let x = unit(along(stated, -dot(stated, normal), normal))
        .ok_or("its terminating plane axes are malformed")?;
    Ok(Limit { origin, normal, x })
}

/// The plane as a SolidCraft object reference.
fn reference(plane: &Limit) -> Value {
    let (n, x) = (plane.normal, plane.x);
    let y = [
        n[1] * x[2] - n[2] * x[1],
        n[2] * x[0] - n[0] * x[2],
        n[0] * x[1] - n[1] * x[0],
    ];
    json!({"type": "plane", "plane": {"type": "custom", "plane": {
        "origin": plane.origin, "x_dir": x, "y_dir": y}}})
}

#[cfg(test)]
mod tests;
