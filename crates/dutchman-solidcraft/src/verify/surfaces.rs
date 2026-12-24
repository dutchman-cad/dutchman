//! A second look at a body whose measures match: the planes and cylinders it is made of. Faces
//! on one surface are joined first, so a face split in pieces or cut at a seam reads as one.
use super::*;
use crate::tolerances::{SURFACE_AREA, SURFACE_DIRECTION, SURFACE_POSITION_MM};
use serde_json::json;

/// The most faces of one body to look at.
const MAX_FACES: usize = 5_000;

/// The most bodies of one design to look at.
const MAX_BODIES: usize = 64;

#[derive(Clone, Copy, Debug)]
enum Shape {
    /// A plane through `point`, facing `normal`.
    Plane {
        normal: [f64; 3],
        point: [f64; 3],
    },
    Cylinder(ReplayedCylinder),
}

/// One surface of a body and the area of its faces on it.
#[derive(Clone, Copy, Debug)]
struct Surface {
    shape: Shape,
    area: f64,
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

impl Shape {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Plane { normal, point },
                Self::Plane {
                    normal: facing,
                    point: through,
                },
            ) => {
                length(minus(*normal, *facing)) <= SURFACE_DIRECTION
                    && dot(*normal, minus(*point, *through)).abs() <= SURFACE_POSITION_MM
            }
            (Self::Cylinder(a), Self::Cylinder(b)) => {
                let along = dot(a.axis, b.axis);
                let apart = minus(b.origin, a.origin);
                let onto = dot(apart, a.axis);
                let off = minus(
                    apart,
                    [a.axis[0] * onto, a.axis[1] * onto, a.axis[2] * onto],
                );
                // Either way along the axis is the same cylinder.
                1.0 - along.abs() <= SURFACE_DIRECTION * SURFACE_DIRECTION
                    && (a.radius - b.radius).abs() <= SURFACE_POSITION_MM
                    && length(off) <= SURFACE_POSITION_MM
            }
            _ => false,
        }
    }

    fn describe(&self) -> String {
        let at = |p: [f64; 3]| format!("({:.3}, {:.3}, {:.3})", p[0], p[1], p[2]);
        match self {
            Self::Plane { normal, point } => {
                format!("the plane through {} facing {}", at(*point), at(*normal))
            }
            Self::Cylinder(c) => format!(
                "the cylinder of radius {:.3} mm about the axis through {} along {}",
                c.radius,
                at(c.origin),
                at(c.axis)
            ),
        }
    }
}

/// The surfaces of `faces`, and whether any face lies on another kind of surface.
fn surfaces(faces: &[ReplayedFace]) -> (Vec<Surface>, bool) {
    let mut found: Vec<Surface> = Vec::new();
    let mut other = false;
    for face in faces {
        let shape = match (face.normal, face.cylinder) {
            (Some(normal), _) => Shape::Plane {
                normal,
                point: face.point,
            },
            (None, Some(cylinder)) => Shape::Cylinder(cylinder),
            (None, None) => {
                other = true;
                continue;
            }
        };
        match found.iter_mut().find(|surface| surface.shape.same(&shape)) {
            Some(surface) => surface.area += face.area,
            None => found.push(Surface {
                shape,
                area: face.area,
            }),
        }
    }
    (found, other)
}

/// How one surface of a body differs from the other body's: what the source has, and what the
/// replay has in its place.
fn difference(source: &[ReplayedFace], written: &[ReplayedFace]) -> Option<(String, String)> {
    let ((source, source_other), (written, written_other)) = (surfaces(source), surfaces(written));
    for want in &source {
        let Some(got) = written.iter().find(|got| got.shape.same(&want.shape)) else {
            // A surface the replay stores as free-form can't be told from a missing one.
            if written_other {
                continue;
            }
            return Some((want.shape.describe(), "none".to_owned()));
        };
        let allowed = SURFACE_AREA.1 * want.area.max(got.area);
        if (want.area - got.area).abs() > allowed.max(SURFACE_AREA.0) {
            return Some((
                format!("{:.3} mm² on {}", want.area, want.shape.describe()),
                format!("{:.3} mm²", got.area),
            ));
        }
    }
    // A source's free-form face may replay as a plane or a cylinder, so extras then say nothing.
    if source_other {
        return None;
    }
    written
        .iter()
        .find(|got| !source.iter().any(|want| want.shape.same(&got.shape)))
        .map(|got| ("none".to_owned(), got.shape.describe()))
}

/// The faces of each of `names` in `design`, in one SolidCraft run.
fn faces(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    design: &[u8],
    names: &[&str],
    label: &str,
) -> Option<Vec<Vec<ReplayedFace>>> {
    let script: Vec<Value> = names
        .iter()
        .map(|name| json!({"command": "model.faces", "params": {"body": name}}))
        .collect();
    let results = cli.run(design, &script, timeout, label).ok()?;
    if results.len() != script.len() {
        return None;
    }
    results
        .iter()
        .map(|result| {
            let rows = result.get("faces")?.as_array()?;
            if rows.len() > MAX_FACES {
                return None;
            }
            rows.iter().map(|row| replayed_face(row).ok()).collect()
        })
        .collect()
}

