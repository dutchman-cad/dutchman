//! A second look at a body whose measures match: the surfaces it is made of. All faces on one
//! plane, cylinder, cone, sphere, or torus count together, so a face split in pieces or cut at a
//! seam reads as one. SolidCraft gives these from the face's surface, also for a body it measures
//! from a mesh; only the area is then a mesh's.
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
    /// `axis` leads from the tip into the cone; `point` is on the face, which may be far from
    /// the tip.
    Cone {
        apex: [f64; 3],
        axis: [f64; 3],
        half_angle: f64,
        point: [f64; 3],
    },
    Sphere {
        center: [f64; 3],
        radius: f64,
    },
    Torus {
        center: [f64; 3],
        axis: [f64; 3],
        major: f64,
        minor: f64,
    },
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

fn along(a: [f64; 3], by: f64) -> [f64; 3] {
    a.map(|value| value * by)
}

/// Whether two unit axes are one line's, either way along it.
fn parallel(a: [f64; 3], b: [f64; 3]) -> bool {
    1.0 - dot(a, b).abs() <= SURFACE_DIRECTION * SURFACE_DIRECTION
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= SURFACE_POSITION_MM
}

/// The point nearest `to` on the axis through `on`.
fn foot(on: [f64; 3], axis: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    let back = minus(on, to);
    minus(on, along(axis, dot(back, axis)))
}

/// Whether the cone from `apex` passes `point`: how far off it is, square to the cone's side.
fn passes(apex: [f64; 3], axis: [f64; 3], half_angle: f64, point: [f64; 3]) -> bool {
    let from = minus(point, apex);
    let height = dot(from, axis);
    let out = length(minus(from, along(axis, height)));
    near(out * half_angle.cos(), height * half_angle.sin())
}

/// The most a free-form face may be smaller than the surface it is taken to hold, as a share: what
/// [`SURFACE_POSITION_MM`] makes at a radius of 0.77 mm. A real design needs it at 0.79 mm.
const MOST_ROOM: f64 = 0.013;

impl Shape {
    /// The share by which the area of a face on this surface and that of a free-form face at
    /// most [`SURFACE_POSITION_MM`] away from it can differ: that distance bends less, or more,
    /// around a small radius. Flat faces have none.
    fn room(&self) -> f64 {
        let share = |radius: f64| SURFACE_POSITION_MM / radius;
        let room = match *self {
            Self::Plane { .. } => 0.0,
            Self::Cylinder(ReplayedCylinder { radius, .. }) => share(radius),
            Self::Cone {
                apex, axis, point, ..
            } => share(length(minus(point, foot(apex, axis, point)))),
            Self::Sphere { radius, .. } => 2.0 * share(radius),
            Self::Torus { minor, major, .. } => share(minor) + share(major),
        };
        // Also for a radius of zero, which has no share.
        if room <= MOST_ROOM {
            room
        } else {
            MOST_ROOM
        }
    }

