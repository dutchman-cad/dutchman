//! Source steps that copied a placed component, kept editable: a mirrored copy that follows its
//! original and the plane, and a component pattern.
//!
//! The copies are placed already. A step is kept only where SolidCraft, computing it again, puts
//! every copy where it is placed now, so opening or editing the design never moves one.

use dutchman_core::placement::{compose, Placement3x4, MIRROR_X};
use serde_json::{json, Value};

use crate::document::column_major;
use crate::history::pattern;

/// How far a copy SolidCraft computes may be from its placement: mm, and parts of a unit axis.
const TOLERANCE: f64 = 1e-6;

/// One placed component: its occurrence, its component, and its placement in what holds it.
#[derive(Clone, Copy)]
pub(crate) struct At {
    pub occurrence: u64,
    pub component: u64,
    pub transform: Placement3x4,
}

/// What a kept step is written as.
#[derive(Debug)]
pub(crate) enum Kept {
    /// A row of the assembly's `mirrors`.
    Mirror(Value),
    /// The layout of a pattern feature.
    Pattern(Value),
}

/// The step as SolidCraft holds it, or why it is not kept. `holder` is the component that holds
/// the original and its copies (0: the design), and `siblings` how many occurrences of the
/// original's component it holds.
pub(crate) fn keep(
    layout: &Value,
    holder: u64,
    source: At,
    copies: &[At],
    siblings: usize,
) -> Result<Kept, String> {
    if layout.get("kind").and_then(Value::as_str) == Some("mirror") {
        let [copy] = copies else {
            return Err("a mirror makes one copy of each component".to_owned());
        };
        // SolidCraft sets a copy of the same component by the middle of the part, which the
        // source does not state.
        if copy.component == source.component {
            return Err("its copy is the same part, not its mirror image".to_owned());
        }
        let plane = pattern::mirror_plane(Some(layout))?;
        let reflection = reflection(layout).ok_or("its mirror plane is malformed")?;
        let expected = compose(&compose(&reflection, &source.transform), &MIRROR_X);
        if !close(&expected, &copy.transform) {
            return Err("the mirror plane does not give the placement of its copy".to_owned());
        }
        return Ok(Kept::Mirror(json!({
            "frame": holder,
            "local": column_major(&MIRROR_X),
            "occurrence": copy.occurrence,
            "source": source.occurrence,
            "plane": plane,
        })));
    }
    if copies.iter().any(|copy| copy.component != source.component) {
        return Err("its copies are not all the same component".to_owned());
    }
    // A pattern names the component it copies, not which of its placements.
    if siblings != copies.len().saturating_add(1) {
        return Err(
            "the component is also placed on its own, and a component pattern cannot say which placement it copies"
                .to_owned(),
        );
    }
    let written = pattern::layout(Some(layout))?;
    let steps = steps(&written).ok_or("its layout has no component pattern that matches")?;
    if steps.len() != copies.len()
        || !steps
            .iter()
            .zip(copies)
            .all(|(step, copy)| close(&compose(step, &source.transform), &copy.transform))
    {
        return Err("its layout does not give the placements of its copies".to_owned());
    }
    Ok(Kept::Pattern(written))
}

/// `layout` with its points and directions moved by `by`, a rigid placement.
pub(crate) fn moved(layout: &Value, by: &Placement3x4) -> Value {
    let mut layout = layout.clone();
    for (path, point) in [
        ("/plane_origin", true),
        ("/plane_normal", false),
        ("/direction", false),
        ("/second/direction", false),
        ("/axis_origin", true),
        ("/axis_dir", false),
    ] {
        if let Some(value) = layout.pointer_mut(path) {
            if let Some([x, y, z]) = xyz(value) {
                let [x, y, z] =
                    by.map(|[a, b, c, t]| a * x + b * y + c * z + if point { t } else { 0.0 });
                *value = json!({"x": x, "y": y, "z": z});
            }
        }
    }
    layout
}

fn xyz(value: &Value) -> Option<[f64; 3]> {
    Some([
        value.get("x")?.as_f64()?,
        value.get("y")?.as_f64()?,
        value.get("z")?.as_f64()?,
    ])
}

