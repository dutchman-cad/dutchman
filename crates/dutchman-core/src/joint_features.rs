//! Assembly constraints are design features, with the feature's own scope.

/// The joint features in source arena order.
pub fn joints(
    ir: &cadmpeg_ir::CadIr,
) -> impl Iterator<Item = &cadmpeg_ir::design::feature::Feature> {
    ir.design.features.iter().filter(|feature| {
        matches!(
            feature.definition.operation,
            cadmpeg_ir::design::feature::FeatureOperation::Joint(_)
                | cadmpeg_ir::design::feature::FeatureOperation::RigidGroup(_)
        )
    })
}

/// Project resolved design joints into the downstream assembly solver's row format.
/// Unsupported operands remain explicit rows so the solver names the loss.
pub(crate) fn rows(ir: &cadmpeg_ir::CadIr) -> Result<Vec<serde_json::Value>, serde_json::Error> {
    use serde_json::json;
    let mut rows = Vec::new();
    for feature in joints(ir) {
        if let cadmpeg_ir::design::feature::FeatureOperation::RigidGroup(group) =
            &feature.definition.operation
        {
            rows.extend(rigid_group(ir, feature, group)?);
            continue;
        }
        let mut operation = serde_json::to_value(&feature.definition.operation)?;
        let bound = has_binding(&operation, 0);
        let drives = operation
            .pointer("/value/kind/value/drives")
            .cloned()
            .unwrap_or_else(|| json!([]));
        let projected = (|| {
            if let Some(kind) = operation.pointer_mut("/value/kind") {
                resolve_dimensions(ir, kind, 0)?;
            }
            project(operation.get("value").unwrap_or(&operation))
        })();
        let suppression = feature
            .suppressed
            .as_ref()
            .map(|dimension| ir.dimension_value(dimension))
            .transpose();
        let (suppressed, operands) = match suppression {
            Ok(Some(Some(suppressed))) => (suppressed, projected),
            Ok(None) => (false, projected),
            _ => (false, Err("design-joint/suppression-unavailable: joint suppression has no evaluated value")),
        };
        let ordinal = ir
            .model
            .features
            .iter()
            .find(|row| row.id == feature.id)
            .map(|row| row.ordinal)
            .or_else(|| operation_ordinal(feature));
        let operands =
            operands.unwrap_or_else(|reason| json!({"kind":"not_supported_yet","reason":reason}));
        let mut row = json!({"id":feature.id.as_str().replace(":feature#", ":joint#"),"_feature":feature.id,"ordinal":ordinal,"operands":operands,"suppressed":suppressed,
            "drives":drives,"native_ref":feature.native_ref});
        if bound {
            if let Some(fields) = row.as_object_mut() {
                fields.insert("driving_parameter".to_owned(), json!(true));
            }
        }
        rows.push(row);
    }
    for scope in &ir.design.scopes {
        for (occurrence, state) in &scope.occurrences {
            if state.grounded != Some(true) {
                continue;
            }
            rows.push(json!({"id":occurrence,"suppressed":false,"drives":[],
                "operands":{"kind":"grounded","value":{"connector":{
                    "operand":{"container":{"kind":"occurrence","occurrence":occurrence,"occurrence_path":[]},"object":"","subelements":[]},
                    "frame":[[1.0,0.0,0.0,0.0],[0.0,1.0,0.0,0.0],[0.0,0.0,1.0,0.0]],"detached":false}}}}));
        }
    }
    Ok(rows)
}

fn operation_ordinal(feature: &cadmpeg_ir::design::feature::Feature) -> Option<u64> {
    let cadmpeg_ir::design::feature::FeatureOperation::Joint(joint) = &feature.definition.operation
    else {
        return None;
    };
    use cadmpeg_ir::design::{dimension::Dimension, options::NativeOption};
    let option = joint
        .native_options
        .iter()
        .find(|(key, _)| key.as_str() == "dutchman:ordinal")?
        .1;
    match option {
        NativeOption::Integer(Dimension::Literal(value)) => u64::try_from(*value).ok(),
        NativeOption::Text(Dimension::Literal(value)) => value.as_str().parse().ok(),
        _ => None,
    }
}