/// Adds a `surfaces` check to each body pair of `evidence` that SolidCraft measured exactly on
/// both sides, and says how the first that differs does. A body whose faces can't be read is
/// left `not_checked`, which changes no verdict.
pub(super) fn check(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    designs: (&[u8], &[u8]),
    source: &Eval,
    written: &Eval,
    evidence: &mut Value,
) -> Option<String> {
    let name = |eval: &Eval, index: &Value| -> Option<String> {
        let index = usize::try_from(index.as_u64()?).ok()?;
        let body = eval.raw.get("bodies")?.as_array()?.get(index)?;
        Some(body.get("name")?.as_str()?.to_owned())
    };
    let bodies = evidence.get_mut("bodies")?.as_array_mut()?;
    let pairs: Vec<(usize, String, String)> = bodies
        .iter()
        .enumerate()
        .filter(|(_, body)| body.get("measured").and_then(Value::as_str) == Some("exact"))
        .filter_map(|(at, body)| {
            Some((
                at,
                name(source, body.get("source_index")?)?,
                name(written, body.get("written_index")?)?,
            ))
        })
        .take(MAX_BODIES)
        .collect();
    if pairs.is_empty() {
        return None;
    }
    let (history, original) = designs;
    let names: Vec<&str> = pairs.iter().map(|(_, name, _)| name.as_str()).collect();
    let want = faces(cli, timeout, original, &names, "original-faces")?;
    let names: Vec<&str> = pairs.iter().map(|(_, _, name)| name.as_str()).collect();
    let got = faces(cli, timeout, history, &names, "history-faces")?;
    let mut first = None;
    for ((at, _, _), (want, got)) in pairs.iter().zip(want.iter().zip(&got)) {
        let check = match difference(want, got) {
            Some((source, written)) => {
                if first.is_none() {
                    first = Some(format!(
                        "a body's surfaces differ: the original has {source}, the replay {written}"
                    ));
                }
                json!({"status": "fail", "source": source, "written": written})
            }
            None => json!({"status": "pass"}),
        };
        if let Some(checks) = bodies
            .get_mut(*at)
            .and_then(|body| body.get_mut("checks"))
            .and_then(Value::as_object_mut)
        {
            checks.insert("surfaces".to_owned(), check);
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(z: f64, up: f64, area: f64) -> ReplayedFace {
        ReplayedFace {
            name: String::new(),
            area,
            normal: Some([0.0, 0.0, up]),
            cylinder: None,
            point: [1.0, 2.0, z],
        }
    }

    fn bore(radius: f64, x: f64, along: f64, area: f64) -> ReplayedFace {
        ReplayedFace {
            name: String::new(),
            area,
            normal: None,
            cylinder: Some(ReplayedCylinder {
                origin: [x, 40.0, 3.0],
                axis: [0.0, 0.0, along],
                radius,
            }),
            point: [x + radius, 40.0, 7.0],
        }
    }

    #[test]
    fn a_split_face_and_a_seam_read_as_one_surface() {
        let whole = [plane(0.0, -1.0, 100.0), bore(1.5, 30.0, 1.0, 47.0)];
        let pieces = [
            plane(0.0, -1.0, 40.0),
            bore(1.5, 30.0, 1.0, 23.5),
            plane(0.0, -1.0, 60.0),
            bore(1.5, 30.0, -1.0, 23.5),
        ];
        assert_eq!(difference(&whole, &pieces), None);
    }

    #[test]
    fn a_bore_too_deep_moved_or_wider_differs() {
        let source = [plane(5.0, 1.0, 7.1), bore(1.5, 30.0, 1.0, 47.1)];
        for written in [
            [plane(3.0, 1.0, 7.1), bore(1.5, 30.0, 1.0, 66.0)],
            [plane(5.0, 1.0, 7.1), bore(1.5, 30.5, 1.0, 47.1)],
            [plane(5.0, 1.0, 7.1), bore(1.6, 30.0, 1.0, 47.1)],
            [plane(5.0, 1.0, 7.1), bore(1.5, 30.0, 1.0, 66.0)],
        ] {
            assert!(difference(&source, &written).is_some(), "{written:?}");
        }
    }

    #[test]
    fn a_free_form_face_leaves_what_it_could_stand_for_alone() {
        let spline = ReplayedFace {
            normal: None,
            ..plane(0.0, 1.0, 5.0)
        };
        let flat = [plane(5.0, 1.0, 10.0)];
        let free = std::slice::from_ref(&spline);
        assert_eq!(difference(free, &flat), None);
        assert_eq!(difference(&flat, free), None);
    }
}
