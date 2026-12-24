//! A second look at a body whose measures match: the surfaces it is made of. All faces on one
//! plane or cylinder count together, so a face split in pieces or cut at a seam reads as one;
//! cones, spheres, and tori are compared by their total area. SolidCraft gives a face's plane or
//! cylinder from its surface, also for a body it measures from a mesh; only the area is then a
//! mesh's.
use super::*;
use crate::tolerances::{
    SURFACE_AREA, SURFACE_DIRECTION, SURFACE_MESH_AREA_RELATIVE, SURFACE_POSITION_MM,
};
use serde_json::json;

/// The most faces of one body to look at.
const MAX_FACES: usize = 5_000;

/// A direction no usual design is aligned with, to tell cylinders apart by where they are.
const ACROSS: [f64; 3] = [0.267_261_241_9, 0.534_522_483_8, 0.801_783_725_7];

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

    /// Its kind, then a number that two shapes which are [`Shape::same`] differ in by little
    /// (a plane's offset along its normal, where a cylinder's axis passes the origin), then the
    /// rest of it, so equal shapes sort together.
    fn order(&self) -> [f64; 9] {
        match self {
            Self::Plane {
                normal: [a, b, c],
                point: [x, y, z],
            } => {
                let offset = a * x + b * y + c * z;
                [0.0, offset, *a, *b, *c, *x, *y, *z, 0.0]
            }
            Self::Cylinder(cylinder) => {
                let ([a, b, c], [x, y, z]) = (cylinder.axis, cylinder.origin);
                let along = dot(cylinder.origin, cylinder.axis);
                let nearest = [x - a * along, y - b * along, z - c * along];
                let place = dot(nearest, ACROSS);
                [1.0, place, cylinder.radius, a, b, c, x, y, z]
            }
        }
    }

    /// How far from the origin the point it is given by is.
    fn reach(&self) -> f64 {
        match self {
            Self::Plane { point, .. } => length(*point),
            Self::Cylinder(cylinder) => length(cylinder.origin),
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

/// One plane or cylinder, with the area each of two bodies has on faces given exactly by it.
struct Surface {
    shape: Shape,
    order: [f64; 9],
    source: f64,
    written: f64,
}

fn ordered(a: &[f64; 9], b: &[f64; 9]) -> std::cmp::Ordering {
    a.iter()
        .zip(b)
        .map(|(a, b)| a.total_cmp(b))
        .find(|order| order.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// Each surface once, in an order the order of the faces has no part in.
fn surfaces(source: &[Face], written: &[Face]) -> Vec<Surface> {
    let of_source = source.iter().map(|face| (face, face.area, 0.0));
    let of_written = written.iter().map(|face| (face, 0.0, face.area));
    let mut surfaces: Vec<Surface> = of_source
        .chain(of_written)
        .filter_map(|(face, source, written)| {
            let shape = face.shape?;
            Some(Surface {
                shape,
                order: shape.order(),
                source,
                written,
            })
        })
        .collect();
    surfaces.sort_unstable_by(|a, b| ordered(&a.order, &b.order));
    surfaces.dedup_by(|next, kept| {
        let equal = ordered(&next.order, &kept.order).is_eq();
        if equal {
            kept.source += next.source;
            kept.written += next.written;
        }
        equal
    });
    surfaces
}

/// Compares the area each body has on every plane and cylinder of either, and of each other
/// known kind, where `relative` is the share of an area that may differ. A body can lack area
/// only where it has that much more free-form area than the other, and that is left open rather
/// than passed.
///
/// Faces on one surface are looked at once, and a surface is compared only with those near it in
/// order, so this is a sort for most bodies. Its worst case is a body pair whose surfaces are all
/// different and all near each other: every one with every other, at most 10,000 by 10,000.
fn compare(source: &[Face], written: &[Face], relative: f64) -> Surfaces {
    let free_source = area(source, Face::free_form);
    let free_written = area(written, Face::free_form);
    let mut open = None;
    let mut weigh = |want: f64, got: f64, what: &dyn Fn() -> String| {
        let allowed = (relative * want.max(got)).max(SURFACE_AREA.0);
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
    let surfaces = surfaces(source, written);
    let reach = surfaces.iter().map(|s| s.shape.reach()).fold(0.0, f64::max);
    // Two shapes that are the same are never further apart in order than this.
    let window = SURFACE_POSITION_MM + 2.0 * SURFACE_DIRECTION * reach;
    for (at, surface) in surfaces.iter().enumerate() {
        let near = |other: &&Surface| {
            let [kind, place, ..] = surface.order;
            let [other_kind, other_place, ..] = other.order;
            kind.total_cmp(&other_kind).is_eq() && (place - other_place).abs() <= window
        };
        let (before, from) = surfaces.split_at(at);
        let (mut want, mut got) = (0.0, 0.0);
        // Every face within the limits, so the order of the faces can't matter.
        for other in before
            .iter()
            .rev()
            .take_while(near)
            .chain(from.iter().take_while(near))
        {
            if surface.shape.same(&other.shape) {
                want += other.source;
                got += other.written;
            }
        }
        if let Some(differs) = weigh(want, got, &|| surface.shape.describe()) {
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

/// Why faces or steps were not looked at once the check's time was used.
pub(super) const OUT_OF_TIME: &str = "the time for the check ran out";

/// What one body's list of faces gave.
type Listed = Result<Vec<Face>, &'static str>;

/// The faces of each of `names` in `design`, in one SolidCraft run; `Err` when the run gives
/// nothing.
fn list(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    design: &[u8],
    names: &[&str],
    label: &str,
) -> Result<Vec<Listed>, &'static str> {
    let script: Vec<Value> = names
        .iter()
        .map(|name| json!({"command": "model.faces", "params": {"body": name}}))
        .collect();
    let failed = "SolidCraft did not list the faces";
    let unreadable = "the list of faces could not be read";
    let results = match cli.run(design, &script, timeout, label) {
        Ok(results) if results.len() == script.len() => results,
        Err(why) if crate::evaluator::out_of_time(&why) => {
            return Err("SolidCraft ran out of time listing the faces")
        }
        _ => return Err(failed),
    };
    Ok(results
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
        .collect())
}

/// The faces of each of `names` in `design`, in batches while the check has time. A body
/// SolidCraft can't answer for stops its whole run, so the bodies of such a batch are then asked
/// for one by one.
fn faces(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    allowance: Allowance,
    design: &[u8],
    names: &[&str],
    label: &str,
) -> Vec<Listed> {
    let ask = |names: &[&str]| match allowance.left() {
        Some(left) => list(cli, left, design, names, label),
        None => Err(OUT_OF_TIME),
    };
    let none = |names: &[&str], why| names.iter().map(|_| Err(why)).collect::<Vec<Listed>>();
    names
        .chunks(BATCH)
        .flat_map(|batch| match ask(batch) {
            Ok(listed) => listed,
            Err(_) if batch.len() > 1 => batch
                .chunks(1)
                .flat_map(|one| ask(one).unwrap_or_else(|why| none(one, why)))
                .collect(),
            Err(why) => none(batch, why),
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

/// The names to ask for the faces of body `index` by: its own, or those of the pieces it is the
/// sum of. `None` when one has no name or shares it.
fn names(eval: &Eval, index: &Value) -> Option<Vec<String>> {
    let at = usize::try_from(index.as_u64()?).ok()?;
    let body = eval.raw.get("bodies")?.get(at)?;
    let Some(pieces) = body.get("pieces").and_then(Value::as_array) else {
        return own_name(eval, index).map(|name| vec![name]);
    };
    let names = pieces
        .iter()
        .map(|name| name.as_str().filter(|name| !name.is_empty()))
        .collect::<Option<Vec<&str>>>()?;
    let distinct: std::collections::BTreeSet<&str> = names.iter().copied().collect();
    (!names.is_empty() && distinct.len() == names.len())
        .then(|| names.into_iter().map(str::to_owned).collect())
}

/// The faces of the next `names.len()` bodies listed, as one list; `Err` with the first body
/// that couldn't be read, and why.
fn together<'a>(
    names: &'a [String],
    listed: &mut impl Iterator<Item = Listed>,
) -> Result<Vec<Face>, (&'a str, &'static str)> {
    let mut faces = Ok(Vec::new());
    for name in names {
        let one = listed.next().unwrap_or(Err("the faces were not listed"));
        match (&mut faces, one) {
            (Ok(faces), Ok(one)) => faces.extend(one),
            (Ok(_), Err(reason)) => faces = Err((name.as_str(), reason)),
            (Err(_), _) => {}
        }
    }
    faces
}

/// What to call body `index` of `eval` in a message.
fn called(eval: &Eval, index: Option<&Value>) -> String {
    let index = index
        .and_then(Value::as_u64)
        .and_then(|index| usize::try_from(index).ok());
    index
        .and_then(|index| {
            let body = eval.raw.get("bodies")?.get(index)?;
            let pieces = body.get("pieces").and_then(Value::as_array);
            let names: Vec<&str> = match pieces {
                Some(pieces) => pieces.iter().filter_map(Value::as_str).collect(),
                None => body
                    .get("name")
                    .and_then(Value::as_str)
                    .into_iter()
                    .collect(),
            };
            Some(names.join(" and ")).filter(|name| !name.is_empty())
        })
        .unwrap_or_else(|| {
            index.map_or_else(
                || "without a partner".to_owned(),
                |index| format!("number {}", index.saturating_add(1)),
            )
        })
}

/// Adds a `surfaces` check to every body pair of `evidence`, and says how the first that differs
/// does. A pair whose surfaces can't be compared is `not_checked` with the reason, which leaves
/// the history not confirmed.
pub(super) fn check(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    allowance: Allowance,
    designs: (&[u8], &[u8]),
    source: &Eval,
    written: &Eval,
    evidence: &mut Value,
) -> Option<String> {
    let bodies = evidence.get_mut("bodies")?.as_array_mut()?;
    let mut pairs = Vec::new();
    let mut checks = Vec::new();
    for (at, body) in bodies.iter().enumerate() {
        let both = body
            .get("source_index")
            .and_then(|index| names(source, index))
            .zip(
                body.get("written_index")
                    .and_then(|index| names(written, index)),
            );
        let relative = if body.get("measured").and_then(Value::as_str) == Some("exact") {
            SURFACE_AREA.1
        } else {
            SURFACE_MESH_AREA_RELATIVE
        };
        let called = called(source, body.get("source_index"));
        match both {
            None => checks.push((
                at,
                json!({"status": "not_checked", "body": called,
                    "reason": "the body has no name, or another has the same"}),
            )),
            Some(both) => pairs.push((at, called, both, relative)),
        }
    }
    let mut first = None;
    if !pairs.is_empty() {
        let (history, original) = designs;
        let all: Vec<&str> = pairs
            .iter()
            .flat_map(|(_, _, (names, _), _)| names.iter().map(String::as_str))
            .collect();
        let mut want = faces(cli, allowance, original, &all, "original-faces").into_iter();
        let all: Vec<&str> = pairs
            .iter()
            .flat_map(|(_, _, (_, names), _)| names.iter().map(String::as_str))
            .collect();
        let mut got = faces(cli, allowance, history, &all, "history-faces").into_iter();
        for (at, body, (source_names, written_names), relative) in &pairs {
            let want = together(source_names, &mut want);
            let got = together(written_names, &mut got);
            let check = match (want, got) {
                (Err((piece, reason)), _) | (_, Err((piece, reason))) => {
                    json!({"status": "not_checked", "body": piece, "reason": reason})
                }
                (Ok(want), Ok(got)) => match compare(&want, &got, *relative) {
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
                        json!({"status": "not_confirmed", "body": body, "surface": surface})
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
#[allow(clippy::indexing_slicing)]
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
        matches!(
            compare(source, written, SURFACE_AREA.1),
            Surfaces::Differ(..)
        )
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
        assert_eq!(compare(&whole, &pieces, SURFACE_AREA.1), Surfaces::Same);
    }

    #[test]
    fn the_order_of_near_surfaces_does_not_matter() {
        let near = [plane(0.0, 1.0, 10.0), plane(0.008, 1.0, 20.0)];
        let turned = [near[1].clone(), near[0].clone()];
        assert_eq!(compare(&near, &turned, SURFACE_AREA.1), Surfaces::Same);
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
        assert!(matches!(
            compare(&held, &flat, SURFACE_AREA.1),
            Surfaces::Open(_)
        ));
        assert!(matches!(
            compare(&flat, &held, SURFACE_AREA.1),
            Surfaces::Open(_)
        ));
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

    /// Lists the faces it is given for each design, and fails for the body `broken`.
    #[derive(Debug)]
    struct Lists {
        original: Vec<Value>,
        history: Vec<Value>,
        broken: Option<&'static str>,
    }

    impl SolidCraftEvaluator for Lists {
        fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
            Err("not used".to_owned())
        }

        fn run(
            &self,
            design: &[u8],
            commands: &[Value],
            _: Duration,
            _: &str,
        ) -> Result<Vec<Value>, String> {
            commands
                .iter()
                .map(|command| {
                    let body = command.pointer("/params/body").and_then(Value::as_str);
                    if self.broken.is_some() && body == self.broken {
                        return Err("step failed".to_owned());
                    }
                    let faces = if design == b"original" {
                        &self.original
                    } else {
                        &self.history
                    };
                    Ok(json!({"body": body, "faces": faces}))
                })
                .collect()
        }
    }

    fn flat(z: f64, area: f64) -> Value {
        json!({"name": "flat", "area": area, "point": [1.0, 2.0, z], "plane_normal": [0.0, 0.0, 1.0]})
    }

    fn hole(radius: f64, x: f64, area: f64) -> Value {
        json!({"name": "hole", "area": area, "point": [x + radius, 40.0, 5.0],
            "cylinder": {"origin": [x, 40.0, 0.0], "axis": [0.0, 0.0, 1.0], "radius": radius}})
    }

    /// Checks bodies of the given names, and returns what each one's `surfaces` says.
    fn checked(
        cli: &Lists,
        names: &[&str],
        measured: &str,
        limit: Duration,
    ) -> (Option<String>, Vec<Value>) {
        let bodies: Vec<Value> = names.iter().map(|name| json!({"name": name})).collect();
        let eval = parse(
            &json!({"bodies": bodies.iter().map(|body| json!({"name": body["name"],
                "volume_mm3": 1000.0})).collect::<Vec<_>>(), "timeline": []}),
        );
        let Ok(eval) = eval else {
            return (None, Vec::new());
        };
        let pairs: Vec<Value> = (0..names.len())
            .map(|at| {
                json!({"source_index": at, "written_index": at, "measured": measured,
                    "checks": {}})
            })
            .collect();
        let mut evidence = json!({"bodies": pairs});
        let designs = (&b"history"[..], &b"original"[..]);
        let first = check(
            cli,
            Allowance::new(limit),
            designs,
            &eval,
            &eval,
            &mut evidence,
        );
        let said = evidence["bodies"]
            .as_array()
            .map(|bodies| {
                bodies
                    .iter()
                    .map(|body| body["checks"]["surfaces"].clone())
                    .collect()
            })
            .unwrap_or_default();
        (first, said)
    }

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn a_hole_moved_with_a_countersink_elsewhere_differs_though_every_total_matches() {
        // A 100 x 100 x 10 mm plate with a 3 mm through hole, and a countersink elsewhere.
        let countersink = json!({"name": "sink", "area": 33.3, "point": [70.0, 70.0, 9.0],
            "surface_type": "cone"});
        let faces = |x: f64| {
            vec![
                flat(0.0, 9_979.9),
                flat(10.0, 9_950.0),
                hole(1.5, x, 94.248),
                countersink.clone(),
            ]
        };
        let cli = Lists {
            original: faces(30.0),
            history: faces(31.0),
            broken: None,
        };
        let (first, said) = checked(&cli, &["Plate"], "exact", MINUTE);
        assert!(first.is_some_and(|why| why.contains("cylinder of radius 1.500")));
        assert_eq!(said[0]["status"], "fail");
    }

    #[test]
    fn a_hole_moved_on_a_body_measured_from_a_mesh_differs() {
        // Its areas are the mesh's, 0.7% under the exact ones; its surfaces are exact.
        let plate =
            |x: f64, scale: f64| vec![flat(10.0, 9_921.46 * scale), hole(5.0, x, 314.159 * scale)];
        let lists = |x: f64| Lists {
            original: plate(30.0, 1.0),
            history: plate(x, 0.993),
            broken: None,
        };
        let (first, said) = checked(&lists(31.0), &["Plate"], "mesh", MINUTE);
        assert!(first.is_some());
        assert_eq!(said[0]["status"], "fail");
        let (first, said) = checked(&lists(30.0), &["Plate"], "mesh", MINUTE);
        assert_eq!((first, said[0]["status"].as_str()), (None, Some("pass")));
    }

    #[test]
    fn faces_solidcraft_does_not_list_are_not_checked_with_a_reason() {
        let cli = Lists {
            original: vec![flat(0.0, 1.0)],
            history: vec![flat(0.0, 1.0)],
            broken: Some("Plate"),
        };
        let (first, said) = checked(&cli, &["Plate"], "exact", MINUTE);
        assert_eq!(first, None);
        assert_eq!(said[0]["status"], "not_checked");
        assert_eq!(said[0]["body"], "Plate");
        assert_eq!(said[0]["reason"], "SolidCraft did not list the faces");
    }

    #[test]
    fn one_unreadable_body_leaves_the_other_compared() {
        let cli = Lists {
            original: vec![flat(0.0, 100.0)],
            history: vec![flat(0.0, 100.0)],
            broken: Some("B"),
        };
        let (_, said) = checked(&cli, &["A", "B"], "exact", MINUTE);
        assert_eq!(said[0]["status"], "pass");
        assert_eq!(said[1]["status"], "not_checked");
    }

    #[test]
    fn no_faces_are_asked_for_once_the_time_is_used() {
        let cli = Lists {
            original: Vec::new(),
            history: Vec::new(),
            broken: None,
        };
        let (_, said) = checked(&cli, &["A"], "exact", Duration::ZERO);
        assert_eq!(said[0]["reason"], OUT_OF_TIME);
    }

    #[test]
    fn many_surfaces_compare_the_same_in_any_order() {
        let holes: Vec<Face> = (0..5_000)
            .map(|n| bore(1.5, f64::from(n), 1.0, 47.1))
            .collect();
        let turned: Vec<Face> = holes.iter().rev().cloned().collect();
        assert_eq!(compare(&holes, &turned, SURFACE_AREA.1), Surfaces::Same);
        let mut moved = turned;
        if let Some(one) = moved.first_mut() {
            *one = bore(1.5, 9_000.0, 1.0, 47.1);
        }
        assert!(differ(&holes, &moved));
    }

    /// Two imported blocks and the one body of the history that holds both, with faces and
    /// measures SolidCraft would give. `hole` is where the history puts the first block's hole.
    #[derive(Debug)]
    struct Blocks {
        hole: f64,
        second: &'static str,
        broken: Option<&'static str>,
    }

    impl Blocks {
        fn faces(start: f64, hole: Option<f64>) -> Vec<Value> {
            let end = if hole.is_some() { 87.434 } else { 100.0 };
            let mut faces = vec![flat(0.0, end), flat(10.0, end)];
            for x in [start, start + 10.0] {
                faces.push(
                    json!({"name": "side", "area": 100.0, "point": [x, 5.0, 5.0],
                    "plane_normal": [1.0, 0.0, 0.0]}),
                );
            }
            for y in [0.0, 10.0] {
                faces.push(json!({"name": "end", "area": 100.0, "point": [5.0, y, 5.0],
                    "plane_normal": [0.0, 1.0, 0.0]}));
            }
            faces.extend(hole.map(|x| hole_at(x)));
            faces
        }

        fn body(name: &str, volume: f64, x: [f64; 2], center: f64) -> Value {
            json!({"name": name, "volume_mm3": volume, "area_mm2": volume * 0.6,
                "bbox": {"min": [x[0], 0, 0], "max": [x[1], 10, 10]},
                "center_of_mass": [center, 5, 5], "measured_by": "smlib"})
        }
    }

    fn hole_at(x: f64) -> Value {
        hole(2.0, x, 125.664)
    }

    impl SolidCraftEvaluator for Blocks {
        fn evaluate(&self, _: &[u8], _: Duration, label: &str) -> Result<Value, String> {
            let (first, second) = (874.336, 1000.0);
            let bodies = if label == "original" {
                vec![
                    Self::body("Left", first, [0.0, 10.0], 5.0),
                    Self::body(self.second, second, [30.0, 40.0], 35.0),
                ]
            } else {
                let center = (first * 5.0 + second * 35.0) / (first + second);
                vec![Self::body("Body1", first + second, [0.0, 40.0], center)]
            };
            Ok(json!({"bodies": bodies, "timeline": []}))
        }

        fn run(
            &self,
            _: &[u8],
            commands: &[Value],
            _: Duration,
            _: &str,
        ) -> Result<Vec<Value>, String> {
            commands
                .iter()
                .map(|command| {
                    let body = command.pointer("/params/body").and_then(Value::as_str);
                    if self.broken.is_some() && body == self.broken {
                        return Err("step failed".to_owned());
                    }
                    let faces = match body {
                        Some("Left") => Self::faces(0.0, Some(5.0)),
                        Some("Right") => Self::faces(30.0, None),
                        _ => [Self::faces(0.0, Some(self.hole)), Self::faces(30.0, None)].concat(),
                    };
                    Ok(json!({"body": body, "faces": faces}))
                })
                .collect()
        }
    }

    /// The outcome of the whole comparison, its evidence, and what that leaves unconfirmed.
    fn blocks(cli: &Blocks) -> (Outcome, Value, Option<Result<String, String>>) {
        let mut evidence = Value::Null;
        let expected = Expected {
            solids: 1,
            single_body_regions: 2,
            ..Expected::default()
        };
        let outcome = compare_measurements(
            cli,
            MINUTE,
            b"history",
            b"original",
            expected,
            None,
            "part",
            "",
            false,
            Some(&mut evidence),
        );
        let note = crate::verify::sizes::note(&json!({"geometry": evidence}));
        (outcome, evidence, note)
    }

    #[test]
    fn one_body_of_two_blocks_is_compared_with_the_faces_of_both() {
        let cli = Blocks {
            hole: 5.0,
            second: "Right",
            broken: None,
        };
        let (outcome, evidence, note) = blocks(&cli);
        assert_eq!((outcome, note), (Outcome::Matches, None), "{evidence}");
        assert_eq!(evidence["bodies"][0]["measured"], "exact");
        assert_eq!(
            evidence["bodies"][0]["checks"]["surfaces"]["status"],
            "pass"
        );

        let moved = Blocks { hole: 6.0, ..cli };
        let (outcome, evidence, _) = blocks(&moved);
        assert!(matches!(outcome, Outcome::Differs(_)), "{evidence}");
        assert_eq!(
            evidence["bodies"][0]["checks"]["surfaces"]["status"],
            "fail"
        );
    }

    #[test]
    fn a_piece_that_cant_be_read_or_told_apart_leaves_the_sum_not_confirmed() {
        let unreadable = Blocks {
            hole: 5.0,
            second: "Right",
            broken: Some("Right"),
        };
        let (_, _, note) = blocks(&unreadable);
        assert!(
            matches!(&note, Some(Err(why)) if why.contains("body Right")),
            "{note:?}"
        );
        let shared = Blocks {
            second: "Left",
            broken: None,
            ..unreadable
        };
        let (_, _, note) = blocks(&shared);
        assert!(
            matches!(&note, Some(Err(why)) if why.contains("another has the same")),
            "{note:?}"
        );
    }
}