fn project(joint: &serde_json::Value) -> Result<serde_json::Value, &'static str> {
    use serde_json::{json, Value};
    let connectors = joint
        .get("connectors")
        .and_then(Value::as_array)
        .ok_or("joint connectors are not supported yet")?;
    let [a, b] = connectors.as_slice() else {
        return Err("joint connector count is not supported yet");
    };
    let kind = joint.get("kind").ok_or("joint kind is not supported yet")?;
    if kind.get("kind").and_then(Value::as_str) != Some("motion") {
        return relation(joint, kind, a, b);
    }
    let family = match kind.pointer("/value/motion/kind").and_then(Value::as_str) {
        Some("rigid") => "fixed",
        Some("revolute") => "revolute",
        Some("slider") => "slider",
        Some("cylindrical") => "cylindrical",
        Some("planar") => "planar",
        Some("ball") => "ball",
        _ => return Err("joint motion is not supported yet"),
    };
    if kind.pointer("/value/axes").is_some() {
        return Err("design-joint/motion-options-not-projected: a separate motion frame is not supported yet");
    }
    let axis = kind
        .pointer("/value/motion/value/axis")
        .and_then(Value::as_str)
        .unwrap_or("z");
    if !matches!(axis, "x" | "y" | "z") {
        return Err("design-joint/axis-not-projected: this motion axis is not supported yet");
    }
    let sense = match joint.pointer("/alignment/kind").and_then(Value::as_str) {
        Some("aligned" | "nearest") | None => "aligned",
        Some("opposed") => "opposed",
        _ => return Err("joint alignment is not supported yet"),
    };
    let number = |key: &str| -> Result<f64, &'static str> {
        match kind.pointer(&format!("/value/offset/{key}")) {
            None | Some(Value::Null) => Ok(0.0),
            Some(value) => value
                .get("value")
                .and_then(Value::as_f64)
                .filter(|number| number.is_finite())
                .ok_or("design-joint/offset-unavailable: joint offset has no evaluated value"),
        }
    };
    let angle = number("angle")?;
    let (x, y, z) = (number("x")?, number("y")?, number("z")?);
    let opposed = sense == "opposed";
    if axis != "z" && [angle, x, y, z].iter().any(|value| *value != 0.0) {
        return Err("design-joint/axis-offset-not-projected: offsets on a non-z motion axis are not supported yet");
    }
    // New: C1 = C0 T(v) R(a) F. Existing solver: C0 = C1 T(w) R(b) F.
    // Conjugating the inverse by F keeps the frame-sense convention explicit.
    let offset = [
        -angle.cos() * x - angle.sin() * y,
        if opposed {
            -angle.sin() * x + angle.cos() * y
        } else {
            angle.sin() * x - angle.cos() * y
        },
        if opposed { z } else { -z },
    ];
    let mut mapped_kind = json!({"kind":family,"angle":if opposed { angle } else { -angle },"translation_offset":offset});
    if family == "slider" || family == "cylindrical" {
        put(&mut mapped_kind, "distance", json!(0.0))?;
    }
    for limit in kind
        .pointer("/value/limits")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if limit.get("axis").and_then(Value::as_str) != Some(axis) {
            return Err("design-joint/limit-axis-not-projected: a limit outside the motion axis is not supported yet");
        }
        let Some(bounds) = limit.get("limits") else {
            continue;
        };
        let lower = bounds.pointer("/min/value").and_then(Value::as_f64);
        let upper = bounds.pointer("/max/value").and_then(Value::as_f64);
        let name = match limit.get("kind").and_then(Value::as_str) {
            Some("rotation") => "angular_limits",
            Some("translation") => "linear_limits",
            _ => return Err("joint limit kind is not supported yet"),
        };
        put(
            &mut mapped_kind,
            name,
            match (lower, upper) {
                (Some(min), Some(max)) => json!({"kind":"range","minimum":min,"maximum":max}),
                (Some(min), None) => json!({"kind":"minimum","minimum":min}),
                (None, Some(max)) => json!({"kind":"maximum","maximum":max}),
                _ => continue,
            },
        )?;
    }
    let mut first = connector(a)?;
    let mut second = connector(b)?;
    let turn = match axis {
        "x" => [
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
        ],
        "y" => [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
        ],
        _ => crate::placement::IDENTITY,
    };
    append_frame(&mut first, &turn)?;
    let second_turn = if opposed {
        // F Q F preserves the source's connector alignment after changing basis.
        let flip = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
        ];
        crate::placement::compose(&flip, &crate::placement::compose(&turn, &flip))
    } else {
        turn
    };
    append_frame(&mut second, &second_turn)?;
    let old_angle = if opposed { angle } else { -angle };
    if family == "cylindrical" {
        let [x, y, z] = offset;
        put(&mut mapped_kind, "distance", json!(z))?;
        put(&mut mapped_kind, "translation_offset", json!([x, y, 0.0]))?;
    }
    if family == "revolute" {
        let mut movement = crate::placement::IDENTITY;
        for (row, amount) in movement.iter_mut().zip(offset) {
            if let Some(cell) = row.get_mut(3) {
                *cell = amount;
            }
        }
        append_frame(&mut second, &movement)?;
        if let Some(fields) = mapped_kind.as_object_mut() {
            fields.remove("translation_offset");
        }
    } else if family == "slider" {
        let turn = [
            [old_angle.cos(), -old_angle.sin(), 0.0, 0.0],
            [old_angle.sin(), old_angle.cos(), 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        append_frame(&mut second, &turn)?;
        let [x, y, z] = offset;
        put(&mut mapped_kind, "distance", json!(z))?;
        put(
            &mut mapped_kind,
            "translation_offset",
            json!([
                old_angle.cos() * x + old_angle.sin() * y,
                -old_angle.sin() * x + old_angle.cos() * y,
                0.0
            ]),
        )?;
        if let Some(fields) = mapped_kind.as_object_mut() {
            fields.remove("angle");
        }
    }
    if joint
        .pointer("/native_options/dutchman:grounded/value/value")
        .and_then(Value::as_bool)
        == Some(true)
        && family == "fixed"
        && first
            .pointer("/operand/container/kind")
            .and_then(Value::as_str)
            == Some("root")
        && second
            .pointer("/operand/container/kind")
            .and_then(Value::as_str)
            == Some("occurrence")
    {
        return Ok(json!({"kind":"grounded","value":{"connector":second}}));
    }
    Ok(json!({"kind":"pair","value":{"kind":mapped_kind,
        "connectors":[first,second],"frame_sense":sense}}))
}

fn connector(value: &serde_json::Value) -> Result<serde_json::Value, &'static str> {
    use serde_json::{json, Value};
    let kind = value
        .get("kind")
        .and_then(Value::as_str)
        .ok_or("joint connector kind is absent")?;
    if !matches!(kind, "frame" | "plane" | "axis" | "point") {
        return Err("joint connector construction is not supported yet");
    }
    let resolved = value
        .get("resolved")
        .ok_or("joint connector frame is not supported yet")?;
    let vector = |key: &str| coordinates(resolved.get(key)?);
    let origin = if kind == "point" {
        coordinates(resolved)
    } else {
        vector("origin")
    }
    .ok_or("joint connector origin is absent")?;
    let (x, y, z) = match kind {
        "frame" => (
            vector("x_axis").ok_or("joint frame x axis is absent")?,
            vector("y_axis").ok_or("joint frame y axis is absent")?,
            vector("z_axis").ok_or("joint frame z axis is absent")?,
        ),
        "plane" => {
            let x = vector("x_axis").ok_or("joint plane x axis is absent")?;
            let z = vector("normal").ok_or("joint plane normal is absent")?;
            (x, cross(z, x), z)
        }
        "axis" => {
            let z = vector("direction").ok_or("joint axis direction is absent")?;
            let [zx, _, _] = z;
            let hint = if zx.abs() < 0.9 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            };
            let x = cross(hint, z);
            let [a, b, c] = x;
            let length = (a * a + b * b + c * c).sqrt();
            if length <= 0.0 || !length.is_finite() {
                return Err("joint axis has no perpendicular direction");
            }
            let x = [a / length, b / length, c / length];
            (x, cross(z, x), z)
        }
        _ => ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
    };
    let [xx, xy, xz] = x;
    let [yx, yy, yz] = y;
    let [zx, zy, zz] = z;
    let [ox, oy, oz] = origin;
    fn legacy_operand(value: &Value) -> Option<&str> {
        if value.pointer("/native/codec").and_then(Value::as_str) == Some("dutchman") {
            return value.pointer("/native/value/value").and_then(Value::as_str);
        }
        match value {
            Value::Object(fields) => fields.values().find_map(legacy_operand),
            Value::Array(values) => values.iter().find_map(legacy_operand),
            _ => None,
        }
    }
    let original_operand = value
        .get("inputs")
        .and_then(legacy_operand)
        .map(|text| {
            serde_json::from_str::<Value>(text)
                .map_err(|_| "earlier neutral joint selection cannot be read")
        })
        .transpose()?;
    let mut contexts = Vec::new();
    fn collect<'a>(value: &'a Value, out: &mut Vec<&'a Value>) {
        match value {
            Value::Object(fields) => {
                if let Some(context) = fields.get("context") {
                    if !out.contains(&context) {
                        out.push(context);
                    }
                }
                for (key, value) in fields {
                    if key != "context" {
                        collect(value, out);
                    }
                }
            }
            Value::Array(values) => {
                for value in values {
                    collect(value, out);
                }
            }
            _ => {}
        }
    }
    if let Some(inputs) = value.get("inputs") {
        collect(inputs, &mut contexts);
    }
    let container = match contexts.as_slice() {
        [] => json!({"kind":"root"}),
        [context] if context.get("kind").and_then(Value::as_str) == Some("occurrence") => {
            let path = context
                .get("value")
                .and_then(Value::as_array)
                .ok_or("joint occurrence path is absent")?;
            let mut ids = Vec::new();
            for step in path {
                if step.get("configuration").is_some() {
                    return Err("configured joint paths are not supported yet");
                }
                ids.push(
                    step.pointer("/occurrence/value")
                        .and_then(Value::as_str)
                        .ok_or("joint path step is not supported yet")?,
                );
            }
            let (first, rest) = ids.split_first().ok_or("joint path is empty")?;
            json!({"kind":"occurrence","occurrence":first,"occurrence_path":rest})
        }
        _ => return Err("joint selection context is not supported yet"),
    };
    let operand = if let Some(mut operand) = original_operand {
        if operand.pointer("/container/kind").and_then(Value::as_str) == Some("occurrence") {
            put(&mut operand, "container", container)?;
        }
        operand
    } else {
        json!({"container":container,"object":"","subelements":[]})
    };
    Ok(json!({"operand":operand,
        "frame":[[xx,yx,zx,ox],[xy,yy,zy,oy],[xz,yz,zz,oz]],"detached":false}))
}

