//! Exact spline endpoint restriction shared by sketch conversion and writers.

/// Restrict the full CADIR knot vector to [U[p], U[pole_count]]. Repeating each
/// boundary knot p+1 times makes the first and last poles points on the curve;
/// discarding the outside knots and poles then leaves the same polynomial curve.
pub fn clamp_periodic<const N: usize>(
    degree: usize,
    knots: Vec<f64>,
    points: Vec<[f64; N]>,
) -> Option<(Vec<f64>, Vec<[f64; N]>)> {
    let start = *knots.get(degree)?;
    let end = *knots.get(points.len())?;
    restrict(degree, knots, points, start, end)
}

/// The part of a spline between two parameters of its domain, with full end knots. The poles
/// are exact affine blends, so the curve and its parameters stay the same.
pub fn restrict<const N: usize>(
    degree: usize,
    mut knots: Vec<f64>,
    mut points: Vec<[f64; N]>,
    start: f64,
    end: f64,
) -> Option<(Vec<f64>, Vec<[f64; N]>)> {
    if degree == 0
        || degree > 9
        || points.len() > 500
        || points.len() <= degree
        || knots.len() != points.len() + degree + 1
        || knots.iter().any(|k| !k.is_finite())
        || knots.windows(2).any(|pair| pair.first() > pair.get(1))
    {
        return None;
    }
    let domain = *knots.get(degree)?..=*knots.get(points.len())?;
    if !domain.contains(&start) || !domain.contains(&end) || start >= end {
        return None;
    }
    if !(end - start).is_finite() {
        return None;
    }
    // No knot, also not an inner one, may repeat more often than the order.
    let mut run = 0usize;
    let mut previous = None;
    for &knot in &knots {
        run = if previous == Some(knot) { run + 1 } else { 1 };
        if run > degree + 1 {
            return None;
        }
        previous = Some(knot);
    }
    for boundary in [start, end] {
        let multiplicity = knots.iter().filter(|k| **k == boundary).count();
        if multiplicity > degree + 1 {
            return None;
        }
        for _ in multiplicity..=degree {
            insert_spline_knot(degree, &mut knots, &mut points, boundary)?;
        }
    }
    let first = knots.iter().position(|k| *k == start)?;
    let last = knots.iter().rposition(|k| *k == end)?;
    let count = (last + 1).checked_sub(first + degree + 1)?;
    Some((
        knots.get(first..=last)?.to_vec(),
        points.get(first..first + count)?.to_vec(),
    ))
}

/// One Boehm insertion: untouched poles on either side, affine blends between.
pub fn insert_spline_knot<const N: usize>(
    degree: usize,
    knots: &mut Vec<f64>,
    points: &mut Vec<[f64; N]>,
    value: f64,
) -> Option<()> {
    let span = knots.iter().rposition(|k| *k <= value)?;
    let multiplicity = knots.iter().filter(|k| **k == value).count();
    let left = span.checked_sub(degree)?;
    let right = span.checked_sub(multiplicity)?;
    if left > right || right >= points.len() {
        return None;
    }
    let mut inserted = Vec::with_capacity(points.len() + 1);
    for i in 0..=points.len() {
        let point = if i <= left {
            *points.get(i)?
        } else if i > right {
            *points.get(i - 1)?
        } else {
            let low = *knots.get(i)?;
            let high = *knots.get(i + degree)?;
            let width = high - low;
            if !width.is_finite() || width <= 0.0 {
                return None;
            }
            let alpha = (value - low) / width;
            if !alpha.is_finite() || !(0.0..=1.0).contains(&alpha) {
                return None;
            }
            let a = points.get(i - 1)?;
            let b = points.get(i)?;
            std::array::from_fn(|axis| {
                (1.0 - alpha) * a.get(axis).copied().unwrap_or_default()
                    + alpha * b.get(axis).copied().unwrap_or_default()
            })
        };
        if point.iter().any(|v| !v.is_finite()) {
            return None;
        }
        inserted.push(point);
    }
    knots.insert(span + 1, value);
    *points = inserted;
    Some(())
}

