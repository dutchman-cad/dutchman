//! Constant-radius helical sweeps, using SolidCraft's sketch-profile coil.

use dutchman_core::{Report, Severity};
use serde_json::{json, Value};

use super::extrude::{body_names, operation};
use super::profile::profile;
use super::sketch::{cross, dot, number, p2, synthesized, unit, v3, Mapped, V3};
use super::{name, Context};

pub(crate) fn map(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    report: &mut Report,
    preceding: &mut [Value],
) -> Result<Value, String> {
    if definition
        .pointer("/construction/travel/kind")
        .and_then(Value::as_str)
        == Some("radial")
    {
        return spiral(feature, definition, ctx, report);
    }
    if !crate::VersionGate::SketchProfileCoil.supported(ctx.target_version) {
        return Err(format!(
            "needs SolidCraft 0.25 patch 1 or newer (target {})",
            ctx.target_version.minor()
        ));
    }
    let targets = super::targets::listed(feature, definition, ctx)?;
    let construction = definition
        .get("construction")
        .ok_or("its helical construction is not resolved")?;
    let base = v3(construction.get("axis_origin")).ok_or("its helix axis origin is malformed")?;
    let axis = v3(construction.get("axis_direction"))
        .and_then(unit)
        .ok_or("its helix axis direction is malformed")?;
    // Stored principal axes can carry rotation round-off. Keep those exact in SolidCraft.
    let axis = unit(axis.map(|v| if v.abs() < 1e-12 { 0.0 } else { v }))
        .ok_or("its helix axis direction is malformed")?;
    let travel = construction
        .get("travel")
        .ok_or("its helix travel is missing")?;
    if travel.get("kind").and_then(Value::as_str) != Some("axial") {
        return Err("conical helical sweeps are not supported yet: SolidCraft's sketch-profile coil has no radial growth or cone angle".into());
    }
    if number(construction.get("cone_angle")) != Some(0.0) {
        return Err("a non-zero or unread helix cone angle is not supported yet: SolidCraft's sketch-profile coil has no cone angle".into());
    }
    let positive = |value| number(value).filter(|v| *v > 0.0);
    let pitch = positive(construction.get("pitch")).ok_or("its helix pitch is malformed")?;
    let height = number(travel.get("height"))
        .filter(|v| *v != 0.0)
        .ok_or("its helix height is malformed")?;
    let turns = positive(construction.get("turns")).ok_or("its helix turns are malformed")?;
    let flag = |key| {
        construction
            .get(key)
            .and_then(Value::as_bool)
            .ok_or_else(|| format!("its helix {key} flag is missing"))
    };
    let reversed = flag("reversed")?;
    let left_handed = flag("left_handed")?;
    let signed_axis = if reversed != (height < 0.0) {
        axis.map(|v| -v)
    } else {
        axis
    };
    let (sketch_id, mut profiles) = profile(construction.get("profile"), ctx)?;
    let reference = construction.get("profile").map(super::profile::planar);
    super::profile::keep_holes(reference, &sketch_id, &mut profiles, ctx);
    let mapped = ctx
        .sketches
        .get(&sketch_id)
        .ok_or("its helix profile is not an earlier mapped sketch")?
        .clone();
    if let Some(expected) = feature
        .pointer("/source_properties/helix_sweep")
        .and_then(Value::as_str)
    {
        let expected: Value =
            serde_json::from_str(expected).map_err(|_| "its helix start point is unreadable")?;
        let expected = v3(Some(&expected)).ok_or("its helix start point is missing")?;
        let entities: Vec<_> = super::profile::sketch_entities(ctx, &sketch_id)
            .into_iter()
            .filter(|e| e.get("construction").and_then(Value::as_bool) != Some(true))
            .collect();
        let geometry = entities.first().filter(|_| entities.len() == 1).and_then(|e| e.get("geometry"))
            .filter(|g| g.get("kind").and_then(Value::as_str) == Some("circle"))
            .ok_or("helix sweep section is not supported yet: a single circular profile is required to prove its radius and start angle")?;
        let [u, v] = p2(geometry.get("center")).ok_or("its helix section center is missing")?;
        let center: V3 = std::array::from_fn(|i| {
            mapped.origin.get(i).copied().unwrap_or(0.0)
                + u * mapped.x_dir.get(i).copied().unwrap_or(0.0)
                + v * mapped.y_dir.get(i).copied().unwrap_or(0.0)
        });
        // A section can be axial or perpendicular to the path tangent. The latter
        // is carried by axial_sketch into the equivalent axial ellipse before coil emission.
        let rel: V3 = std::array::from_fn(|i| {
            center.get(i).copied().unwrap_or(0.0) - base.get(i).copied().unwrap_or(0.0)
        });
        let side: V3 = std::array::from_fn(|i| {
            rel.get(i).copied().unwrap_or(0.0)
                - dot(rel, signed_axis) * signed_axis.get(i).copied().unwrap_or(0.0)
        });
        let radius = dot(side, side).sqrt();
        let radial = unit(side).ok_or("its helix section lies on the axis")?;
        let around = cross(signed_axis, radial);
        let travel = if left_handed {
            -std::f64::consts::TAU * radius
        } else {
            std::f64::consts::TAU * radius
        };
        let tangent = unit(std::array::from_fn(|i| {
            around.get(i).copied().unwrap_or(0.0) * travel
                + signed_axis.get(i).copied().unwrap_or(0.0) * pitch
        }))
        .ok_or("its helix start tangent is malformed")?;
        let offset: V3 = std::array::from_fn(|i| {
            mapped.origin.get(i).copied().unwrap_or(0.0) - base.get(i).copied().unwrap_or(0.0)
        });
        let axial = dot(mapped.normal, signed_axis).abs() <= 1e-9
            && dot(mapped.normal, offset).abs() <= 1e-6;
        // Check the full normal, not just its axial component: arbitrary tilted
        // sections can have the same lead angle without being normal to this path.
        let path_normal = dot(mapped.normal, tangent).abs() >= 1.0 - 1e-9;
        if !axial && !path_normal {
            return Err("helix sweep section is not supported yet: its profile must lie in a plane containing the helix axis or perpendicular to the start path tangent".into());
        }
        if center
            .iter()
            .zip(expected)
            .any(|(a, b)| (a - b).abs() > 1e-6)
        {
            return Err("helix sweep section is not supported yet: its center does not match the helix radius and start angle".into());
        }
    }
    let (sketch, moved) = axial_sketch(
        &sketch_id,
        &mapped,
        base,
        signed_axis,
        left_handed,
        pitch,
        feature,
        ctx,
        preceding,
    )?;
    let pitch_expr = dimension(feature, ctx, "Pitch", pitch, "length", " mm");
    let height_expr = dimension(feature, ctx, "Height", height.abs(), "length", " mm");
    let turns_expr = dimension(feature, ctx, "Turns", turns, "real", "");
    let independent = match construction.get("law").and_then(Value::as_str) {
        Some("pitch_height_angle") => [&pitch_expr, &height_expr],
        Some("pitch_turns_angle") => [&pitch_expr, &turns_expr],
        _ => [&height_expr, &turns_expr],
    };
    if independent
        .iter()
        .any(|expr| !ctx.params.values().any(|name| name == *expr))
    {
        report.push(
            Severity::Degraded,
            name(feature).unwrap_or("Helix"),
            "helix dimensions without feature parameter bindings kept as their resolved values",
        );
    }
    let (pitch_expr, turns_expr) = match construction.get("law").and_then(Value::as_str) {
        Some("pitch_height_angle") => (
            pitch_expr.clone(),
            format!("({height_expr}) / ({pitch_expr})"),
        ),
        Some("pitch_turns_angle") => (pitch_expr, turns_expr),
        Some("height_turns_angle" | "height_turns_growth") => {
            (format!("({height_expr}) / ({turns_expr})"), turns_expr)
        }
        _ => return Err("its helix parameter law is not supported yet".to_owned()),
    };
    let operation = operation(definition.get("op"))?;
    let names = body_names(feature, ctx, operation);
    let id = ctx.id();
    ctx.builds = true;
    let mut out = json!({
        "id": id,
        "name": name(feature).map(str::to_owned).unwrap_or_else(|| format!("Helix{id}")),
        "type": "coil", "suppressed": false,
        "sketch": sketch, "profiles": profiles,
        "base": base, "axis": signed_axis,
        "pitch": pitch_expr, "turns": turns_expr,
        "clockwise": left_handed,
        "operation": operation,
    });
    if let (Some(out), Some(names)) = (out.as_object_mut(), names) {
        out.insert("body_names".to_owned(), json!(names));
    }
    if let (Some(out), Some(targets)) = (out.as_object_mut(), targets) {
        out.insert("targets".to_owned(), json!(targets));
    }
    if moved {
        report.push_coded(
            Severity::Info,
            name(feature).unwrap_or("Helix"),
            "history/coil-profile-moved",
            "coil profile moved into the axis plane for SolidCraft 0.51; its sketch dimensions were not kept",
        );
    }
    Ok(out)
}