    /// The cone, sphere, or torus of a face, when SolidCraft gives it.
    fn round(row: &Value, point: [f64; 3]) -> Option<Self> {
        let number = |of: &Value, key: &str| of.get(key)?.as_f64().filter(|v| v.is_finite());
        let triple = |of: &Value, key: &str| -> Option<[f64; 3]> {
            let values = of.get(key)?.as_array()?;
            let [x, y, z] = values.as_slice() else {
                return None;
            };
            let finite = |v: &Value| v.as_f64().filter(|v| v.is_finite());
            Some([finite(x)?, finite(y)?, finite(z)?])
        };
        if let Some(cone) = row.get("cone") {
            return Some(Self::Cone {
                apex: triple(cone, "apex")?,
                axis: triple(cone, "axis")?,
                half_angle: number(cone, "half_angle_deg")?.to_radians(),
                point,
            });
        }
        if let Some(sphere) = row.get("sphere") {
            return Some(Self::Sphere {
                center: triple(sphere, "center")?,
                radius: number(sphere, "radius")?,
            });
        }
        let torus = row.get("torus")?;
        Some(Self::Torus {
            center: triple(torus, "center")?,
            axis: triple(torus, "axis")?,
            major: number(torus, "major")?,
            minor: number(torus, "minor")?,
        })
    }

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
            (
                Self::Cone {
                    apex,
                    axis,
                    half_angle,
                    point,
                },
                Self::Cone {
                    apex: tip,
                    axis: down,
                    half_angle: angle,
                    point: through,
                },
            ) => {
                // Compared at the faces: the tip of a slim cone is far away, and moves a lot
                // when its side moves little.
                let axes_meet = |at: [f64; 3]| {
                    let apart = minus(foot(*apex, *axis, at), foot(*tip, *down, at));
                    length(apart) <= SURFACE_POSITION_MM
                };
                length(minus(*axis, *down)) <= SURFACE_DIRECTION
                    && (half_angle - angle).abs() <= SURFACE_DIRECTION
                    && axes_meet(*point)
                    && axes_meet(*through)
                    && passes(*apex, *axis, *half_angle, *through)
                    && passes(*tip, *down, *angle, *point)
            }
            (
                Self::Sphere { center, radius },
                Self::Sphere {
                    center: about,
                    radius: other,
                },
            ) => near(*radius, *other) && length(minus(*center, *about)) <= SURFACE_POSITION_MM,
            (
                Self::Torus {
                    center,
                    axis,
                    major,
                    minor,
                },
                Self::Torus {
                    center: about,
                    axis: around,
                    major: ring,
                    minor: tube,
                },
            ) => {
                parallel(*axis, *around)
                    && near(*major, *ring)
                    && near(*minor, *tube)
                    && length(minus(*center, *about)) <= SURFACE_POSITION_MM
            }
            _ => false,
        }
    }

    /// Its kind, then a number that two shapes which are [`Shape::same`] differ in by little
    /// (a plane's offset along its normal, where a cylinder's or cone's axis passes the origin,
    /// where a sphere's or torus's center is), then the rest of it, so equal shapes sort
    /// together.
    fn order(&self) -> [f64; 12] {
        let none = 0.0;
        match self {
            Self::Plane {
                normal: [a, b, c],
                point: [x, y, z],
            } => {
                let offset = a * x + b * y + c * z;
                [0.0, offset, *a, *b, *c, *x, *y, *z, none, none, none, none]
            }
            Self::Cylinder(cylinder) => {
                let ([a, b, c], [x, y, z]) = (cylinder.axis, cylinder.origin);
                let along = dot(cylinder.origin, cylinder.axis);
                let nearest = [x - a * along, y - b * along, z - c * along];
                let place = dot(nearest, ACROSS);
                [
                    1.0,
                    place,
                    cylinder.radius,
                    a,
                    b,
                    c,
                    x,
                    y,
                    z,
                    none,
                    none,
                    none,
                ]
            }
            Self::Cone {
                apex,
                axis,
                half_angle,
                point: [u, v, w],
            } => {
                let place = dot(foot(*apex, *axis, [0.0; 3]), ACROSS);
                let ([a, b, c], [x, y, z]) = (*axis, *apex);
                [2.0, place, *half_angle, a, b, c, x, y, z, *u, *v, *w]
            }
            Self::Sphere { center, radius } => {
                let [x, y, z] = *center;
                let place = dot(*center, ACROSS);
                [
                    3.0, place, *radius, x, y, z, none, none, none, none, none, none,
                ]
            }
            Self::Torus {
                center,
                axis,
                major,
                minor,
            } => {
                let ([a, b, c], [x, y, z]) = (*axis, *center);
                let place = dot(*center, ACROSS);
                [4.0, place, *major, *minor, a, b, c, x, y, z, none, none]
            }
        }
    }

    /// How far from the origin the point it is compared at is.
    fn reach(&self) -> f64 {
        match self {
            Self::Plane { point, .. } => length(*point),
            Self::Cylinder(cylinder) => length(cylinder.origin),
            Self::Cone { point, .. } => length(*point),
            Self::Sphere { center, .. } | Self::Torus { center, .. } => length(*center),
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
            Self::Cone {
                apex,
                axis,
                half_angle,
                ..
            } => format!(
                "the cone of half angle {:.3} degrees with its tip at {} along {}",
                half_angle.to_degrees(),
                at(*apex),
                at(*axis)
            ),
            Self::Sphere { center, radius } => {
                format!("the sphere of radius {radius:.3} mm about {}", at(*center))
            }
            Self::Torus {
                center,
                axis,
                major,
                minor,
            } => format!(
                "the torus of radii {major:.3} mm and {minor:.3} mm about {} along {}",
                at(*center),
                at(*axis)
            ),
        }
    }
}

