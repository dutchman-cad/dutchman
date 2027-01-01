//! Primitive dimensions and frames in the legacy mapper contract.
//!
//! SolidCraft's sphere and torus are always whole, so a piece of one is projected as a sketch
//! of its section and a revolve of that sketch about the primitive's axis.
use super::json::{kind, payload, vector, xyz};
use super::parameters::Binder;
use super::{boolean_scope, Plan};
use serde_json::{json, Value};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// How close (radians) a bound must be to the end of its range to be that end.
const ANGLE: f64 = 1e-9;

/// The shortest edge (mm) a section may have.
const LENGTH: f64 = 1e-6;

/// The fields of a primitive that are read; any other is refused.
const KEYS: &[&str] = &[
    "shape",
    "placement",
    "output",
    "native_options",
    "source_settings",
];

/// Where a primitive stands: its origin and axes in the model.
struct Frame {
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
    z: [f64; 3],
}

fn frame(value: &Value) -> Result<Frame, String> {
    let Some(placement) = value.get("placement") else {
        return Ok(Frame {
            origin: [0.0; 3],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
            z: [0.0, 0.0, 1.0],
        });
    };
    if placement
        .get("resolved_in")
        .and_then(Value::as_object)
        .is_some_and(|v| !v.is_empty())
    {
        return Err("configured primitive frames are not projected yet".into());
    }
    let frame = placement
        .get("resolved")
        .ok_or("its primitive frame is not resolved")?;
    let v = |key| {
        frame
            .get(key)
            .and_then(vector)
            .filter(|v| v.iter().all(|n| n.is_finite()))
            .ok_or("its placement is malformed")
    };
    Ok(Frame {
        origin: v("origin")?,
        x: v("x_axis")?,
        y: v("y_axis")?,
        z: v("z_axis")?,
    })
}

/// Refuses a cylinder that leans: FreeCAD states how far its height leans from its axis as
/// `FirstAngle` and `SecondAngle`, and cadmpeg keeps them as native options where they are not
/// zero. Written upright, it would be another solid.
fn refuse_leaning(value: &Value) -> Result<(), String> {
    let leans = value
        .get("native_options")
        .and_then(Value::as_object)
        .is_some_and(|options| {
            options
                .keys()
                .any(|key| matches!(key.rsplit(':').next(), Some("FirstAngle" | "SecondAngle")))
        });
    if leans {
        return Err("a cylinder whose height leans from its axis is not supported yet".into());
    }
    Ok(())
}

fn radial(value: &Value, binder: &Binder<'_>) -> Result<f64, String> {
    let n = binder.number(payload(value))?;
    match kind(value) {
        Some("radius") => Ok(n),
        Some("diameter") => Ok(n / 2.0),
        _ => Err("its radius is malformed".into()),
    }
}

/// What a sphere or torus is cut down to, in radians.
#[derive(Clone, Copy)]
struct Bounds {
    /// Where its section starts and ends, or `None` for the whole half circle of a sphere or
    /// the whole circle of a torus.
    latitudes: Option<[f64; 2]>,
    /// How far it turns about its axis, a full turn included.
    longitude: f64,
}

/// The bounds of a sphere or torus, or `None` for a whole one: a source may state the bounds
/// of a whole primitive too.
fn bounds(label: &str, body: &Value, binder: &Binder<'_>) -> Result<Option<Bounds>, String> {
    let latitudes = match body.get("latitudes") {
        None => None,
        Some(stated) => {
            let angle = |index: usize| {
                stated
                    .get(index)
                    .filter(|angle| !angle.is_null())
                    .ok_or_else(|| "its latitudes are not resolved".to_owned())
                    .and_then(|angle| binder.angle(angle))
            };
            let (low, high) = (angle(0)?, angle(1)?);
            if high - low <= ANGLE {
                return Err(format!(
                    "its latitudes ({} to {} degrees) enclose no solid",
                    low.to_degrees(),
                    high.to_degrees()
                ));
            }
            if label == "sphere" {
                if low < -FRAC_PI_2 - ANGLE || high > FRAC_PI_2 + ANGLE {
                    return Err("its latitudes pass the poles of the sphere".into());
                }
                // Within rounding of a pole is on it.
                let low = if low <= ANGLE - FRAC_PI_2 {
                    -FRAC_PI_2
                } else {
                    low
                };
                let high = if high >= FRAC_PI_2 - ANGLE {
                    FRAC_PI_2
                } else {
                    high
                };
                (low > -FRAC_PI_2 || high < FRAC_PI_2).then_some([low, high])
            } else {
                if high - low > TAU + ANGLE {
                    return Err("its latitudes pass a full turn".into());
                }
                (high - low < TAU - ANGLE).then_some([low, high])
            }
        }
    };
    let longitude = match body.get("longitude") {
        None => TAU,
        Some(stated) => binder.angle(stated)?,
    };
    if longitude <= ANGLE || longitude > TAU + ANGLE {
        return Err(format!(
            "its turn of {} degrees about its axis makes no solid",
            longitude.to_degrees()
        ));
    }
    let whole = longitude >= TAU - ANGLE;
    Ok((latitudes.is_some() || !whole).then_some(Bounds {
        latitudes,
        longitude: if whole { TAU } else { longitude },
    }))
}