fn has_binding(value: &serde_json::Value, depth: usize) -> bool {
    if depth > 64 {
        return true;
    }
    if value.get("kind").and_then(serde_json::Value::as_str) == Some("parameter") {
        return true;
    }
    match value {
        serde_json::Value::Object(fields) => {
            fields.values().any(|value| has_binding(value, depth + 1))
        }
        serde_json::Value::Array(values) => {
            values.iter().any(|value| has_binding(value, depth + 1))
        }
        _ => false,
    }
}

fn resolve_dimensions(
    ir: &cadmpeg_ir::CadIr,
    value: &mut serde_json::Value,
    depth: usize,
) -> Result<(), &'static str> {
    use serde_json::{json, Value};
    if depth > 64 {
        return Err(
            "design-joint/dimension-depth: joint dimensions exceed the supported nesting depth",
        );
    }
    if matches!(
        value.get("kind").and_then(Value::as_str),
        Some("parameter" | "negated")
    ) {
        let dimension: cadmpeg_ir::design::dimension::Dimension<Value> =
            serde_json::from_value(value.clone())
                .map_err(|_| "joint dimension binding is not supported yet")?;
        let resolved = ir
            .dimension_value(&dimension)
            .map_err(|_| "joint parameter value is not available")?
            .ok_or("joint parameter has no evaluated value")?;
        *value = json!({"kind":"literal","value":resolved});
        return Ok(());
    }
    match value {
        Value::Object(fields) => {
            for value in fields.values_mut() {
                resolve_dimensions(ir, value, depth + 1)?;
            }
        }
        Value::Array(values) => {
            for value in values {
                resolve_dimensions(ir, value, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn append_frame(
    connector: &mut serde_json::Value,
    movement: &crate::placement::Placement3x4,
) -> Result<(), &'static str> {
    let frame: crate::placement::Placement3x4 = serde_json::from_value(
        connector
            .get("frame")
            .cloned()
            .ok_or("joint frame is absent")?,
    )
    .map_err(|_| "joint frame cannot be read")?;
    let composed = crate::placement::compose(&frame, movement);
    put(
        connector,
        "frame",
        serde_json::to_value(composed).map_err(|_| "joint frame cannot be written")?,
    )
}

fn coordinates(value: &serde_json::Value) -> Option<[f64; 3]> {
    if let Some(raw) = value.as_array() {
        let [x, y, z] = raw.as_slice() else {
            return None;
        };
        Some([x.as_f64()?, y.as_f64()?, z.as_f64()?])
    } else {
        Some([
            value.get("x")?.as_f64()?,
            value.get("y")?.as_f64()?,
            value.get("z")?.as_f64()?,
        ])
    }
}
fn cross([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> [f64; 3] {
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

fn relation(
    joint: &serde_json::Value,
    kind: &serde_json::Value,
    a: &serde_json::Value,
    b: &serde_json::Value,
) -> Result<serde_json::Value, &'static str> {
    use serde_json::{json, Value};
    let name = match kind.get("kind").and_then(Value::as_str) {
        Some("concentric") => "axis_coincidence",
        Some("coincident") => "plane_coincidence",
        Some("insert") => "insert",
        Some("distance") => "distance",
        Some("angle") => "angle",
        Some("parallel") => "parallel",
        Some("perpendicular") => "perpendicular",
        Some("tangent") => "tangent",
        Some("point_on_axis") => "point_on_axis",
        Some("native") => "native",
        Some("coupling") => match kind.pointer("/value/coupling/kind").and_then(Value::as_str) {
            Some("gear") => "gears",
            Some("belt") => "belt",
            Some("screw") => "screw",
            Some("rack_pinion") => "rack_pinion",
            _ => "native",
        },
        _ => {
            return Err(
                "design-joint/relation-not-projected: this joint relation is not supported yet",
            )
        }
    };
    let mut definition = json!({"kind":name});
    for (source, target) in [
        ("offset", "distance"),
        ("distance", "distance"),
        ("angle", "angle"),
    ] {
        if let Some(value) = kind
            .pointer(&format!("/value/{source}/value"))
            .and_then(Value::as_f64)
        {
            put(&mut definition, target, json!(value))?;
        }
    }
    let sense = joint
        .pointer("/alignment/kind")
        .and_then(Value::as_str)
        .unwrap_or("opposed");
    if name == "insert" {
        if let Some(fields) = definition.as_object_mut() {
            fields.remove("distance");
        }
        put(&mut definition, "sense", json!(sense))?;
        if let Some(offset) = kind.pointer("/value/offset/value") {
            put(&mut definition, "offset", offset.clone())?;
        }
    }
    if name == "native" {
        put(
            &mut definition,
            "name",
            kind.get("value")
                .cloned()
                .unwrap_or_else(|| json!("unknown")),
        )?;
    }
    if let Some(contact) = kind.pointer("/value/contact") {
        put(&mut definition, "contact", contact.clone())?;
    }
    if let Some(bounds) = kind.pointer("/value/limits") {
        let min = bounds.pointer("/min/value").and_then(Value::as_f64);
        let max = bounds.pointer("/max/value").and_then(Value::as_f64);
        let key = if name == "angle" {
            "angular_limits"
        } else {
            "linear_limits"
        };
        match (min, max) {
            (Some(min), Some(max)) => {
                put(
                    &mut definition,
                    key,
                    json!({"kind":"range","minimum":min,"maximum":max}),
                )?;
            }
            (Some(min), None) => put(
                &mut definition,
                key,
                json!({"kind":"minimum","minimum":min}),
            )?,
            (None, Some(max)) => put(
                &mut definition,
                key,
                json!({"kind":"maximum","maximum":max}),
            )?,
            _ => {}
        }
    }
    Ok(
        json!({"kind":"pair","value":{"kind":definition,"connectors":[connector(a)?,connector(b)?],"frame_sense":sense}}),
    )
}

fn rigid_group(
    ir: &cadmpeg_ir::CadIr,
    feature: &cadmpeg_ir::design::feature::Feature,
    group: &cadmpeg_ir::design::ops::assembly::RigidGroup,
) -> Result<Vec<serde_json::Value>, serde_json::Error> {
    use cadmpeg_ir::design::selection::StepRef;
    use serde_json::json;
    let mut projected = Vec::new();
    let suppressed = match feature
        .suppressed
        .as_ref()
        .map(|value| ir.dimension_value(value))
        .transpose()
    {
        Ok(Some(Some(value))) => value,
        Ok(None) => false,
        _ => {
            projected.push(json!({"id":feature.id,"_feature":feature.id,"suppressed":false,
                "operands":{"kind":"not_supported_yet","reason":"design-joint/suppression-unavailable: rigid group suppression has no evaluated value"},"drives":[]}));
            return Ok(projected);
        }
    };
    let mut members = Vec::new();
    for path in &group.members {
        let mut ids = Vec::new();
        for step in &path.0 {
            match &step.occurrence {
                StepRef::Occurrence(id) => ids.push(id.as_str()),
                _ => {
                    ids.clear();
                    break;
                }
            }
        }
        let world = ir
            .effective_transform(path)
            .ok()
            .flatten()
            .map(|transform| {
                let [a, b, c, _] = transform.rows();
                [a, b, c]
            });
        let world = if path.0.is_empty() {
            Some(crate::placement::IDENTITY)
        } else {
            world
        };
        if ids.len() != path.0.len() || world.is_none() {
            projected.push(json!({"id":feature.id,"_feature":feature.id,"suppressed":false,
                "operands":{"kind":"not_supported_yet","reason":"design-joint/rigid-group-placement-unavailable: the rigid group's stored placements are not supported yet"},"drives":[]}));
            return Ok(projected);
        }
        let container = match ids.split_first() {
            None => json!({"kind":"root"}),
            Some((first, rest)) => {
                json!({"kind":"occurrence","occurrence":first,"occurrence_path":rest})
            }
        };
        members.push((container, world.unwrap_or(crate::placement::IDENTITY)));
    }
    let Some((first, rest)) = members.split_first() else {
        return Ok(projected);
    };
    let ordinal = ir
        .model
        .features
        .iter()
        .find(|row| row.id == feature.id)
        .map(|row| row.ordinal);
    for (index, (container, world)) in rest.iter().enumerate() {
        let frame = crate::placement::compose(&crate::placement::inverse(world), &first.1);
        let connector = |container: &serde_json::Value, frame| json!({"operand":{"container":container,"object":"","subelements":[]},"frame":frame,"detached":false});
        projected.push(json!({"id":format!("{}m{}",feature.id.as_str().replace(":feature#",":joint#"),index),"_feature":feature.id,"ordinal":ordinal,"member":index,
            "suppressed":suppressed,"native_ref":feature.native_ref,"drives":[],"operands":{"kind":"pair","value":{"kind":{"kind":"fixed"},"frame_sense":"aligned",
                "connectors":[connector(&first.0,crate::placement::IDENTITY),connector(container,frame)]}}}));
    }
    Ok(projected)
}

fn put(
    object: &mut serde_json::Value,
    key: &str,
    value: serde_json::Value,
) -> Result<(), &'static str> {
    object
        .as_object_mut()
        .ok_or("joint record has no fields")?
        .insert(key.to_owned(), value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_y_axis_revolute_keeps_its_pose_and_limits_after_changing_basis() {
        let frame = |opposed: bool| {
            json!({"kind":"frame","resolved":{
            "origin":{"x":0.0,"y":0.0,"z":0.0}, "x_axis":[1.0,0.0,0.0],
            "y_axis":[0.0,if opposed { -1.0 } else { 1.0 },0.0],
            "z_axis":[0.0,0.0,if opposed { -1.0 } else { 1.0 }]}})
        };
        for sense in ["aligned", "opposed"] {
            let mapped = project(&json!({"connectors":[frame(false),frame(sense == "opposed")],
                "alignment":{"kind":sense},"kind":{"kind":"motion","value":{
                    "motion":{"kind":"revolute","value":{"axis":"y"}},"offset":{},
                    "limits":[{"kind":"rotation","axis":"y","limits":{
                        "min":{"kind":"literal","value":-0.25},"max":{"kind":"literal","value":0.5}}}],"drives":[]}}})).unwrap();
            let a: crate::placement::Placement3x4 =
                serde_json::from_value(mapped["value"]["connectors"][0]["frame"].clone()).unwrap();
            let b: crate::placement::Placement3x4 =
                serde_json::from_value(mapped["value"]["connectors"][1]["frame"].clone()).unwrap();
            let facing = if sense == "opposed" {
                [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, -1.0, 0.0, 0.0],
                    [0.0, 0.0, -1.0, 0.0],
                ]
            } else {
                crate::placement::IDENTITY
            };
            assert_eq!(a, crate::placement::compose(&b, &facing));
            assert_eq!([a[0][2], a[1][2], a[2][2]], [0.0, 1.0, 0.0]);
            assert_eq!(
                mapped["value"]["kind"]["angular_limits"],
                json!({"kind":"range","minimum":-0.25,"maximum":0.5})
            );
        }
    }
}
