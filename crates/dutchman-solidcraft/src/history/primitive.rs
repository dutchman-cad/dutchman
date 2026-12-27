//! Solid primitives, as SolidCraft primitive features: spheres, tori, coils along any axis,
//! full cylinders and cones placed by their feature frame, and boxes.
//!
//! cadmpeg places a box by its minimum corner: it spans its frame's positive x, y and z from
//! the frame origin. SolidCraft's box is axis-aligned, placed by its lowest corner, so a box
//! whose frame axes each lie along a model axis (either way) maps to the same solid.
//!
//! SolidCraft has no box turned off the model axes and no torus about an axis other than Z.
//! Each is made at the origin as its own body, then turned and shifted into place by a move. A
//! move takes whole bodies, so one that joins, cuts or intersects is a tool body, moved and
//! then combined with the one body before it; the body it changes never moves.

use dutchman_core::placement::{rigid, Placement3x4};
use serde_json::{json, Value};

use super::extrude::{body_names, operation};
use super::sketch::{cross, dot, number, unit, v3};
use super::{modify, move_body, name, Context};
use crate::openscad::geometry::{axis_angle, snap};

/// How close to the Z axis (as a cosine) a torus's axis must be.
const ALONG_Z: f64 = 1.0 - 1e-9;

/// Maps a sphere feature whose operation is `definition`.
pub(crate) fn sphere(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
) -> Result<Value, String> {
    let center = v3(definition.get("center")).ok_or("its center is malformed")?;
    let radius = length(definition.get("radius"), "radius")?;
    let operation = operation(definition.get("op"))?;
    Ok(primitive(
        feature,
        ctx,
        operation,
        "sphere",
        "Sphere",
        json!({"center": center, "radius": mm(radius)}),
    ))
}

/// Maps a torus feature whose operation is `definition`.
pub(crate) fn torus(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    preceding: &[Value],
) -> Result<Value, String> {
    let center = v3(definition.get("center")).ok_or("its center is malformed")?;
    let axis = v3(definition.get("axis"))
        .and_then(unit)
        .ok_or("its axis is malformed")?;
    let major = length(definition.get("major_radius"), "major radius")?;
    let minor = length(definition.get("minor_radius"), "minor radius")?;
    let operation = operation(definition.get("op"))?;
    let fields =
        |center: [f64; 3]| json!({"center": center, "major": mm(major), "minor": mm(minor)});
    // SolidCraft's torus lies about Z; one about -Z is the same solid.
    let [x, y, z] = axis;
    if z.abs() >= ALONG_Z {
        return Ok(primitive(
            feature,
            ctx,
            operation,
            "torus",
            "Torus",
            fields(center),
        ));
    }
    // The shortest turn that takes Z to the axis is about Z x axis.
    let across = x.hypot(y);
    let solid = Upright {
        kind: "torus",
        default_name: "Torus",
        fields: fields([0.0; 3]),
        axis: [-y / across, x / across, 0.0],
        angle: across.atan2(z),
        origin: center,
    };
    moved(feature, ctx, operation, solid, preceding)
}

