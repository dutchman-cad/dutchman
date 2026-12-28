//! The whole sketch curves a stored outline runs along.
use super::{dot, meets_only_at_ends, near, ring_within, sub, text, Curve, EPS, P};
use crate::input_edges::off_segment;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// How far (mm) a stored outline may lie from the sketch curves it was made from. A modeler
/// fits the corners of a lofted outline with one spline, to a few micrometers.
const FIT_MM: f64 = 1e-2;
/// The same as a share of the outline's size, so that a small outline has to fit closer.
const FIT_SHARE: f64 = 1e-3;
/// Places along a sketch curve that have to lie on the outline.
const PLACES: u32 = 32;

/// The distance from `p` to a line, arc or circle, its ends included.
fn off(curve: Curve, p: P) -> Option<f64> {
    let length = |d: P| dot(d, d).sqrt();
    match curve {
        Curve::Line(a, b) => Some(off_segment(
            [p.0, p.1, 0.0],
            [a.0, a.1, 0.0],
            [b.0, b.1, 0.0],
        )),
        Curve::Round(center, radius, start, end, _) => Some(if curve.parameter(p).is_some() {
            (length(sub(p, center)) - radius).abs()
        } else {
            length(sub(p, curve.at(start))).min(length(sub(p, curve.at(end))))
        }),
        Curve::Oval(_) | Curve::Spline(..) => None,
    }
}