/// The part of a planar CADIR spline between two parameters of its domain. `None` when it is
/// not readable or a parameter lies outside.
pub fn restricted(curve: &serde_json::Value, start: f64, end: f64) -> Option<serde_json::Value> {
    use serde_json::{json, Value};
    let degree = usize::try_from(curve.get("degree")?.as_u64()?).ok()?;
    let knots = curve
        .get("knots")?
        .as_array()?
        .iter()
        .map(Value::as_f64)
        .collect::<Option<Vec<_>>>()?;
    let rows = curve.pointer("/poles/points")?.as_array()?;
    let rational = curve.pointer("/poles/kind").and_then(Value::as_str) == Some("rational");
    let points = rows
        .iter()
        .map(|row| {
            let (at, weight) = if rational {
                (row.get("point")?, row.get("weight")?.as_f64()?)
            } else {
                (row, 1.0)
            };
            let (u, v) = (at.get("u")?.as_f64()?, at.get("v")?.as_f64()?);
            (weight > 0.0 && weight.is_finite()).then_some(([u, v], weight))
        })
        .collect::<Option<Vec<_>>>()?;
    // As in `clamped`: equal weights stay out of the arithmetic.
    let shared = points
        .first()
        .map(|(_, weight)| *weight)
        .filter(|first| points.iter().all(|(_, weight)| weight == first));
    let points = points
        .into_iter()
        .map(|([u, v], weight)| match shared {
            Some(_) => [u, v, 1.0],
            None => [u * weight, v * weight, weight],
        })
        .collect();
    let (knots, points) = restrict(degree, knots, points, start, end)?;
    let rows: Vec<Value> = points
        .into_iter()
        .map(|[u, v, w]| {
            let (point, weight) = match shared {
                Some(weight) => (json!({"u":u,"v":v}), weight),
                None => (json!({"u":u/w,"v":v/w}), w),
            };
            if rational {
                json!({"point":point,"weight":weight})
            } else {
                point
            }
        })
        .collect();
    let mut result = curve.clone();
    *result.get_mut("knots")? = json!(knots);
    *result.pointer_mut("/poles/points")? = json!(rows);
    if let Some(periodic) = result.get_mut("periodic") {
        *periodic = json!(false);
    }
    Some(result)
}

/// How far end knots may differ, as part of the whole knot range, and still count as repeated.
/// The writer uses such a curve as it is.
const REPEATED: f64 = 1e-9;

