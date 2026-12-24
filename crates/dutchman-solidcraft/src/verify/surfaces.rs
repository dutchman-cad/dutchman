//! A second look at a body whose measures match: the surfaces it is made of. All faces on one
//! plane or cylinder count together, so a face split in pieces or cut at a seam reads as one;
//! cones, spheres, and tori are compared by their total area.
use super::*;
use crate::tolerances::{SURFACE_AREA, SURFACE_DIRECTION, SURFACE_POSITION_MM};
use serde_json::json;

/// The most faces of one body to look at.
const MAX_FACES: usize = 5_000;

/// Why a body measured from a mesh has no surfaces to compare.
pub(super) const MESH: &str = "a body was measured from a mesh";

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

/// The kinds of surface SolidCraft names that are neither a plane nor a cylinder, nor free-form.
const KINDS: [&str; 3] = ["cone", "sphere", "torus"];

/// One face as SolidCraft lists it.
#[derive(Clone, Debug)]
struct Face {
    area: f64,
    /// Its surface, when it is a plane or a cylinder.
    shape: Option<Shape>,
    /// Its kind, when it is one of [`KINDS`].
    kind: Option<&'static str>,
}

impl Face {
    fn of(row: &Value) -> Option<Self> {
        let face = replayed_face(row).ok()?;
        let shape = match (face.normal, face.cylinder) {
            (Some(normal), _) => Some(Shape::Plane {
                normal,
                point: face.point,
            }),
            (None, cylinder) => cylinder.map(Shape::Cylinder),
        };
        let named = row.get("surface_type").and_then(Value::as_str);
        Some(Self {
            area: face.area,
            shape,
            kind: KINDS.into_iter().find(|kind| named == Some(*kind)),
        })
    }

    /// Whether it may hold any surface at all: neither a plane, a cylinder, nor a known kind.
    fn free_form(&self) -> bool {
        self.shape.is_none() && self.kind.is_none()
    }
}

fn area(faces: &[Face], counts: impl Fn(&Face) -> bool) -> f64 {
    faces
        .iter()
        .filter(|face| counts(face))
        .map(|face| face.area)
        .sum()
}

/// How the surfaces of two bodies compare.
#[derive(Debug, PartialEq)]
enum Surfaces {
    Same,
    /// What the source has, and what the replay has in its place.
    Differ(String, String),
    /// A surface that may lie in a free-form face of the body that lacks it.
    Open(String),
}

/// Compares the area each body has on every plane and cylinder of either, and of each other
/// known kind. A body can lack area only where it has that much more free-form area than the
/// other, and that is left open rather than passed.
fn compare(source: &[Face], written: &[Face]) -> Surfaces {
    let free_source = area(source, Face::free_form);
    let free_written = area(written, Face::free_form);
    let mut open = None;
    let mut weigh = |want: f64, got: f64, what: &dyn Fn() -> String| {
        let allowed = (SURFACE_AREA.1 * want.max(got)).max(SURFACE_AREA.0);
        let missing = (want - got).abs();
        if missing <= allowed {
            return None;
        }
        let spare = if got < want {
            free_written - free_source
        } else {
            free_source - free_written
        };
        if spare >= missing - allowed {
            open.get_or_insert_with(what);
            return None;
        }
        Some(Surfaces::Differ(
            format!("{want:.3} mm² on {}", what()),
            format!("{got:.3} mm²"),
        ))
    };
    for face in source.iter().chain(written) {
        let Some(shape) = face.shape else { continue };
        // Every face within the limits, so the order of the faces can't matter.
        let on = |other: &Face| other.shape.is_some_and(|other| shape.same(&other));
        let differs = weigh(area(source, on), area(written, on), &|| shape.describe());
        if let Some(differs) = differs {
            return differs;
        }
    }
    for kind in KINDS {
        let of_kind = |face: &Face| face.kind == Some(kind);
        let differs = weigh(area(source, of_kind), area(written, of_kind), &|| {
            format!("its {kind} faces")
        });
        if let Some(differs) = differs {
            return differs;
        }
    }
    open.map_or(Surfaces::Same, Surfaces::Open)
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
    let unreadable = "the list of faces could not be read";
    let results = match cli.run(design, &script, timeout, label) {
        Ok(results) if results.len() == script.len() => results,
        other => {
            let why = match other {
                Err(why) if crate::evaluator::out_of_time(&why) => {
                    "SolidCraft ran out of time listing the faces"
                }
                _ => failed,
            };
            return names.iter().map(|_| Err(why)).collect();
        }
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
                .ok_or(unreadable)?;
            if rows.len() > MAX_FACES {
                return Err("the body has more than 5,000 faces");
            }
            rows.iter()
                .map(|row| Face::of(row).ok_or(unreadable))
                .collect()
        })
        .collect()
}