fn unit([x, y, z]: [f64; 3]) -> Option<[f64; 3]> {
    let length = x.hypot(y).hypot(z);
    (length.is_finite() && length > 1e-12).then(|| [x / length, y / length, z / length])
}

fn close(a: &Placement3x4, b: &Placement3x4) -> bool {
    a.iter()
        .flatten()
        .zip(b.iter().flatten())
        .all(|(a, b)| (a - b).abs() <= TOLERANCE)
}

fn reflection(layout: &Value) -> Option<Placement3x4> {
    let [a, b, c] = xyz(layout.get("plane_origin")?)?;
    let n = unit(xyz(layout.get("plane_normal")?)?)?;
    let [x, y, z] = n;
    let offset = 2.0 * (a * x + b * y + c * z);
    let row = |k: f64, [i, j, l]: [f64; 3]| {
        [
            i - 2.0 * k * x,
            j - 2.0 * k * y,
            l - 2.0 * k * z,
            offset * k,
        ]
    };
    Some([
        row(x, [1.0, 0.0, 0.0]),
        row(y, [0.0, 1.0, 0.0]),
        row(z, [0.0, 0.0, 1.0]),
    ])
}

/// The movement from the original to each copy of a written pattern, in SolidCraft's order:
/// along the second direction before the first.
fn steps(layout: &Value) -> Option<Vec<Placement3x4>> {
    let list =
        |key: &str| -> Option<[f64; 3]> { serde_json::from_value(layout.get(key)?.clone()).ok() };
    let count = |key: &str| layout.get(key)?.as_str()?.parse::<u32>().ok();
    let amount = |key: &str, of: &str| {
        layout
            .get(key)?
            .as_str()?
            .strip_suffix(of)?
            .trim()
            .parse::<f64>()
            .ok()
    };
    // Copies on both sides of the original are numbered in another order.
    if layout.get("alignment").is_some() || layout.get("alignment2").is_some() {
        return None;
    }
    let mut out = Vec::new();
    match layout.get("type")?.as_str()? {
        "rectangular" => {
            let ([a, b, c], n, gap) = (list("dir1")?, count("count1")?, amount("spacing1", "mm")?);
            let ([d, e, f], m, gap2) = if layout.get("dir2").is_some() {
                (list("dir2")?, count("count2")?, amount("spacing2", "mm")?)
            } else {
                ([0.0; 3], 1, 0.0)
            };
            for i in 0..n {
                for j in 0..m {
                    if (i, j) == (0, 0) {
                        continue;
                    }
                    let (s, t) = (f64::from(i) * gap, f64::from(j) * gap2);
                    out.push([
                        [1.0, 0.0, 0.0, a * s + d * t],
                        [0.0, 1.0, 0.0, b * s + e * t],
                        [0.0, 0.0, 1.0, c * s + f * t],
                    ]);
                }
            }
        }
        "circular" => {
            let (origin, axis) = (list("origin")?, unit(list("axis")?)?);
            let (n, angle) = (count("count")?, amount("angle", "deg")?);
            // A full turn leaves out the copy that would land on the original.
            let gaps = if angle >= 360.0 { n } else { n.checked_sub(1)? };
            for i in 1..n {
                let turn = angle.to_radians() * f64::from(i) / f64::from(gaps);
                out.push(rotation(origin, axis, turn));
            }
        }
        _ => return None,
    }
    Some(out)
}