/// The kinds of surface SolidCraft names that are neither a plane nor free-form.
const KINDS: [&str; 4] = ["cylinder", "cone", "sphere", "torus"];

/// One face as SolidCraft lists it.
#[derive(Clone, Debug)]
pub(super) struct Face {
    pub(super) name: String,
    pub(super) area: f64,
    /// A point on it, or right beside it when the face is curved.
    pub(super) point: [f64; 3],
    /// The center of its area, when SolidCraft gives it.
    pub(super) centroid: Option<[f64; 3]>,
    /// Its surface, when SolidCraft gives its place and size.
    shape: Option<Shape>,
    /// Its kind, when it is one of [`KINDS`].
    kind: Option<&'static str>,
}

impl Face {
    fn of(row: &Value) -> Option<Self> {
        let face = replayed_face(row).ok()?;
        let named = row.get("surface_type").and_then(Value::as_str);
        // SolidCraft 0.69 gives some rounded edges a plane normal as well, square to the middle
        // of the round. Such a face is no plane.
        let curved = KINDS.into_iter().any(|kind| named == Some(kind));
        let shape = match (face.cylinder, face.normal) {
            (Some(cylinder), _) => Some(Shape::Cylinder(cylinder)),
            (None, Some(normal)) if !curved => Some(Shape::Plane {
                normal,
                point: face.point,
            }),
            (None, _) => Shape::round(row, face.point),
        };
        let centroid = row.get("centroid").and_then(Value::as_array);
        let centroid = centroid.and_then(|center| match center.as_slice() {
            [x, y, z] => Some([x.as_f64()?, y.as_f64()?, z.as_f64()?]),
            _ => None,
        });
        Some(Self {
            name: face.name,
            area: face.area,
            point: face.point,
            centroid: centroid.filter(|center| center.iter().all(|v| v.is_finite())),
            shape,
            kind: KINDS.into_iter().find(|kind| named == Some(*kind)),
        })
    }