/// The sketch the coil takes its profile from. SolidCraft needs the profile on a plane through
/// the coil's axis, while a source can sketch it on a plane across the axis: a section normal
/// to the helix, say, which is tilted by the helix's lead angle. The profile is then carried
/// into the axial plane through its points along the helix's tangent there. A helical sweep
/// of the carried profile fills the same tube as the sweep of the original, whose section
/// along the tangent is the same curve stretched by the lead angle. A sketch only this coil
/// uses is rewritten in place; a shared one is copied.
#[allow(clippy::too_many_arguments)]
fn axial_sketch(
    sketch_id: &str,
    mapped: &Mapped,
    base: V3,
    axis: V3,
    left: bool,
    pitch: f64,
    feature: &Value,
    ctx: &mut Context,
    preceding: &mut [Value],
) -> Result<(u64, bool), String> {
    let sub = |[a0, a1, a2]: V3, [b0, b1, b2]: V3| [a0 - b0, a1 - b1, a2 - b2];
    let lin = |[p0, p1, p2]: V3, [q0, q1, q2]: V3, k: f64| [p0 + k * q0, p1 + k * q1, p2 + k * q2];
    if dot(mapped.normal, axis).abs() <= 1e-9
        && dot(mapped.normal, sub(mapped.origin, base)).abs() <= 1e-7
    {
        return Ok((mapped.feature, false));
    }
    // The profile's own points (circle centers and line ends of curves that are not
    // construction); a sketch's datum point and guides are not part of it.
    let mut own: Vec<[f64; 2]> = Vec::new();
    for entity in super::profile::sketch_entities(ctx, sketch_id) {
        if entity.get("construction").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let geometry = entity.get("geometry").unwrap_or(&Value::Null);
        for key in ["center", "start", "end", "position"] {
            if let Some(at) = p2(geometry.get(key)) {
                own.push(at);
            }
        }
    }
    let count = own.len().max(1) as f64;
    let mut center = [0.0; 2];
    for at in &own {
        center[0] += at[0] / count;
        center[1] += at[1] / count;
    }
    let pivot = lin(
        lin(mapped.origin, mapped.x_dir, center[0]),
        mapped.y_dir,
        center[1],
    );
    let rel = sub(pivot, base);
    let side = lin(rel, axis, -dot(rel, axis));
    let radius = dot(side, side).sqrt();
    let radial = unit(side)
        .filter(|_| radius > 1e-9)
        .ok_or("its profile lies on the coil's axis, so it has no axial plane to move to yet")?;
    // The plane through the axis and the profile, and the helix's tangent in it.
    let normal = cross(axis, radial);
    let around = 2.0 * std::f64::consts::PI * radius;
    // SolidCraft turns a coil right-handed about its axis, left-handed when `clockwise`.
    let turning = if left { -around } else { around };
    let tangent = unit(lin(normal.map(|v| v * turning), axis, pitch))
        .ok_or("its helix tangent is malformed")?;
    let carry = |v: V3| lin(v, tangent, -dot(v, normal) / dot(tangent, normal));
    let (ix, iy) = (carry(mapped.x_dir), carry(mapped.y_dir));
    let x = unit(ix)
        .or_else(|| unit(iy))
        .ok_or("its profile plane holds the helix's tangent")?;
    let mut y = cross(normal, x);
    let mut matrix = [[dot(x, ix), dot(x, iy)], [dot(y, ix), dot(y, iy)]];
    let mut det = matrix[0][0] * matrix[1][1] - matrix[0][1] * matrix[1][0];
    if det < 0.0 {
        y = y.map(|v| -v);
        matrix[1] = matrix[1].map(|v| -v);
        det = -det;
    }
    if det <= 1e-9 {
        return Err("its profile plane holds the helix's tangent".to_owned());
    }
    let origin = lin(pivot, carry(sub(mapped.origin, pivot)), 1.0);
    let mut entities = Vec::new();
    for entity in super::profile::sketch_entities(ctx, sketch_id) {
        match affine(entity, matrix) {
            Some(carried) => entities.push(carried),
            // A construction guide of a kind that cannot be carried bounds no profile.
            None if entity.get("construction").and_then(Value::as_bool) == Some(true) => {}
            None => {
                return Err(
                    "its profile is on a plane across the coil's axis, and a curve of it cannot \
                     be carried into the axial plane yet"
                        .to_owned(),
                )
            }
        }
    }
    let uses = ctx
        .arena("features")
        .iter()
        .filter(|row| row.to_string().contains(&format!("\"{sketch_id}\"")))
        .count();
    let in_place = uses <= 2;
    let id = if in_place { mapped.feature } else { ctx.id() };
    let title = if in_place {
        preceding
            .iter()
            .find(|row| row.get("id").and_then(Value::as_u64) == Some(id))
            .and_then(name)
            .map(str::to_owned)
    } else {
        None
    }
    .unwrap_or_else(|| format!("{} profile", name(feature).unwrap_or("Helix")));
    let (written, new) = synthesized(id, &title, (origin, x, y), &entities)?;
    if in_place {
        let slot = preceding
            .iter_mut()
            .find(|row| row.get("id").and_then(Value::as_u64) == Some(id))
            .ok_or("its helix profile is not an earlier mapped sketch")?;
        if let (Some(slot), Some(fields)) = (slot.as_object_mut(), written.as_object()) {
            for key in ["plane", "sketch"] {
                if let Some(value) = fields.get(key) {
                    slot.insert(key.to_owned(), value.clone());
                }
            }
        }
        ctx.sketches.insert(sketch_id.to_owned(), new);
    } else {
        ctx.extra.push(written);
    }
    Ok((id, true))
}

