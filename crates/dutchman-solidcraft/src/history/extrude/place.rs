//! Which of the places where a profile meets a curved end face an extrusion ends at.
//!
//! The source states the nearest or the farthest one. SolidCraft 0.69 ends at the half of a
//! cylinder that the picked point lies on, where the face covers the whole profile there. It
//! ends at the first crossing of any other curved face. So the place is the source's own where
//! the profile meets the face only once, or where the face is shown to cover the profile at the
//! place SolidCraft takes. In every other case only the result can prove it.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::super::sketch::{along, cross, dot, minus, number, unit, v3, V3};
use super::super::{faces, profile, Context};

/// How far, in millimeters, a profile has to stay clear of a surface or a boundary to count as
/// inside it, before it, or covered by it.
const MARGIN: f64 = 1e-3;

/// How far from square a direction may be, as a cosine, to count as square to an axis.
const SQUARE: f64 = 1e-9;

/// Where the sweep starts.
#[derive(Debug, Default)]
pub(super) struct Start {
    /// Points around the profile, which say what lies ahead of it.
    samples: Vec<V3>,
    /// Corners of a rectangle that holds the whole swept profile. Empty when none is proven to.
    hull: Vec<V3>,
}

impl Start {
    /// The start of the extrude `definition` of `sketch`, whose normal is `normal`. `plain`: it
    /// sweeps nothing outside the curves of that sketch.
    pub(super) fn of(
        definition: &Value,
        sketch: &str,
        ctx: &Context,
        normal: V3,
        plain: bool,
    ) -> Self {
        let start = definition.get("start");
        if !matches!(
            start
                .and_then(|start| start.get("kind"))
                .and_then(Value::as_str),
            None | Some("profile_plane" | "offset_profile_plane")
        ) {
            return Self::default();
        }
        let Ok(offset) = super::start_offset(start) else {
            return Self::default();
        };
        let lifted = |points: Vec<V3>| -> Vec<V3> {
            points
                .into_iter()
                .map(|point| along(point, offset.unwrap_or(0.0), normal))
                .collect()
        };
        let whole = json!({"kind": "sketch", "value": sketch});
        let hull = profile::sweep_enclosure(Some(&whole), ctx)
            .map(lifted)
            .unwrap_or_default();
        let samples = profile::sweep_samples(definition.get("profile").map(profile::planar), ctx)
            .filter(|points| !points.is_empty())
            .map_or_else(|| hull.clone(), lifted);
        let plain = plain && !profile::holds_text(ctx, sketch);
        Self {
            samples,
            hull: if plain { hull } else { Vec::new() },
        }
    }
}

#[cfg(test)]
impl Start {
    /// A square profile, 0.2 mm wide, square to X around `center`.
    pub(super) fn around([x, y, z]: V3) -> Self {
        let hull = vec![
            [x, y - 0.1, z - 0.1],
            [x, y + 0.1, z - 0.1],
            [x, y + 0.1, z + 0.1],
            [x, y - 0.1, z + 0.1],
        ];
        Self {
            samples: hull.clone(),
            hull,
        }
    }
}

/// What the geometry says about a stated place.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct Settled {
    /// The end is at the half of the cylinder that the sweep enters by.
    pub enters: bool,
    /// The profile meets the face only once, so both places are the same.
    pub once: bool,
    /// The face covers the whole profile at the stated place, and SolidCraft ends there.
    pub covered: bool,
}

/// The surface of an end face, and what of it the face covers.
#[derive(Debug)]
pub(super) enum Round {
    Cylinder(Cylinder),
    Sphere(Sphere),
}

#[derive(Debug)]
pub(in super::super) struct Cylinder {
    pub origin: V3,
    pub axis: V3,
    pub radius: f64,
    /// The heights a whole band runs between, along the axis from `origin`.
    pub band: Option<(f64, f64)>,
    /// The corners of a face bounded by straight sides and arcs under half a turn.
    pub corners: Vec<V3>,
}

#[derive(Debug)]
pub(super) struct Sphere {
    pub center: V3,
    pub radius: f64,
    /// The planes of the circles that bound the face, with their normals toward it. `None` when
    /// something else bounds it.
    pub rims: Option<Vec<(V3, V3)>>,
}

impl Cylinder {
    /// The direction across the axis in which a sweep along `travel` leaves the cylinder.
    fn radial(&self, travel: V3) -> Option<V3> {
        unit(along(travel, -dot(travel, self.axis), self.axis))
    }

    /// How far `point` lies from the axis along `radial`, and square to both.
    fn across(&self, point: V3, radial: V3) -> (f64, f64) {
        let from = minus(point, self.origin);
        (dot(from, radial), dot(from, cross(self.axis, radial)))
    }