    /// Whether nothing says that it lies on another surface than `other`.
    pub(super) fn may_be(&self, other: &Self) -> bool {
        match (&self.shape, &other.shape) {
            (Some(one), Some(other)) => one.same(other),
            _ => true,
        }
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

/// One surface, with the area each of two bodies has on faces given exactly by it.
struct Surface {
    shape: Shape,
    order: [f64; 12],
    source: f64,
    written: f64,
}

fn ordered(a: &[f64; 12], b: &[f64; 12]) -> std::cmp::Ordering {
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

/// Compares the area each body has on every plane, cylinder, cone, sphere, and torus of either,
/// where `relative` is the share of an area that may differ. A body can lack area only where it
/// has that much more free-form area than the other, give or take the [`Shape::room`] of the
/// surface, and that is left open rather than passed.
/// So is a cone, sphere, or torus SolidCraft names without saying where it is.
///
/// Faces on one surface are looked at once, and a surface is compared only with those near it in
/// order, so this is a sort for most bodies. Its worst case is a body pair whose surfaces are all
/// different and all near each other: every one with every other, at most 10,000 by 10,000.
fn compare(source: &[Face], written: &[Face], relative: f64) -> Surfaces {
    let free_source = area(source, Face::free_form);
    let free_written = area(written, Face::free_form);
    let mut open = None;
    let mut unplaced = None;
    let mut weigh = |want: f64, got: f64, room: f64, what: &dyn Fn() -> String| {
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
        if spare * (1.0 + room) >= missing - allowed {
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
        let close = |other: &&Surface| {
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
            .take_while(close)
            .chain(from.iter().take_while(close))
        {
            if surface.shape.same(&other.shape) {
                want += other.source;
                got += other.written;
            }
        }
        if let Some(differs) = weigh(want, got, surface.shape.room(), &|| {
            surface.shape.describe()
        }) {
            return differs;
        }
    }
    for kind in KINDS {
        let of_kind = |face: &Face| face.shape.is_none() && face.kind == Some(kind);
        let (want, got) = (area(source, of_kind), area(written, of_kind));
        if let Some(differs) = weigh(want, got, 0.0, &|| format!("its {kind} faces")) {
            return differs;
        }
        if want.max(got) > SURFACE_AREA.0 {
            unplaced.get_or_insert(kind);
        }
    }
    let open = open.or_else(|| unplaced.map(|kind| format!("its {kind} faces")));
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
            // Two empty lists would agree without anything having been compared.
            if rows.is_empty() {
                return Err("SolidCraft listed no faces");
            }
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

/// Body `index` of `eval` as measured, when it encloses a volume.
fn solid<'a>(eval: &'a Eval, index: Option<&Value>) -> Option<&'a Measured> {
    let index = usize::try_from(index?.as_u64()?).ok()?;
    eval.bodies.get(index).filter(|body| body.is_solid())
}

/// Adds a `surfaces` check to every body pair of `evidence`, and says how the first that differs
/// does. The faces of a solid pair whose surfaces agree are then looked at by [`places`]. A pair
/// whose surfaces can't be compared is `not_checked` with the reason, leaving it not confirmed.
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
            Some(both) => {
                let allowed = solid(source, body.get("source_index"))
                    .zip(solid(written, body.get("written_index")))
                    .map(|(source, written)| position_allowed(source, written));
                pairs.push((at, called, both, relative, allowed));
            }
        }
    }
    let mut first = None;
    if !pairs.is_empty() {
        let (history, original) = designs;
        let all: Vec<&str> = pairs
            .iter()
            .flat_map(|(_, _, (names, _), ..)| names.iter().map(String::as_str))
            .collect();
        let mut want = faces(cli, allowance, original, &all, "original-faces").into_iter();
        let all: Vec<&str> = pairs
            .iter()
            .flat_map(|(_, _, (_, names), ..)| names.iter().map(String::as_str))
            .collect();
        let mut got = faces(cli, allowance, history, &all, "history-faces").into_iter();
        let mut placed = Vec::new();
        let mut looked_at = Vec::new();
        for (at, body, (source_names, written_names), relative, allowed) in &pairs {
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
                    agree => {
                        let mut check = match agree {
                            Surfaces::Open(surface) => json!({"status": "not_confirmed",
                                "body": body, "surface": surface}),
                            _ => json!({"status": "pass"}),
                        };
                        if let Some(allowed) = *allowed {
                            let least = SURFACE_AREA.0;
                            match places::alone(&want, &got, *relative, least, allowed) {
                                Some(alone) => {
                                    looked_at.push((checks.len(), body));
                                    placed.push(places::Body {
                                        names: (source_names.clone(), written_names.clone()),
                                        alone,
                                        allowed,
                                    });
                                }
                                None => {
                                    if let Some(check) = check.as_object_mut() {
                                        check.insert("status".to_owned(), json!("not_checked"));
                                        check.insert("body".to_owned(), json!(body));
                                        check.insert(
                                            "reason".to_owned(),
                                            json!("SolidCraft did not give every face's centroid"),
                                        );
                                    }
                                }
                            }
                        }
                        check
                    }
                },
            };
            checks.push((*at, check));
        }
        let found = places::check(cli, allowance, designs, &placed);
        for ((slot, body), found) in looked_at.into_iter().zip(found) {
            let Some((_, check)) = checks.get_mut(slot) else {
                continue;
            };
            match found {
                places::Places::Differ(source, written) => {
                    if first.is_none() {
                        first = Some(format!(
                            "body \"{body}\" has material in a different place: the original has {source}, the replay \
                             {written}"
                        ));
                    }
                    *check = json!({"status": "fail", "body": body,
                        "source": source, "written": written});
                }
                places::Places::Same => {}
                places::Places::TooOld(faces, reason) => {
                    if let Some(check) = check.as_object_mut() {
                        check.insert("body".to_owned(), json!(body));
                        check.insert("sides_not_checked".to_owned(), json!(reason));
                        check.insert("faces_without_partner".to_owned(), json!(faces));
                    }
                }
                places::Places::Open(faces, reason) => {
                    if let Some(check) = check.as_object_mut() {
                        check.insert("status".to_owned(), json!("not_confirmed"));
                        check.insert("body".to_owned(), json!(body));
                        check.insert("reason".to_owned(), json!(reason));
                        check.insert("faces_without_partner".to_owned(), json!(faces));
                    }
                }
            }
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
        Face {
            name: "Face".to_owned(),
            area,
            point: [0.0; 3],
            centroid: None,
            shape,
            kind,
        }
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

    /// Two round grooves about the z axis of a turned part at the given heights, two V grooves,
    /// and a ball pocket at the depth `ball`, as SolidCraft lists them.
    fn turned(round: [f64; 2], vee: [f64; 2], ball: f64) -> Vec<Face> {
        let mut rows = vec![
            json!({"name": "wall", "area": 3000.0, "point": [30.0, 0.0, 1.0],
            "cylinder": {"origin": [0.0, 0.0, 0.0], "axis": [0.0, 0.0, 1.0], "radius": 30.0}}),
        ];
        for z in round {
            rows.push(
                json!({"name": "round", "area": 580.0, "point": [29.0, 0.0, z],
                "surface_type": "torus", "torus": {"center": [0.0, 0.0, z],
                    "axis": [0.0, 0.0, 1.0], "major": 30.0, "minor": 1.0}}),
            );
        }
        for z in vee {
            for side in [1.0, -1.0] {
                rows.push(json!({"name": "vee", "area": 262.0,
                    "point": [29.5, 0.0, z + 0.5 * side], "surface_type": "cone",
                    "cone": {"apex": [0.0, 0.0, z - 29.0 * side], "axis": [0.0, 0.0, side],
                        "half_angle_deg": 45.0}}));
            }
        }
        rows.push(
            json!({"name": "ball", "area": 90.0, "point": [0.0, 0.0, ball - 5.0],
            "surface_type": "sphere", "sphere": {"center": [0.0, 0.0, ball], "radius": 5.0}}),
        );
        rows.iter().filter_map(Face::of).collect()
    }

    /// SolidCraft 0.69.2 lists the same rounded edge with a plane normal and a point anywhere on it.
    #[test]
    fn a_rounded_edge_with_a_plane_normal_is_compared_as_the_cylinder_it_is() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let edge = |x: f64, turn: f64| {
            let (sin, cos) = turn.sin_cos();
            Face::of(&json!({"name": "round", "area": 471.239,
                "point": [x + cos, 14.0 + sin, 29.9], "plane_normal": [half, half, 0.0],
                "surface_type": "cylinder",
                "cylinder": {"origin": [x, 14.0, -150.0], "axis": [0.0, 0.0, 1.0], "radius": 1.0}}))
            .expect("the face is read")
        };
        let cylinder = |face: &Face| matches!(face.shape, Some(Shape::Cylinder(_)));
        let (one, other, moved) = (edge(14.0, 0.1), edge(14.0, 1.2), edge(14.5, 0.1));
        assert!(cylinder(&one) && cylinder(&other));
        let shape = |face: &Face| face.shape.expect("it has a shape");
        assert!(shape(&one).same(&shape(&other)));
        assert!(!shape(&one).same(&shape(&moved)));
    }

