//! Sharp corners of a sweep path whose profile is not drawn square to it.
//!
//! A stored Fusion body with such a profile goes on past the corner with the section that lies in
//! the corner's mitre plane. SolidCraft keeps the profile at the angle it has where the path
//! starts, and fills the gap that leaves at the corner with faces of its own. The walls and the
//! end face past the corner then differ, by less than the check of the finished body can tell on a
//! slender part. That body's path also has splines, so it does not show which of the two decides.
//! A profile square to a path of straight lines ends square to it in both programs, and a smooth
//! path has no corner to differ at.

use serde_json::Value;

use super::sketch::{cross, dot, number, p2, unit, V3};
use super::Context;

/// How far apart (mm) the ends of two path curves may be and still meet, as SolidCraft joins
/// the curves of a path.
const MEET: f64 = 1e-3;

/// How far from square or parallel two unit directions may be.
const DIRECTION: f64 = 1e-5;

/// The most curves one path is searched for corners.
const MAX_CURVES: usize = 2048;

/// One end of a path curve: where it is, and the unit direction from there into the curve,
/// when the curve states it exactly.
#[derive(Clone, Copy, Debug)]
struct End {
    at: V3,
    into: Option<V3>,
}

/// Refuses a path of plane-sketch curves with a corner not proved smooth, when the profile on
/// the plane `profile` (a point and the unit normal) is not proved square to the path's start.
pub(super) fn check(path: Option<&Value>, profile: (V3, V3), ctx: &Context) -> Result<(), String> {
    let Some(curves) = path
        .filter(|path| path.get("kind").and_then(Value::as_str) == Some("sketch_curves"))
        .and_then(|path| path.pointer("/value/curves"))
        .and_then(Value::as_array)
        .filter(|curves| curves.len() > 1)
    else {
        return Ok(());
    };
    if curves.len() > MAX_CURVES {
        return Err("its path has more curves than are searched for corners".to_owned());
    }
    let mapped = path
        .and_then(|path| path.pointer("/value/sketch"))
        .and_then(Value::as_str)
        .and_then(|sketch| ctx.sketches.get(sketch))
        .ok_or("its path sketch is not an earlier mapped sketch")?;
    let origin = mapped.world([0.0, 0.0]);
    let ends = curves
        .iter()
        .map(|curve| {
            let geometry = curve
                .as_str()
                .and_then(|curve| ctx.row("sketch_entities", curve))
                .and_then(|row| row.get("geometry"))?;
            let ends = ends(geometry)?;
            Some(ends.map(|(at, into)| End {
                at: mapped.world(at),
                into: into.and_then(|into| unit(sub(mapped.world(into), origin))),
            }))
        })
        .collect::<Option<Vec<_>>>();
    // A curve without two readable ends proves neither a smooth path nor a square profile.
    if ends.is_some_and(|ends| smooth(&ends) || square(&ends, profile)) {
        return Ok(());
    }
    Err(
        "sweeps whose profile is not square to the start of the path are not supported yet \
         when the path has a sharp corner: SolidCraft builds the part after the corner at \
         another angle than the source"
            .to_owned(),
    )
}

/// One end of a sketch curve and the direction into the curve there, in sketch coordinates.
type End = ([f64; 2], Option<[f64; 2]>);