/// A sketch entity with its geometry carried through the plane map `m` (columns: the images
/// of the old u and v axes), or `None` for a curve this cannot carry exactly.
fn affine(entity: &Value, m: [[f64; 2]; 2]) -> Option<Value> {
    let at = |value: Option<&Value>| -> Option<Value> {
        let [u, v] = p2(value)?;
        Some(json!({"u": m[0][0] * u + m[0][1] * v, "v": m[1][0] * u + m[1][1] * v}))
    };
    let mut out = entity.clone();
    let geometry = out.get_mut("geometry")?.as_object_mut()?;
    // m = R(beta) diag(s1, s2) R(gamma).
    let (e, f) = ((m[0][0] + m[1][1]) / 2.0, (m[0][0] - m[1][1]) / 2.0);
    let (g, h) = ((m[1][0] + m[0][1]) / 2.0, (m[1][0] - m[0][1]) / 2.0);
    let (q, r) = (e.hypot(h), f.hypot(g));
    let (s1, s2) = (q + r, q - r);
    let (a1, a2) = (g.atan2(f), h.atan2(e));
    let (beta, gamma) = ((a2 + a1) / 2.0, (a2 - a1) / 2.0);
    let kind = geometry.get("kind")?.as_str()?.to_owned();
    match kind.as_str() {
        "point" => {
            let position = at(geometry.get("position"))?;
            geometry.insert("position".to_owned(), position);
        }
        "line" => {
            let (start, end) = (at(geometry.get("start"))?, at(geometry.get("end"))?);
            geometry.insert("start".to_owned(), start);
            geometry.insert("end".to_owned(), end);
        }
        "circle" | "arc" => {
            let center = at(geometry.get("center"))?;
            let radius = number(geometry.get("radius"))?;
            geometry.insert("center".to_owned(), center);
            if (s1 - s2).abs() <= 1e-12 * s1 {
                geometry.insert("radius".to_owned(), json!(radius * s1));
                for key in ["start_angle", "end_angle"] {
                    if let Some(angle) = number(geometry.get(key)) {
                        geometry.insert(key.to_owned(), json!(angle + beta + gamma));
                    }
                }
            } else {
                let bounds = if kind == "arc" {
                    let start = number(geometry.get("start_angle"))? - gamma;
                    let mut sweep =
                        number(geometry.get("end_angle"))? - number(geometry.get("start_angle"))?;
                    if sweep <= 0.0 {
                        sweep += std::f64::consts::TAU;
                    }
                    Some([start, start + sweep])
                } else {
                    None
                };
                geometry.remove("radius");
                geometry.remove("start_angle");
                geometry.remove("end_angle");
                geometry.insert("kind".to_owned(), json!("ellipse"));
                geometry.insert("major_angle".to_owned(), json!(beta));
                geometry.insert("major_radius".to_owned(), json!(radius * s1));
                geometry.insert("minor_radius".to_owned(), json!(radius * s2));
                if let Some(bounds) = bounds {
                    geometry.insert("bounds".to_owned(), json!(bounds));
                }
            }
        }
        _ => return None,
    }
    Some(out)
}

/// Bind only a uniquely named property of this feature with the resolved value and unit.
/// Spreadsheet expressions use the ordinary parameter mapper's evaluated-value fallback.
fn dimension(
    feature: &Value,
    ctx: &Context,
    property: &str,
    value: f64,
    kind: &str,
    suffix: &str,
) -> String {
    let owner = feature.get("id").and_then(Value::as_str);
    let mut matching = ctx.arena("parameters").iter().filter(|p| {
        owner.is_some()
            && p.get("owner").and_then(Value::as_str) == owner
            && p.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| n.eq_ignore_ascii_case(property))
            && p.pointer("/value/kind").and_then(Value::as_str) == Some(kind)
            && number(p.get("value")) == Some(value)
    });
    if let Some(parameter) = matching.next() {
        if matching.next().is_none() {
            if let Some(name) = parameter
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| ctx.params.get(id))
            {
                return name.clone();
            }
        }
    }
    format!("{value}{suffix}")
}