/// The rows a piece of a sphere or torus is projected as.
pub(super) struct Piece {
    pub(super) sketch: Value,
    pub(super) entities: Vec<Value>,
    /// The parameters that set the section.
    pub(super) bound: Vec<String>,
    /// The revolve of the sketch, whose own parameters are left in the binder.
    pub(super) revolve: Value,
}

/// The piece of a sphere or torus `value` states, with its sketch named `sketch`, or `None`
/// when it is another shape or a whole one, which [`project`] maps.
///
/// The section lies in the frame's xz plane, on its +x side, where the longitude starts. A
/// sphere's piece ends in planes across its axis; a torus's in cones from the center of its
/// tube. FreeCAD, whose files are where these pieces come from, builds both that way.
pub(super) fn piece(
    value: &Value,
    feature: &str,
    plan: &Plan,
    sketch: &str,
    name: &str,
    binder: &Binder<'_>,
) -> Result<Option<Piece>, String> {
    let shape = value.get("shape").unwrap_or(&Value::Null);
    let Some(label @ ("sphere" | "torus")) = kind(shape) else {
        return Ok(None);
    };
    let body = payload(shape);
    let Some(Bounds {
        latitudes,
        longitude,
    }) = bounds(label, body, binder)?
    else {
        return Ok(None);
    };
    super::ops::refuse_stated(value, KEYS, &[])?;
    // The bounds are read again below, so that the section and the turn each keep the names of
    // their own parameters.
    binder.take();
    let Frame { origin, x, z, .. } = frame(value)?;
    let (op, None, proven_target) = scope(value, feature, plan)? else {
        return Err("a Boolean targeting only some input bodies is not supported yet".into());
    };
    let positive = |stated: Option<&Value>, what: &str| {
        radial(
            stated
                .filter(|v| !v.is_null())
                .ok_or_else(|| format!("its {what} is malformed"))?,
            binder,
        )
        .and_then(|radius| {
            if radius > LENGTH {
                Ok(radius)
            } else {
                Err(format!("its {what} is malformed"))
            }
        })
    };
    let section = if label == "sphere" {
        let radius = positive(body.get("radius"), "radius")?;
        sphere_section(radius, latitudes.unwrap_or([-FRAC_PI_2, FRAC_PI_2]))?
    } else {
        let major = positive(body.pointer("/radii/0"), "major radius")?;
        let minor = positive(body.pointer("/radii/1"), "minor radius")?;
        torus_section(major, minor, latitudes)?
    };
    for angle in body
        .get("latitudes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        binder.angle(angle)?;
    }
    let bound = binder.take();
    if let Some(angle) = body.get("longitude") {
        binder.angle(angle)?;
    }
    let mut entities = Vec::new();
    let mut boundary = Vec::new();
    for (index, geometry) in section.into_iter().enumerate() {
        let id = format!("{sketch}/{index}");
        boundary.push(json!({"entity": id, "reversed": false}));
        entities.push(json!({"id": id, "sketch": sketch, "endpoint_refs": [],
            "geometry": geometry, "construction": false}));
    }
    // Sketch u runs along the frame's x axis and v along its z axis.
    let normal = [
        x[1] * z[2] - x[2] * z[1],
        x[2] * z[0] - x[0] * z[2],
        x[0] * z[1] - x[1] * z[0],
    ];
    let mut revolve = json!({
        "construction": {"kind": "resolved", "value": {
            "profile": {"kind": "sketch", "value": sketch},
            "axis": {"origin": xyz(origin), "direction": xyz(z)},
            "extent": {"kind": "one_sided",
                "termination": {"kind": "angle", "angle": longitude}}}},
        "op": op});
    carry(&mut revolve, proven_target);
    Ok(Some(Piece {
        sketch: json!({"id": sketch, "name": name, "profiles": [boundary],
            "placement": {"kind": "resolved", "frame": {
                "origin": xyz(origin), "normal": xyz(normal), "u_axis": xyz(x)}}}),
        entities,
        bound,
        revolve: json!({"kind": "revolve", "value": revolve}),
    }))
}