/// Maps a coil feature whose operation is `definition`: a section swept along a helix.
///
/// CADIR says which way a coil turns as seen from its base looking along its axis; SolidCraft
/// as seen looking back down the axis at its base. A coil CADIR calls clockwise is therefore
/// one SolidCraft calls anticlockwise. Negative axial travel reverses the mapped axis and
/// the turning flag together, preserving the source's angular travel about its original axis.
///
/// SolidCraft's round coil is always full, so a hollow one is two features: the outer coil as a
/// new body, then a coil of the inner diameter, along the same center line, cut from it.
pub(crate) fn coil(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
) -> Result<Value, String> {
    let construction = definition
        .get("construction")
        .ok_or("its construction is malformed")?;
    let placement = construction
        .get("placement")
        .ok_or("its placement is malformed")?;
    if placement.get("kind").and_then(Value::as_str) != Some("explicit") {
        return Err(
            "a coil whose placement cadmpeg keeps in native form is not mapped yet".to_owned(),
        );
    }
    let base = v3(placement.get("origin")).ok_or("its base is malformed")?;
    let axis = v3(placement.get("axis"))
        .and_then(unit)
        .ok_or("its axis is malformed")?;
    let radial = v3(placement.get("radial"))
        .and_then(unit)
        .ok_or("its start direction is malformed")?;
    if number(construction.get("taper")).ok_or("its taper is malformed")? != 0.0 {
        return Err(
            "a tapered coil is not mapped yet: SolidCraft's coil has no taper option".to_owned(),
        );
    }
    let diameter = length(construction.get("diameter"), "diameter")?;
    let extent = construction
        .get("extent")
        .ok_or("its extent is malformed")?;
    let signed = |key: &str| {
        number(extent.get(key))
            .filter(|value| *value != 0.0)
            .ok_or_else(|| format!("its {key} is malformed"))
    };
    let (turns, pitch, down) = match extent.get("kind").and_then(Value::as_str) {
        Some("revolutions_pitch") => {
            let turns = length(extent.get("revolutions"), "revolutions")?;
            let pitch = signed("pitch")?;
            (number_text(turns), mm(pitch.abs()), pitch < 0.0)
        }
        Some("revolutions_height") => {
            let turns = length(extent.get("revolutions"), "revolutions")?;
            let height = signed("height")?;
            (
                number_text(turns),
                format!("({} mm) / ({turns})", height.abs()),
                height < 0.0,
            )
        }
        Some("height_pitch") => {
            let height = signed("height")?;
            let pitch = signed("pitch")?;
            if height.is_sign_negative() != pitch.is_sign_negative() {
                return Err("its extent is malformed".to_owned());
            }
            (
                format!("({} mm) / ({} mm)", height.abs(), pitch.abs()),
                mm(pitch.abs()),
                pitch < 0.0,
            )
        }
        Some("spiral") => {
            return Err(
                "a flat spiral coil is not mapped yet: SolidCraft's coil has no spiral mode"
                    .to_owned(),
            )
        }
        _ => return Err("its extent is malformed".to_owned()),
    };
    let axis = if down { axis.map(|v| -v) } else { axis };
    let start = coil_start_angle(axis, radial)?;
    let section = construction
        .get("section")
        .ok_or("its section is malformed")?;
    let (shape, size) = match section.get("kind").and_then(Value::as_str) {
        Some("circular") => (
            "circular",
            length(section.get("diameter"), "section diameter")?,
        ),
        Some("square") => ("square", length(section.get("size"), "section size")?),
        Some("external_triangle" | "internal_triangle") => {
            return Err(
                "a coil of triangular section is not mapped yet: SolidCraft's coil only has \
                 circular and square sections"
                    .to_owned(),
            )
        }
        _ => return Err("its section is malformed".to_owned()),
    };
    let inner = section
        .get("inner_diameter")
        .map(|inner| length(Some(inner), "section inner diameter"))
        .transpose()?;
    let position = match construction
        .get("section_placement")
        .and_then(Value::as_str)
    {
        Some("inside") => Some(-1i8),
        Some("center") => None,
        Some("outside") => Some(1),
        _ => return Err("its section placement is malformed".to_owned()),
    };
    let clockwise = construction
        .get("clockwise")
        .and_then(Value::as_bool)
        .ok_or("its turning direction is malformed")?;
    let result = definition.get("result").ok_or("its result is malformed")?;
    let operation = match result.get("kind").and_then(Value::as_str) {
        Some("new_body") => "new_body",
        Some("boolean") => operation(result.get("operation"))?,
        _ => return Err("its result is malformed".to_owned()),
    };
    let mut fields = json!({
        "base": base,
        "axis": axis,
        "diameter": mm(diameter),
        "turns": turns,
        "pitch": pitch,
        "section": shape,
        "section_size": mm(size),
    });
    if let Value::Object(fields) = &mut fields {
        if start.abs() > 1e-9 {
            fields.insert("start_angle".to_owned(), json!(format!("{start} deg")));
        }
        if let Some(position) = position {
            fields.insert("position".to_owned(), json!(position));
        }
        if clockwise == down {
            fields.insert("clockwise".to_owned(), json!(true));
        }
    }
    let Some(inner) = inner else {
        return Ok(primitive(feature, ctx, operation, "coil", "Coil", fields));
    };
    if operation != "new_body" || shape != "circular" || inner >= size {
        return Err("its hollow section is malformed".to_owned());
    }
    if !crate::VersionGate::HollowCoil.supported(ctx.target_version) {
        return Err("a coil of hollow section needs SolidCraft 0.60 or newer; choose a newer target to keep this feature editable".to_owned());
    }
    // The section's center lies on the coil's diameter, or half a section inside or outside
    // it. The inner section is smaller, so its coil needs another diameter for the same center.
    let mut hollow = fields.clone();
    if let Value::Object(hollow) = &mut hollow {
        let across = diameter + f64::from(position.unwrap_or(0)) * (size - inner);
        hollow.insert("diameter".to_owned(), json!(mm(across)));
        hollow.insert("section_size".to_owned(), json!(mm(inner)));
    }
    let earlier_bodies = ctx.builds;
    let mut outer = primitive(feature, ctx, operation, "coil", "Coil", fields);
    // The cut names the outer coil's body, so it leaves every other body alone.
    match outer.get("body_names") {
        Some(names) => {
            if let Value::Object(hollow) = &mut hollow {
                hollow.insert("targets".to_owned(), names.clone());
            }
        }
        None if earlier_bodies => {
            return Err(
                "a coil of hollow section is not mapped yet when the file does not say which \
                 body it makes: cutting its inside could also remove material from other bodies"
                    .to_owned(),
            )
        }
        None => {}
    }
    if let Some(fields) = outer.as_object_mut() {
        let label = name(feature).unwrap_or("Coil");
        fields.insert("name".to_owned(), json!(format!("{label} (outer)")));
    }
    if let Some(id) = feature.get("id").and_then(Value::as_str) {
        ctx.hollow_coils.insert(id.to_owned());
    }
    // The cut comes last and keeps the source name, so later features follow both.
    ctx.extra.push(outer);
    Ok(primitive(feature, ctx, "cut", "coil", "Coil", hollow))
}