/// A planar Archimedean spiral. The section stays on its original axial plane.
fn spiral(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    report: &mut Report,
) -> Result<Value, String> {
    if !crate::VersionGate::SpiralSweep.supported(ctx.target_version) {
        return Err("spiral sweeps need SolidCraft 0.69 or newer; choose a newer target".into());
    }
    let c = definition
        .get("construction")
        .ok_or("its spiral construction is missing")?;
    if number(c.get("cone_angle")) != Some(0.0) {
        return Err("a spiral with taper is not supported yet".into());
    }
    let pitch = number(c.get("pitch"))
        .filter(|v| *v > 0.0)
        .ok_or("its spiral pitch is unread")?;
    let turns = number(c.get("turns"))
        .filter(|v| *v > 0.0)
        .ok_or("its spiral turns are unread")?;
    let base = v3(c.get("axis_origin")).ok_or("its spiral axis origin is unread")?;
    let axis = v3(c.get("axis_direction"))
        .and_then(unit)
        .ok_or("its spiral axis is unread")?;
    let (sketch_id, mut profiles) = profile(c.get("profile"), ctx)?;
    let reference = c.get("profile").map(super::profile::planar);
    super::profile::keep_holes(reference, &sketch_id, &mut profiles, ctx);
    let mapped = ctx
        .sketches
        .get(&sketch_id)
        .ok_or("its spiral section is not mapped")?
        .clone();
    let sub = |[a, b, c]: V3, [d, e, f]: V3| [a - d, b - e, c - f];
    let add = |[a, b, c]: V3, [d, e, f]: V3, k: f64| [a + k * d, b + k * e, c + k * f];
    if dot(mapped.normal, axis).abs() > 1e-9
        || dot(mapped.normal, sub(mapped.origin, base)).abs() > 1e-7
    {
        return Err("a spiral section not in a plane through the axis is not supported yet".into());
    }
    // The in-plane direction across the axis, and the section's extent along it and the axis.
    let across = unit(cross(axis, mapped.normal)).ok_or("its spiral section plane is unread")?;
    let (lo, hi) = section_bounds(ctx, &sketch_id, &mapped, base, across, axis)?;
    let [r0, z0] = lo;
    let [r1, z1] = hi;
    let radial = if r0 + r1 < 0.0 {
        across.map(|v| -v)
    } else {
        across
    };
    let radius = (r0 + r1).abs() / 2.0;
    let width = r1 - r0;
    let center = add(add(base, radial, radius), axis, (z0 + z1) / 2.0);
    if radius <= width / 2.0 {
        return Err("a growing spiral that passes the axis is not supported yet".into());
    }
    if width + 1e-12 * width.max(pitch) >= pitch {
        return Err("neighboring spiral turns touch or overlap: the radial section width must be less than pitch".into());
    }
    let lead = (pitch / (std::f64::consts::TAU * (radius - width / 2.0))).atan();
    let error = width * (1.0 / lead.cos() - 1.0);
    let has_geometry = ctx
        .geometry
        .get("bodies")
        .and_then(Value::as_array)
        .is_some_and(|b| !b.is_empty());
    if !has_geometry && error > crate::tolerances::POSITION_MIN_MM {
        return Err("the spiral sweep's section orientation exceeds the length tolerance and there is no source geometry to verify".into());
    }
    let left = c
        .get("left_handed")
        .and_then(Value::as_bool)
        .ok_or("its spiral hand is unread")?;
    // A spiral states no height, so pitch and turns are its only law.
    if c.get("law").and_then(Value::as_str) != Some("pitch_turns_angle") {
        return Err("its spiral parameter law is not supported yet".into());
    }
    let (points, splines) = spiral_points(radius, pitch, turns, width, left)?;
    let operation = operation(definition.get("op"))?;
    // `t` is the curve's own variable, so a parameter of that name can't be used in it.
    let free = |expr: String, value: String| if expr == "t" { value } else { expr };
    let p = free(
        dimension(feature, ctx, "Pitch", pitch, "length", " mm"),
        format!("{pitch} mm"),
    );
    let t = free(
        dimension(feature, ctx, "Turns", turns, "real", ""),
        turns.to_string(),
    );
    if [&p, &t]
        .iter()
        .any(|expr| !ctx.params.values().any(|name| name == *expr))
    {
        report.push(
            Severity::Degraded,
            name(feature).unwrap_or("Spiral"),
            "spiral dimensions without feature parameter bindings kept as their resolved values",
        );
    }
    let sign = if left { "-" } else { "" };
    let count = splines.len();
    // Neighboring splines state the angle at their shared point with the same formula, so the
    // chain stays joined when the pitch or turns change.
    let angle = |part: usize| match part {
        0 => "0".to_owned(),
        _ if part == count => format!("2 * pi * ({t})"),
        _ => format!("2 * pi * ({t}) * {part} / {count}"),
    };
    let ids: Vec<String> = (1..=count).map(|part| format!("s{part}")).collect();
    let equations: Vec<Value> = ids
        .iter()
        .enumerate()
        .map(|(part, curve)| {
            json!({"degrees":{"curve":curve,"start":angle(part),"end":angle(part + 1),"tolerance":CURVE_TOLERANCE,
                "x":format!("({radius} mm + ({p}) * t / (2 * pi)) * cos(t rad)"),
                "y":format!("{sign}({radius} mm + ({p}) * t / (2 * pi)) * sin(t rad)")}})
        })
        .collect();
    let curves: Vec<Value> = ids
        .iter()
        .zip(splines)
        .map(|(curve, pts)| json!({"id":curve,"type":"spline","degree":3,"construction":false,"pts":pts}))
        .collect();
    let id = ctx.id();
    let origin = add(center, radial, -radius);
    ctx.extra.push(json!({"id":id,"name":"Spiral path","type":"sketch","suppressed":false,
        "plane":{"type":"custom","plane":{"origin":origin,"x_dir":radial,"y_dir":cross(axis, radial)}},
        "sketch":{"points":points,"curves":curves,
            "equations":equations,"constraints":[],"counters":{"p":points.len()-1,"s":count}}}));
    let names = body_names(feature, ctx, operation);
    let out_id = ctx.id();
    ctx.builds = true;
    // Equation splines take no end tangents, so a chain's joints are only nearly tangent: a
    // matching replay must prove the sweep.
    ctx.topological_replay_required |= count > 1;
    let mut out = super::sweep::plain(
        out_id,
        name(feature).unwrap_or("Spiral"),
        mapped.feature,
        profiles,
        operation,
    );
    if let Some(fields) = out.as_object_mut() {
        fields.insert("path_sketch".to_owned(), json!(id));
        fields.insert("path".to_owned(), json!(ids));
        fields.insert("whole_curves".to_owned(), json!(true));
        if let Some(names) = names {
            fields.insert("body_names".to_owned(), json!(names));
        }
    }
    Ok(out)
}