/// The same planar CADIR spline with full end knots, or None when it already has them or is
/// periodic. Periodic curves have rules of their own in the writer.
pub fn clamped(curve: &serde_json::Value) -> Result<Option<serde_json::Value>, String> {
    use serde_json::{json, Value};
    let fail = || "its spline is not completely readable".to_owned();
    let degree = curve
        .get("degree")
        .and_then(Value::as_u64)
        .filter(|d| (1..=9).contains(d))
        .ok_or_else(fail)? as usize;
    let rows = curve
        .pointer("/poles/points")
        .and_then(Value::as_array)
        .ok_or_else(fail)?;
    if rows.len() <= degree || rows.len() > 500 {
        return Err("its spline control point count is out of range".into());
    }
    let knots = curve
        .get("knots")
        .and_then(Value::as_array)
        .ok_or_else(fail)?;
    if knots.len() != rows.len() + degree + 1 {
        return Err("its spline knot count does not fit its control points".into());
    }
    let knots: Vec<f64> = knots
        .iter()
        .map(Value::as_f64)
        .collect::<Option<_>>()
        .ok_or_else(fail)?;
    if knots.iter().any(|k| !k.is_finite()) || knots.windows(2).any(|w| w.first() > w.get(1)) {
        return Err("its spline has nonfinite or decreasing knots".into());
    }
    let start = *knots.get(degree).ok_or_else(fail)?;
    let end = *knots.get(rows.len()).ok_or_else(fail)?;
    if end <= start || !(end - start).is_finite() {
        return Err("its spline has a zero-length or nonfinite domain".into());
    }
    if curve.get("periodic").and_then(Value::as_bool) == Some(true) {
        return Ok(None);
    }
    let (Some(&low), Some(&high)) = (knots.first(), knots.last()) else {
        return Err(fail());
    };
    let rational = curve.pointer("/poles/kind").and_then(Value::as_str) == Some("rational");
    // Refuse a bad weight also when the knots need no work.
    if rational
        && rows.iter().any(|row| {
            row.get("weight")
                .and_then(Value::as_f64)
                .is_some_and(|weight| !weight.is_finite() || weight <= 0.0)
        })
    {
        return Err("its spline weights must be positive and finite".into());
    }
    let near = REPEATED * (high - low);
    if start - low <= near && high - end <= near {
        return Ok(None);
    }
    let points = rows
        .iter()
        .map(|row| {
            let weight = if rational {
                row.get("weight").and_then(Value::as_f64).ok_or_else(fail)?
            } else {
                1.0
            };
            let point = if rational {
                row.get("point").ok_or_else(fail)?
            } else {
                row
            };
            let u = point.get("u").and_then(Value::as_f64).ok_or_else(fail)?;
            let v = point.get("v").and_then(Value::as_f64).ok_or_else(fail)?;
            Ok(([u, v], weight))
        })
        .collect::<Result<Vec<_>, String>>()?;
    // Equal weights don't shape the curve. Keep them out of the arithmetic, which could round
    // them apart.
    let shared = points
        .first()
        .map(|(_, weight)| *weight)
        .filter(|first| points.iter().all(|(_, weight)| weight == first));
    let points = points
        .into_iter()
        .map(|([u, v], weight)| match shared {
            Some(_) => [u, v, 1.0],
            None => [u * weight, v * weight, weight],
        })
        .collect();
    let (knots, points) = clamp_periodic(degree, knots, points)
        .ok_or("its spline endpoint knots cannot be inserted exactly")?;
    if points.len() > 500 {
        return Err("clamping its spline needs more than 500 control points".into());
    }
    let rows = points
        .into_iter()
        .map(|[u, v, w]| {
            let (point, weight) = match shared {
                Some(weight) => (json!({"u":u,"v":v}), weight),
                None => (json!({"u":u/w,"v":v/w}), w),
            };
            if rational {
                json!({"point":point,"weight":weight})
            } else {
                point
            }
        })
        .collect::<Vec<_>>();
    let mut result = curve.clone();
    *result.get_mut("knots").ok_or_else(fail)? = json!(knots);
    *result.pointer_mut("/poles/points").ok_or_else(fail)? = json!(rows);
    Ok(Some(result))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn curve(degree: usize, knots: &[f64], weights: &[f64]) -> Value {
        json!({"degree":degree,"periodic":false,"knots":knots,
            "poles":{"kind":"rational","points":weights.iter().enumerate().map(|(i,w)|
                json!({"point":{"u":i as f64,"v":(i*i) as f64},"weight":w})).collect::<Vec<_>>()}})
    }

    // Independent recursive Cox-de Boor definition, with the left limit at the end.
    fn basis(i: usize, p: usize, k: &[f64], t: f64) -> f64 {
        if p == 0 {
            return if k[i] <= t && t < k[i + 1] { 1.0 } else { 0.0 };
        }
        let a = k[i + p] - k[i];
        let b = k[i + p + 1] - k[i + 1];
        (if a > 0.0 {
            (t - k[i]) / a * basis(i, p - 1, k, t)
        } else {
            0.0
        }) + (if b > 0.0 {
            (k[i + p + 1] - t) / b * basis(i + 1, p - 1, k, t)
        } else {
            0.0
        })
    }
    fn at(c: &Value, t: f64) -> [f64; 2] {
        let k: Vec<_> = c["knots"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        let p = c["degree"].as_u64().unwrap() as usize;
        let mut h = [0.0; 3];
        for (i, row) in c["poles"]["points"].as_array().unwrap().iter().enumerate() {
            let b = basis(i, p, &k, t) * row["weight"].as_f64().unwrap();
            h[0] += b * row["point"]["u"].as_f64().unwrap();
            h[1] += b * row["point"]["v"].as_f64().unwrap();
            h[2] += b;
        }
        [h[0] / h[2], h[1] / h[2]]
    }
    #[test]
    fn spline_open_clamping_matches_definition_and_hand_endpoints() {
        for (p, k, w, start) in [
            (
                2,
                vec![0., 1., 2., 3., 4., 5.],
                vec![1., 1., 1.],
                [0.5, 0.5],
            ),
            (
                3,
                vec![0., 1., 2., 3., 4., 5., 6., 7.],
                vec![1.; 4],
                [1., 4. / 3.],
            ),
            (
                2,
                vec![0., 1., 2., 3., 4., 5.],
                vec![1., 2., 1.],
                [2. / 3., 2. / 3.],
            ),
            (2, vec![0., 0., 0., 1., 2., 3.], vec![1.; 3], [0., 0.]),
        ] {
            let original = curve(p, &k, &w);
            let converted = clamped(&original).unwrap().unwrap();
            let row = &converted["poles"]["points"][0]["point"];
            assert!((row["u"].as_f64().unwrap() - start[0]).abs() < 1e-14);
            assert!((row["v"].as_f64().unwrap() - start[1]).abs() < 1e-14);
            for i in 0..1000 {
                let t = k[p] + (k[w.len()] - k[p]) * i as f64 / 1000.;
                let a = at(&original, t);
                let b = at(&converted, t);
                for axis in 0..2 {
                    assert!((a[axis] - b[axis]).abs() < 1e-12);
                }
            }
            assert_eq!(clamped(&converted).unwrap(), None);
        }
    }
    #[test]
    fn spline_clamped_and_periodic_are_unchanged() {
        for k in [
            vec![0., 0., 0., 1., 1., 1.],
            vec![0., 0., 1e-12, 1., 1., 1.],
            vec![0., 1., 2., 3., 4., 5.],
        ] {
            let mut c = curve(2, &k, &[1.; 3]);
            c["periodic"] = json!(k[0] != k[1]);
            assert_eq!(clamped(&c).unwrap(), None);
        }
    }
    #[test]
    fn spline_equal_weights_stay_exactly_equal() {
        let c = curve(3, &[0., 0.3, 0.7, 1.1, 1.9, 2.3, 3.1, 3.7], &[0.7; 4]);
        let c = clamped(&c).unwrap().unwrap();
        for row in c["poles"]["points"].as_array().unwrap() {
            assert_eq!(row["weight"], 0.7);
        }
    }
    #[test]
    fn a_part_of_a_spline_follows_the_whole_curve() {
        for weights in [[1.; 5], [1., 2., 0.5, 3., 1.]] {
            let whole = curve(3, &[0., 0., 0., 0., 0.4, 1., 1., 1., 1.], &weights);
            for (from, to) in [(0., 1.), (0., 0.3), (0.2, 0.7), (0.4, 1.)] {
                let part = restricted(&whole, from, to).unwrap();
                for i in 0..50 {
                    let t = from + (to - from) * f64::from(i) / 50.;
                    let (a, b) = (at(&whole, t), at(&part, t));
                    assert!((a[0] - b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12);
                }
            }
            for (from, to) in [(-0.1, 1.), (0., 1.1), (0.5, 0.5), (0.7, 0.2)] {
                assert_eq!(restricted(&whole, from, to), None);
            }
        }
    }
    #[test]
    fn spline_malformed_inputs_have_named_reasons() {
        for (k, w, reason) in [
            (vec![0.; 5], vec![1.; 3], "knot count"),
            (vec![0., 0., 1., 0., 2., 2.], vec![1.; 3], "decreasing"),
            (vec![0.; 6], vec![1.; 3], "zero-length"),
            (vec![0., 0., 0., 1., 1., 1.], vec![1., 0., 1.], "positive"),
        ] {
            assert!(clamped(&curve(2, &k, &w)).unwrap_err().contains(reason));
        }
    }
}
