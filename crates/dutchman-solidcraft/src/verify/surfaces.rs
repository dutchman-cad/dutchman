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

/// One face as SolidCraft lists it.
#[derive(Clone, Debug)]
struct Face {
    face: ReplayedFace,
    /// Whether it may hold a plane or a cylinder that the other body states as such: a
    /// free-form face, not a cone, sphere, or torus.
    free_form: bool,
}

impl Face {
    fn of(row: &Value) -> Option<Self> {
        let face = replayed_face(row).ok()?;
        let kind = row.get("surface_type").and_then(Value::as_str);
        let free_form = face.normal.is_none()
            && face.cylinder.is_none()
            && !matches!(kind, Some("cone" | "sphere" | "torus"));
        Some(Self { face, free_form })
    }
}

/// The planes and cylinders of `faces`, and whether any face is free-form.
fn surfaces(faces: &[Face]) -> (Vec<Surface>, bool) {
    let mut found: Vec<Surface> = Vec::new();
    let mut free_form = false;
    for Face {
        face,
        free_form: free,
    } in faces
    {
        free_form |= free;
        let shape = match (face.normal, face.cylinder) {
            (Some(normal), _) => Shape::Plane {
                normal,
                point: face.point,
            },
            (None, Some(cylinder)) => Shape::Cylinder(cylinder),
            (None, None) => continue,
        };
        match found.iter_mut().find(|surface| surface.shape.same(&shape)) {
            Some(surface) => surface.area += face.area,
            None => found.push(Surface {
                shape,
                area: face.area,
            }),
        }
    }
    (found, free_form)
}

/// How one surface of a body differs from the other body's: what the source has, and what the
/// replay has in its place. A body with free-form faces can hold part of the other's plane or
/// cylinder in them, so what it lacks there says nothing; what it has beyond the other does.
fn difference(source: &[Face], written: &[Face]) -> Option<(String, String)> {
    let ((source, source_free), (written, written_free)) = (surfaces(source), surfaces(written));
    for want in &source {
        let Some(got) = written.iter().find(|got| got.shape.same(&want.shape)) else {
            if written_free {
                continue;
            }
            return Some((want.shape.describe(), "none".to_owned()));
        };
        let allowed = (SURFACE_AREA.1 * want.area.max(got.area)).max(SURFACE_AREA.0);
        let less_in_free_form = if got.area < want.area {
            written_free
        } else {
            source_free
        };
        if (want.area - got.area).abs() > allowed && !less_in_free_form {
            return Some((
                format!("{:.3} mm² on {}", want.area, want.shape.describe()),
                format!("{:.3} mm²", got.area),
            ));
        }
    }
    if source_free {
        return None;
    }
    written
        .iter()
        .find(|got| !source.iter().any(|want| want.shape.same(&got.shape)))
        .map(|got| ("none".to_owned(), got.shape.describe()))
}

/// The faces of each of `names` in `design`, in one SolidCraft run; a body's are `Err` when
/// they can't be read.
fn faces(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    design: &[u8],
    names: &[&str],
    label: &str,
) -> Vec<Result<Vec<Face>, &'static str>> {
    let script: Vec<Value> = names
        .iter()
        .map(|name| json!({"command": "model.faces", "params": {"body": name}}))
        .collect();
    let failed = "SolidCraft did not list the faces";
    let Some(results) = cli
        .run(design, &script, timeout, label)
        .ok()
        .filter(|results| results.len() == script.len())
    else {
        return names.iter().map(|_| Err(failed)).collect();
    };
    results
        .iter()
        .zip(names)
        .map(|(result, name)| {
            if result
                .get("body")
                .and_then(Value::as_str)
                .is_some_and(|body| body != *name)
            {
                return Err("SolidCraft listed the faces of another body");
            }
            let rows = result
                .get("faces")
                .and_then(Value::as_array)
                .ok_or(failed)?;
            if rows.len() > MAX_FACES {
                return Err("the body has too many faces to compare");
            }
            rows.iter().map(|row| Face::of(row).ok_or(failed)).collect()
        })
        .collect()
}

/// The name of body `index` of `eval`, when no other body of it has the same one: SolidCraft is
/// asked for a body's faces by name.
fn own_name(eval: &Eval, index: &Value) -> Option<String> {
    let index = usize::try_from(index.as_u64()?).ok()?;
    let bodies = eval.raw.get("bodies")?.as_array()?;
    let name = bodies.get(index)?.get("name")?.as_str()?;
    let shared = bodies
        .iter()
        .filter(|body| body.get("name").and_then(Value::as_str) == Some(name))
        .count();
    (!name.is_empty() && shared == 1).then(|| name.to_owned())
}