    /// Whether the cylinder lies ahead of the whole profile that `points` are taken around.
    fn ahead(&self, points: &[V3], radial: V3) -> bool {
        let mut last = f64::NEG_INFINITY;
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for point in points {
            let (forward, side) = self.across(*point, radial);
            last = last.max(forward);
            low = low.min(side);
            high = high.max(side);
        }
        // The profile spans every side offset between its outermost points, also where all of
        // those points pass beside the cylinder.
        let closest = if low <= 0.0 && high >= 0.0 {
            0.0
        } else {
            low.abs().min(high.abs())
        };
        let depth = self.radius * self.radius - closest * closest;
        !points.is_empty() && depth > 0.0 && last < -depth.sqrt() - MARGIN
    }

    pub(super) fn settle(&self, travel: V3, start: &Start, far: bool) -> Settled {
        let Some(radial) = self.radial(travel) else {
            return Settled::default();
        };
        let hull = &start.hull;
        let inside = !hull.is_empty()
            && hull.iter().all(|point| {
                let (forward, side) = self.across(*point, radial);
                forward.hypot(side) < self.radius - MARGIN
            });
        // A line along the travel enters by one half and leaves by the other.
        let one_half = !self.corners.is_empty()
            && [1.0, -1.0].iter().any(|half| {
                self.corners
                    .iter()
                    .all(|corner| half * self.across(*corner, radial).0 > MARGIN)
            });
        let ahead = self.ahead(hull, radial);
        let covered = ahead
            && dot(travel, self.axis).abs() < SQUARE
            && self.band.is_some_and(|(low, high)| {
                hull.iter().all(|point| {
                    let height = dot(minus(*point, self.origin), self.axis);
                    self.across(*point, radial).1.abs() < self.radius - MARGIN
                        && height > low + MARGIN
                        && height < high - MARGIN
                })
            });
        Settled {
            enters: !far && self.ahead(&start.samples, radial),
            once: inside || one_half,
            covered,
        }
    }

    /// The point halfway up a whole band, on the half `settled` says.
    pub(super) fn pick(&self, travel: V3, settled: Settled) -> Option<V3> {
        let (low, high) = self.band?;
        let radius = if settled.enters {
            -self.radius
        } else {
            self.radius
        };
        let middle = along(self.origin, (low + high) / 2.0, self.axis);
        Some(along(middle, radius, self.radial(travel)?))
    }
}

impl Sphere {
    pub(super) fn settle(&self, travel: V3, start: &Start, far: bool) -> Settled {
        let Some(travel) = unit(travel) else {
            return Settled::default();
        };
        let hull = &start.hull;
        let reach = |point: &V3| {
            let from = minus(*point, self.center);
            dot(from, from).sqrt()
        };
        let once = !hull.is_empty() && hull.iter().all(|p| reach(p) < self.radius - MARGIN);
        // How far each corner of the profile passes beside the center.
        let beside: Vec<V3> = hull
            .iter()
            .map(|point| {
                let from = minus(*point, self.center);
                along(from, -dot(from, travel), travel)
            })
            .collect();
        let widest = beside
            .iter()
            .map(|side| dot(*side, *side).sqrt())
            .fold(0.0, f64::max);
        let before = !hull.is_empty()
            && widest < self.radius - MARGIN
            && hull
                .iter()
                .all(|p| dot(minus(*p, self.center), travel) < -self.radius - MARGIN);
        // The profile first meets the sphere between these depths ahead of the center.
        let depths = [
            self.radius,
            (self.radius * self.radius - widest * widest)
                .max(0.0)
                .sqrt(),
        ];
        let on_face = self.rims.as_ref().is_some_and(|rims| {
            rims.iter().all(|(at, normal)| {
                let least =
                    |values: &mut dyn Iterator<Item = f64>| values.fold(f64::INFINITY, f64::min);
                let across = least(&mut beside.iter().map(|side| dot(*side, *normal)));
                let ahead = least(&mut depths.iter().map(|d| -d * dot(travel, *normal)));
                dot(minus(self.center, *at), *normal) + across + ahead > MARGIN
            })
        });
        Settled {
            enters: false,
            once,
            covered: !far && before && on_face,
        }
    }
}