/// The lowest and highest `[across, along]` coordinates of the section's curves, measured from
/// `base` along the unit directions `across` and `axis`, which both lie in the section's plane.
fn section_bounds(
    ctx: &Context,
    sketch_id: &str,
    mapped: &Mapped,
    base: V3,
    across: V3,
    axis: V3,
) -> Result<([f64; 2], [f64; 2]), String> {
    let [ox, oy, oz] = mapped.origin;
    let [bx, by, bz] = base;
    let origin = [ox - bx, oy - by, oz - bz];
    // The images of the sketch's u and v axes in (across, along).
    let (au, av) = (dot(mapped.x_dir, across), dot(mapped.y_dir, across));
    let (zu, zv) = (dot(mapped.x_dir, axis), dot(mapped.y_dir, axis));
    let place = |[u, v]: [f64; 2]| {
        [
            dot(origin, across) + au * u + av * v,
            dot(origin, axis) + zu * u + zv * v,
        ]
    };
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    let mut include = |[r, z]: [f64; 2]| {
        let [a, b] = lo;
        let [c, d] = hi;
        lo = [a.min(r), b.min(z)];
        hi = [c.max(r), d.max(z)];
    };
    for entity in super::profile::sketch_entities(ctx, sketch_id) {
        if entity.get("construction").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let g = entity.get("geometry").unwrap_or(&Value::Null);
        match g.get("kind").and_then(Value::as_str) {
            // Points and reference lines bound no profile.
            Some("point" | "reference_line") => {}
            Some("line") => {
                let start = p2(g.get("start")).ok_or("its spiral section endpoint is unread")?;
                let end = p2(g.get("end")).ok_or("its spiral section endpoint is unread")?;
                include(place(start));
                include(place(end));
            }
            Some(kind @ ("circle" | "arc")) => {
                let center = p2(g.get("center")).ok_or("its spiral section center is unread")?;
                let radius = number(g.get("radius"))
                    .filter(|r| *r > 0.0)
                    .ok_or("its spiral section radius is unread")?;
                let [r, z] = place(center);
                if kind == "circle" {
                    include([r - radius, z - radius]);
                    include([r + radius, z + radius]);
                    continue;
                }
                let start =
                    number(g.get("start_angle")).ok_or("its spiral section arc angle is unread")?;
                let end =
                    number(g.get("end_angle")).ok_or("its spiral section arc angle is unread")?;
                // The sweep is signed; its ends bound the arc with the extreme directions
                // it passes through.
                let (from, to) = (start.min(end), start.max(end));
                let at = |angle: f64| {
                    let [u, v] = center;
                    place([u + radius * angle.cos(), v + radius * angle.sin()])
                };
                include(at(from));
                include(at(to));
                for extreme in [au, zu].into_iter().zip([av, zv]).flat_map(|(du, dv)| {
                    let angle = dv.atan2(du);
                    [angle, angle + std::f64::consts::PI]
                }) {
                    if (extreme - from).rem_euclid(std::f64::consts::TAU) <= to - from {
                        include(at(extreme));
                    }
                }
            }
            _ => {
                return Err(
                    "this spiral section curve is not supported yet; use lines, arcs, or circles"
                        .into(),
                )
            }
        }
    }
    if !lo.into_iter().chain(hi).all(f64::is_finite) {
        return Err("its spiral section has no readable bounds".into());
    }
    Ok((lo, hi))
}

/// The most fit points a SolidCraft spline takes.
const SPLINE_POINTS: usize = 500;

/// The most splines a long spiral is split into.
const SPIRAL_SPLINES: usize = 40;

/// How far a spiral's splines may stray from the curve (mm).
const CURVE_TOLERANCE: f64 = 0.01;

/// The sketch's points, and the indexes of the points each spline runs through.
type SpiralPoints = (Vec<Value>, Vec<Vec<usize>>);

/// Fit points of the spiral at evenly spaced angles. With `M = r_max + 2b` bounding the second
/// derivative and step `h`, the natural cubic stays within `M h² / 8` of the curve, so that
/// sets the fewest points at the curve tolerance. Short spirals take points at `M h²` instead,
/// which leaves room for later edits of the pitch and turns, up to the spline's limit.
///
/// A spiral that needs more points than one spline takes becomes a chain of splines of equal
/// angle that share their end points. A natural cubic has no curvature at its ends, where the
/// spiral has. Solving its equations next to an end gives the first inner point `3 - √3` times
/// the curvature it should have. The spline then strays `0.049 M h²` there, within the
/// `M h² / 8` above, and its end tangent turns by `h √3 / 6` times the spiral's turning rate
/// per angle, `(r² + 2b²) / (r² + b²)`. The two splines at a joint turn opposite ways, so a
/// section `width` across has walls that step by twice that angle times half its width. The
/// chain takes enough points to keep the step within the curve tolerance too.
fn spiral_points(
    radius: f64,
    pitch: f64,
    turns: f64,
    width: f64,
    left: bool,
) -> Result<SpiralPoints, String> {
    let end = std::f64::consts::TAU * turns;
    let b = pitch / std::f64::consts::TAU;
    let m = radius + pitch * turns + 2.0 * b;
    let most = (SPLINE_POINTS - 1) as f64;
    let mut needed = (end * (m / (8.0 * CURVE_TOLERANCE)).sqrt()).ceil().max(3.0);
    if needed > most {
        let turning = 1.0 + b * b / (radius * radius + b * b);
        let step = end * turning * width * 3.0_f64.sqrt() / 6.0;
        needed = needed.max((step / CURVE_TOLERANCE).ceil());
    }
    if !needed.is_finite() || needed > most * SPIRAL_SPLINES as f64 {
        return Err(format!("the spiral needs more than {SPIRAL_SPLINES} splines of {SPLINE_POINTS} points, the most a SolidCraft spline takes, to stay within the curve tolerance"));
    }
    let count = (needed / most).ceil();
    let room = (end * (m / CURVE_TOLERANCE).sqrt()).ceil();
    let each = (room.clamp(needed, most * count) / count).ceil() as usize;
    let count = count as usize;
    let n = each * count;
    let mut points = vec![json!({"id":"origin","fixed":true,"pos":[0.0,0.0]})];
    points.extend((0..=n).map(|i| {
        let t = end * i as f64 / n as f64;
        let r = radius + b*t;
        json!({"id":format!("p{}",i+1),"fixed":true,"pos":[r*t.cos(),if left {-r*t.sin()} else {r*t.sin()}]})
    }));
    let splines = (0..count)
        .map(|part| (part * each + 1..=(part + 1) * each + 1).collect())
        .collect();
    Ok((points, splines))
}

#[cfg(test)]
mod spiral_tests {
    use super::*;