/// A turn by `angle` radians about the axis through `origin` along the unit `axis`.
fn rotation([a, b, c]: [f64; 3], [x, y, z]: [f64; 3], angle: f64) -> Placement3x4 {
    let (s, k) = angle.sin_cos();
    let v = 1.0 - k;
    let row = |[i, j, l]: [f64; 3], at: f64| [i, j, l, at - (i * a + j * b + l * c)];
    [
        row([k + x * x * v, x * y * v - z * s, x * z * v + y * s], a),
        row([y * x * v + z * s, k + y * y * v, y * z * v - x * s], b),
        row([z * x * v - y * s, z * y * v + x * s, k + z * z * v], c),
    ]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use dutchman_core::placement::{rigid, IDENTITY, STAND_UP_Y_TO_Z};

    use super::*;

    fn at(occurrence: u64, component: u64, transform: Placement3x4) -> At {
        At {
            occurrence,
            component,
            transform,
        }
    }

    fn v(x: f64, y: f64, z: f64) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    #[test]
    fn a_mirror_is_kept_only_where_its_plane_gives_the_placement() {
        let layout = json!({"kind": "mirror", "plane_origin": v(7.0, 3.0, 0.0),
            "plane_normal": v(0.6, 0.8, 0.0)});
        let source = rotation([4.0, -6.0, 2.0], [0.0, 0.0, 1.0], 0.3);
        // The placement as the assembly states it, then with its reflection moved to the part.
        let stated = compose(&reflection(&layout).unwrap(), &source);
        let (placed, reflected) = rigid(&stated).unwrap();
        assert!(reflected);
        let Kept::Mirror(row) = keep(&layout, 9, at(2, 1, source), &[at(4, 5, placed)], 1).unwrap()
        else {
            panic!("a mirror is a mirror row");
        };
        assert_eq!(row["frame"], 9);
        assert_eq!((&row["source"], &row["occurrence"]), (&json!(2), &json!(4)));
        assert_eq!(row["plane"]["plane"]["origin"], json!([7.0, 3.0, 0.0]));

        let mut off = placed;
        off[0][3] += 0.01;
        let why = keep(&layout, 0, at(2, 1, source), &[at(4, 5, off)], 1).unwrap_err();
        assert!(why.contains("does not give the placement"), "{why}");
        let why = keep(&layout, 0, at(2, 1, source), &[at(4, 1, placed)], 2).unwrap_err();
        assert!(why.contains("same part"), "{why}");

        // Standing the design up moves the plane with the parts.
        let up = moved(&layout, &STAND_UP_Y_TO_Z);
        let (a, b) = (
            compose(&STAND_UP_Y_TO_Z, &source),
            compose(&STAND_UP_Y_TO_Z, &placed),
        );
        assert!(keep(&up, 0, at(2, 1, a), &[at(4, 5, b)], 1).is_ok());
        assert!(keep(&layout, 0, at(2, 1, a), &[at(4, 5, b)], 1).is_err());
    }

    #[test]
    fn a_pattern_is_kept_only_where_its_layout_gives_every_placement() {
        let shift = |x: f64, y: f64| [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, 0.0]];
        let grid = json!({"kind": "linear", "direction": v(1.0, 0.0, 0.0), "spacing": 30.0,
            "count": 2, "second": {"direction": v(0.0, 1.0, 0.0), "spacing": 9.0, "count": 2}});
        let source = at(2, 1, IDENTITY);
        let copies = [
            at(3, 1, shift(0.0, 9.0)),
            at(4, 1, shift(30.0, 0.0)),
            at(5, 1, shift(30.0, 9.0)),
        ];
        assert!(matches!(
            keep(&grid, 0, source, &copies, 4),
            Ok(Kept::Pattern(_))
        ));
        let why = keep(&grid, 0, source, &copies, 5).unwrap_err();
        assert!(why.contains("also placed on its own"), "{why}");
        let mut off = copies;
        off[2].transform[1][3] = 10.0;
        let why = keep(&grid, 0, source, &off, 4).unwrap_err();
        assert!(why.contains("does not give the placements"), "{why}");

        let circle = json!({"kind": "circular", "axis_origin": v(1.0, 2.0, 0.0),
            "axis_dir": v(0.0, 0.0, 1.0), "angle": std::f64::consts::TAU, "count": 3});
        let turned = |i: f64| {
            rotation(
                [1.0, 2.0, 0.0],
                [0.0, 0.0, 1.0],
                std::f64::consts::TAU / 3.0 * i,
            )
        };
        let copies = [at(3, 1, turned(1.0)), at(4, 1, turned(2.0))];
        assert!(keep(&circle, 0, source, &copies, 3).is_ok());
    }
}