/// SolidCraft 0.19 measures start angles from world X projected normal to the axis.
/// Within 1e-6 of either X direction it instead starts at axis × Y (±Z).
/// CLI quarter-turn and short-arc probes confirm both branches and their turning sense.
fn coil_start_angle(axis: [f64; 3], radial: [f64; 3]) -> Result<f64, String> {
    let world_x = [1.0, 0.0, 0.0];
    let perpendicular = cross(axis, world_x);
    let x = if dot(perpendicular, perpendicular).sqrt() > 1e-6 {
        let projection = dot(axis, world_x);
        unit([
            1.0 - axis[0] * projection,
            -axis[1] * projection,
            -axis[2] * projection,
        ])
    } else {
        unit(cross(axis, [0.0, 1.0, 0.0]))
    }
    .ok_or("its axis is malformed")?;
    Ok(dot(radial, cross(axis, x))
        .atan2(dot(radial, x))
        .to_degrees())
}

/// How close (as a cosine) a box frame axis must be to a model axis.
const ALONG_AXIS: f64 = 1.0 - 1e-9;

/// A corner of the box whose operation is `definition`, and its three edges from there.
pub(crate) fn box_sides(definition: &Value) -> Result<([f64; 3], [[f64; 3]; 3]), String> {
    let (size, frame) = stated_box(definition)?;
    if let Some((low, [x, y, z])) = along_axes(size, &frame)? {
        return Ok((low, [[x, 0.0, 0.0], [0.0, y, 0.0], [0.0, 0.0, z]]));
    }
    let (origin, [x, y, z]) = turned_frame(&frame)?;
    let [length_x, width_y, height_z] = size;
    Ok((
        origin,
        [
            x.map(|c| c * length_x),
            y.map(|c| c * width_y),
            z.map(|c| c * height_z),
        ],
    ))
}

/// The sizes of the box whose operation is `definition`, along the x, y and z of its frame, and
/// that frame.
fn stated_box(definition: &Value) -> Result<([f64; 3], Placement3x4), String> {
    let dimensions = definition
        .get("dimensions")
        .and_then(Value::as_array)
        .filter(|dimensions| dimensions.len() == 3)
        .ok_or("a box without resolved dimensions is not mapped yet")?;
    let mut size = [0.0f64; 3];
    for (cell, value) in size.iter_mut().zip(dimensions) {
        *cell = length(Some(value), "size")?;
    }
    Ok((size, frame(definition, "box")?))
}

type BoxBounds = ([f64; 3], [f64; 3]);