/// The name of body `index` of `eval`, when no other body of it has the same one: SolidCraft is
/// asked for a body's faces by name.
pub(super) fn own_name(eval: &Eval, index: &Value) -> Option<String> {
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
                checks.push((at, not_checked(MESH)));
            }
            None => checks.push((
                at,
                not_checked("the body has no name, or another has the same"),
            )),
            Some(_) if pairs.len() == MAX_BODIES => {
                checks.push((at, not_checked("more than 64 bodies")));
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
                (Ok(want), Ok(got)) => match compare(&want, &got) {
                    Surfaces::Differ(source, written) => {
                        if first.is_none() {
                            first = Some(format!(
                                "a body's surfaces differ: the original has {source}, the replay \
                                 {written}"
                            ));
                        }
                        json!({"status": "fail", "source": source, "written": written})
                    }
                    Surfaces::Open(surface) => {
                        json!({"status": "not_confirmed", "surface": surface})
                    }
                    Surfaces::Same => json!({"status": "pass"}),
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

    fn face(shape: Option<Shape>, kind: Option<&'static str>, area: f64) -> Face {
        Face { area, shape, kind }
    }

    fn plane(z: f64, up: f64, area: f64) -> Face {
        let shape = Shape::Plane {
            normal: [0.0, 0.0, up],
            point: [1.0, 2.0, z],
        };
        face(Some(shape), None, area)
    }

    fn bore(radius: f64, x: f64, along: f64, area: f64) -> Face {
        let shape = Shape::Cylinder(ReplayedCylinder {
            origin: [x, 40.0, 3.0],
            axis: [0.0, 0.0, along],
            radius,
        });
        face(Some(shape), None, area)
    }

    fn differ(source: &[Face], written: &[Face]) -> bool {
        matches!(compare(source, written), Surfaces::Differ(..))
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
        assert_eq!(compare(&whole, &pieces), Surfaces::Same);
    }

    #[test]
    fn the_order_of_near_surfaces_does_not_matter() {
        let near = [plane(0.0, 1.0, 10.0), plane(0.008, 1.0, 20.0)];
        let turned = [near[1].clone(), near[0].clone()];
        assert_eq!(compare(&near, &turned), Surfaces::Same);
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
            assert!(differ(&source, &written), "{written:?}");
        }
    }

    #[test]
    fn a_hole_one_millimeter_off_differs_though_no_total_does() {
        // Its volume, area, and box are the source's, and the center of mass of a large part
        // moves less than its limit.
        let source = [plane(10.0, 1.0, 9_992.9), bore(1.5, 30.0, 1.0, 47.1)];
        let written = [plane(10.0, 1.0, 9_992.9), bore(1.5, 31.0, 1.0, 47.1)];
        assert!(differ(&source, &written));
    }

    #[test]
    fn a_rounding_does_not_excuse_a_bore_too_deep() {
        // A large plate with one rounded corner and a hole whose flat bottom is 1% too deep.
        let rounding = || face(None, Some("torus"), 50.0);
        let source = [
            rounding(),
            plane(-50.0, 1.0, 314.16),
            bore(10.0, 30.0, 1.0, 3141.6),
        ];
        let written = [
            rounding(),
            plane(-50.5, 1.0, 314.16),
            bore(10.0, 30.0, 1.0, 3173.0),
        ];
        assert!(differ(&source, &written));
    }

    #[test]
    fn a_cone_of_another_size_differs() {
        let cone = |area: f64| [face(None, Some("cone"), area)];
        assert!(differ(&cone(40.0), &cone(30.0)));
    }

    #[test]
    fn a_free_form_face_leaves_open_only_what_it_could_hold() {
        let spline = |area: f64| face(None, None, area);
        let flat = [plane(5.0, 1.0, 10.0)];
        let held = [plane(5.0, 1.0, 5.0), spline(5.0)];
        // Part of the plane may be in the free-form face, on either side.
        assert!(matches!(compare(&held, &flat), Surfaces::Open(_)));
        assert!(matches!(compare(&flat, &held), Surfaces::Open(_)));
        // A free-form face too small to hold the plane excuses nothing.
        assert!(differ(&flat, &[spline(1.0)]));
        // Nor does one on both sides.
        let source = [plane(5.0, 1.0, 10.0), spline(100.0)];
        let written = [plane(3.0, 1.0, 10.0), spline(100.0)];
        assert!(differ(&source, &written));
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