fn point([u, v]: [f64; 2]) -> Value {
    json!({"u": u, "v": v})
}

fn line(start: [f64; 2], end: [f64; 2]) -> Value {
    json!({"kind": "line", "start": point(start), "end": point(end)})
}

fn arc(center: [f64; 2], radius: f64, [start, end]: [f64; 2]) -> Value {
    json!({"kind": "arc", "center": point(center), "radius": radius,
        "start_angle": start, "end_angle": end})
}

/// The curves around half the section of a sphere between two latitudes, in order: the arc,
/// the line in to the axis, the axis, and the line back out. An end on a pole has no line.
fn sphere_section(radius: f64, [low, high]: [f64; 2]) -> Result<Vec<Value>, String> {
    let at = |angle: f64| [radius * angle.cos(), radius * angle.sin()];
    let (bottom, top) = (at(low), at(high));
    if top[1] - bottom[1] <= LENGTH {
        return Err("its latitudes are too close together to enclose a solid".into());
    }
    // At a pole the axis starts at the arc's own end, so that the two share one point.
    let axis_top = if high < FRAC_PI_2 { [0.0, top[1]] } else { top };
    let axis_bottom = if low > -FRAC_PI_2 {
        [0.0, bottom[1]]
    } else {
        bottom
    };
    let mut section = vec![arc([0.0; 2], radius, [low, high])];
    if axis_top != top {
        section.push(line(top, axis_top));
    }
    section.push(line(axis_top, axis_bottom));
    if axis_bottom != bottom {
        section.push(line(axis_bottom, bottom));
    }
    Ok(section)
}

/// The curves around the section of a torus: its whole tube, or the arc between two angles
/// about the tube and the lines from its ends to the tube's center.
fn torus_section(
    major: f64,
    minor: f64,
    latitudes: Option<[f64; 2]>,
) -> Result<Vec<Value>, String> {
    let center = [major, 0.0];
    let at = |angle: f64| [major + minor * angle.cos(), minor * angle.sin()];
    // The inmost point of the tube, when the section reaches it.
    let inmost = match latitudes {
        Some([low, high]) if (PI - low).rem_euclid(TAU) > high - low => at(low)[0].min(at(high)[0]),
        _ => major - minor,
    };
    if inmost < 0.0 {
        return Err("a torus piece that crosses its own axis is not mapped yet".into());
    }
    let Some([low, high]) = latitudes else {
        return Ok(vec![
            json!({"kind": "circle", "center": point(center), "radius": minor}),
        ]);
    };
    if minor * (high - low) <= LENGTH || minor * (TAU - (high - low)) <= LENGTH {
        return Err("its latitudes are too close together to enclose a solid".into());
    }
    Ok(vec![
        arc(center, minor, [low, high]),
        line(at(high), center),
        line(center, at(low)),
    ])
}

/// The sweep of a cylinder or cone, in radians. cadmpeg states an angle only to bound a partial
/// one, so an absent angle is a full turn. On a feature marked `unstated`, an absent operand is
/// one the reader could not read, so it proves nothing about the sweep.
fn sweep(body: &Value, feature: &str, plan: &Plan, binder: &Binder<'_>) -> Result<f64, String> {
    match body.get("angle") {
        Some(angle) => binder
            .angle(angle)
            .map_err(|reason| format!("its sweep angle is not readable: {reason}")),
        None if partly_read(plan.design, feature) => Err(
            "its sweep angle is not known: the reader could not read every value of this feature"
                .into(),
        ),
        None => Ok(std::f64::consts::TAU),
    }
}

/// A Boolean, the bodies it is limited to, and the one body of its stored input state where its
/// target list is unread.
type Scope<'p> = (&'static str, Option<Value>, Option<&'p str>);