/// The one closed ring of whole curves that runs along `outline`, given as points in the
/// sketch's frame with their height above its plane, the first point repeated at the end.
/// Curves beside the outline, or running past it, are not part of the ring.
pub(in super::super) fn follow(
    outline: &[[f64; 3]],
    geometries: &BTreeMap<String, Value>,
) -> Result<Value, String> {
    if outline.len() < 3 || outline.iter().flatten().any(|v| !v.is_finite()) {
        return Err("the stored outline has too few readable points".into());
    }
    let size = |values: &dyn Fn(&[f64; 3]) -> f64| {
        let (low, high) = outline
            .iter()
            .map(values)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), v| {
                (low.min(v), high.max(v))
            });
        high - low
    };
    let extent = size(&|[u, _, _]| *u).max(size(&|[_, v, _]| *v));
    let fit = FIT_MM.min(extent * FIT_SHARE);
    if fit <= EPS {
        return Err("the stored outline is too small to compare with the sketch".into());
    }
    if outline.iter().any(|[_, _, height]| height.abs() > fit) {
        return Err("the stored outline leaves the sketch plane".into());
    }
    let beside = |(u, v): P| {
        outline.windows(2).any(|pair| {
            let [a, b] = pair else { return false };
            off_segment([u, v, 0.0], *a, *b) <= fit
        })
    };
    let mut along = BTreeMap::new();
    let mut curves = BTreeMap::new();
    for (id, geometry) in geometries {
        // A curve of another family leaves a gap that the closed ring below refuses.
        let Ok(curve @ (Curve::Line(..) | Curve::Round(..))) = Curve::read(geometry) else {
            continue;
        };
        if matches!(curve, Curve::Line(a, b) if near(a, b)) {
            continue;
        }
        let (start, end) = curve.bounds();
        let step = (end - start) / f64::from(PLACES);
        if (0..=PLACES).all(|place| beside(curve.at(start + step * f64::from(place)))) {
            along.insert(id.clone(), geometry.clone());
            curves.insert(id.as_str(), curve);
        }
    }
    if along.is_empty() {
        return Err("no whole sketch curve runs along the stored outline".into());
    }
    let boundary = json!(along
        .keys()
        .map(|id| json!({"entity": id}))
        .collect::<Vec<_>>());
    // A stretch drawn twice counts once; anything else left over keeps the ring from closing.
    let ring = ring_within(&boundary, &along, EPS)?;
    let used: Vec<&str> = ring
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|edge| text(edge, "entity"))
        .collect();
    along.retain(|id, _| used.contains(&id.as_str()));
    meets_only_at_ends(&along)?;
    let covered = outline.iter().all(|[u, v, _]| {
        used.iter()
            .filter_map(|id| off(*curves.get(id)?, (*u, *v)))
            .any(|distance| distance <= fit)
    });
    if !covered {
        return Err("the stored outline leaves the sketch curves".into());
    }
    Ok(ring)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn line(a: P, b: P) -> Value {
        json!({"kind":"line","start":{"u":a.0,"v":a.1},"end":{"u":b.0,"v":b.1}})
    }

    fn arc(center: P, radius: f64, quarter: f64) -> Value {
        let turn = std::f64::consts::FRAC_PI_2;
        json!({"kind":"arc","center":{"u":center.0,"v":center.1},"radius":radius,
            "start_angle":quarter * turn,"end_angle":(quarter + 1.0) * turn})
    }

    /// A rectangle with rounded corners around the origin.
    fn rounded(name: &str, half: P, radius: f64) -> Vec<(String, Value)> {
        let (x, y) = (half.0 - radius, half.1 - radius);
        [
            line((-x, -half.1), (x, -half.1)),
            arc((x, -y), radius, 3.0),
            line((half.0, y), (half.0, -y)),
            arc((x, y), radius, 0.0),
            line((x, half.1), (-x, half.1)),
            arc((-x, y), radius, 1.0),
            line((-half.0, y), (-half.0, -y)),
            arc((-x, -y), radius, 2.0),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, curve)| (format!("{name}{index}"), curve))
        .collect()
    }

    /// Points along the same rounded rectangle, its corners off by up to `error`.
    fn outline(half: P, radius: f64, error: f64) -> Vec<[f64; 3]> {
        let (x, y) = (half.0 - radius, half.1 - radius);
        let mut points = Vec::new();
        for (quarter, center) in [
            (3.0, (x, -y)),
            (0.0, (x, y)),
            (1.0, (-x, y)),
            (2.0, (-x, -y)),
        ] {
            for step in 0..=200 {
                let part = f64::from(step) / 200.0;
                let angle = (quarter + part) * std::f64::consts::FRAC_PI_2;
                let radius = radius + error * (part * std::f64::consts::PI).sin();
                points.push([
                    center.0 + radius * angle.cos(),
                    center.1 + radius * angle.sin(),
                    0.0,
                ]);
            }
        }
        points.push(*points.first().unwrap());
        points
    }

    fn sketch(curves: Vec<(String, Value)>) -> BTreeMap<String, Value> {
        curves.into_iter().collect()
    }

    fn names(ring: &Value) -> Vec<String> {
        let mut names: Vec<_> = ring
            .as_array()
            .unwrap()
            .iter()
            .map(|edge| text(edge, "entity").unwrap().to_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_fitted_outline_names_its_ring_among_nested_and_repeated_curves() {
        let mut curves = rounded("outer", (30.0, 20.0), 4.0);
        curves.extend(rounded("inner", (27.0, 17.0), 3.0));
        // One side and one corner drawn twice, and a side drawn past its corners.
        curves.push(("twice".into(), line((26.0, 20.0), (-26.0, 20.0))));
        curves.push(("twice corner".into(), arc((26.0, 16.0), 4.0, 0.0)));
        curves.push(("past".into(), line((30.0, -19.0), (30.0, 19.0))));
        let curves = sketch(curves);
        let ring = follow(&outline((30.0, 20.0), 4.0, 0.003), &curves).unwrap();
        assert_eq!(
            names(&ring),
            (0..8).map(|n| format!("outer{n}")).collect::<Vec<_>>()
        );
        // Each arc is stated over its full range.
        assert!(ring
            .as_array()
            .unwrap()
            .iter()
            .all(|edge| edge.get("interval").is_some()));
        let ring = follow(&outline((27.0, 17.0), 3.0, 0.0), &curves).unwrap();
        assert_eq!(
            names(&ring),
            (0..8).map(|n| format!("inner{n}")).collect::<Vec<_>>()
        );
    }

    #[test]
    fn an_outline_off_the_curves_or_the_plane_is_refused() {
        let curves = sketch(rounded("outer", (30.0, 20.0), 4.0));
        // Corners further off than a fit, another size, and an outline above the plane.
        assert!(follow(&outline((30.0, 20.0), 4.0, 0.05), &curves).is_err());
        assert!(follow(&outline((29.0, 19.0), 4.0, 0.0), &curves).is_err());
        let mut raised = outline((30.0, 20.0), 4.0, 0.0);
        for point in &mut raised {
            point[2] = 0.5;
        }
        assert!(follow(&raised, &curves)
            .unwrap_err()
            .contains("leaves the sketch plane"));
        // A missing side leaves the ring open.
        let mut open = curves.clone();
        open.remove("outer2");
        assert!(follow(&outline((30.0, 20.0), 4.0, 0.0), &open).is_err());
        // A side only drawn past its corners is not a whole side of the ring.
        open.insert("past".into(), line((30.0, -19.0), (30.0, 19.0)));
        assert!(follow(&outline((30.0, 20.0), 4.0, 0.0), &open).is_err());
    }
}