/// The minimum corner and the extent along the model axes of a box of `size` in `frame`, or
/// `None` when the box is turned off them.
fn along_axes(size: [f64; 3], frame: &Placement3x4) -> Result<Option<BoxBounds>, String> {
    let (origin, columns) = columns(frame);
    // The box in model space: each frame axis runs along one model axis, so the box spans
    // that axis from the origin by its dimension, forwards or backwards.
    let mut low = origin;
    let mut extent = [0.0f64; 3];
    let mut used = [false; 3];
    for (column, dimension) in columns.into_iter().zip(size.iter()) {
        let direction = unit(column).ok_or("its placement is malformed")?;
        let Some(along) = direction
            .iter()
            .position(|c| c.abs() >= ALONG_AXIS)
            .filter(|axis| !used.get(*axis).copied().unwrap_or(true))
        else {
            return Ok(None);
        };
        if let (Some(flag), Some(span), Some(start), Some(sign)) = (
            used.get_mut(along),
            extent.get_mut(along),
            low.get_mut(along),
            direction.get(along),
        ) {
            *flag = true;
            *span = *dimension;
            if *sign < 0.0 {
                *start -= dimension;
            }
        }
    }
    Ok(Some((low, extent)))
}

/// The origin and the x, y and z axes of a frame.
fn columns(frame: &Placement3x4) -> ([f64; 3], [[f64; 3]; 3]) {
    let [[x0, y0, z0, o0], [x1, y1, z1, o1], [x2, y2, z2, o2]] = *frame;
    ([o0, o1, o2], [[x0, x1, x2], [y0, y1, y2], [z0, z1, z2]])
}

/// The origin and axes of the frame of a box turned off the model axes, which a turn and a shift
/// must give: a mirrored or stretched frame is refused.
fn turned_frame(frame: &Placement3x4) -> Result<([f64; 3], [[f64; 3]; 3]), String> {
    match rigid(frame) {
        Ok((frame, false)) => Ok(columns(&frame)),
        _ => Err(
            "a box turned off the model axes is not mapped yet when its frame is mirrored or \
             stretched"
                .to_owned(),
        ),
    }
}

/// Maps a box (a block) whose operation is `definition`: dimensions along its frame's x, y
/// and z, from the frame origin, which is the box's minimum corner.
pub(crate) fn block(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    preceding: &[Value],
) -> Result<Value, String> {
    let (size, frame) = stated_box(definition)?;
    let upright = along_axes(size, &frame)?;
    let fields = |corner: [f64; 3], [length_x, width_y, height_z]: [f64; 3]| {
        json!({"corner": corner, "length": mm(length_x), "width": mm(width_y),
               "height": mm(height_z)})
    };
    if let Some((low, extent)) = upright {
        let operation = operation(definition.get("op"))?;
        return Ok(primitive(
            feature,
            ctx,
            operation,
            "box",
            "Box",
            fields(low, extent),
        ));
    }
    let (origin, axes) = turned_frame(&frame)?;
    let operation = operation(definition.get("op"))?;
    let (axis, angle) = axis_angle(axes).ok_or("its placement is malformed")?;
    let solid = Upright {
        kind: "box",
        default_name: "Box",
        fields: fields([0.0; 3], size),
        axis,
        angle,
        origin,
    };
    moved(feature, ctx, operation, solid, preceding)
}

/// A primitive as SolidCraft makes it at the origin, and the motion that puts it in place: a
/// turn of `angle` radians about `axis` through the origin, then a shift to `origin`.
struct Upright {
    kind: &'static str,
    default_name: &'static str,
    fields: Value,
    axis: [f64; 3],
    angle: f64,
    origin: [f64; 3],
}