    #[test]
    fn spiral_samples_bound_interpolation_and_mirror_fractional_turns() {
        for turns in [1.0, 2.75] {
            let (right, ids) = spiral_points(24.0, 3.0, turns, 1.0, false).unwrap();
            let (left, _) = spiral_points(24.0, 3.0, turns, 1.0, true).unwrap();
            assert_eq!(ids.len(), 1);
            let ids = &ids[0];
            let h = std::f64::consts::TAU * turns / (ids.len() - 1) as f64;
            let m = 24.0 + 3.0 * turns + 6.0 / std::f64::consts::TAU;
            assert!(m * h * h / 8.0 <= 0.01);
            assert!(ids.len() <= 500);
            for (i, index) in ids.iter().enumerate() {
                let t = h * i as f64;
                let r = 24.0 + 3.0 * t / std::f64::consts::TAU;
                assert!((right[*index]["pos"][0].as_f64().unwrap() - r * t.cos()).abs() < 1e-10);
                assert_eq!(right[*index]["pos"][0], left[*index]["pos"][0]);
                assert_eq!(
                    right[*index]["pos"][1].as_f64().unwrap(),
                    -left[*index]["pos"][1].as_f64().unwrap()
                );
            }
        }
        let lengths = |turns| {
            let (_, ids) = spiral_points(24.0, 3.0, turns, 1.0, false).unwrap();
            ids.iter().map(Vec::len).collect::<Vec<_>>()
        };
        assert_eq!(lengths(1.0), [334]);
        assert_eq!(lengths(2.75), [500]);
        assert_eq!(lengths(5.0), [500, 500]);
        assert!(spiral_points(24.0, 3.0, 1e20, 1.0, false)
            .unwrap_err()
            .contains("more than 40 splines of 500 points"));
    }

    /// The second derivatives, per squared step, of the natural cubic through evenly spaced
    /// values.
    fn natural(y: &[f64]) -> Vec<f64> {
        let last = y.len() - 1;
        let (mut c, mut d) = (vec![0.0; last + 1], vec![0.0; last + 1]);
        for i in 1..last {
            let pivot: f64 = 4.0 - c[i - 1];
            c[i] = 1.0 / pivot;
            d[i] = (6.0 * (y[i - 1] - 2.0 * y[i] + y[i + 1]) - d[i - 1]) / pivot;
        }
        for i in (1..last).rev() {
            d[i] -= c[i] * d[i + 1];
        }
        d
    }

    #[test]
    fn a_long_spiral_is_a_chain_within_the_tolerance_at_its_joints() {
        for (radius, pitch, turns, width) in [
            (24.0, 3.0, 5.0, 0.5),
            (24.0, 3.0, 5.0, 2.5),
            (2.0, 3.0, 12.0, 2.0),
        ] {
            let (points, splines) = spiral_points(radius, pitch, turns, width, false).unwrap();
            assert!(splines.len() > 1);
            assert_eq!(splines.concat().len(), points.len() - 1 + splines.len() - 1);
            let step = std::f64::consts::TAU * turns / (points.len() - 2) as f64;
            let mut before: Option<(usize, [f64; 2])> = None;
            for spline in &splines {
                assert!(spline.len() <= SPLINE_POINTS);
                let axis = |k: usize| -> Vec<f64> {
                    spline
                        .iter()
                        .map(|i| points[*i]["pos"][k].as_f64().unwrap())
                        .collect()
                };
                let (x, y) = (axis(0), axis(1));
                let (mx, my) = (natural(&x), natural(&y));
                let last = spline.len() - 1;
                for i in 0..last {
                    for u in [0.2, 0.38, 0.5, 0.62, 0.8] {
                        let v = 1.0 - u;
                        let at = |y: &[f64], m: &[f64]| {
                            v * y[i]
                                + u * y[i + 1]
                                + ((v * v * v - v) * m[i] + (u * u * u - u) * m[i + 1]) / 6.0
                        };
                        let t = step * ((spline[0] - 1 + i) as f64 + u);
                        let r = radius + pitch * t / std::f64::consts::TAU;
                        let off = (at(&x, &mx) - r * t.cos()).hypot(at(&y, &my) - r * t.sin());
                        assert!(off <= CURVE_TOLERANCE, "{off} at {t}");
                    }
                }
                let start = [x[1] - x[0] - mx[1] / 6.0, y[1] - y[0] - my[1] / 6.0];
                if let Some((shared, [a, b])) = before {
                    assert_eq!(shared, spline[0]);
                    let turn = (a * start[1] - b * start[0])
                        .atan2(a * start[0] + b * start[1])
                        .abs();
                    assert!(turn * width / 2.0 <= CURVE_TOLERANCE, "{turn}");
                }
                before = Some((
                    spline[last],
                    [
                        x[last] - x[last - 1] + mx[last - 1] / 6.0,
                        y[last] - y[last - 1] + my[last - 1] / 6.0,
                    ],
                ));
            }
        }
    }