/// Adds a `surfaces` check to every body pair of `evidence`, and says how the first that differs
/// does. A pair whose surfaces can't be compared is `not_checked` with the reason, which changes
/// no verdict.
pub(super) fn check(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    designs: (&[u8], &[u8]),
    source: &Eval,
    written: &Eval,
    evidence: &mut Value,
) -> Option<String> {
    let bodies = evidence.get_mut("bodies")?.as_array_mut()?;
    let mut pairs = Vec::new();
    let mut checks = Vec::new();
    let not_checked = |reason: &str| json!({"status": "not_checked", "reason": reason});
    for (at, body) in bodies.iter().enumerate() {
        let names = body
            .get("source_index")
            .and_then(|index| own_name(source, index))
            .zip(
                body.get("written_index")
                    .and_then(|index| own_name(written, index)),
            );
        match names {
            _ if body.get("measured").and_then(Value::as_str) != Some("exact") => {
                checks.push((at, not_checked("a body was measured from a mesh")));
            }
            None => checks.push((at, not_checked("the body has no name of its own"))),
            Some(_) if pairs.len() == MAX_BODIES => {
                checks.push((at, not_checked("more bodies than are compared")));
            }
            Some((source, written)) => pairs.push((at, source, written)),
        }
    }
    let mut first = None;
    if !pairs.is_empty() {
        let (history, original) = designs;
        let names: Vec<&str> = pairs.iter().map(|(_, name, _)| name.as_str()).collect();
        let want = faces(cli, timeout, original, &names, "original-faces");
        let names: Vec<&str> = pairs.iter().map(|(_, _, name)| name.as_str()).collect();
        let got = faces(cli, timeout, history, &names, "history-faces");
        for ((at, _, _), (want, got)) in pairs.iter().zip(want.into_iter().zip(got)) {
            let check = match (want, got) {
                (Err(reason), _) | (_, Err(reason)) => not_checked(reason),
                (Ok(want), Ok(got)) => match difference(&want, &got) {
                    Some((source, written)) => {
                        if first.is_none() {
                            first = Some(format!(
                                "a body's surfaces differ: the original has {source}, the replay \
                                 {written}"
                            ));
                        }
                        json!({"status": "fail", "source": source, "written": written})
                    }
                    None => json!({"status": "pass"}),
                },
            };
            checks.push((*at, check));
        }
    }
    for (at, check) in checks {
        if let Some(of_body) = bodies
            .get_mut(at)
            .and_then(|body| body.get_mut("checks"))
            .and_then(Value::as_object_mut)
        {
            of_body.insert("surfaces".to_owned(), check);
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(face: ReplayedFace) -> Face {
        Face {
            face,
            free_form: false,
        }
    }

    fn plane(z: f64, up: f64, area: f64) -> Face {
        face(ReplayedFace {
            name: String::new(),
            area,
            normal: Some([0.0, 0.0, up]),
            cylinder: None,
            point: [1.0, 2.0, z],
        })
    }

    fn bore(radius: f64, x: f64, along: f64, area: f64) -> Face {
        face(ReplayedFace {
            name: String::new(),
            area,
            normal: None,
            cylinder: Some(ReplayedCylinder {
                origin: [x, 40.0, 3.0],
                axis: [0.0, 0.0, along],
                radius,
            }),
            point: [x + radius, 40.0, 7.0],
        })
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
    fn a_free_form_face_excuses_only_what_it_could_hold() {
        let mut spline = plane(0.0, 1.0, 5.0);
        spline.face.normal = None;
        spline.free_form = true;
        let flat = [plane(5.0, 1.0, 10.0)];
        let with_spline = [plane(5.0, 1.0, 5.0), spline.clone()];
        // Part of the plane may be in the free-form face, on either side.
        assert_eq!(difference(&with_spline, &flat), None);
        assert_eq!(difference(&flat, &with_spline), None);
        // It excuses nothing that its own side has beyond the other.
        let beyond = [plane(5.0, 1.0, 5.0), plane(2.0, 1.0, 1.0), spline];
        assert!(difference(&flat, &beyond).is_some());
    }

    #[test]
    fn a_body_that_shares_its_name_is_not_asked_for_by_it() {
        let eval = parse(
            &json!({"bodies": [{"name": "A"}, {"name": "A"}, {"name": "B"}], "timeline": []}),
        )
        .ok();
        let name = |at: u64| eval.as_ref().and_then(|eval| own_name(eval, &json!(at)));
        assert_eq!((name(0), name(2)), (None, Some("B".to_owned())));
    }
}