/// Writes `solid` as a body of its own and the move that puts it in place, and combines it with
/// the one body before it when the operation joins, cuts or intersects. The last step keeps the
/// source name, so later features follow them all.
fn moved(
    feature: &Value,
    ctx: &mut Context,
    operation: &'static str,
    solid: Upright,
    preceding: &[Value],
) -> Result<Value, String> {
    let kind = solid.kind;
    if !crate::VersionGate::MovedPrimitive.supported(ctx.target_version) {
        return Err(format!(
            "a {kind} turned off the model axes needs SolidCraft 0.63.0 or newer; choose a newer \
             target to keep this feature editable"
        ));
    }
    // A join with nothing before it makes a body, as a new body does.
    let target = if operation == "new_body" || (operation == "join" && !ctx.builds) {
        None
    } else if !ctx.builds {
        return Err(super::NOTHING_TO_CUT.to_owned());
    } else {
        Some(modify::only_body(ctx, preceding).ok_or_else(|| {
            format!(
                "a {kind} turned off the model axes that joins, cuts, or intersects is not \
                 mapped yet unless the history before it makes exactly one body and the file \
                 names it"
            )
        })?)
    };
    let label = name(feature)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{}{}", solid.default_name, ctx.next_id));
    let names = if target.is_none() {
        body_names(feature, ctx, "new_body")
    } else {
        None
    };
    // The move names the body it takes, so a body the source leaves unnamed gets a name too.
    let body = match names.as_deref() {
        None => own_body_name(ctx, &label),
        Some([body]) => body.clone(),
        Some(_) => {
            return Err(format!(
                "a {kind} that makes several bodies is not mapped yet"
            ))
        }
    };
    let mut made = written(
        feature,
        ctx,
        "new_body",
        (kind, solid.default_name),
        solid.fields,
        Some(vec![body.clone()]),
    );
    if let Some(fields) = made.as_object_mut() {
        fields.insert("name".to_owned(), json!(format!("{label} ({kind})")));
    }
    ctx.extra.push(made);
    if let Some(id) = feature.get("id").and_then(Value::as_str) {
        ctx.moved_primitives.insert(id.to_owned(), body.clone());
    }
    let id = ctx.id();
    let place = |label: &str| {
        move_body::step(
            id,
            label,
            std::slice::from_ref(&body),
            solid.origin.map(snap),
            None,
            Some((solid.axis.map(snap), solid.angle)),
        )
    };
    let Some(target) = target else {
        return Ok(place(&label));
    };
    ctx.extra.push(place(&format!("{label} (move)")));
    Ok(modify::combine_step(
        feature,
        ctx,
        &target,
        &[body],
        operation,
        false,
    ))
}

/// A name for a body the source does not name, which no body of the design has.
fn own_body_name(ctx: &Context, label: &str) -> String {
    super::numbered_name(&format!("{label} body"), |name| {
        ctx.body_name_taken(name)
            || ctx.moved_primitives.values().any(|known| known == name)
            || ctx
                .arena("bodies")
                .iter()
                .any(|body| body.get("name").and_then(Value::as_str) == Some(name))
    })
}

/// The feature frame of a placed primitive (`kind` names it in reasons): three rows of a 3×4
/// local-to-model transform.
fn frame(definition: &Value, kind: &str) -> Result<[[f64; 4]; 3], String> {
    let rows = definition
        .get("placement")
        .and_then(Value::as_array)
        .filter(|rows| rows.len() == 3)
        .ok_or_else(|| format!("a {kind} primitive without a placement is not mapped yet"))?;
    let mut frame = [[0.0f64; 4]; 3];
    for (row, values) in frame.iter_mut().zip(rows) {
        let values = values
            .as_array()
            .filter(|values| values.len() == 4)
            .ok_or("its placement is malformed")?;
        for (cell, value) in row.iter_mut().zip(values) {
            *cell = value
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or("its placement is malformed")?;
        }
    }
    Ok(frame)
}