    fn model() -> Value {
        json!({"sketch_entities":[{"id":"section-circle","sketch":"section","geometry":{"kind":"circle","center":{"u":24.0,"v":7.0},"radius":0.5}}],
        "parameters":[
            {"id":"pitch","owner":"spiral","name":"Pitch","value":{"kind":"length","value":3.0}},
            {"id":"turns","owner":"spiral","name":"Turns","value":{"kind":"real","value":2.75}}]})
    }
    fn definition() -> Value {
        json!({"op":"new_body","construction":{"profile":{"kind":"sketch","value":"section"},"axis_origin":{"x":0.,"y":0.,"z":0.},"axis_direction":{"x":0.,"y":0.,"z":1.},"pitch":3.,"turns":2.75,"law":"pitch_turns_angle","cone_angle":0.,"left_handed":false}})
    }
    fn context(model: &Value) -> Context<'_> {
        let mut ctx = Context::testing(model);
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        ctx.next_id = 2;
        let (_, mapped) = synthesized(
            1,
            "Section",
            ([0., 0., 0.], [1., 0., 0.], [0., 0., 1.]),
            &[],
        )
        .unwrap();
        ctx.sketches.insert("section".into(), mapped);
        ctx.params.insert("pitch".into(), "pitch".into());
        ctx.params.insert("turns".into(), "turns".into());
        ctx
    }
    fn mapped(definition: &Value, ctx: &mut Context) -> Result<Value, String> {
        spiral(
            &json!({"id":"spiral"}),
            definition,
            ctx,
            &mut Report::default(),
        )
    }
    #[test]
    fn spiral_equations_keep_editable_parameters_and_offset_center() {
        let model = model();
        let mut ctx = context(&model);
        let out = mapped(&definition(), &mut ctx).unwrap();
        assert_eq!(out["type"], "sweep");
        assert_eq!(out["operation"], "new_body");
        let path = ctx.extra.last().unwrap();
        assert_eq!(path["plane"]["plane"]["origin"], json!([0., 0., 7.]));
        let equation = &path["sketch"]["equations"][0]["degrees"];
        assert_eq!(equation["end"], "2 * pi * (turns)");
        assert_eq!(
            equation["x"],
            "(24 mm + (pitch) * t / (2 * pi)) * cos(t rad)"
        );
    }
    #[test]
    fn a_long_spiral_keeps_its_parameters_along_the_chain() {
        for (turns, count) in [(2.75, 1), (5.0, 2)] {
            let mut model = model();
            model["parameters"][1]["value"]["value"] = json!(turns);
            let mut ctx = context(&model);
            let mut d = definition();
            d["construction"]["turns"] = json!(turns);
            let out = mapped(&d, &mut ctx).unwrap();
            let sketch = &ctx.extra.last().unwrap()["sketch"];
            let equations = sketch["equations"].as_array().unwrap();
            assert_eq!(equations.len(), count);
            assert_eq!(sketch["counters"]["s"], json!(count));
            // Only a matching replay keeps a chain.
            assert_eq!(ctx.topological_replay_required, count > 1);
            if count == 1 {
                assert_eq!(out["path"], json!(["s1"]));
                continue;
            }
            assert_eq!(out["path"], json!(["s1", "s2"]));
            let [first, second] = [0_usize, 1].map(|i| &equations[i]["degrees"]);
            assert_eq!(first["start"], "0");
            assert_eq!(first["end"], "2 * pi * (turns) * 1 / 2");
            assert_eq!(second["start"], first["end"]);
            assert_eq!(second["end"], "2 * pi * (turns)");
            assert_eq!(second["curve"], "s2");
            assert_eq!(second["x"], first["x"]);
            assert_eq!(second["x"], "(24 mm + (pitch) * t / (2 * pi)) * cos(t rad)");
            let ends = |i: usize| sketch["curves"][i]["pts"].as_array().unwrap().clone();
            assert_eq!(ends(0).last(), ends(1).first());
        }
    }
    #[test]
    fn unbound_spiral_dimensions_are_reported() {
        let model = model();
        for bound in [true, false] {
            let mut ctx = context(&model);
            if !bound {
                ctx.params.clear();
            }
            let mut report = Report::default();
            spiral(
                &json!({"id":"spiral"}),
                &definition(),
                &mut ctx,
                &mut report,
            )
            .unwrap();
            assert_eq!(report.losses().is_empty(), bound);
        }
    }
    #[test]
    fn a_dimension_named_like_the_curve_variable_keeps_its_value() {
        let model = model();
        for id in ["pitch", "turns"] {
            let mut ctx = context(&model);
            ctx.params.insert(id.into(), "t".into());
            let mut report = Report::default();
            spiral(
                &json!({"id":"spiral"}),
                &definition(),
                &mut ctx,
                &mut report,
            )
            .unwrap();
            let equation = &ctx.extra.last().unwrap()["sketch"]["equations"][0]["degrees"];
            let (pitch, turns) = if id == "pitch" {
                ("3 mm", "turns")
            } else {
                ("pitch", "2.75")
            };
            assert_eq!(
                equation["x"],
                format!("(24 mm + ({pitch}) * t / (2 * pi)) * cos(t rad)")
            );
            assert_eq!(equation["end"], format!("2 * pi * ({turns})"));
            assert_eq!(report.losses().len(), 1);
        }
    }
    #[test]
    fn a_left_handed_spiral_and_a_section_on_the_far_side_keep_their_place() {
        let mut model = model();
        model["sketch_entities"][0]["geometry"]["center"]["u"] = json!(-24.0);
        let mut ctx = context(&model);
        let mut d = definition();
        d["construction"]["left_handed"] = json!(true);
        mapped(&d, &mut ctx).unwrap();
        let path = ctx.extra.last().unwrap();
        // The path starts at the section, on the -x side, and turns clockwise about +z.
        assert_eq!(path["plane"]["plane"]["x_dir"][0], -1.0);
        assert_eq!(path["plane"]["plane"]["y_dir"][1], -1.0);
        assert_eq!(path["sketch"]["points"][1]["pos"][0], 24.0);
        assert!(path["sketch"]["points"][2]["pos"][1].as_f64().unwrap() < 0.0);
        let y = path["sketch"]["equations"][0]["degrees"]["y"]
            .as_str()
            .unwrap();
        assert!(y.starts_with("-("), "{y}");
    }
    #[test]
    fn spiral_refuses_other_laws_an_unread_hand_other_curves_and_too_many_points() {
        let round = model();
        let mut ctx = context(&round);
        let mut d = definition();
        d["construction"]["law"] = json!("pitch_height_angle");
        assert!(mapped(&d, &mut ctx).unwrap_err().contains("parameter law"));
        d = definition();
        d["construction"]["left_handed"] = Value::Null;
        assert!(mapped(&d, &mut ctx).unwrap_err().contains("hand"));
        d = definition();
        d["construction"]["turns"] = json!(1e20);
        assert!(mapped(&d, &mut ctx)
            .unwrap_err()
            .contains("more than 40 splines of 500 points"));
        assert!(ctx.extra.is_empty(), "a refusal leaves no path sketch");
        let mut oval = model();
        oval["sketch_entities"][0]["geometry"]["kind"] = json!("ellipse");
        let mut ctx = context(&oval);
        assert!(mapped(&definition(), &mut ctx)
            .unwrap_err()
            .contains("lines, arcs, or circles"));
    }
    #[test]
    fn section_bounds_follow_arcs_points_and_turned_sketch_axes() {
        // A half disc of radius 2 toward the axis: a line and the arc from 90 to 270 degrees.
        let half = std::f64::consts::FRAC_PI_2;
        let model = json!({"sketch_entities":[
            {"id":"a","sketch":"section","geometry":{"kind":"arc","center":{"u":24.0,"v":7.0},
                "radius":2.0,"start_angle":3.0 * half,"end_angle":half}},
            {"id":"l","sketch":"section","geometry":{"kind":"line",
                "start":{"u":24.0,"v":5.0},"end":{"u":24.0,"v":9.0}}},
            {"id":"p","sketch":"section","geometry":{"kind":"point","position":{"u":0.0,"v":0.0}}}]});
        let ctx = context(&model);
        let mapped = ctx.sketches.get("section").unwrap();
        let (lo, hi) = section_bounds(
            &ctx,
            "section",
            mapped,
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
        )
        .unwrap();
        for (got, want) in lo.into_iter().chain(hi).zip([22.0, 5.0, 24.0, 9.0]) {
            assert!((got - want).abs() < 1e-9, "{got} {want}");
        }
        // Directions at 45 degrees to the sketch's axes: a circle is still its own diameter wide.
        let circle = json!({"sketch_entities":[{"id":"c","sketch":"section",
            "geometry":{"kind":"circle","center":{"u":24.0,"v":0.0},"radius":1.0}}]});
        let ctx = context(&circle);
        let mapped = ctx.sketches.get("section").unwrap();
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let (lo, hi) =
            section_bounds(&ctx, "section", mapped, [0.0; 3], [s, 0.0, s], [-s, 0.0, s]).unwrap();
        let [r0, _] = lo;
        let [r1, _] = hi;
        assert!((r1 - r0 - 2.0).abs() < 1e-9);
    }
    #[test]
    fn spiral_refuses_old_versions_taper_touching_axis_and_wrong_plane() {
        let model = model();
        let mut ctx = context(&model);
        ctx.target_version = crate::SolidCraftVersion::V0_46_0;
        assert!(mapped(&definition(), &mut ctx)
            .unwrap_err()
            .contains("0.69"));
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        let mut d = definition();
        d["construction"]["cone_angle"] = json!(0.1);
        assert!(mapped(&d, &mut ctx).unwrap_err().contains("taper"));
        d = definition();
        d["construction"]["pitch"] = json!(0.8);
        assert!(mapped(&d, &mut ctx).unwrap_err().contains("touch"));
        d = definition();
        d["construction"]["pitch"] = json!(120.0);
        assert!(mapped(&d, &mut ctx).unwrap_err().contains("orientation"));
        d = definition();
        d["construction"]["axis_origin"]["x"] = json!(24.0);
        assert!(mapped(&d, &mut ctx).unwrap_err().contains("axis"));
        d = definition();
        d["construction"]["axis_origin"]["y"] = json!(1.0);
        assert!(mapped(&d, &mut ctx).unwrap_err().contains("plane through"));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod path_tests {
    use super::*;

    #[test]
    fn consumed_path_keeps_coil_law_and_refuses_incompatible_sections() {
        let model = json!({"sketch_entities":[{"id":"circle","sketch":"section","construction":false,
            "geometry":{"kind":"circle","center":{"u":8.0,"v":0.0},"radius":1.0}}]});
        let mut ctx = Context::new(&model);
        ctx.target_version = crate::SolidCraftVersion::V0_54_1;
        ctx.sketches.insert(
            "section".into(),
            Mapped {
                feature: 1,
                normal: [0.0, 1.0, 0.0],
                origin: [0.0; 3],
                x_dir: [1.0, 0.0, 0.0],
                y_dir: [0.0, 0.0, 1.0],
                points: vec![],
                point_displacement: 0.0,
                shapes: Default::default(),
            },
        );
        let mut feature = json!({"id":"sweep","name":"Sweep","source_properties":{"helix_sweep":json!({"x":8.0,"y":0.0,"z":0.0}).to_string()}});
        let mut definition = json!({"op":"new_body","construction":{
            "profile":{"kind":"sketch","value":"section"},"axis_origin":{"x":0.0,"y":0.0,"z":0.0},
            "axis_direction":{"x":0.0,"y":0.0,"z":1.0},"pitch":5.0,"turns":4.0,
            "travel":{"kind":"axial","height":20.0},"cone_angle":0.0,
            "left_handed":true,"reversed":false,"law":"pitch_turns_angle"}});
        let mut report = Report::default();
        for op in ["new_body", "cut"] {
            definition["op"] = json!(op);
            let mapped = map(&feature, &definition, &mut ctx, &mut report, &mut []).unwrap();
            assert_eq!(mapped["type"], "coil");
            assert_eq!(mapped["operation"], op);
            assert_eq!(mapped["clockwise"], true);
            assert_eq!(mapped["pitch"], "5 mm");
        }
        // SolidWorks' usual profile is normal to the start tangent, tilted by
        // the lead angle from an axial plane (about 4.55 degrees here).
        let original = ctx.sketches["section"].clone();
        definition["construction"]["pitch"] = json!(4.0);
        for left in [false, true] {
            let around = if left {
                -std::f64::consts::TAU * 8.0
            } else {
                std::f64::consts::TAU * 8.0
            };
            let normal = unit([0.0, around, 4.0]).unwrap();
            assert!((normal[2].abs() - 0.0793266868).abs() < 1e-6);
            let mut tilted = original.clone();
            tilted.normal = normal;
            tilted.y_dir = cross(normal, tilted.x_dir);
            ctx.sketches.insert("section".into(), tilted);
            definition["construction"]["left_handed"] = json!(left);
            let mut preceding = [json!({"id":1,"name":"Section"})];
            let written =
                map(&feature, &definition, &mut ctx, &mut report, &mut preceding).unwrap();
            assert_eq!(written["type"], "coil");
            assert_eq!(preceding[0]["sketch"]["curves"][0]["type"], "ellipse");
            assert!(dot(ctx.sketches["section"].normal, [0.0, 0.0, 1.0]).abs() < 1e-9);
            // The same axial component alone is insufficient: this normal points
            // in the radial direction rather than along the start tangent.
            let mut wrong = original.clone();
            wrong.normal = [normal[1], 0.0, normal[2]];
            ctx.sketches.insert("section".into(), wrong);
            assert!(map(&feature, &definition, &mut ctx, &mut report, &mut [])
                .unwrap_err()
                .contains("start path tangent"));
        }
        ctx.sketches.insert("section".into(), original);
        feature["source_properties"]["helix_sweep"] =
            json!(json!({"x":0.0,"y":8.0,"z":0.0}).to_string());
        assert!(map(&feature, &definition, &mut ctx, &mut report, &mut [])
            .unwrap_err()
            .contains("start angle"));
        ctx.sketches.get_mut("section").unwrap().normal = [0.0, 0.0, 1.0];
        assert!(map(&feature, &definition, &mut ctx, &mut report, &mut [])
            .unwrap_err()
            .contains("plane containing"));
        ctx.target_version = crate::SolidCraftVersion::V0_24_1;
        assert!(map(&feature, &definition, &mut ctx, &mut report, &mut [])
            .unwrap_err()
            .contains("needs SolidCraft"));
    }
}