/// The two ends of a sketch curve; `None` for a curve without two ends that can be read.
fn ends(geometry: &Value) -> Option<[End; 2]> {
    let from = |[a0, a1]: [f64; 2], [b0, b1]: [f64; 2]| [b0 - a0, b1 - a1];
    match geometry.get("kind").and_then(Value::as_str)? {
        "line" => {
            let (start, end) = (p2(geometry.get("start"))?, p2(geometry.get("end"))?);
            Some([
                (start, Some(from(start, end))),
                (end, Some(from(end, start))),
            ])
        }
        "arc" => {
            let [u, v] = p2(geometry.get("center"))?;
            let value = |key| number(geometry.get(key));
            let (radius, start, end) =
                (value("radius")?, value("start_angle")?, value("end_angle")?);
            // The sense the arc runs in from its start.
            let sense = (end - start).signum();
            let at = |angle: f64, sense: f64| {
                (
                    [u + radius * angle.cos(), v + radius * angle.sin()],
                    Some([-sense * angle.sin(), sense * angle.cos()]),
                )
            };
            Some([at(start, sense), at(end, -sense)])
        }
        "nurbs" => {
            let curve = geometry.get("curve")?;
            if curve.get("periodic").and_then(Value::as_bool) == Some(true) {
                return None;
            }
            let order = usize::try_from(curve.get("degree")?.as_u64()?)
                .ok()?
                .checked_add(1)?;
            let knots = curve.get("knots")?.as_array()?;
            let same = |knots: &[Value]| {
                let first = knots.first().and_then(Value::as_f64);
                first.is_some() && knots.iter().all(|knot| knot.as_f64() == first)
            };
            // Only a clamped spline runs from its first pole to its last, along its hull.
            let last = knots.len().checked_sub(order)?;
            if !same(knots.get(..order)?) || !same(knots.get(last..)?) {
                return None;
            }
            let poles = curve.pointer("/poles/points")?.as_array()?;
            let pole = |index: usize| {
                let pole = poles.get(index)?;
                p2(pole.get("point").or(Some(pole)))
            };
            let last = poles.len().checked_sub(1)?;
            let (start, end) = (pole(0)?, pole(last)?);
            Some([
                (start, Some(from(start, pole(1)?))),
                (end, Some(from(end, pole(last.checked_sub(1)?)?))),
            ])
        }
        _ => None,
    }
}

/// Whether every end of a curve that meets another curve runs on into it without a corner.
fn smooth(curves: &[[End; 2]]) -> bool {
    curves.iter().enumerate().all(|(own, ends)| {
        ends.iter().all(|end| {
            curves
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != own)
                .flat_map(|(_, ends)| ends)
                .filter(|other| length(sub(end.at, other.at)) <= MEET)
                .all(|other| {
                    end.into
                        .zip(other.into)
                        .is_some_and(|([a0, a1, a2], [b0, b1, b2])| {
                            length([a0 + b0, a1 + b1, a2 + b2]) <= DIRECTION
                        })
                })
        })
    })
}

/// Whether the profile's plane is square to the path at the path end nearest to it. Which one of
/// several ends in that plane the profile lies at is not known here, so it has to be square to a
/// curve at each of them.
fn square(curves: &[[End; 2]], (origin, normal): (V3, V3)) -> bool {
    let free = |own: usize, end: &End| {
        curves
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != own)
            .flat_map(|(_, ends)| ends)
            .all(|other| length(sub(end.at, other.at)) > MEET)
    };
    let all = || {
        curves
            .iter()
            .enumerate()
            .flat_map(|(own, ends)| ends.iter().map(move |end| (own, end)))
    };
    let open = all().any(|(own, end)| free(own, end));
    let ends: Vec<(f64, &End)> = all()
        .filter(|(own, end)| !open || free(*own, end))
        .map(|(_, end)| (dot(sub(end.at, origin), normal).abs(), end))
        .collect();
    let Some(nearest) = ends.iter().map(|(off, _)| *off).min_by(f64::total_cmp) else {
        return false;
    };
    let near: Vec<&End> = ends
        .into_iter()
        .filter(|(off, _)| *off <= nearest + MEET)
        .map(|(_, end)| end)
        .collect();
    // Two curves of a closed path meet at each end.
    near.iter().all(|end| {
        near.iter()
            .filter(|other| length(sub(end.at, other.at)) <= MEET)
            .any(|other| {
                other
                    .into
                    .is_some_and(|into| length(cross(into, normal)) <= DIRECTION)
            })
    })
}

fn sub([a0, a1, a2]: V3, [b0, b1, b2]: V3) -> V3 {
    [a0 - b0, a1 - b1, a2 - b2]
}

