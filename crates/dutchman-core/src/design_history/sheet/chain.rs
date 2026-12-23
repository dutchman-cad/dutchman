//! The order of a whole sketch's curves as one open chain.
use serde_json::Value;

/// Curve ends this near (mm) meet: the sketch writer joins them at one point too.
const MEETS: f64 = 1e-4;
/// The most curves one contour profile may have. Every curve is compared with every other.
const MAX_CURVES: usize = 1_000;

/// A side given along the drawn direction needs a line to show that direction.
const NO_DIRECTION: &str = "its contour profile has no line that shows which way it was drawn, so the side of its sheet is not known; this is not supported yet";

type Point = [f64; 2];

fn number(value: &Value, key: &str) -> Option<f64> {
    value
        .get(key)
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
}

fn point(value: Option<&Value>) -> Option<Point> {
    let value = value?;
    Some([number(value, "u")?, number(value, "v")?])
}

/// The start and end of a line or an arc in its stated direction.
fn ends(geometry: &Value) -> Result<(Point, Point), String> {
    let malformed = "a curve of its contour profile is malformed";
    match geometry.get("kind").and_then(Value::as_str) {
        Some("line") => point(geometry.get("start"))
            .zip(point(geometry.get("end")))
            .ok_or_else(|| malformed.to_owned()),
        Some("arc") => {
            let [u, v] = point(geometry.get("center")).ok_or(malformed)?;
            let radius = number(geometry, "radius").ok_or(malformed)?;
            let at = |key: &str| {
                number(geometry, key)
                    .map(|angle| [u + radius * angle.cos(), v + radius * angle.sin()])
                    .ok_or(malformed)
            };
            Ok((at("start_angle")?, at("end_angle")?))
        }
        _ => Err(
            "a contour flange along anything but sketch lines and arcs is not supported yet".into(),
        ),
    }
}

fn meets(a: Point, b: Point) -> bool {
    let ([ax, ay], [bx, by]) = (a, b);
    (ax - bx).hypot(ay - by) <= MEETS
}

struct Curve<'a> {
    id: &'a str,
    start: Point,
    end: Point,
    line: bool,
}