impl Round {
    /// The cylinder or sphere that the one face of `selection` lies on, with what its boundary
    /// proves of the part it covers. `pick` is a point inside the face.
    pub(super) fn read(ctx: &Context, selection: Option<&Value>, pick: V3) -> Option<Self> {
        let selection = selection?;
        let ids = match selection.get("kind").and_then(Value::as_str)? {
            "faces" => selection.get("value"),
            "resolved" => selection.pointer("/value/faces"),
            _ => None,
        };
        let [id] = ids?.as_array()?.as_slice() else {
            return None;
        };
        let face = faces::unmoved(ctx, id.as_str()?)?;
        let surface = ctx
            .row("surfaces", face.get("surface")?.as_str()?)?
            .pointer("/geometry/value")?;
        let radius = number(surface.get("radius"))?.abs();
        let boundary = Boundary::read(ctx, face);
        match surface.get("kind")?.as_str()? {
            "cylinder" => {
                let origin = v3(surface.get("origin"))?;
                let axis = v3(surface.get("axis")).and_then(unit)?;
                let (band, corners) = match boundary {
                    Some(Boundary { rims, corners }) if corners.is_empty() => {
                        let heights: Vec<f64> = rims
                            .iter()
                            .map(|(center, _)| dot(minus(*center, origin), axis))
                            .collect();
                        let band = match heights.as_slice() {
                            [a, b] => Some((a.min(*b), a.max(*b))),
                            _ => None,
                        };
                        (band, corners)
                    }
                    Some(Boundary { rims, corners }) if rims.is_empty() => (None, corners),
                    _ => (None, Vec::new()),
                };
                Some(Self::Cylinder(Cylinder {
                    origin,
                    axis,
                    radius,
                    band,
                    corners,
                }))
            }
            "sphere" => {
                let rims =
                    boundary
                        .filter(|boundary| boundary.corners.is_empty())
                        .map(|boundary| {
                            boundary
                                .rims
                                .into_iter()
                                .map(|(center, axis)| {
                                    let away = dot(minus(pick, center), axis) < 0.0;
                                    (center, if away { axis.map(|part| -part) } else { axis })
                                })
                                .collect()
                        });
                Some(Self::Sphere(Sphere {
                    center: v3(surface.get("center"))?,
                    radius,
                    rims,
                }))
            }
            _ => None,
        }
    }

    pub(super) fn settle(&self, travel: V3, start: &Start, far: bool) -> Settled {
        match self {
            Self::Cylinder(cylinder) => cylinder.settle(travel, start, far),
            Self::Sphere(sphere) => sphere.settle(travel, start, far),
        }
    }
}

/// The edges around a face, without its seams.
struct Boundary {
    /// Whole circles: the center and the axis.
    rims: Vec<(V3, V3)>,
    /// The ends of straight edges and of arcs under half a turn.
    corners: Vec<V3>,
}

impl Boundary {
    /// `None` when an edge is anything else, or can't be read.
    fn read(ctx: &Context, face: &Value) -> Option<Self> {
        let loops: Vec<&Value> = match face.pointer("/loops/loops").and_then(Value::as_array) {
            Some(loops) => loops.iter().collect(),
            None => face
                .pointer("/loops/outer")
                .into_iter()
                .chain(face.pointer("/loops/inner")?.as_array()?)
                .collect(),
        };
        let mut uses: BTreeMap<&str, usize> = BTreeMap::new();
        for id in loops {
            let row = ctx.row("loops", id.as_str()?)?;
            for coedge in row.pointer("/boundary/coedges")?.as_array()? {
                let edge = ctx
                    .row("coedges", coedge.as_str()?)?
                    .get("edge")?
                    .as_str()?;
                let count = uses.entry(edge).or_default();
                *count = count.saturating_add(1);
            }
        }
        let mut found = Self {
            rims: Vec::new(),
            corners: Vec::new(),
        };
        for edge in uses
            .iter()
            .filter(|(_, count)| **count == 1)
            .map(|(id, _)| id)
        {
            found.add(ctx, ctx.row("edges", edge)?)?;
        }
        Some(found)
    }

    fn add(&mut self, ctx: &Context, edge: &Value) -> Option<()> {
        let carrier = edge.get("carrier")?;
        let curve = ctx
            .row("curves", carrier.get("curve")?.as_str()?)?
            .pointer("/geometry/value")?;
        let straight = match curve.get("kind")?.as_str()? {
            "line" => true,
            "circle" => false,
            _ => return None,
        };
        if !straight {
            let range = carrier.get("param_range")?.as_array()?;
            let [from, to] = range.as_slice() else {
                return None;
            };
            let turn = (number(Some(to))? - number(Some(from))?).abs();
            if (turn - std::f64::consts::TAU).abs() < SQUARE {
                let axis = v3(curve.get("axis")).and_then(unit)?;
                self.rims.push((v3(curve.get("center"))?, axis));
                return Some(());
            }
            // An arc under half a turn stays on the half that both its ends lie on.
            if turn >= std::f64::consts::PI - SQUARE {
                return None;
            }
        }
        for end in ["start", "end"] {
            let vertex = ctx.row("vertices", edge.get("ends")?.get(end)?.as_str()?)?;
            let point = ctx.row("points", vertex.get("point")?.as_str()?)?;
            self.corners.push(v3(point.get("position"))?);
        }
        Some(())
    }
}

#[cfg(test)]
mod tests;