/// Maps a cylinder or cone primitive whose operation is `definition`. Each stands on its
/// feature frame's origin and runs along the frame's z axis, a cone with its first radius at
/// the origin; the placement gives that frame in the model as three rows of a 3×4 transform.
pub(crate) fn placed(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
) -> Result<Value, String> {
    let solid = definition.get("solid").ok_or("its solid is malformed")?;
    let kind = solid.get("kind").and_then(Value::as_str).unwrap_or("");
    if !matches!(kind, "cylinder" | "cone") {
        return Err(format!("{kind} primitives are not mapped yet"));
    }
    let full = number(solid.get("angle"))
        .is_some_and(|angle| (angle - std::f64::consts::TAU).abs() < 1e-9);
    if !full {
        return Err(format!(
            "a part-turn {kind} is not mapped yet: SolidCraft's {kind} is always whole"
        ));
    }
    let frame = frame(definition, kind)?;
    let [r0, r1, r2] = frame;
    let base = [r0[3], r1[3], r2[3]];
    let axis = unit([r0[2], r1[2], r2[2]]).ok_or("its placement is malformed")?;
    let height = length(solid.get("height"), "height")?;
    let operation = operation(definition.get("op"))?;
    if kind == "cylinder" {
        let radius = length(solid.get("radius"), "radius")?;
        return Ok(primitive(
            feature,
            ctx,
            operation,
            "cylinder",
            "Cylinder",
            json!({"base": base, "axis": axis, "radius": mm(radius), "height": mm(height)}),
        ));
    }
    if !crate::VersionGate::ConePrimitive.supported(ctx.target_version) {
        return Err(format!(
            "a cone needs SolidCraft 0.24 patch 1 or newer (target {})",
            ctx.target_version.minor()
        ));
    }
    let radius = |key: &str| {
        number(solid.get(key))
            .filter(|radius| *radius >= 0.0)
            .ok_or_else(|| format!("its {key} is malformed"))
    };
    let (bottom, top) = (radius("radius1")?, radius("radius2")?);
    if bottom == 0.0 && top == 0.0 {
        return Err("its radii are malformed".to_owned());
    }
    Ok(primitive(
        feature,
        ctx,
        operation,
        "cone",
        "Cone",
        json!({"base": base, "axis": axis, "radius": mm(bottom), "top_radius": mm(top),
               "height": mm(height)}),
    ))
}

fn primitive(
    feature: &Value,
    ctx: &mut Context,
    operation: &'static str,
    kind: &str,
    default_name: &str,
    fields: Value,
) -> Value {
    // A first join makes a body. Name it only when the file states one result, so a
    // later moved primitive can select it without guessing which body the join made.
    let first_join = operation == "join"
        && !ctx.builds
        && crate::VersionGate::MovedPrimitive.supported(ctx.target_version);
    let one_result = if feature
        .pointer("/source_properties/historical_bodies")
        .is_some()
    {
        super::reference::body_bindings(feature)
            .ok()
            .flatten()
            .is_some_and(|bindings| bindings.len() == 1)
    } else {
        feature
            .get("outputs")
            .and_then(Value::as_array)
            .is_some_and(|outputs| outputs.len() == 1)
    };
    let naming_operation = if first_join && one_result {
        "new_body"
    } else {
        operation
    };
    let body_names = body_names(feature, ctx, naming_operation);
    written(
        feature,
        ctx,
        operation,
        (kind, default_name),
        fields,
        body_names,
    )
}

/// A primitive of `kind` making the bodies `body_names`.
fn written(
    feature: &Value,
    ctx: &mut Context,
    operation: &'static str,
    (kind, default_name): (&str, &str),
    fields: Value,
    body_names: Option<Vec<String>>,
) -> Value {
    let id = ctx.id();
    ctx.builds = true;
    let mut out = json!({
        "id": id,
        "name": name(feature).map(str::to_owned).unwrap_or_else(|| format!("{default_name}{id}")),
        "type": kind,
        "suppressed": false,
        "operation": operation,
    });
    if let (Some(out), Value::Object(fields)) = (out.as_object_mut(), fields) {
        out.extend(fields);
        if let Some(names) = body_names {
            out.insert("body_names".to_owned(), json!(names));
        }
    }
    out
}

fn length(value: Option<&Value>, what: &str) -> Result<f64, String> {
    number(value)
        .filter(|length| *length > 0.0)
        .ok_or_else(|| format!("its {what} is malformed"))
}

fn number_text(value: f64) -> String {
    super::helpers::clean(value)
}

fn mm(length: f64) -> String {
    format!("{} mm", super::helpers::clean(length))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_box_with_a_stretched_frame_keeps_its_named_refusal() {
        // Resolved design frames require unit axes, so exercise the mapper's defensive
        // check directly rather than constructing a design the schema cannot represent.
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let definition = json!({
            "dimensions": [10.0, 10.0, 10.0], "op": "new_body",
            "placement": [[2.0 * h, -h, 0.0, 0.0], [2.0 * h, h, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]
        });
        let model = Value::Null;
        let mut ctx = Context::testing(&model);
        let reason = block(&json!({"id": "box"}), &definition, &mut ctx, &[]).unwrap_err();
        assert!(
            reason.contains("not mapped yet when its frame is mirrored or stretched"),
            "{reason}"
        );
        assert!(!ctx.builds);
        assert!(ctx.extra.is_empty());
    }
}
