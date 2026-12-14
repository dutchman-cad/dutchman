//! Bounded region inference from the complete geometry of a native pick's sketch.
//! No native text is interpreted, and cached selections from other consumers are unused.
use super::*;
const EPS: f64 = 1e-7;
type Point = [f64; 2];
const REFUSAL: &str = "its native sketch profile does not identify one proven closed region; resolved boundary curves are needed";

impl Sketches<'_> {
    pub(in super::super) fn native_region(
        &self,
        sketch: &str,
        witness: Option<&Value>,
    ) -> Result<Value, String> {
        let entities = self.entities.get(sketch).ok_or(REFUSAL)?;
        if entities.len() > 256 {
            return Err(REFUSAL.into());
        }
        let mut curves = BTreeMap::new();
        for entity in entities {
            if entity.get("construction").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            let row = entity_row(entity, sketch)?.ok_or(REFUSAL)?;
            let geometry = row.get("geometry").ok_or(REFUSAL)?;
            if kind(geometry) == Some("point") {
                continue;
            }
            let id = text(entity, "id").ok_or(REFUSAL)?;
            if curves.insert(id.to_owned(), geometry.clone()).is_some() {
                return Err(REFUSAL.into());
            }
        }
        if curves.is_empty() {
            return Err(REFUSAL.into());
        }
        let point = witness.map(|w| self.native_point(sketch, w)).transpose()?;
        let mut candidates = Vec::new();
        if curves.values().all(|g| kind(g) == Some("circle")) {
            let mut circles: Vec<(Point, f64)> = Vec::new();
            for (id, geometry) in &curves {
                let center = uv(geometry.get("center").ok_or(REFUSAL)?)?;
                let radius = scalar(geometry, "radius")?;
                if !radius.is_finite() || radius <= EPS || radius > 1e12 {
                    return Err(REFUSAL.into());
                }
                // Separation excludes intersections, tangencies, and nesting,
                // so every circle bounds exactly one independent region.
                for (other, r) in &circles {
                    if distance(center, *other) <= radius + r + EPS {
                        return Err(REFUSAL.into());
                    }
                }
                circles.push((center, radius));
                if point.is_none_or(|p| distance(p, center) < radius - EPS) {
                    candidates.push(json!([{"entity":id,"reversed":false,"interval":[0.0,std::f64::consts::TAU]}]));
                }
            }
        } else if curves.values().all(|g| kind(g) == Some("line")) {
            let boundary = json!(curves
                .keys()
                .map(|id| json!({"entity":id}))
                .collect::<Vec<_>>());
            let ring = fragments::whole_ring(&boundary, &curves, false)?;
            let mut vertices = Vec::new();
            for edge in ring.as_array().ok_or(REFUSAL)? {
                let geometry = curves
                    .get(text(edge, "entity").ok_or(REFUSAL)?)
                    .ok_or(REFUSAL)?;
                let key = if edge.get("reversed").and_then(Value::as_bool) == Some(true) {
                    "end"
                } else {
                    "start"
                };
                vertices.push(uv(geometry.get(key).ok_or(REFUSAL)?)?);
            }
            if vertices.len() < 3 {
                return Err(REFUSAL.into());
            }
            let mut orientation: Option<bool> = None;
            for (i, a) in vertices.iter().enumerate() {
                let b = vertices.get((i + 1) % vertices.len()).ok_or(REFUSAL)?;
                let length = distance(*a, *b);
                if !length.is_finite() || length <= EPS {
                    return Err(REFUSAL.into());
                }
                // Every other vertex must lie strictly on the same side of
                // every edge: this proves a simple, strictly convex polygon.
                for (j, p) in vertices.iter().enumerate() {
                    if j == i || j == (i + 1) % vertices.len() {
                        continue;
                    }
                    let side = cross(*a, *b, *p) / length;
                    if !side.is_finite()
                        || side.abs() <= EPS
                        || orientation.is_some_and(|sign| sign != (side > 0.0))
                    {
                        return Err(REFUSAL.into());
                    }
                    orientation = Some(side > 0.0);
                }
                if let Some(p) = point {
                    let side = cross(*a, *b, p) / length;
                    if !side.is_finite() || side.abs() <= EPS || orientation != Some(side > 0.0) {
                        return Err(REFUSAL.into());
                    }
                }
            }
            // Keep complete intervals on this consumer's boundary. Inferring
            // indices into another consumer's cached profile list is unsound.
            let mut ring = ring;
            for edge in ring.as_array_mut().ok_or(REFUSAL)? {
                edge.as_object_mut()
                    .ok_or(REFUSAL)?
                    .insert("interval".into(), json!([0.0, 1.0]));
            }
            candidates.push(ring);
        } else {
            return Err(REFUSAL.into());
        }
        let [outer] = candidates.as_slice() else {
            return Err(REFUSAL.into());
        };
        Ok(json!({"outer":outer,"holes":[]}))
    }

    fn native_point(&self, sketch: &str, witness: &Value) -> Result<Point, String> {
        if witness
            .as_object()
            .is_none_or(|w| w.len() != 1 || !w.contains_key("point"))
        {
            return Err(REFUSAL.into());
        }
        let p = witness.get("point").and_then(vector).ok_or(REFUSAL)?;
        let placed = self.placement(self.sketches.get(sketch).ok_or(REFUSAL)?);
        let frame = placed.get("frame").ok_or(REFUSAL)?;
        let o = frame.get("origin").and_then(vector).ok_or(REFUSAL)?;
        let u = frame.get("u_axis").and_then(vector).ok_or(REFUSAL)?;
        let n = frame.get("normal").and_then(vector).ok_or(REFUSAL)?;
        let dot = |a: [f64; 3], b: [f64; 3]| a.into_iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        if p.into_iter()
            .chain(o)
            .chain(u)
            .chain(n)
            .any(|x| !x.is_finite() || x.abs() > 1e12)
            || (dot(u, u) - 1.0).abs() > EPS
            || (dot(n, n) - 1.0).abs() > EPS
            || dot(u, n).abs() > EPS
        {
            return Err(REFUSAL.into());
        }
        let [px, py, pz] = p;
        let [ox, oy, oz] = o;
        let d = [px - ox, py - oy, pz - oz];
        if dot(d, n).abs() > EPS {
            return Err(REFUSAL.into());
        }
        let [nx, ny, nz] = n;
        let [ux, uy, uz] = u;
        let v = [ny * uz - nz * uy, nz * ux - nx * uz, nx * uy - ny * ux];
        Ok([dot(d, u), dot(d, v)])
    }
}
fn uv(value: &Value) -> Result<Point, String> {
    let u = scalar(value, "u")?;
    let v = scalar(value, "v")?;
    if !u.is_finite() || !v.is_finite() || u.abs() > 1e12 || v.abs() > 1e12 {
        return Err(REFUSAL.into());
    }
    Ok([u, v])
}
fn distance([ax, ay]: Point, [bx, by]: Point) -> f64 {
    (ax - bx).hypot(ay - by)
}
fn cross([ax, ay]: Point, [bx, by]: Point, [px, py]: Point) -> f64 {
    (bx - ax) * (py - ay) - (by - ay) * (px - ax)
}
