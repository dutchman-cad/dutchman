//! Whether the objects of a compound are apart, from the sizes and frames the design states.
//!
//! SolidCraft has no compound, so one is written as a join. That keeps the shape only when its
//! objects neither touch nor overlap. Each object here gets a box that holds all of it. Boxes
//! with room between them prove the objects apart. An object without a stated box proves
//! nothing.

use std::collections::BTreeMap;

use serde_json::Value;

use super::super::json::{kind, payload, vector};
use super::super::parameters::Binder;

/// How much room two boxes need between them, in millimeters.
const GAP: f64 = 1e-6;

/// How many objects of one compound are compared before none is shown to be apart.
const MAX_COMPARED: usize = 1_000;

/// A box along the model axes.
#[derive(Debug, Clone, Copy)]
pub(super) struct Bounds {
    low: [f64; 3],
    high: [f64; 3],
}

impl Bounds {
    fn union(self, other: Self) -> Self {
        let ([a, b, c], [d, e, f]) = (self.low, other.low);
        let ([g, h, i], [j, k, l]) = (self.high, other.high);
        Self {
            low: [a.min(d), b.min(e), c.min(f)],
            high: [g.max(j), h.max(k), i.max(l)],
        }
    }

    fn apart_from(&self, other: &Self) -> bool {
        let past = |low: [f64; 3], high: [f64; 3]| {
            low.into_iter()
                .zip(high)
                .any(|(low, high)| low > high + GAP)
        };
        past(self.low, other.high) || past(other.low, self.high)
    }

    /// The box that holds this one after it moves onto `frame`, a stated placement.
    fn placed(self, placement: &Value) -> Option<Self> {
        if placement
            .get("resolved_in")
            .and_then(Value::as_object)
            .is_some_and(|fields| !fields.is_empty())
        {
            return None;
        }
        let frame = placement.get("resolved")?;
        let part = |key: &str| frame.get(key).and_then(vector);
        let [ox, oy, oz] = part("origin")?;
        let ([xx, xy, xz], [yx, yy, yz], [zx, zy, zz]) =
            (part("x_axis")?, part("y_axis")?, part("z_axis")?);
        let ([a, b, c], [d, e, f]) = (self.low, self.high);
        let mut held: Option<Self> = None;
        for x in [a, d] {
            for y in [b, e] {
                for z in [c, f] {
                    let point = [
                        ox + x * xx + y * yx + z * zx,
                        oy + x * xy + y * yy + z * zy,
                        oz + x * xz + y * yz + z * zz,
                    ];
                    if !point.iter().all(|part| part.is_finite()) {
                        return None;
                    }
                    let corner = Self {
                        low: point,
                        high: point,
                    };
                    held = Some(held.map_or(corner, |held| held.union(corner)));
                }
            }
        }
        held
    }
}

/// The box of a primitive solid, where the design states its sizes and its frame.
pub(super) fn solid(feature: &Value, binder: &Binder<'_>) -> Option<Bounds> {
    let operation = feature.pointer("/definition/operation")?;
    if kind(operation) != Some("primitive") || feature.get("unstated").is_some() {
        return None;
    }
    let value = payload(operation);
    let shape = value.get("shape")?;
    let body = payload(shape);
    let number = |value: &Value| {
        binder
            .number(value)
            .ok()
            .filter(|number| number.is_finite())
    };
    let radial = |value: &Value| -> Option<f64> {
        let size = number(payload(value))?;
        match kind(value)? {
            "radius" => Some(size),
            "diameter" => Some(size / 2.0),
            _ => None,
        }
    };
    let radii = || -> Option<(f64, f64)> {
        match body.get("radii")?.as_array()?.as_slice() {
            [first, second] => Some((radial(first)?, radial(second)?)),
            _ => None,
        }
    };
    // A round solid about the Z axis, from `bottom` to `top`.
    let round = |radius: f64, bottom: f64, top: f64| Bounds {
        low: [-radius, -radius, bottom],
        high: [radius, radius, top],
    };
    let local = match kind(shape)? {
        "box" => match body.get("size")?.as_array()?.as_slice() {
            [x, y, z] => Bounds {
                low: [0.0; 3],
                high: [number(x)?, number(y)?, number(z)?],
            },
            _ => return None,
        },
        "cylinder" => round(
            radial(body.get("radius")?)?,
            0.0,
            number(body.get("height")?)?,
        ),
        "cone" => {
            let (first, second) = radii()?;
            round(first.max(second), 0.0, number(body.get("height")?)?)
        }
        "sphere" => {
            let radius = radial(body.get("radius")?)?;
            round(radius, -radius, radius)
        }
        "torus" => {
            let (major, minor) = radii()?;
            round(major + minor, -minor, minor)
        }
        _ => return None,
    };
    match value.get("placement") {
        Some(placement) => local.placed(placement),
        None => Some(local),
    }
}

/// The box of what a Boolean or a compound of `shapes` makes, before its own placement.
pub(super) fn combined(op: &str, shapes: &[&str], held: &BTreeMap<&str, Bounds>) -> Option<Bounds> {
    let of = |shape: &&str| held.get(*shape).copied();
    match op {
        // A cut stays inside its base, and an intersection inside each of its objects.
        "cut" => shapes.first().and_then(of),
        "intersect" => shapes.iter().find_map(of),
        _ => shapes
            .iter()
            .map(of)
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .reduce(Bounds::union),
    }
}

/// `bounds` after the placement `feature` states for its result.
pub(super) fn after_placement(bounds: Bounds, feature: &Value) -> Option<Bounds> {
    match feature.get("placement") {
        Some(placement) => bounds.placed(placement),
        None => Some(bounds),
    }
}

/// Whether every pair of `shapes` has room between its boxes.
pub(super) fn all_apart(shapes: &[&str], held: &BTreeMap<&str, Bounds>) -> bool {
    if shapes.len() > MAX_COMPARED {
        return false;
    }
    let boxes: Option<Vec<&Bounds>> = shapes.iter().map(|shape| held.get(*shape)).collect();
    boxes.is_some_and(|boxes| {
        boxes.iter().enumerate().all(|(place, one)| {
            boxes
                .iter()
                .skip(place.saturating_add(1))
                .all(|other| one.apart_from(other))
        })
    })
}
