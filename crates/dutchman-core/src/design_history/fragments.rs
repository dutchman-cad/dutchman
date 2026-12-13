//! Conservative analytic reconstruction of design fragment references.
use super::{scalar, text};
use serde_json::{json, Value};
use std::{collections::BTreeMap, f64::consts::TAU};
const EPS: f64 = 1e-7;
type P = (f64, f64);
fn sub(a: P, b: P) -> P {
    (a.0 - b.0, a.1 - b.1)
}
fn dot(a: P, b: P) -> f64 {
    a.0 * b.0 + a.1 * b.1
}
fn cross(a: P, b: P) -> f64 {
    a.0 * b.1 - a.1 * b.0
}
fn near(a: P, b: P) -> bool {
    let d = sub(a, b);
    dot(d, d) <= EPS * EPS
}
fn point(v: &Value) -> Result<P, String> {
    Ok((scalar(v, "u")?, scalar(v, "v")?))
}
#[derive(Clone, Copy, PartialEq)]
struct Ellipse {
    center: P,
    axis: P,
    radii: P,
    start: f64,
    end: f64,
    closed: bool,
}
impl Ellipse {
    fn local(self, p: P) -> P {
        let d = sub(p, self.center);
        (
            dot(d, self.axis) / self.radii.0,
            cross(self.axis, d) / self.radii.1,
        )
    }
    fn world(self, p: P) -> P {
        let (x, y) = (p.0 * self.radii.0, p.1 * self.radii.1);
        (
            self.center.0 + self.axis.0 * x - self.axis.1 * y,
            self.center.1 + self.axis.1 * x + self.axis.0 * y,
        )
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Curve {
    Line(P, P),
    Round(P, f64, f64, f64, bool),
    Oval(Ellipse),
}
impl Curve {
    fn read(v: &Value) -> Result<Self, String> {
        let p = |k| point(v.get(k).unwrap_or(&Value::Null));
        match text(v, "kind") {
            Some("line") => Ok(Self::Line(p("start")?, p("end")?)),
            Some("circle" | "arc") => {
                let closed = text(v, "kind") == Some("circle");
                let a = if closed {
                    0.
                } else {
                    scalar(v, "start_angle")?
                };
                let b = if closed {
                    TAU
                } else {
                    a + (scalar(v, "end_angle")? - a).rem_euclid(TAU)
                };
                let r = scalar(v, "radius")?;
                if r <= EPS {
                    return Err("fragment circle radius is too small".into());
                }
                Ok(Self::Round(p("center")?, r, a, b, closed))
            }
            Some("ellipse") => {
                let angle = scalar(v, "major_angle")?;
                let radii = (scalar(v, "major_radius")?, scalar(v, "minor_radius")?);
                if radii.0 <= EPS || radii.1 <= EPS || radii.1 > radii.0 {
                    return Err("fragment ellipse radii are not supported yet".into());
                }
                let (start, end, closed) = match v.get("bounds") {
                    None => (0., TAU, true),
                    Some(bounds) => {
                        let [start, end] = bounds
                            .as_array()
                            .map(Vec::as_slice)
                            .ok_or("fragment ellipse bounds are missing")?
                        else {
                            return Err("fragment ellipse bounds are missing".into());
                        };
                        let start = start.as_f64().ok_or("fragment ellipse start is missing")?;
                        let end = end.as_f64().ok_or("fragment ellipse end is missing")?;
                        if end <= start || end - start > TAU {
                            return Err("fragment ellipse interval is not supported yet".into());
                        }
                        (start, end, false)
                    }
                };
                Ok(Self::Oval(Ellipse {
                    center: p("center")?,
                    axis: (angle.cos(), angle.sin()),
                    radii,
                    start,
                    end,
                    closed,
                }))
            }
            other => Err(format!(
                "fragment intersections with {} are not supported yet",
                other.unwrap_or("unstated curves")
            )),
        }
    }
    // Only equivalent bounded carriers can share fragment numbering. Collinear
    // curves with different extents take the endpoint-cut and source-face proof path.
    fn same_carrier(self, other: Self) -> bool {
        match (self, other) {
            (Self::Line(a, b), Self::Line(c, d)) => {
                !near(a, b) && ((near(a, c) && near(b, d)) || (near(a, d) && near(b, c)))
            }
            _ => self == other,
        }
    }
    fn bounds(self) -> (f64, f64) {
        match self {
            Self::Line(..) => (0., 1.),
            Self::Round(_, _, a, b, _) => (a, b),
            Self::Oval(e) => (e.start, e.end),
        }
    }
    fn closed(self) -> bool {
        matches!(
            self,
            Self::Round(_, _, _, _, true) | Self::Oval(Ellipse { closed: true, .. })
        )
    }
    fn at(self, t: f64) -> P {
        match self {
            Self::Line(a, b) => (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)),
            Self::Round(c, r, ..) => (c.0 + r * t.cos(), c.1 + r * t.sin()),
            Self::Oval(e) => e.world((t.cos(), t.sin())),
        }
    }
    fn parameter(self, p: P) -> Option<f64> {
        let (a, b) = self.bounds();
        let t = match self {
            Self::Line(x, y) => {
                let d = sub(y, x);
                if dot(d, d) <= EPS * EPS {
                    return None;
                }
                dot(sub(p, x), d) / dot(d, d)
            }
            Self::Round(c, _, start, ..) => start + (p.1 - c.1).atan2(p.0 - c.0).sub_angle(start),
            Self::Oval(e) => {
                let p = e.local(p);
                e.start + p.1.atan2(p.0).sub_angle(e.start)
            }
        };
        (t >= a - EPS && t <= b + EPS).then_some(t.clamp(a, b))
    }
}
trait Angle {
    fn sub_angle(self, a: f64) -> f64;
}
impl Angle for f64 {
    fn sub_angle(self, a: f64) -> f64 {
        (self - a).rem_euclid(TAU)
    }
}
// Each ellipse lies inside its major-radius circle and contains its minor-radius
// disk. Strict separation of these disks proves that the boundaries cannot meet.
fn separated(c: P, radii: P, d: P, other: P) -> bool {
    let delta = sub(d, c);
    let distance = delta.0.hypot(delta.1);
    distance.is_finite()
        && (distance > radii.0 + other.0 + EPS
            || distance + other.0 < radii.1 - EPS
            || distance + radii.0 < other.1 - EPS)
}

fn intersections(a: Curve, b: Curve) -> Result<Vec<P>, String> {
    match (a, b) {
        (Curve::Line(p, q), Curve::Oval(e)) => {
            let p = e.local(p);
            let q = e.local(q);
            if ![p.0, p.1, q.0, q.1]
                .iter()
                .all(|n| n.is_finite() && n.abs() <= 1e50)
            {
                return Err("fragment ellipse intersection exceeds the supported size".into());
            }
            let points =
                intersections(Curve::Line(p, q), Curve::Round((0., 0.), 1., 0., TAU, true))?;
            let points: Vec<_> = points.into_iter().map(|p| e.world(p)).collect();
            if points.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
                return Err("fragment ellipse intersection exceeds the supported size".into());
            }
            Ok(points)
        }
        (Curve::Oval(_), Curve::Line(..)) => intersections(b, a),
        (Curve::Oval(e), Curve::Oval(f)) if e.axis == f.axis && e.radii == f.radii => {
            let center = e.local(f.center);
            if ![center.0, center.1]
                .iter()
                .all(|n| n.is_finite() && n.abs() <= 1e50)
            {
                return Err("ellipse intersection exceeds the supported size".into());
            }
            let points = intersections(
                Curve::Round((0., 0.), 1., 0., TAU, true),
                Curve::Round(center, 1., 0., TAU, true),
            )
            .map_err(|reason| {
                if reason.contains("coincident") {
                    "coincident ellipse curves are not supported yet".to_owned()
                } else {
                    reason
                }
            })?;
            let points: Vec<_> = points.into_iter().map(|p| e.world(p)).collect();
            if points.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
                return Err("ellipse intersection exceeds the supported size".into());
            }
            Ok(points)
        }
        (Curve::Oval(e), Curve::Oval(f)) if separated(e.center, e.radii, f.center, f.radii) => {
            Ok(vec![])
        }
        (Curve::Oval(e), Curve::Oval(f))
            if e.center == f.center
                && e.axis == f.axis
                && ((e.radii.0 < f.radii.0 - EPS && e.radii.1 < f.radii.1 - EPS)
                    || (f.radii.0 < e.radii.0 - EPS && f.radii.1 < e.radii.1 - EPS)) =>
        {
            Ok(vec![])
        }
        (Curve::Oval(e), Curve::Round(c, r, ..)) | (Curve::Round(c, r, ..), Curve::Oval(e))
            if separated(e.center, e.radii, c, (r, r)) =>
        {
            Ok(vec![])
        }
        (Curve::Oval(_), _) | (_, Curve::Oval(_)) => {
            Err("intersections between these ellipse curves are not supported yet".into())
        }
        (Curve::Line(p, q), Curve::Line(r, s)) => {
            let d = sub(q, p);
            let e = sub(s, r);
            let det = cross(d, e);
            if det.abs() < EPS {
                let length = dot(d, d);
                if cross(sub(r, p), d).abs() < EPS {
                    if length <= EPS * EPS || dot(e, e) <= EPS * EPS {
                        return Err(
                            "coincident fragment carriers with zero length are not supported yet"
                                .into(),
                        );
                    }
                    // Preserve the existing no-cut behavior for disjoint and
                    // end-to-end segments. Only a bounded overlap adds cuts.
                    let along = |point| dot(sub(point, p), d) / length;
                    let (from, to) = (along(r), along(s));
                    let shared = from.max(to).min(1.) - from.min(to).max(0.);
                    if shared * length.sqrt() > EPS {
                        return Ok(vec![p, q, r, s]);
                    }
                }
                return Ok(vec![]);
            }
            Ok(vec![a.at(cross(sub(r, p), e) / det)])
        }
        (Curve::Line(p, q), Curve::Round(c, r, ..)) => {
            let d = sub(q, p);
            let f = sub(p, c);
            let aa = dot(d, d);
            if aa <= EPS * EPS {
                return Err("a fragment carrier has zero length".into());
            }
            let bb = 2. * dot(f, d);
            let disc = bb * bb - 4. * aa * (dot(f, f) - r * r);
            if disc < 0. {
                return Ok(vec![]);
            }
            Ok(vec![
                a.at((-bb - disc.sqrt()) / (2. * aa)),
                a.at((-bb + disc.sqrt()) / (2. * aa)),
            ])
        }
        (Curve::Round(..), Curve::Line(..)) => intersections(b, a),
        (Curve::Round(c, r, ..), Curve::Round(d, s, ..)) => {
            let delta = sub(d, c);
            let length = dot(delta, delta).sqrt();
            if length <= EPS {
                if (r - s).abs() <= EPS {
                    return Err("coincident fragment circles are not supported yet".into());
                }
                return Ok(vec![]);
            }
            if length > r + s + EPS || length < (r - s).abs() - EPS {
                return Ok(vec![]);
            }
            let x = (r * r - s * s + length * length) / (2. * length);
            let h = (r * r - x * x).max(0.).sqrt();
            let base = (c.0 + x * delta.0 / length, c.1 + x * delta.1 / length);
            Ok(vec![
                (base.0 - h * delta.1 / length, base.1 + h * delta.0 / length),
                (base.0 + h * delta.1 / length, base.1 - h * delta.0 / length),
            ])
        }
    }
}
/// Whole CurveRefs omit direction. Recover it from a unique endpoint chain,
/// without turning whole carriers into trimmed operands or considering unpicked
/// curves. Other curve families retain their existing whole-loop representation.
pub(super) fn whole_ring(
    boundary: &Value,
    geometries: &BTreeMap<String, Value>,
    hole: bool,
) -> Result<Value, String> {
    let edges = boundary
        .as_array()
        .ok_or("the selected boundary is not stated")?;
    if edges.is_empty() {
        return Err("it selects a sketch profile that does not exist".into());
    }
    if edges.len() > 4096 {
        return Err("the selected boundary exceeds the supported size".into());
    }
    let mut selected = BTreeMap::new();
    for edge in edges {
        let id = text(edge, "entity").ok_or("a region boundary has no curve")?;
        let geometry = geometries
            .get(id)
            .ok_or("a region boundary curve is not stated")?;
        if !matches!(
            text(geometry, "kind"),
            Some("line" | "arc" | "circle" | "ellipse")
        ) {
            return Ok(boundary.clone());
        }
        selected.insert(id.to_owned(), geometry.clone());
    }
    let mut result = ring(boundary, &selected)?;
    let closed_hole = hole
        && selected.len() == 1
        && selected.values().next().is_some_and(|g| {
            text(g, "kind") == Some("circle")
                || (text(g, "kind") == Some("ellipse") && g.get("bounds").is_none())
        });
    for edge in result.as_array_mut().into_iter().flatten() {
        if let Some(fields) = edge.as_object_mut() {
            fields.remove("interval");
            // A single closed hole has no endpoint to determine its direction;
            // its interior lies on the opposite side from the outer boundary.
            if closed_hole {
                fields.insert("reversed".into(), json!(true));
            }
        }
    }
    Ok(result)
}