    #[test]
    fn a_groove_or_pocket_in_another_place_differs_though_no_total_does() {
        let source = turned([4.0, 16.0], [8.0, 12.0], 22.0);
        assert_eq!(source.len(), 8);
        assert_eq!(compare(&source, &source, SURFACE_AREA.1), Surfaces::Same);
        for (written, surface) in [
            (
                turned([4.05, 16.0], [8.0, 12.0], 22.0),
                "the torus of radii",
            ),
            // Moved apart alike, so not even the center of mass moves.
            (turned([3.0, 17.0], [8.0, 12.0], 22.0), "the torus of radii"),
            (turned([4.0, 16.0], [7.95, 12.05], 22.0), "the cone of half"),
            (
                turned([4.0, 16.0], [8.0, 12.0], 21.95),
                "the sphere of radius",
            ),
        ] {
            for relative in [SURFACE_AREA.1, SURFACE_MESH_AREA_RELATIVE] {
                let said = compare(&source, &written, relative);
                assert!(
                    matches!(&said, Surfaces::Differ(want, _) if want.contains(surface)),
                    "{said:?}"
                );
            }
        }
    }

    #[test]
    fn a_round_face_in_two_halves_or_another_order_reads_as_one_surface() {
        let source = turned([4.0, 16.0], [8.0, 12.0], 22.0);
        let mut written: Vec<Face> = Vec::new();
        for face in source.iter().rev() {
            let half = Face {
                area: face.area / 2.0,
                ..face.clone()
            };
            // The other half is given by another point, and an axis has no way along it.
            let mut other = half.clone();
            match &mut other.shape {
                Some(Shape::Cone { point, .. }) => point[0] = -point[0],
                Some(Shape::Torus { axis, .. }) => *axis = axis.map(|value| -value),
                _ => {}
            }
            written.extend([half, other]);
        }
        assert_eq!(compare(&source, &written, SURFACE_AREA.1), Surfaces::Same);
        assert_eq!(compare(&written, &source, SURFACE_AREA.1), Surfaces::Same);
    }