/// The Boolean of the primitive `value` and what it changes.
fn scope<'p>(value: &Value, feature: &str, plan: &'p Plan) -> Result<Scope<'p>, String> {
    let output = value.get("output").ok_or("its result is malformed")?;
    match boolean_scope::named(output, feature, plan)? {
        Some((op, targets)) => Ok((op, targets, None)),
        None => {
            let proven_target = super::ops::proven_solid_target(output, feature, plan);
            let output = super::ops::settle_stored_body(output, feature, plan);
            Ok((super::ops::required_op(&output)?, None, proven_target))
        }
    }
}

/// Adds the proven target, if any, to the fields of a history row.
fn carry(row: &mut Value, proven_target: Option<&str>) {
    if let (Some(body), Some(fields)) = (proven_target, row.as_object_mut()) {
        fields.insert("proven_target".into(), json!(body));
    }
}

/// Whether the reader marked `feature` as one with operands it could not read.
fn partly_read(design: &Value, feature: &str) -> bool {
    super::json::rows(design, "features")
        .find(|row| super::json::text(row, "id") == Some(feature))
        .is_some_and(|row| row.get("unstated").is_some())
}

/// Projects the primitive `value`, the operation of `feature`.
pub(super) fn project(
    value: &Value,
    feature: &str,
    plan: &Plan,
    binder: &Binder<'_>,
) -> Result<(Value, Vec<String>), String> {
    super::ops::refuse_stated(value, KEYS, &[])?;
    refuse_leaning(value)?;
    let Frame { origin, x, y, z } = frame(value)?;
    let placement: Vec<_> = (0..3)
        .filter_map(|i| Some(json!([x.get(i)?, y.get(i)?, z.get(i)?, origin.get(i)?])))
        .collect();
    let shape = value.get("shape").ok_or("its solid is malformed")?;
    let label = kind(shape).ok_or("its solid is malformed")?;
    let body = payload(shape);
    let number = |key| {
        body.get(key)
            .ok_or_else(|| format!("its {key} is malformed"))
            .and_then(|v| binder.number(v))
    };
    let radial = |v: &Value| radial(v, binder);
    let (op, targets, proven_target) = scope(value, feature, plan)?;
    let mut row = match label {
        "sphere" | "torus" => {
            if bounds(label, body, binder)?.is_some() {
                return Err(format!("a partial {label} is not mapped yet"));
            }
            if label == "sphere" {
                json!({"kind":"sphere","value":{"center":xyz(origin),"radius":radial(body.get("radius").ok_or("its radius is malformed")?)?,"op":op}})
            } else {
                let radii = body
                    .get("radii")
                    .and_then(Value::as_array)
                    .ok_or("its radii are malformed")?;
                json!({"kind":"torus","value":{"center":xyz(origin),"axis":xyz(z),"major_radius":radial(radii.first().ok_or("its major radius is malformed")?)?,"minor_radius":radial(radii.get(1).ok_or("its minor radius is malformed")?)?,"op":op}})
            }
        }
        "box" => {
            let size = body
                .get("size")
                .and_then(Value::as_array)
                .filter(|v| v.len() == 3)
                .ok_or("a box without resolved dimensions is not mapped yet")?;
            let size: Vec<f64> = size
                .iter()
                .map(|v| binder.number(v))
                .collect::<Result<_, _>>()?;
            json!({"kind":"block","value":{"dimensions":size,"placement":placement,"op":op}})
        }
        "cylinder" | "cone" => {
            let angle = sweep(body, feature, plan, binder)?;
            let mut solid = json!({"kind":label,"height":number("height")?,"angle":angle});
            if let Some(fields) = solid.as_object_mut() {
                if label == "cylinder" {
                    fields.insert(
                        "radius".into(),
                        json!(radial(
                            body.get("radius").ok_or("its radius is malformed")?
                        )?),
                    );
                } else {
                    let radii = body
                        .get("radii")
                        .and_then(Value::as_array)
                        .ok_or("its radii are malformed")?;
                    fields.insert(
                        "radius1".into(),
                        json!(radial(radii.first().ok_or("its radius is malformed")?)?),
                    );
                    fields.insert(
                        "radius2".into(),
                        json!(radial(radii.get(1).ok_or("its radius is malformed")?)?),
                    );
                }
            }
            json!({"kind":"primitive","value":{"solid":solid,"placement":placement,"op":op}})
        }
        _ => return Err(format!("{label} primitives are not mapped yet")),
    };
    if let Some(fields) = row.get_mut("value") {
        boolean_scope::insert(fields, targets);
        carry(fields, proven_target);
    }
    Ok((row, Vec::new()))
}
#[cfg(test)]
mod tests;
