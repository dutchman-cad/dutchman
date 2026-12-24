//! Primitive dimensions and frames in the legacy mapper contract.
use super::json::{kind, payload, vector, xyz};
use super::parameters::Binder;
use super::{boolean_scope, Plan};
use serde_json::{json, Value};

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
    super::ops::refuse_stated(
        value,
        &[
            "shape",
            "placement",
            "output",
            "native_options",
            "source_settings",
        ],
        &[],
    )?;
    let (origin, x, y, z) = if let Some(placement) = value.get("placement") {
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
        (v("origin")?, v("x_axis")?, v("y_axis")?, v("z_axis")?)
    } else {
        ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0])
    };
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
    let radial = |v: &Value| -> Result<f64, String> {
        let n = binder.number(payload(v))?;
        match kind(v) {
            Some("radius") => Ok(n),
            Some("diameter") => Ok(n / 2.0),
            _ => Err("its radius is malformed".into()),
        }
    };
    let output = value.get("output").ok_or("its result is malformed")?;
    let (op, targets) = match boolean_scope::named(output, feature, plan)? {
        Some(scope) => scope,
        None => (super::ops::required_op(output)?, None),
    };
    let mut row = match label {
        "sphere" | "torus" => {
            if body.get("latitudes").is_some() || body.get("longitude").is_some() {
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
    }
    Ok((row, Vec::new()))
}
#[cfg(test)]
mod tests;