    #[test]
    fn a_slim_cone_is_compared_at_its_face_and_not_at_its_far_tip() {
        // A 10 mm shaft drafted by a tenth of a degree: its tip is 2.9 m away.
        let shaft = |out: f64| {
            let half_angle = 0.1_f64.to_radians();
            let tip = 100.0 + (5.0 + out) / half_angle.tan();
            let shape = Shape::Cone {
                apex: [0.0, 0.0, tip],
                axis: [0.0, 0.0, -1.0],
                half_angle,
                point: [5.0 + out, 0.0, 100.0],
            };
            [face(Some(shape), Some("cone"), 300.0)]
        };
        let limit = SURFACE_AREA.1;
        assert_eq!(compare(&shaft(0.0), &shaft(0.005), limit), Surfaces::Same);
        assert!(differ(&shaft(0.0), &shaft(0.05)));
    }

    #[test]
    fn a_round_face_without_its_place_is_left_open() {
        let torus = [face(None, Some("torus"), 50.0)];
        let said = compare(&torus, &torus, SURFACE_AREA.1);
        assert_eq!(said, Surfaces::Open("its torus faces".to_owned()));
        // As is a cylinder, whatever normal comes with it.
        let row = json!({"name": "round", "area": 50.0, "point": [1.0, 0.0, 0.0],
            "plane_normal": [1.0, 0.0, 0.0], "surface_type": "cylinder"});
        let bare = [Face::of(&row).expect("the face is read")];
        let said = compare(&bare, &bare, SURFACE_AREA.1);
        assert_eq!(said, Surfaces::Open("its cylinder faces".to_owned()));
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
        // The section of a slanted cylinder, which a replay rounds with an arc 0.005 mm off it.
        let corner = |radius: f64, area: f64| {
            let shape = Shape::Cylinder(ReplayedCylinder {
                origin: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                radius,
            });
            face(Some(shape), Some("cylinder"), area)
        };
        assert!(matches!(
            compare(&[spline(6.616)], &[corner(0.789, 6.639)], SURFACE_AREA.1),
            Surfaces::Open(_)
        ));
        // A larger radius leaves less room, a larger gap needs more, and a tiny radius gives no
        // more than 0.77 mm does.
        assert!(differ(&[spline(6.616)], &[corner(78.9, 6.639)]));
        assert!(differ(&[spline(6.4)], &[corner(0.789, 6.639)]));
        assert!(differ(&[spline(6.4)], &[corner(0.001, 6.639)]));
        // A radius 0.05 mm too large is five times the distance allowed.
        for radius in [0.2, 0.789, 5.0] {
            let wrong = radius + 0.05;
            let corners = [corner(wrong, 100.0 * wrong / radius)];
            assert!(differ(&[spline(100.0)], &corners), "{radius}");
        }
        // Without a free-form face there is no room at all.
        for (area, relative) in [(100.1015, SURFACE_AREA.1), (102.075, 2e-2)] {
            assert!(matches!(
                compare(&[corner(0.5, 100.0)], &[corner(0.5, area)], relative),
                Surfaces::Differ(..)
            ));
        }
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
        json!({"name": "flat", "area": area, "point": [1.0, 2.0, z],
            "centroid": [1.0, 2.0, z], "plane_normal": [0.0, 0.0, 1.0]})
    }

