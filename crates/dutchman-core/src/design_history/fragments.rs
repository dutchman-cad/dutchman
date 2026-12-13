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
#[derive(Clone, Copy)]
enum Curve {
    Line(P, P),
    Round(P, f64, f64, f64, bool),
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
            other => Err(format!(
                "fragment intersections with {} are not supported yet",
                other.unwrap_or("unstated curves")
            )),
        }
    }
    fn bounds(self) -> (f64, f64) {
        match self {
            Self::Line(..) => (0., 1.),
            Self::Round(_, _, a, b, _) => (a, b),
        }
    }
    fn closed(self) -> bool {
        matches!(self, Self::Round(_, _, _, _, true))
    }
    fn at(self, t: f64) -> P {
        match self {
            Self::Line(a, b) => (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)),
            Self::Round(c, r, ..) => (c.0 + r * t.cos(), c.1 + r * t.sin()),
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
fn intersections(a: Curve, b: Curve) -> Result<Vec<P>, String> {
    match (a, b) {
        (Curve::Line(p, q), Curve::Line(r, s)) => {
            let d = sub(q, p);
            let e = sub(s, r);
            let det = cross(d, e);
            if det.abs() < EPS {
                if cross(sub(r, p), d).abs() < EPS {
                    return Err("coincident fragment carriers are not supported yet".into());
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
                if other == id {
                    continue;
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
                    "fragment {id} cut count mismatch: expected {expected}, found {}",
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
    Ok(json!(ordered))
}

#[cfg(test)]
mod tests {
    use super::*;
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