/// The curves after the one at `first`, leaving it by `leave`, up to a free end.
fn walk(curves: &[Curve<'_>], first: usize, leave: Point) -> Result<Vec<usize>, String> {
    let mut found = Vec::new();
    let mut from = first;
    let mut at = leave;
    loop {
        let mut next = None;
        for (index, curve) in curves.iter().enumerate() {
            if index == from {
                continue;
            }
            let (enters, leaves) = (meets(curve.start, at), meets(curve.end, at));
            if !enters && !leaves {
                continue;
            }
            if next.is_some() || (enters && leaves) {
                return Err(
                    "a contour flange along a profile that branches is not supported yet".into(),
                );
            }
            next = Some((index, if enters { curve.end } else { curve.start }));
        }
        let Some((index, leave)) = next else {
            return Ok(found);
        };
        if index == first || found.len() >= curves.len() {
            return Err("a contour flange along a closed profile is not supported yet".into());
        }
        found.push(index);
        from = index;
        at = leave;
    }
}

/// The ids of a sketch's profile curves, in order along its one open chain. The chain runs so
/// that the first curve the sketch lists keeps its stated direction, because a side of an open
/// profile is given relative to that curve. With `along_lines` it runs the way its lines are
/// drawn instead: a sketch states every arc counterclockwise, so only a line shows which way the
/// source drew the chain.
pub(super) fn ordered(rows: &[Value], along_lines: bool) -> Result<Vec<String>, String> {
    let mut curves = Vec::new();
    for row in rows {
        let geometry = row.get("geometry").unwrap_or(&Value::Null);
        if row.get("construction").and_then(Value::as_bool) == Some(true)
            || geometry.get("kind").and_then(Value::as_str) == Some("point")
        {
            continue;
        }
        if curves.len() >= MAX_CURVES {
            return Err("its contour profile has too many curves; not supported yet".into());
        }
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .ok_or("a curve of its contour profile has no id")?;
        let (start, end) = ends(geometry)?;
        if meets(start, end) {
            return Err("a contour flange along a closed profile is not supported yet".into());
        }
        let line = geometry.get("kind").and_then(Value::as_str) == Some("line");
        curves.push(Curve {
            id,
            start,
            end,
            line,
        });
    }
    let first = curves
        .first()
        .ok_or("the sketch of its contour profile states no curves")?;
    let after = walk(&curves, 0, first.end)?;
    let before = walk(&curves, 0, first.start)?;
    if before.len() + after.len() + 1 != curves.len() {
        return Err("a contour flange along several separate chains is not supported yet".into());
    }
    let mut chain: Vec<&Curve<'_>> = before
        .iter()
        .rev()
        .chain([&0])
        .chain(after.iter())
        .filter_map(|index| curves.get(*index))
        .collect();
    if along_lines && !runs_along_lines(&chain)? {
        chain.reverse();
    }
    Ok(chain.iter().map(|curve| curve.id.to_owned()).collect())
}

/// Whether the lines of an ordered chain are drawn along it rather than against it.
fn runs_along_lines(chain: &[&Curve<'_>]) -> Result<bool, String> {
    if let [only] = chain {
        return if only.line {
            Ok(true)
        } else {
            Err(NO_DIRECTION.into())
        };
    }
    let mut along = None;
    for (index, curve) in chain.iter().enumerate().filter(|(_, curve)| curve.line) {
        let meets_end =
            |other: &&Curve<'_>, at: Point| meets(other.start, at) || meets(other.end, at);
        let forward = match chain.get(index + 1) {
            Some(next) => meets_end(next, curve.end),
            None => index
                .checked_sub(1)
                .and_then(|index| chain.get(index))
                .is_some_and(|last| meets_end(last, curve.start)),
        };
        if along.is_some_and(|along| along != forward) {
            return Err("the lines of its contour profile are drawn in different directions, so the side of its sheet is not known; this is not supported yet".into());
        }
        along = Some(forward);
    }
    along.ok_or_else(|| NO_DIRECTION.into())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(id: &str, a: Point, b: Point) -> Value {
        json!({"id":id,"construction":false,"geometry":{"kind":"line",
            "start":{"u":a[0],"v":a[1]},"end":{"u":b[0],"v":b[1]}}})
    }

    const A: Point = [0.0, 0.0];
    const B: Point = [20.0, 0.0];
    const C: Point = [20.0, 15.0];
    const D: Point = [40.0, 15.0];

    #[test]
    fn the_first_listed_curve_keeps_its_direction() {
        for (rows, expected) in [
            (vec![line("a", A, B)], vec!["a"]),
            (vec![line("a", A, B), line("b", B, C)], vec!["a", "b"]),
            (vec![line("a", B, A), line("b", B, C)], vec!["b", "a"]),
            (
                vec![line("b", B, C), line("c", D, C), line("a", A, B)],
                vec!["a", "b", "c"],
            ),
            (
                vec![line("b", C, B), line("c", D, C), line("a", A, B)],
                vec!["c", "b", "a"],
            ),
        ] {
            assert_eq!(ordered(&rows, false).unwrap(), expected);
        }
    }

    #[test]
    fn a_chain_along_its_lines_ignores_which_way_its_arcs_are_stated() {
        // From (0, 0) along the line to B, then a quarter arc that the sketch lists first.
        let arc = json!({"id":"r","geometry":{"kind":"arc","center":{"u":20.0,"v":5.0},"radius":5.0,
            "start_angle":-std::f64::consts::FRAC_PI_2,"end_angle":0.0}});
        for (from, to, expected) in [(A, B, ["a", "r"]), (B, A, ["r", "a"])] {
            let rows = [arc.clone(), line("a", from, to)];
            assert_eq!(ordered(&rows, true).unwrap(), expected);
        }
        assert_eq!(ordered(&[line("a", B, A)], true).unwrap(), ["a"]);
        assert!(ordered(std::slice::from_ref(&arc), true)
            .unwrap_err()
            .contains("no line"));
        assert!(ordered(&[line("a", A, B), line("b", C, B)], true)
            .unwrap_err()
            .contains("different directions"));
    }

    #[test]
    fn arcs_join_and_construction_and_points_are_left_out() {
        let mut helper = line("h", A, D);
        helper["construction"] = json!(true);
        let rows = [
            helper,
            json!({"id":"p","geometry":{"kind":"point","position":{"u":0.0,"v":0.0}}}),
            line("a", A, B),
            json!({"id":"r","geometry":{"kind":"arc","center":{"u":20.0,"v":5.0},"radius":5.0,
                "start_angle":-std::f64::consts::FRAC_PI_2,"end_angle":0.0}}),
        ];
        assert_eq!(ordered(&rows, false).unwrap(), ["a", "r"]);
    }

    #[test]
    fn a_sketch_that_is_not_one_open_chain_is_refused() {
        for (rows, reason) in [
            (vec![], "states no curves"),
            (
                vec![line("a", A, B), line("b", B, C), line("c", C, A)],
                "closed profile",
            ),
            (vec![line("a", A, B), line("b", C, D)], "separate chains"),
            (
                vec![line("a", A, B), line("b", B, C), line("c", B, D)],
                "branches",
            ),
            (
                vec![json!({"id":"e","geometry":{"kind":"ellipse"}})],
                "lines and arcs",
            ),
        ] {
            let why = ordered(&rows, false).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
    }
}