    fn hole(radius: f64, x: f64, area: f64) -> Value {
        json!({"name": "hole", "area": area, "point": [x + radius, 40.0, 5.0],
            "centroid": [x, 40.0, 5.0],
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
    fn empty_lists_of_faces_are_not_checked() {
        for (original, history) in [
            (vec![], vec![]),
            (vec![flat(0.0, 1.0)], vec![]),
            (vec![], vec![flat(0.0, 1.0)]),
        ] {
            let cli = Lists {
                original,
                history,
                broken: None,
            };
            let (first, said) = checked(&cli, &["Plate"], "exact", MINUTE);
            assert_eq!(first, None);
            assert_eq!(said[0]["status"], "not_checked");
            assert_eq!(said[0]["reason"], "SolidCraft listed no faces");
        }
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
        slow: Slow,
    }

    /// How long each measure of a design, and each run that lists faces, takes.
    #[derive(Clone, Copy, Debug, Default)]
    struct Slow {
        measure: Duration,
        faces: Duration,
    }

    impl Blocks {
        fn faces(start: f64, hole: Option<f64>) -> Vec<Value> {
            let end = if hole.is_some() { 87.434 } else { 100.0 };
            let mut faces = vec![flat(0.0, end), flat(10.0, end)];
            for x in [start, start + 10.0] {
                faces.push(
                    json!({"name": "side", "area": 100.0, "point": [x, 5.0, 5.0],
                    "centroid": [x, 5.0, 5.0],
                    "plane_normal": [1.0, 0.0, 0.0]}),
                );
            }
            for y in [0.0, 10.0] {
                faces.push(json!({"name": "end", "area": 100.0, "point": [5.0, y, 5.0],
                    "centroid": [5.0, y, 5.0],
                    "plane_normal": [0.0, 1.0, 0.0]}));
            }
            faces.extend(hole.map(hole_at));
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
            std::thread::sleep(self.slow.measure);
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
            std::thread::sleep(self.slow.faces);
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
        blocks_within(cli, MINUTE)
    }

    fn blocks_within(
        cli: &Blocks,
        limit: Duration,
    ) -> (Outcome, Value, Option<Result<String, String>>) {
        let mut evidence = Value::Null;
        let expected = Expected {
            solids: 1,
            single_body_regions: 2,
            ..Expected::default()
        };
        let outcome = compare_measurements(
            cli,
            limit,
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
            slow: Slow::default(),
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
    fn slow_measures_leave_the_surfaces_their_own_time() {
        // Both measures together take longer than the limit; each one alone does not.
        let slow = Slow {
            measure: Duration::from_millis(600),
            faces: Duration::ZERO,
        };
        let same = Blocks {
            hole: 5.0,
            second: "Right",
            broken: None,
            slow,
        };
        let limit = Duration::from_secs(1);
        let (outcome, evidence, note) = blocks_within(&same, limit);
        assert_eq!((outcome, note), (Outcome::Matches, None), "{evidence}");
        assert_eq!(
            evidence["bodies"][0]["checks"]["surfaces"]["status"],
            "pass"
        );

        // A hole in another place is found as well, though no measure tells it.
        let moved = Blocks { hole: 6.0, ..same };
        let (outcome, evidence, _) = blocks_within(&moved, limit);
        assert!(matches!(outcome, Outcome::Differs(_)), "{evidence}");
    }

    #[test]
    fn surfaces_that_use_up_their_own_time_are_not_confirmed() {
        // The faces of the original take the whole time, so those of the history are not listed.
        let cli = Blocks {
            hole: 5.0,
            second: "Right",
            broken: None,
            slow: Slow {
                measure: Duration::ZERO,
                faces: Duration::from_millis(60),
            },
        };
        let (outcome, evidence, note) = blocks_within(&cli, Duration::from_millis(50));
        assert_eq!(outcome, Outcome::Matches, "{evidence}");
        assert_eq!(
            evidence["bodies"][0]["checks"]["surfaces"]["reason"],
            OUT_OF_TIME
        );
        assert!(
            matches!(&note, Some(Err(why)) if why.contains(OUT_OF_TIME)),
            "{note:?}"
        );
    }

    #[test]
    fn a_piece_that_cant_be_read_or_told_apart_leaves_the_sum_not_confirmed() {
        let unreadable = Blocks {
            hole: 5.0,
            second: "Right",
            broken: Some("Right"),
            slow: Slow::default(),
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