pub(super) fn ring(
    boundary: &Value,
    geometries: &BTreeMap<String, Value>,
) -> Result<Value, String> {
    let edges = boundary
        .as_array()
        .ok_or("the fragment boundary is not stated")?;
    if edges.is_empty() || edges.len() > 4096 || geometries.len() > 4096 {
        return Err("the fragment arrangement exceeds the supported size".into());
    }
    let curves = geometries
        .iter()
        // Sketch points have no span and cannot split a profile carrier. A point
        // named by a boundary still fails the carrier lookup below.
        .filter(|(_, g)| text(g, "kind") != Some("point"))
        .map(|(id, g)| {
            Curve::read(g)
                .map(|c| (id.clone(), c))
                .map_err(|e| format!("entity {id}: {e}"))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let mut uses = Vec::new();
    let mut needs_face_proof = false;
    for edge in edges {
        let id = text(edge, "entity").ok_or("a fragment has no carrier")?;
        let c = *curves
            .get(id)
            .ok_or_else(|| format!("fragment carrier {id} is not stated"))?;
        let (mut a, mut b) = c.bounds();
        if let Some(f) = edge.get("fragment") {
            let k = f
                .get("index")
                .and_then(Value::as_u64)
                .ok_or("a fragment index is not stated")?;
            let n = f
                .get("count")
                .and_then(Value::as_u64)
                .ok_or("a fragment count is not stated")?;
            if n == 0 || n > 4096 || k >= n {
                return Err(format!("fragment {id} has an unsupported index or count"));
            }
            let mut cuts = Vec::new();
            for (other, d) in &curves {
                if other == id || c.same_carrier(*d) {
                    continue;
                }
                if let (Curve::Line(p, q), Curve::Line(r, s)) = (c, *d) {
                    let direction = sub(q, p);
                    if cross(direction, sub(s, r)).abs() < EPS
                        && cross(sub(r, p), direction).abs() < EPS
                    {
                        let length2 = dot(direction, direction);
                        let from = dot(sub(r, p), direction) / length2;
                        let to = dot(sub(s, p), direction) / length2;
                        let shared = from.max(to).min(1.) - from.min(to).max(0.);
                        needs_face_proof |= shared * length2.sqrt() > EPS;
                        if std::env::var_os("DUTCHMAN_REGION_CARRIERS").is_some() {
                            let length2 = dot(direction, direction);
                            let from = dot(sub(r, p), direction) / length2;
                            let to = dot(sub(s, p), direction) / length2;
                            let lo = from.min(to).max(0.);
                            let hi = from.max(to).min(1.);
                            let shape = if hi < lo - EPS {
                                "disjoint"
                            } else if (hi - lo).abs() <= EPS {
                                "touching"
                            } else if lo <= EPS && hi >= 1. - EPS {
                                "containing"
                            } else {
                                "overlapping"
                            };
                            eprintln!("REGION_CARRIERS shape={shape} carrier={id} other={other}");
                        }
                    }
                }
                for p in intersections(c, *d)? {
                    if d.parameter(p).is_some() {
                        if let Some(t) = c.parameter(p) {
                            if c.closed() || (t > a + EPS && t < b - EPS) {
                                cuts.push(t)
                            }
                        }
                    }
                }
            }
            cuts.sort_by(f64::total_cmp);
            cuts.dedup_by(|x, y| near(c.at(*x), c.at(*y)));
            // A single explicit fragment of an unsplit closed carrier starts at
            // its own parameter origin. Intersected carriers still need cut proof.
            if c.closed() && n == 1 && cuts.is_empty() {
                cuts.push(a);
            }
            let expected = if c.closed() { n } else { n - 1 };
            if cuts.len() as u64 != expected {
                if std::env::var_os("DUTCHMAN_REGION_COUNTS").is_some() {
                    eprintln!(
                        "REGION_COUNTS cut_proof closed={} index={} count={} expected={} found={}",
                        c.closed(),
                        k,
                        n,
                        expected,
                        cuts.len()
                    );
                }
                return Err(format!(
                    "{}fragment {id} cut count mismatch: expected {expected}, found {}",
                    if needs_face_proof {
                        "coincident fragment carriers are not supported yet: "
                    } else {
                        ""
                    },
                    cuts.len()
                ));
            }
            if c.closed() {
                let first = *cuts.first().ok_or("a closed fragment has no cuts")?;
                cuts.push(first + TAU);
            } else {
                cuts.insert(0, a);
                cuts.push(b);
            }
            let i = usize::try_from(k).map_err(|_| "the fragment index is too large")?;
            a = *cuts.get(i).ok_or("the fragment start is missing")?;
            b = *cuts.get(i + 1).ok_or("the fragment end is missing")?;
        }
        // Several picks can name the same bounded carrier and interval. Keep
        // one operand, but never collapse distinct spans merely by endpoints
        // (the two halves of a circle have the same endpoints).
        let duplicate = uses.iter().any(|(row, start, end): &(Value, P, P)| {
            let Some(other) = text(row, "entity").and_then(|id| curves.get(id)) else {
                return false;
            };
            let midpoint = row
                .get("interval")
                .and_then(Value::as_array)
                .and_then(|v| Some((v.first()?.as_f64()? + v.get(1)?.as_f64()?) / 2.));
            (c.same_carrier(*other) || matches!((c, *other), (Curve::Line(..), Curve::Line(..))))
                && ((near(*start, c.at(a)) && near(*end, c.at(b)))
                    || (near(*end, c.at(a)) && near(*start, c.at(b))))
                && midpoint.is_some_and(|t| near(other.at(t), c.at((a + b) / 2.)))
        });
        if duplicate {
            continue;
        }
        uses.push((json!({"entity":id,"interval":[a,b]}), c.at(a), c.at(b)));
    }
    let (row, start, mut end) = uses.remove(0);
    let mut ordered = vec![row];
    while !uses.is_empty() {
        let matches: Vec<_> = uses
            .iter()
            .enumerate()
            .flat_map(|(i, (_, a, b))| [(i, false, *a), (i, true, *b)])
            .filter(|(_, _, p)| near(*p, end))
            .collect();
        let [(i, reverse, _)] = matches.as_slice() else {
            return Err("fragment boundary does not close uniquely within sketch tolerance".into());
        };
        let (mut row, a, b) = uses.remove(*i);
        if let Some(o) = row.as_object_mut() {
            o.insert("reversed".into(), json!(reverse));
        }
        end = if *reverse { a } else { b };
        ordered.push(row);
    }
    if !near(start, end) {
        return Err("fragment boundary does not close within sketch tolerance".into());
    }
    if needs_face_proof {
        for row in &mut ordered {
            if let Some(fields) = row.as_object_mut() {
                fields.insert("_coincident_face_proof".into(), json!(true));
            }
        }
    }
    Ok(json!(ordered))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_carriers_recover_the_return_edge_without_trimming() {
        let geometries = BTreeMap::from([
            ("bottom".into(), line((0., 0.), (1., 0.))),
            ("diagonal".into(), line((1., 0.), (0., 1.))),
            ("return".into(), line((0., 0.), (0., 1.))),
            // Unselected geometry must not prevent the selected loop closing.
            ("unused".into(), json!({"kind":"nurbs"})),
        ]);
        let boundary = json!([{"entity":"bottom"},{"entity":"diagonal"},{"entity":"return"}]);
        let result = whole_ring(&boundary, &geometries, false).unwrap();
        assert_eq!(result[2]["reversed"], true);
        assert!(result
            .as_array()
            .unwrap()
            .iter()
            .all(|edge| edge.get("interval").is_none()));
    }

    #[test]
    fn whole_closed_hole_runs_opposite_to_the_outer_circle() {
        let geometries = BTreeMap::from([("circle".into(), circle(0.))]);
        let boundary = json!([{"entity":"circle"}]);
        let outer = whole_ring(&boundary, &geometries, false).unwrap();
        let hole = whole_ring(&boundary, &geometries, true).unwrap();
        assert_ne!(outer[0]["reversed"], true);
        assert_eq!(hole[0]["reversed"], true);
        assert_eq!(hole[0]["entity"], "circle");
        assert!(hole[0].get("interval").is_none());
    }

    #[test]
    fn whole_spline_boundaries_keep_the_existing_carrier_representation() {
        let geometries = BTreeMap::from([("spline".into(), json!({"kind":"nurbs"}))]);
        let boundary = json!([{"entity":"spline"}]);
        assert_eq!(whole_ring(&boundary, &geometries, false).unwrap(), boundary);
    }

    fn circle(x: f64) -> Value {
        json!({"kind":"circle","center":{"u":x,"v":0.},"radius":1.})
    }
    fn line(a: P, b: P) -> Value {
        json!({"kind":"line","start":{"u":a.0,"v":a.1},"end":{"u":b.0,"v":b.1}})
    }
    fn edge(id: &str, k: u64, n: u64) -> Value {
        json!({"entity":id,"fragment":{"index":k,"count":n}})
    }
    #[test]
    fn explicit_whole_fragments_keep_intervals_and_require_complete_cut_counts() {
        let curves = BTreeMap::from([("round".into(), circle(0.))]);
        let resolved = ring(&json!([edge("round", 0, 1)]), &curves).unwrap();
        assert_eq!(resolved[0]["interval"], json!([0., TAU]));
        let intersected = BTreeMap::from([
            ("round".into(), circle(0.)),
            ("across".into(), line((-2., 0.), (2., 0.))),
        ]);
        assert!(ring(&json!([edge("round", 0, 1)]), &intersected)
            .unwrap_err()
            .contains("cut count mismatch"));
        let square = BTreeMap::from([
            ("bottom".into(), line((0., 0.), (1., 0.))),
            ("right".into(), line((1., 0.), (1., 1.))),
            ("top".into(), line((1., 1.), (0., 1.))),
            ("left".into(), line((0., 1.), (0., 0.))),
        ]);
        let resolved = ring(
            &json!([
                edge("bottom", 0, 1),
                edge("right", 0, 1),
                edge("top", 0, 1),
                edge("left", 0, 1)
            ]),
            &square,
        )
        .unwrap();
        assert_eq!(resolved.as_array().unwrap().len(), 4);
        for edge in resolved.as_array().unwrap() {
            assert_eq!(edge["interval"], json!([0., 1.]));
        }
    }

    #[test]
    fn duplicate_reversed_carriers_preserve_cut_numbering() {
        let curves = BTreeMap::from([
            ("a".into(), line((0., 0.), (4., 0.))),
            ("b".into(), line((4., 0.), (0., 0.))),
            ("right".into(), line((2., 0.), (2., 2.))),
            ("top".into(), line((2., 2.), (0., 0.))),
        ]);
        // The duplicate selection runs backwards but names the same left half.
        let boundary = json!([edge("a", 0, 2), edge("b", 1, 2),
            {"entity":"right"}, {"entity":"top"}]);
        let resolved = ring(&boundary, &curves).unwrap();
        assert_eq!(resolved.as_array().unwrap().len(), 3);
        let mut mismatch = boundary;
        mismatch[1]["fragment"]["count"] = json!(3);
        assert!(ring(&mismatch, &curves)
            .unwrap_err()
            .contains("cut count mismatch"));
    }
    #[test]
    fn overlapping_carriers_merge_only_the_same_resolved_span() {
        let curves = BTreeMap::from([
            ("long".into(), line((0., 0.), (6., 0.))),
            ("short".into(), line((2., 0.), (6., 0.))),
            ("right".into(), line((6., 0.), (6., 2.))),
            ("top".into(), line((6., 2.), (2., 0.))),
        ]);
        let result = ring(
            &json!([edge("long", 1, 2), edge("short", 0, 1),
            {"entity":"right"}, {"entity":"top"}]),
            &curves,
        )
        .unwrap();
        assert_eq!(result.as_array().unwrap().len(), 3);
        assert_eq!(result[0]["interval"], json!([1. / 3., 1.]));
        assert_eq!(result[0]["_coincident_face_proof"], true);
    }

    #[test]
    fn disjoint_and_end_to_end_carriers_keep_the_existing_no_cut_path() {
        let base = line((0., 0.), (4., 0.));
        for start in [4., 6., 4. - EPS / 2.] {
            let other = line((start, 0.), (8., 0.));
            assert!(
                intersections(Curve::read(&base).unwrap(), Curve::read(&other).unwrap())
                    .unwrap()
                    .is_empty()
            );
            let curves = BTreeMap::from([
                ("base".into(), base.clone()),
                ("other".into(), other),
                ("right".into(), line((4., 0.), (0., 3.))),
                ("left".into(), line((0., 3.), (0., 0.))),
            ]);
            let result = ring(
                &json!([edge("base", 0, 1),
                {"entity":"right"}, {"entity":"left"}]),
                &curves,
            )
            .unwrap();
            assert!(result
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row.get("_coincident_face_proof").is_none()));
        }
    }

    #[test]
    fn zero_length_coincident_carriers_remain_named_refusals() {
        let a = Curve::Line((0., 0.), (0., 0.));
        let b = Curve::Line((0., 0.), (2., 0.));
        assert!(intersections(a, b).unwrap_err().contains("zero length"));
    }

    #[test]
    fn sketch_points_do_not_poison_fragment_arrangements() {
        let mut curves = BTreeMap::from([("a".into(), circle(0.)), ("b".into(), circle(1.))]);
        let boundary = json!([edge("a", 1, 2), edge("b", 0, 2)]);
        let expected = ring(&boundary, &curves).unwrap();
        curves.insert(
            "p".into(),
            json!({"kind":"point", "position":{"u":7.,"v":9.}}),
        );
        assert_eq!(ring(&boundary, &curves).unwrap(), expected);
        assert!(ring(&json!([{"entity":"p"}]), &curves).is_err());
    }
    #[test]
    fn overlapping_circles_prove_lens_and_crescent() {
        let curves = BTreeMap::from([("a".into(), circle(0.)), ("b".into(), circle(1.))]);
        // First cut after zero is the upper intersection on both circles.
        for b in [0, 1] {
            let resolved = ring(&json!([edge("a", 1, 2), edge("b", b, 2)]), &curves).unwrap();
            assert_eq!(resolved.as_array().unwrap().len(), 2);
            assert!(resolved[0]["interval"][1].as_f64().unwrap() > TAU);
        }
    }
    #[test]
    fn rectangle_and_circle_on_right_edge() {
        let curves = BTreeMap::from([
            ("bottom".into(), line((-2., -2.), (0., -2.))),
            ("right".into(), line((0., -2.), (0., 2.))),
            ("top".into(), line((0., 2.), (-2., 2.))),
            ("left".into(), line((-2., 2.), (-2., -2.))),
            ("c".into(), circle(0.)),
        ]);
        let inside = json!([edge("right",0,3),edge("c",0,2),edge("right",2,3),{"entity":"top"},{"entity":"left"},{"entity":"bottom"}]);
        assert!(ring(&inside, &curves).is_ok());
        assert!(ring(&json!([edge("right", 1, 3), edge("c", 1, 2)]), &curves).is_ok());
        let err = ring(&json!([edge("right", 0, 2)]), &curves).unwrap_err();
        assert!(err.contains("cut count mismatch"));
    }
}

#[cfg(test)]
mod ellipse_tests {
    use super::*;
    fn ellipse(angle: f64, bounds: Option<[f64; 2]>) -> Value {
        let mut v = json!({"kind":"ellipse","center":{"u":17.,"v":-9.},
            "major_angle":angle,"major_radius":10.,"minor_radius":5.});
        if let Some(bounds) = bounds {
            v["bounds"] = json!(bounds);
        }
        v
    }
    fn line(a: P, b: P) -> Value {
        json!({"kind":"line","start":{"u":a.0,"v":a.1},"end":{"u":b.0,"v":b.1}})
    }
    #[test]
    fn rotated_ellipse_and_two_chords_preserve_both_seam_intervals() {
        let oval = ellipse(0.7, None);
        let Curve::Oval(e) = Curve::read(&oval).unwrap() else {
            panic!("ellipse")
        };
        let curves = BTreeMap::from([
            ("oval".into(), oval),
            (
                "upper".into(),
                line(e.world((-0.8, 0.6)), e.world((0.8, 0.6))),
            ),
            (
                "lower".into(),
                line(e.world((-0.8, -0.6)), e.world((0.8, -0.6))),
            ),
        ]);
        let boundary = json!([
            {"entity":"oval","fragment":{"index":3,"count":4}},
            {"entity":"upper"},
            {"entity":"oval","fragment":{"index":1,"count":4}},
            {"entity":"lower"}]);
        let resolved = ring(&boundary, &curves).unwrap();
        let edges = resolved.as_array().unwrap();
        assert_eq!(edges.len(), 4);
        let ranges: Vec<_> = edges
            .iter()
            .filter(|edge| edge["entity"] == "oval")
            .map(|edge| {
                (
                    edge["interval"][0].as_f64().unwrap(),
                    edge["interval"][1].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(ranges.len(), 2);
        let sweep: f64 = ranges.iter().map(|(a, b)| b - a).sum();
        assert!((sweep - 4. * 0.6_f64.asin()).abs() < 1e-12);
        assert!(ranges.iter().any(|(_, b)| *b > TAU));
        let mut missing = boundary.clone();
        missing[0]["fragment"]["count"] = json!(3);
        assert!(ring(&missing, &curves).is_err());
    }
    #[test]
    fn elliptical_arc_keeps_its_interval_and_closing_chord() {
        let oval = ellipse(0.3, Some([0., 4.]));
        let c = Curve::read(&oval).unwrap();
        let curves = BTreeMap::from([
            ("arc".into(), oval),
            ("chord".into(), line(c.at(4.), c.at(0.))),
        ]);
        let resolved = ring(&json!([{"entity":"arc"},{"entity":"chord"}]), &curves).unwrap();
        assert_eq!(resolved[0]["interval"], json!([0., 4.]));
        assert_eq!(resolved.as_array().unwrap().len(), 2);
    }
    #[test]
    fn translated_rotated_ellipses_keep_the_lens_intervals() {
        let left = ellipse(0.7, None);
        let Curve::Oval(e) = Curve::read(&left).unwrap() else {
            panic!("ellipse")
        };
        let mut right = left.clone();
        let center = e.world((1., 0.));
        right["center"] = json!({"u":center.0,"v":center.1});
        let curves = BTreeMap::from([("left".into(), left), ("right".into(), right)]);
        let boundary = json!([
            {"entity":"left","fragment":{"index":1,"count":2}},
            {"entity":"right","fragment":{"index":0,"count":2}}]);
        let resolved = ring(&boundary, &curves).unwrap();
        let edges = resolved.as_array().unwrap();
        assert_eq!(edges.len(), 2);
        for edge in edges {
            let start = edge["interval"][0].as_f64().unwrap();
            let end = edge["interval"][1].as_f64().unwrap();
            assert!((end - start - TAU / 3.).abs() < 1e-12);
        }
        let mut missing = boundary.clone();
        missing[0]["fragment"]["count"] = json!(3);
        assert!(ring(&missing, &curves).is_err());
        let c = Curve::read(&curves["left"]).unwrap();
        assert!(intersections(c, c)
            .unwrap_err()
            .contains("coincident ellipse"));
    }
    #[test]
    fn bounding_disks_prove_only_strictly_separated_conic_boundaries() {
        assert!(separated((0., 0.), (10., 5.), (20., 0.), (2., 2.)));
        assert!(separated((0., 0.), (10., 5.), (1., 0.), (2., 2.)));
        assert!(separated((0., 0.), (10., 5.), (1., 0.), (20., 20.)));
        assert!(!separated((0., 0.), (10., 5.), (12., 0.), (2., 2.)));
        assert!(!separated((0., 0.), (10., 5.), (0., 0.), (7., 7.)));
        assert!(!separated(
            (0., 0.),
            (10., 5.),
            (f64::MAX, f64::MAX),
            (2., 2.)
        ));
        let a = Curve::read(&ellipse(0.7, None)).unwrap();
        let far = Curve::Round((100., 100.), 1., 0., TAU, true);
        assert!(intersections(a, far).unwrap().is_empty());
        assert!(intersections(far, a).unwrap().is_empty());
    }
    #[test]
    fn unproved_ellipse_intersections_are_refused() {
        let a = Curve::read(&ellipse(0., None)).unwrap();
        let b = Curve::read(&ellipse(0.5, None)).unwrap();
        assert!(intersections(a, b)
            .unwrap_err()
            .contains("not supported yet"));
        let mut malformed = ellipse(0., Some([4., 0.]));
        assert!(Curve::read(&malformed).is_err());
        malformed["bounds"] = json!([0., TAU + 1.]);
        assert!(Curve::read(&malformed).is_err());
    }
}