fn length(v: V3) -> f64 {
    dot(v, v).sqrt()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use serde_json::json;

    use super::*;

    const X: V3 = [1.0, 0.0, 0.0];

    fn space(geometry: &Value) -> [End; 2] {
        ends(geometry).unwrap().map(|([u, v], into)| End {
            at: [u, v, 0.0],
            into: into.and_then(|[u, v]| unit([u, v, 0.0])),
        })
    }

    fn line(a: [f64; 2], b: [f64; 2]) -> Value {
        json!({"kind": "line", "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}})
    }

    fn arc(center: [f64; 2], radius: f64, start: f64, end: f64) -> Value {
        json!({"kind": "arc", "center": {"u": center[0], "v": center[1]}, "radius": radius,
            "start_angle": start.to_radians(), "end_angle": end.to_radians()})
    }

    fn spline(poles: &[[f64; 2]]) -> Value {
        let points: Vec<_> = poles
            .iter()
            .map(|p| json!({"u": p[0], "v": p[1]}))
            .collect();
        json!({"kind": "nurbs", "curve": {"degree": 3, "periodic": false,
            "knots": [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            "poles": {"kind": "polynomial", "points": points}}})
    }

    #[test]
    fn a_corner_is_told_from_a_smooth_joint_in_any_sense() {
        let run = |a: Value, b: Value| smooth(&[space(&a), space(&b)]);
        let first = line([0.0, 0.0], [30.0, 0.0]);
        // The arc turns left out of the line, drawn either way round.
        assert!(run(first.clone(), arc([30.0, 20.0], 20.0, -90.0, 0.0)));
        assert!(run(first.clone(), arc([30.0, 20.0], 20.0, 0.0, -90.0)));
        assert!(run(
            line([30.0, 0.0], [0.0, 0.0]),
            spline(&[[30.0, 0.0], [40.0, 0.0], [50.0, 8.0], [60.0, 8.0]])
        ));
        assert!(!run(first.clone(), line([30.0, 0.0], [60.0, 5.0])));
        assert!(!run(
            first.clone(),
            spline(&[[30.0, 0.0], [40.0, 2.0], [50.0, 8.0], [60.0, 8.0]])
        ));
        // A curve that turns straight back is no smooth joint.
        assert!(!run(first, arc([30.0, 20.0], 20.0, -90.0, -180.0)));
    }

    #[test]
    fn the_profile_is_judged_at_the_path_end_it_lies_at() {
        // The path leaves its first end along x and its last at a slant.
        let bent = [
            space(&line([0.0, 0.0], [30.0, 0.0])),
            space(&line([60.0, 10.0], [30.0, 0.0])),
        ];
        assert!(square(&bent, ([0.0, 5.0, 0.0], X)));
        assert!(!square(&bent, ([60.0, 5.0, 0.0], X)));
        assert!(!square(
            &bent,
            ([0.0, 0.0, 0.0], unit([1.0, 0.1, 0.0]).unwrap())
        ));
    }

    #[test]
    fn a_profile_with_both_path_ends_in_its_plane_is_square_to_both() {
        // Three sides of a block whose upper leg comes back to x = 0 level or at a slant.
        let bent = |back: f64| {
            [
                space(&line([0.0, 0.0], [30.0, 0.0])),
                space(&line([30.0, 0.0], [30.0, 20.0])),
                space(&line([30.0, 20.0], [0.0, back])),
            ]
        };
        let plane = ([0.0, 5.0, 0.0], X);
        for (back, expected) in [(20.0, true), (30.0, false)] {
            let mut path = bent(back);
            assert_eq!(square(&path, plane), expected, "{back}");
            path.reverse();
            assert_eq!(square(&path, plane), expected, "{back} reversed");
        }
        // A closed path is square to the plane at a corner when one of the curves there is.
        let mut closed = [
            space(&line([0.0, 0.0], [30.0, 0.0])),
            space(&line([30.0, 0.0], [30.0, 20.0])),
            space(&line([30.0, 20.0], [0.0, 20.0])),
            space(&line([0.0, 20.0], [0.0, 0.0])),
        ];
        assert!(square(&closed, plane));
        closed.reverse();
        assert!(square(&closed, plane));
        assert!(!square(
            &closed,
            ([0.0, 0.0, 0.0], unit([1.0, 0.1, 0.0]).unwrap())
        ));
    }

    #[test]
    fn a_curve_without_readable_ends_proves_nothing() {
        let mut open = spline(&[[0.0, 0.0], [1.0, 0.0], [2.0, 1.0], [3.0, 1.0]]);
        assert!(ends(&open).is_some());
        open["curve"]["knots"] = json!([0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]);
        assert!(ends(&open).is_none());
        open["curve"]["knots"] = json!([]);
        assert!(ends(&open).is_none());
        assert!(ends(&json!({"kind": "circle", "radius": 2.0})).is_none());
    }
}
