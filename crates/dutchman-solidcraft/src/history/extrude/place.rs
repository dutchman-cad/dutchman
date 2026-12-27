//! Which of the places where a profile meets a curved end face an extrusion ends at.
//!
//! The source states the nearest or the farthest one. SolidCraft 0.69 ends at the half of a
//! cylinder that the picked point lies on, where the face covers the whole profile there. It
//! ends at the first crossing of any other curved face. So the place is the source's own where
//! the profile meets the face only once, or where the face is shown to cover the profile at the
//! place SolidCraft takes. In every other case only the result can prove it, and only where the
//! two places lie far enough apart to show in its volume.
//!
//! The finished design can hold the end face with another outline than it had at this step. So
//! what a face covers is read from the step's input alone.

use std::collections::BTreeSet;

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
    /// The area of the profile, as far as it is known.
    area: f64,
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
            area: if plain {
                profile::known_area(definition.get("profile").map(profile::planar), ctx)
            } else {
                0.0
            },
        }
    }

    /// The least volume between two ends that lie `apart` along the whole profile.
    pub(super) fn volume(&self, apart: f64) -> f64 {
        self.area * apart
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
            area: 0.04,
        }
    }

    /// [`Self::around`] for a text or a thin wall, whose points are known, but not its area.
    pub(super) fn thin_around(center: V3) -> Self {
        Self {
            samples: Self::around(center).samples,
            ..Self::default()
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
    /// How far apart the two places are at least, for every line of the profile. Zero where it
    /// is not known.
    pub apart: f64,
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
}

#[derive(Debug)]
pub(super) struct Sphere {
    pub center: V3,
    pub radius: f64,
}

/// The least length that lines passing at most `widest` beside the middle of a cylinder or sphere
/// of this radius run inside it.
fn chord(radius: f64, widest: f64) -> f64 {
    2.0 * (radius * radius - widest * widest).max(0.0).sqrt()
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

    /// `inset`: how much closer to the axis the end surface can lie than this cylinder.
    pub(super) fn settle(&self, travel: V3, start: &Start, far: bool, inset: f64) -> Settled {
        let Some(radial) = self.radial(travel) else {
            return Settled::default();
        };
        let hull = &start.hull;
        let once = !hull.is_empty()
            && hull.iter().all(|point| {
                let (forward, side) = self.across(*point, radial);
                forward.hypot(side) < self.radius - inset - MARGIN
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
        let before = self.ahead(&start.samples, radial);
        let widest = start
            .samples
            .iter()
            .map(|point| self.across(*point, radial).1.abs())
            .fold(0.0, f64::max);
        Settled {
            enters: !far && before,
            once,
            covered,
            apart: if before {
                chord(self.radius - inset, widest)
            } else {
                0.0
            },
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
    /// `inset`: how much closer to the center the end surface can lie than this sphere.
    pub(super) fn settle(&self, travel: V3, start: &Start, inset: f64) -> Settled {
        let Some(travel) = unit(travel) else {
            return Settled::default();
        };
        let reach = |point: &V3| {
            let from = minus(*point, self.center);
            let forward = dot(from, travel);
            let beside = along(from, -forward, travel);
            (forward, dot(beside, beside).sqrt())
        };
        let radius = self.radius - inset;
        let once = !start.hull.is_empty()
            && start.hull.iter().all(|point| {
                let (forward, beside) = reach(point);
                forward.hypot(beside) < radius - MARGIN
            });
        let widest = start
            .samples
            .iter()
            .map(|point| reach(point).1)
            .fold(0.0, f64::max);
        let before = !start.samples.is_empty()
            && start
                .samples
                .iter()
                .all(|point| reach(point).0 < -self.radius - MARGIN);
        Settled {
            once,
            apart: if before { chord(radius, widest) } else { 0.0 },
            ..Settled::default()
        }
    }
}

impl Round {
    /// The cylinder or sphere that the one face of `selection` lies on in the finished design. A
    /// band read there says where to pick the face, and nothing of what it covered at this step.
    pub(super) fn read(ctx: &Context, selection: Option<&Value>) -> Option<Self> {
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
        match surface.get("kind")?.as_str()? {
            "cylinder" => {
                let origin = v3(surface.get("origin"))?;
                let axis = v3(surface.get("axis")).and_then(unit)?;
                let heights: Vec<f64> = rims(ctx, face)
                    .unwrap_or_default()
                    .iter()
                    .map(|center| dot(minus(*center, origin), axis))
                    .collect();
                Some(Self::Cylinder(Cylinder {
                    origin,
                    axis,
                    radius,
                    band: match heights.as_slice() {
                        [a, b] => Some((a.min(*b), a.max(*b))),
                        _ => None,
                    },
                }))
            }
            "sphere" => Some(Self::Sphere(Sphere {
                center: v3(surface.get("center"))?,
                radius,
            })),
            _ => None,
        }
    }

    pub(super) fn settle(&self, travel: V3, start: &Start, far: bool, inset: f64) -> Settled {
        let settled = match self {
            Self::Cylinder(cylinder) => cylinder.settle(travel, start, far, inset),
            Self::Sphere(sphere) => sphere.settle(travel, start, inset),
        };
        Settled {
            covered: false,
            ..settled
        }
    }
}

/// The centers of the whole circles around a face, seams aside. `None` when anything else bounds
/// it.
fn rims(ctx: &Context, face: &Value) -> Option<Vec<V3>> {
    let loops: Vec<&Value> = match face.pointer("/loops/loops").and_then(Value::as_array) {
        Some(loops) => loops.iter().collect(),
        None => face
            .pointer("/loops/outer")
            .into_iter()
            .chain(face.pointer("/loops/inner")?.as_array()?)
            .collect(),
    };
    let (mut once, mut seams) = (BTreeSet::new(), BTreeSet::new());
    for id in loops {
        let row = ctx.row("loops", id.as_str()?)?;
        for coedge in row.pointer("/boundary/coedges")?.as_array()? {
            let edge = ctx
                .row("coedges", coedge.as_str()?)?
                .get("edge")?
                .as_str()?;
            if !once.insert(edge) {
                seams.insert(edge);
            }
        }
    }
    once.difference(&seams)
        .map(|edge| {
            let carrier = ctx.row("edges", edge)?.get("carrier")?;
            let curve = ctx
                .row("curves", carrier.get("curve")?.as_str()?)?
                .pointer("/geometry/value")?;
            let range = carrier.get("param_range")?.as_array()?;
            let [from, to] = range.as_slice() else {
                return None;
            };
            let turn = (number(Some(to))? - number(Some(from))?).abs();
            (curve.get("kind")?.as_str()? == "circle"
                && (turn - std::f64::consts::TAU).abs() < SQUARE)
                .then(|| v3(curve.get("center")))
                .flatten()
        })
        .collect()
}

#[cfg(test)]
mod tests;
