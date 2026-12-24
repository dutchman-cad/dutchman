//! Sweeps, as SolidCraft sweep features.
//!
//! A solid or surface sweep of one sketch profile along planar sketch curves maps with
//! rotation-minimizing, fixed or fixed-binormal orientation, optional twist and end scale,
//! or one guide rail. A circular section stated by its diameter is drawn in a helper sketch
//! at an end of its open path. A whole-sketch path or rail maps when it has one curve. A solid
//! sweep's path may join the curves of several planar sketches into one open chain. A path that
//! joins curves of a 3D sketch with those of other sketches is drawn in a 3D sketch of its own,
//! and so is one across planar sketches for a surface sweep or a circular section.
//! Taper, explicit
//! corner transitions, several sections, partial paths, tangent extension, simplification
//! and other orientation or profile interpolation laws are not mapped.

use serde_json::{json, Map, Value};

use super::extrude::{body_names, first_body, operation};
use super::profile::profile;
use super::sketch::{along, minus, number, p2, unit, V3};
use super::{name, Context};

/// How far from the whole path (as a fraction of it) a sweep's extent may be and still be it.
const WHOLE: f64 = 1e-9;

/// Maps a sweep feature whose operation is `definition`.
pub(crate) fn map(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    let shape = definition.get("shape").unwrap_or(&Value::Null);
    let surface = match shape.get("kind").and_then(Value::as_str) {
        Some("solid") => false,
        Some("surface") => true,
        _ => return Err("its swept shape is not resolved".to_owned()),
    };
    if shape
        .get("sections")
        .and_then(Value::as_array)
        .is_some_and(|sections| !sections.is_empty())
    {
        return Err("sweeps through several sections are not mapped yet".to_owned());
    }
    let section = shape.get("section").unwrap_or(&Value::Null);
    let generated = match section.get("kind").and_then(Value::as_str) {
        Some("profile") => false,
        Some("generated") => true,
        _ => return Err("its sweep section is not resolved".to_owned()),
    };
    if definition.get("path_tangent").and_then(Value::as_bool) == Some(true) {
        return Err(
            "sweeps that extend the path through tangent-connected edges are not mapped yet"
                .to_owned(),
        );
    }
    if definition.get("linearize").and_then(Value::as_bool) == Some(true) {
        return Err(
            "sweeps that simplify linear edges and planar faces are not mapped yet".to_owned(),
        );
    }
    // A section the source states by size alone is drawn once the path places it.
    let drawn = if generated {
        None
    } else {
        let (sketch_id, mut profiles) = profile(section.get("value"), ctx)?;
        if !surface {
            let reference = section.get("value").map(super::profile::planar);
            super::profile::keep_holes(reference, &sketch_id, &mut profiles, ctx);
        }
        let sketch = ctx
            .sketches
            .get(&sketch_id)
            .ok_or("its sketch is not an earlier mapped sketch")?
            .feature;
        Some((sketch, profiles))
    };

    let topological =
        definition.pointer("/path/kind").and_then(Value::as_str) == Some("historical_edges");
    if generated && topological {
        return Err(
            "a circular section along input edges is not mapped yet; draw the path in a sketch"
                .to_owned(),
        );
    }
    // Edges that a construction curve's picks state become a 3D sketch of their own, and so do
    // curves picked in several sketches, unless SolidCraft's own path across sketches holds them.
    let joined = redrawn(definition)
        .then(|| mixed_path(definition.pointer("/path/value"), ctx))
        .transpose()?;
    let wire_edges: Option<&[Value]> =
        if definition.pointer("/path/kind").and_then(Value::as_str) == Some("wire_edges") {
            Some(
                definition
                    .pointer("/path/value/edges")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .filter(|edges| !edges.is_empty())
                    .ok_or("its path is malformed")?,
            )
        } else {
            joined.as_deref()
        };
    let (path_sketch, path, edges) = if topological {
        if !crate::VersionGate::TopologicalEdges.supported(ctx.target_version) {
            return Err("sweep paths of input edges need SolidCraft 0.44 or newer; choose a newer target to keep this feature editable".to_owned());
        }
        let selection = definition.get("path").ok_or("it has no path")?;
        let (inputs, points) = super::blend::historical(feature, selection, ctx)?;
        super::blend::connected(&inputs)?;
        if let Some((sketch, path)) = super::edge_path::sketch(feature, selection, &inputs, ctx)? {
            let path = path.into_iter().map(Value::from).collect();
            (Some(sketch), path, None)
        } else {
            (None, Vec::new(), Some((inputs, points)))
        }
    } else if wire_edges.is_some() {
        (None, Vec::new(), None)
    } else if definition.pointer("/path/kind").and_then(Value::as_str) == Some("sketch_chain") {
        if !crate::VersionGate::CrossSketchPath.supported(ctx.target_version) {
            return Err("sweep paths across several sketches need SolidCraft 0.69 or newer; choose a newer target to keep this feature editable".to_owned());
        }
        let (sketch, path) = chain(definition.pointer("/path/value"), ctx)?;
        (Some(sketch), path, None)
    } else {
        let (sketch, path) = curves(definition.get("path"), ctx, "path")?;
        let path = path.into_iter().map(Value::from).collect();
        (Some(sketch), path, None)
    };
    whole(definition.get("path_extent"), "path")?;
    let placed = generated
        .then(|| {
            let path = definition.get("path").unwrap_or(&Value::Null);
            super::circular_section::place(section, path, wire_edges, ctx)
        })
        .transpose()?;

    let mut extra = Map::new();
    match definition
        .pointer("/orientation/kind")
        .and_then(Value::as_str)
    {
        None | Some("corrected_frenet") => {}
        // Along a path in one plane, keeping the section's angle to the path tangent is the
        // rotation-minimizing sweep.
        Some("follow_path") if planar_path(definition.get("path")) => {}
        Some("follow_path") => {
            return Err(
                "sweeps that follow a path not drawn in one plane sketch are not \
                mapped yet: how the source turns the profile along it is not known"
                    .to_owned(),
            )
        }
        Some("fixed") => {
            extra.insert("orientation".to_owned(), json!("parallel"));
        }
        Some("binormal") => {
            let direction = definition.pointer("/orientation/direction");
            let coordinates = ["x", "y", "z"]
                .map(|axis| number(direction.and_then(|direction| direction.get(axis))));
            let [Some(x), Some(y), Some(z)] = coordinates else {
                return Err("its sweep binormal direction is not resolved".to_owned());
            };
            extra.insert("orientation".to_owned(), json!({"direction": [x, y, z]}));
        }
        Some("auxiliary") => {
            return Err("sweeps oriented by an auxiliary path are not mapped yet".to_owned())
        }
        Some("guide_surface") => {
            return Err("sweeps oriented by guide faces are not mapped yet".to_owned())
        }
        Some(other) => {
            return Err(format!(
                "sweeps oriented by {} are not mapped yet",
                other.replace('_', " ")
            ))
        }
    }
    match definition.get("transition").and_then(Value::as_str) {
        None | Some("transformed") => {}
        Some(transition) => {
            return Err(format!(
                "sweeps with {} corner transitions are not mapped yet",
                transition.trim_end_matches("_corner").replace('_', " ")
            ))
        }
    }
    match definition.get("transformation").and_then(Value::as_str) {
        None | Some("constant") => {}
        Some(transformation) => {
            let law = match transformation {
                "multi_section" => "multiple",
                "s_shape" => "S-shaped",
                "interpolation" => "native smooth",
                other => other,
            };
            return Err(format!(
                "sweeps with {law} section interpolation are not mapped yet"
            ));
        }
    }
    if number(definition.get("taper")).is_some_and(|taper| taper != 0.0) {
        return Err("tapered sweeps are not mapped yet".to_owned());
    }
    if let Some(scale) = number(definition.get("scale")).filter(|scale| *scale != 1.0) {
        if !(0.01..=100.0).contains(&scale) {
            return Err("sweep end scales outside 0.01 to 100 are not mapped yet".to_owned());
        }
        extra.insert("scale".to_owned(), json!(scale.to_string()));
    }
    if let Some(twist) = number(definition.get("twist")).filter(|twist| *twist != 0.0) {
        if twist.abs() > 4.0 * std::f64::consts::TAU {
            return Err("sweep twists beyond four turns are not mapped yet".to_owned());
        }
        extra.insert(
            "twist".to_owned(),
            json!(format!("{} deg", twist.to_degrees())),
        );
    }
    if let Some(rail) = definition.get("guide_rail").filter(|rail| !rail.is_null()) {
        if ["orientation", "twist", "scale"]
            .iter()
            .any(|key| extra.contains_key(*key))
        {
            return Err(
                "sweeps combining a guide rail with orientation, twist, or scale are not mapped yet"
                    .to_owned(),
            );
        }
        let (rail_sketch, rail_curves) = curves(rail.get("path"), ctx, "guide rail")?;
        whole(rail.get("extent"), "guide rail")?;
        extra.insert(
            "rails".to_owned(),
            json!([{"sketch": rail_sketch, "curves": rail_curves}]),
        );
    }
    let operation = if surface {
        "new_body"
    } else {
        first_body(operation(shape.get("op"))?, ctx)
    };
    if let Some(selection) = definition.get("targets") {
        if surface {
            return Err("its surface sweep targets are not supported yet".into());
        }
        if ctx.target_version < crate::SolidCraftVersion::V0_60_0 {
            return Err("its sweep targets need SolidCraft 0.60 or newer; choose a newer target to keep this feature editable".into());
        }
        extra.insert(
            "targets".into(),
            json!(
                super::targets::names(feature, selection, ctx).map_err(|reason| {
                    format!("its sweep target bodies could not be mapped: {reason}")
                })?
            ),
        );
    }
    let body_names = body_names(feature, ctx, operation);
    let (sketch, profiles) = match (drawn, placed) {
        (Some(drawn), _) => drawn,
        (None, Some(section)) => section.draw(feature, ctx)?,
        (None, None) => return Err("its sweep section is not resolved".to_owned()),
    };

    ctx.topological_replay_required |= topological;
    let (path_sketch, path) = match wire_edges {
        Some(wire_edges) => {
            let sketch = ctx.id();
            let (feature, wires) = super::spatial::path_sketch(sketch, wire_edges)?;
            ctx.extra.push(feature);
            (Some(sketch), wires.into_iter().map(Value::from).collect())
        }
        None => (path_sketch, path),
    };
    // Unread source options or an unstated body form: only a matching replay proves the sweep.
    ctx.native_loft_replay_required |= definition.get("native_option_names").is_some()
        || definition.get("unstated_body").is_some();
    let id = ctx.id();
    ctx.builds = true;
    let mut out = plain(
        id,
        &name(feature)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Sweep{id}")),
        sketch,
        profiles,
        operation,
    );
    if let Some(fields) = out.as_object_mut() {
        if surface {
            fields.insert("type".to_owned(), json!("surface_sweep"));
        }
        if let Some((inputs, points)) = edges {
            // Body-edge paths leave the sketch-path fields empty in the saved feature.
            fields.insert("path_sketch".to_owned(), json!(0));
            fields.insert("path".to_owned(), json!([]));
            fields.insert("path_edges".to_owned(), json!(points));
            ctx.blends.push(super::blend::Pending {
                feature: 0,
                outcome: 0,
                subject: String::new(),
                edges: inputs,
                named_edges: Vec::new(),
                carriers: Vec::new(),
                angle_chamfer: false,
                offset_chamfer: false,
                curvature: false,
                square_faces: false,
                unequal: None,
                face: None,
                extra: None,
                trimmed: false,
                path: true,
                chain: false,
            });
        } else {
            fields.insert("path_sketch".to_owned(), json!(path_sketch));
            fields.insert("path".to_owned(), json!(path));
        }
        if surface {
            fields.remove("operation");
        }
        fields.extend(extra);
        if let Some(names) = body_names {
            fields.insert("body_names".to_owned(), json!(names));
        }
    }
    Ok(out)
}

/// The most curves a path across several sketches is put in order from.
const MAX_CHAIN: usize = 256;

/// How far apart two curve ends may be and still meet: SolidCraft's joint tolerance for a path
/// of planar sketch curves (mm).
const JOINT: f64 = 1e-5;

/// The path sketch and the path entries of curves from several planar sketches, in chain order.
/// SolidCraft stores no direction per entry: it takes each from the shared end points, so the
/// curves must be proven to meet as one open chain.
fn chain(entries: Option<&Value>, ctx: &Context) -> Result<(u64, Vec<Value>), String> {
    let malformed = || "its path is malformed".to_owned();
    let entries = entries
        .and_then(Value::as_array)
        .filter(|entries| !entries.is_empty())
        .ok_or_else(malformed)?;
    if entries.len() > MAX_CHAIN {
        return Err("its path has more curves than are put in order".to_owned());
    }
    let mut links = Vec::with_capacity(entries.len());
    for entry in entries {
        let text = |key| entry.get(key).and_then(Value::as_str);
        let mapped = ctx
            .sketches
            .get(text("sketch").ok_or_else(malformed)?)
            .ok_or("its path sketch is not an earlier mapped sketch")?;
        let curve = text("curve")
            .and_then(|id| mapped.curve(id))
            .ok_or("its path uses a curve the sketch does not carry")?;
        let end = |index: Option<usize>| {
            index
                .and_then(|index| mapped.points.get(index))
                .map(|(_, point)| mapped.world(*point))
                .ok_or("its path across several sketches has a curve without two end points")
        };
        links.push((
            mapped.feature,
            curve.ids(),
            [end(curve.start)?, end(curve.end)?],
        ));
    }
    let order = order(&links.iter().map(|link| link.2).collect::<Vec<_>>())
        .ok_or("its path curves in several sketches do not meet end to end as one open chain")?;
    let mut links: Vec<_> = links.into_iter().map(Some).collect();
    let mut sketch = None;
    let mut path = Vec::new();
    for index in order {
        let (feature, ids, _) = links
            .get_mut(index)
            .and_then(Option::take)
            .ok_or_else(malformed)?;
        let first = *sketch.get_or_insert(feature);
        path.extend(ids.into_iter().map(|curve| {
            if feature == first {
                Value::from(curve)
            } else {
                json!({"sketch": feature, "curve": curve})
            }
        }));
    }
    Ok((sketch.ok_or_else(malformed)?, path))
}

/// How far apart (mm) the ends of two curves of a 3D sketch may be and still meet, as
/// SolidCraft joins the curves of such a path.
const SPATIAL_JOINT: f64 = 1e-3;

/// Whether two points are within `tolerance` of each other.
fn meet(a: &V3, b: &V3, tolerance: f64) -> bool {
    let along = minus(*a, *b);
    super::sketch::dot(along, along).sqrt() <= tolerance
}

/// Whether the path of this sweep joins curves of several sketches and is drawn in a 3D sketch
/// of its own. SolidCraft's path across sketches takes planar curves only, and only a solid
/// sweep has one; a circular section is placed on the curves as they are drawn.
fn redrawn(definition: &Value) -> bool {
    let kind = |path: &str| definition.pointer(path).and_then(Value::as_str);
    match kind("/path/kind") {
        Some("mixed_chain") => true,
        Some("sketch_chain") => {
            kind("/shape/kind") == Some("surface")
                || kind("/shape/section/kind") == Some("generated")
        }
        _ => false,
    }
}

/// The report's note on a sweep whose path is [`redrawn`].
pub(super) fn path_note(definition: &Value) -> Option<&'static str> {
    redrawn(definition).then_some(
        "its path joins curves of several sketches, so it is drawn at the solved positions in a \
         3D sketch of its own; it does not follow changes to those sketches",
    )
}

/// The curves of a path picked in several sketches, 3D or planar, as 3D sketch geometry in
/// chain order, from the free end of the curve picked first that has one.
fn mixed_path(entries: Option<&Value>, ctx: &Context) -> Result<Vec<Value>, String> {
    let malformed = || "its path is malformed".to_owned();
    let entries = entries
        .and_then(Value::as_array)
        .filter(|entries| !entries.is_empty())
        .ok_or_else(malformed)?;
    if entries.len() > MAX_CHAIN {
        return Err("its path has more curves than are put in order".to_owned());
    }
    let mut curves = Vec::with_capacity(entries.len());
    let mut ends = Vec::with_capacity(entries.len());
    for entry in entries {
        let text = |key| entry.get(key).and_then(Value::as_str);
        let (sketch, curve) = text("sketch").zip(text("curve")).ok_or_else(malformed)?;
        let geometry = if entry.get("spatial").and_then(Value::as_bool) == Some(true) {
            ctx.spatial
                .get(sketch)
                .ok_or("its path sketch is not an earlier mapped 3D sketch")?
                .wires
                .get(curve)
                .ok_or("its path uses a curve the 3D sketch does not carry")?;
            ctx.row("spatial_sketch_entities", curve)
                .and_then(|row| row.get("geometry"))
                .cloned()
                .ok_or("its path uses a missing 3D sketch curve")?
        } else {
            lifted(sketch, curve, ctx)?
        };
        let [start, end] = super::spatial::ends(&geometry)?
            .ok_or("its path joins a closed curve to other curves")?;
        ends.push([start.at, end.at]);
        curves.push(Some(geometry));
    }
    let order = order_within(&ends, SPATIAL_JOINT, false)
        .ok_or("its path curves in several sketches do not meet end to end as one open chain")?;
    order
        .into_iter()
        .map(|index| {
            curves
                .get_mut(index)
                .and_then(Option::take)
                .ok_or_else(malformed)
        })
        .collect()
}

/// The curve `curve` of the planar sketch `sketch` as 3D sketch geometry in model space. The
/// mapped sketch can use other axes for the same plane, so the curve is turned by the axes the
/// source states. Its ends must be those of the curve the mapped sketch holds.
fn lifted(sketch: &str, curve: &str, ctx: &Context) -> Result<Value, String> {
    let mapped = ctx
        .sketches
        .get(sketch)
        .ok_or("its path sketch is not an earlier mapped sketch")?;
    let drawn = mapped
        .curve(curve)
        .ok_or("its path uses a curve the sketch does not carry")?;
    let geometry = ctx
        .row("sketch_entities", curve)
        .and_then(|row| row.get("geometry"))
        .ok_or("its path uses a curve the sketch does not carry")?;
    let at = |index: Option<usize>| {
        index
            .and_then(|index| mapped.points.get(index))
            .map(|(_, point)| mapped.world(*point))
    };
    let (start, end) = at(drawn.start)
        .zip(at(drawn.end))
        .ok_or("its path across several sketches has a curve without two end points")?;
    let xyz = |[x, y, z]: V3| json!({"x": x, "y": y, "z": z});
    let malformed = || "its path uses a malformed sketch curve".to_owned();
    let field = |key: &str| number(geometry.get(key)).ok_or_else(malformed);
    let [normal, x_dir, y_dir] = ctx
        .row("sketches", sketch)
        .and_then(super::sketch::source_axes)
        .ok_or("a flat curve of its path is in a sketch whose plane is not stated")?;
    let place = |point: Option<&Value>| {
        let [u, v] = p2(point).ok_or_else(malformed)?;
        Ok::<_, String>(along(along(mapped.origin, u, x_dir), v, y_dir))
    };
    let out = match geometry.get("kind").and_then(Value::as_str) {
        Some("line") => json!({"kind": "line", "start": xyz(start), "end": xyz(end)}),
        Some("arc") => {
            let center = at(drawn.center).ok_or_else(malformed)?;
            let spoke = minus(start, center);
            json!({"kind": "arc", "center": xyz(center), "normal": xyz(normal),
                "reference_direction": xyz(unit(spoke).ok_or_else(malformed)?),
                "radius": super::sketch::dot(spoke, spoke).sqrt(), "start_angle": 0.0,
                "end_angle": field("end_angle")? - field("start_angle")?})
        }
        Some("ellipse") => {
            let (sin, cos) = field("major_angle")?.sin_cos();
            let axis = along(x_dir.map(|v| v * cos), sin, y_dir);
            let bound = |index: usize| {
                number(geometry.get("bounds").and_then(|bounds| bounds.get(index)))
                    .ok_or_else(malformed)
            };
            json!({"kind": "ellipse", "center": xyz(place(geometry.get("center"))?),
                "normal": xyz(normal), "major_direction": xyz(axis),
                "major_radius": field("major_radius")?, "minor_radius": field("minor_radius")?,
                "start_angle": bound(0)?, "end_angle": bound(1)?})
        }
        Some("nurbs") => {
            let mut spline = geometry.get("curve").cloned().ok_or_else(malformed)?;
            let rational =
                spline.pointer("/poles/kind").and_then(Value::as_str) == Some("rational");
            let poles = spline
                .pointer_mut("/poles/points")
                .and_then(Value::as_array_mut)
                .ok_or_else(malformed)?;
            for pole in poles {
                let point = if rational {
                    pole.get_mut("point").ok_or_else(malformed)?
                } else {
                    pole
                };
                *point = xyz(place(Some(&*point))?);
            }
            json!({"kind": "nurbs", "curve": spline})
        }
        other => {
            return Err(format!(
                "a path drawn in one 3D sketch from several sketches cannot hold a flat {} curve yet",
                other.unwrap_or("unknown").replace('_', " ")
            ))
        }
    };
    let placed = super::spatial::ends(&out)?.is_some_and(|[a, b]| {
        meet(&a.at, &start, JOINT) && meet(&b.at, &end, JOINT)
    });
    if !placed {
        return Err(
            "a flat curve of its path could not be placed in one 3D sketch with the others".to_owned(),
        );
    }
    Ok(out)
}

/// The order in which curves with these end points form one open chain without a branch, from
/// the free end of the first listed curve that has one; `None` when they form no such chain.
fn order(ends: &[[V3; 2]]) -> Option<Vec<usize>> {
    order_within(ends, JOINT, false)
}

/// [`order`], for ends that meet within `tolerance`. With `ring`, curves that form one closed
/// ring are ordered too, from the first listed.
fn order_within(ends: &[[V3; 2]], tolerance: f64, ring: bool) -> Option<Vec<usize>> {
    let meet = |a: &V3, b: &V3| meet(a, b, tolerance);
    // The curve ends that meet each curve end.
    let mut joined = Vec::with_capacity(ends.len());
    for (index, curve) in ends.iter().enumerate() {
        let [start, end] = curve;
        if meet(start, end) {
            return None;
        }
        let mut both = [None, None];
        for (slot, point) in both.iter_mut().zip(curve) {
            for (other, points) in ends.iter().enumerate() {
                for (side, at) in points.iter().enumerate() {
                    if other != index && meet(point, at) && slot.replace((other, side)).is_some() {
                        return None;
                    }
                }
            }
        }
        joined.push(both);
    }
    let free = joined.iter().enumerate().find_map(|(index, both)| {
        let side = both.iter().position(Option::is_none)?;
        Some((index, side))
    });
    let closed = free.is_none();
    let (mut curve, mut side) = free.or_else(|| (ring && !ends.is_empty()).then_some((0, 0)))?;
    let mut order = vec![curve];
    // Enter each curve at one end and leave it at the other.
    while let Some((next, entered)) = *joined.get(curve)?.get(usize::from(side == 0))? {
        if closed && next == 0 {
            break;
        }
        if order.len() >= ends.len() {
            return None;
        }
        order.push(next);
        (curve, side) = (next, entered);
    }
    (order.len() == ends.len()).then_some(order)
}

/// Whether a path is curves of one plane sketch.
fn planar_path(path: Option<&Value>) -> bool {
    matches!(
        path.and_then(|path| path.get("kind"))
            .and_then(Value::as_str),
        Some("sketch" | "sketch_curves")
    )
}

/// The SolidCraft sketch feature and curve ids a path of sketch curves uses; `what` names it
/// in the reason when it cannot be mapped.
pub(super) fn curves(
    path: Option<&Value>,
    ctx: &Context,
    what: &str,
) -> Result<(u64, Vec<String>), String> {
    let path = path.ok_or_else(|| format!("it has no {what}"))?;
    // A whole sketch with one non-construction curve has an unambiguous path. For
    // several curves, the sketch's entity table does not establish traversal order.
    if path.get("kind").and_then(Value::as_str) == Some("sketch") {
        let sketch = path
            .get("value")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("its {what} sketch is not resolved"))?;
        let mapped = ctx
            .sketches
            .get(sketch)
            .ok_or_else(|| format!("its {what} sketch is not an earlier mapped sketch"))?;
        let curve = mapped
            .curve(only_curve(sketch, ctx, what)?)
            .ok_or_else(|| format!("its {what} uses a curve the sketch does not carry"))?;
        return Ok((mapped.feature, curve.ids()));
    }
    match path.get("kind").and_then(Value::as_str) {
        Some("sketch_curves") => {}
        Some("spatial_sketch_curves") => return spatial_curves(path.get("value"), ctx, what),
        Some("spatial_sketch_selection") => {
            return Err(format!(
                "a {what} in a 3D sketch given by native selection records is not mapped yet"
            ))
        }
        Some("unresolved") => return Err(format!("its {what} is not resolved")),
        Some("native") => {
            return Err(format!(
                "a {what} given by a native reference is not mapped yet"
            ))
        }
        Some("edges" | "historical_edges") => {
            return Err(format!("a {what} of topological edges is not mapped yet"))
        }
        Some("curves") => {
            return Err(format!(
                "a {what} of geometric curves outside a sketch is not mapped yet"
            ))
        }
        _ => return Err(format!("its {what} is not a set of sketch curves")),
    }
    let value = path.get("value").unwrap_or(&Value::Null);
    let sketch = value
        .get("sketch")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("its {what} is malformed"))?;
    let mapped = ctx
        .sketches
        .get(sketch)
        .ok_or_else(|| format!("its {what} sketch is not an earlier mapped sketch"))?;
    let ids = value
        .get("curves")
        .and_then(Value::as_array)
        .filter(|curves| !curves.is_empty())
        .ok_or_else(|| format!("its {what} is malformed"))?
        .iter()
        .map(|entity| {
            entity
                .as_str()
                .and_then(|entity| mapped.curve(entity))
                .map(|curve| curve.ids())
                .ok_or_else(|| format!("its {what} uses a curve the sketch does not carry"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((mapped.feature, ids.into_iter().flatten().collect()))
}

/// The one curve of a sketch picked whole as a path, by its source id.
pub(super) fn only_curve<'a>(
    sketch: &str,
    ctx: &'a Context,
    what: &str,
) -> Result<&'a str, String> {
    let mut entities = ctx.arena("sketch_entities").iter().filter(|entity| {
        entity.get("sketch").and_then(Value::as_str) == Some(sketch)
            && entity.get("construction").and_then(Value::as_bool) != Some(true)
            && entity.pointer("/geometry/kind").and_then(Value::as_str) != Some("point")
    });
    let entity = entities
        .next()
        .ok_or_else(|| format!("its {what} sketch has no path curves"))?;
    if entities.next().is_some() {
        return Err(format!(
            "a whole-sketch {what} with several curves has no resolved traversal order"
        ));
    }
    entity
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("its {what} uses a curve the sketch does not carry"))
}

/// The SolidCraft sketch feature and wire ids of curves picked in a 3D sketch.
fn spatial_curves(
    value: Option<&Value>,
    ctx: &Context,
    what: &str,
) -> Result<(u64, Vec<String>), String> {
    let value = value.unwrap_or(&Value::Null);
    let sketch = value
        .get("sketch")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("its {what} is malformed"))?;
    let mapped = ctx
        .spatial
        .get(sketch)
        .ok_or_else(|| format!("its {what} sketch is not an earlier mapped 3D sketch"))?;
    let selected = value
        .get("curves")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("its {what} is malformed"))?;
    let unstated = ctx
        .row("spatial_sketches", sketch)
        .and_then(|row| row.get("construction_stated"))
        .and_then(Value::as_bool)
        == Some(false);
    let mut rows = Vec::new();
    for entity in selected {
        let row = entity
            .as_str()
            .and_then(|id| ctx.row("spatial_sketch_entities", id))
            .ok_or_else(|| format!("its {what} uses a missing 3D sketch curve"))?;
        rows.push(row);
    }
    if unstated {
        unstated_chain(&rows, what)?;
    }
    if selected.is_empty() {
        return Err(format!("its {what} is malformed"));
    }
    let picked: Vec<&Value> = match traversal(&rows, what)? {
        Some(order) => order
            .into_iter()
            .filter_map(|index| selected.get(index))
            .collect(),
        None => selected.iter().collect(),
    };
    let mut ids = Vec::new();
    for entity in picked {
        let wires = entity
            .as_str()
            .and_then(|entity| mapped.wires.get(entity))
            .ok_or_else(|| format!("its {what} uses a curve the 3D sketch does not carry"))?;
        ids.extend(wires.iter().cloned());
    }
    Ok((mapped.feature, ids))
}

/// The order that walks picked 3D sketch curves end to end, when the order they are picked in
/// does not; `None` when it does, or when a curve does not state two ends. SolidCraft follows
/// the curves in the order written.
fn traversal(rows: &[&Value], what: &str) -> Result<Option<Vec<usize>>, String> {
    if rows.len() < 2 {
        return Ok(None);
    }
    let mut ends: Vec<[V3; 2]> = Vec::with_capacity(rows.len());
    for row in rows {
        let two = row
            .get("geometry")
            .and_then(|geometry| super::spatial::ends(geometry).ok().flatten());
        let Some([start, end]) = two else {
            return Ok(None);
        };
        ends.push([start.at, end.at]);
    }
    let walks = |leave: usize| {
        let mut at = ends.first().and_then(|first| first.get(leave));
        for [start, end] in ends.iter().skip(1) {
            at = match at {
                Some(from) if meet(from, start, SPATIAL_JOINT) => Some(end),
                Some(from) if meet(from, end, SPATIAL_JOINT) => Some(start),
                _ => return false,
            };
        }
        at.is_some()
    };
    if walks(1) || walks(0) {
        return Ok(None);
    }
    (ends.len() <= MAX_CHAIN)
        .then(|| order_within(&ends, SPATIAL_JOINT, true))
        .flatten()
        .map(Some)
        .ok_or_else(|| format!("its {what} is not one open chain of curves"))
}

/// Without construction provenance, never choose a branch or omit extra curves.
/// Multi-curve carriers other than lines need a proven traversal before admission.
fn unstated_chain(rows: &[&Value], what: &str) -> Result<(), String> {
    if rows.len() <= 1 {
        return Ok(());
    }
    let reason =
        || format!("its {what} is not proven to be one chain with construction geometry unstated");
    if rows.len() > 2048 {
        return Err(reason());
    }
    let mut ends = Vec::new();
    for row in rows {
        let geometry = row.get("geometry").ok_or_else(reason)?;
        if geometry.get("kind").and_then(Value::as_str) != Some("line") {
            return Err(reason());
        }
        let a = geometry.get("start").ok_or_else(reason)?;
        let b = geometry.get("end").ok_or_else(reason)?;
        if a == b {
            return Err(reason());
        }
        if ends
            .iter()
            .any(|(x, y)| (x == &a && y == &b) || (x == &b && y == &a))
        {
            return Err(reason());
        }
        ends.push((a, b));
    }
    // Exact solved endpoints only; no snapping or inferred traversal.
    for (a, b) in &ends {
        for point in [a, b] {
            if ends
                .iter()
                .filter(|(x, y)| x == point || y == point)
                .count()
                > 2
            {
                return Err(reason());
            }
        }
    }
    for reverse in [false, true] {
        let Some((a, b)) = ends.first() else {
            return Err(reason());
        };
        let mut previous = if reverse { a } else { b };
        let mut connected = true;
        for (a, b) in ends.iter().skip(1) {
            if previous == a {
                previous = b;
            } else if previous == b {
                previous = a;
            } else {
                connected = false;
                break;
            }
        }
        if connected {
            return Ok(());
        }
    }
    Err(reason())
}

/// Refuses an extent that is not the whole of a path or rail.
fn whole(extent: Option<&Value>, what: &str) -> Result<(), String> {
    let Some(extent) = extent.filter(|extent| !extent.is_null()) else {
        return Ok(());
    };
    let along = number(extent.get("along_fraction")).unwrap_or(1.0);
    let against = number(extent.get("against_fraction")).unwrap_or(0.0);
    if (along - 1.0).abs() > WHOLE || against.abs() > WHOLE {
        return Err(format!(
            "sweeps along part of their {what} are not mapped yet"
        ));
    }
    Ok(())
}

/// Common saved form for a whole-profile sweep.
pub(super) fn plain(id: u64, name: &str, sketch: u64, profiles: Value, operation: &str) -> Value {
    json!({"id":id,"name":name,"type":"sweep","suppressed":false,
        "sketch":sketch,"profiles":profiles,"operation":operation})
}

#[cfg(test)]
mod construction_tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    #[test]
    fn construction_curve_edges_become_a_3d_sketch_of_their_own() {
        let point = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
        let edges = [
            json!({"kind":"line","start":point(0.0,0.0,0.0),"end":point(10.0,0.0,0.0)}),
            json!({"kind":"arc","center":point(10.0,0.0,5.0),"normal":point(0.0,-1.0,0.0),
                "reference_direction":point(0.0,0.0,-1.0),"radius":5.0,
                "start_angle":0.0,"end_angle":std::f64::consts::FRAC_PI_2}),
        ];
        let (sketch, wires) = super::super::spatial::path_sketch(7, &edges).unwrap();
        assert_eq!(sketch["id"], 7);
        assert_eq!(sketch["type"], "sketch");
        assert_eq!(sketch["sketch"]["view"]["three_d"], true);
        assert_eq!(wires, ["w1", "w2"]);
        assert!(sketch["sketch"]["wires"][1]["arc"].is_object());
        let spline = [json!({"kind":"native","native_kind":"x"})];
        assert!(super::super::spatial::path_sketch(8, &spline).is_err());
    }

    #[test]
    fn spatial_unknown_extra_curves_cannot_choose_a_path() {
        let line = |a, b| json!({"geometry":{"kind":"line","start":a,"end":b}});
        let a = line(0, 1);
        let b = line(1, 2);
        let branch = line(1, 3);
        let extra = line(4, 5);
        assert!(unstated_chain(&[&a], "path").is_ok());
        assert!(unstated_chain(&[&a, &b], "path").is_ok());
        for rows in [vec![&a, &b, &branch], vec![&a, &b, &extra], vec![&a, &a]] {
            assert!(unstated_chain(&rows, "path")
                .unwrap_err()
                .contains("one chain"));
            assert!(unstated_chain(&rows, "guide rail").is_err());
        }
    }

    #[test]
    fn curves_of_several_sketches_order_only_as_one_open_chain() {
        let p = |x: f64, z: f64| [x, 0.0, z];
        let (a, b, c) = (p(0.0, 0.0), p(1.0, 0.0), p(1.0, 1.0));
        assert_eq!(order(&[[a, b], [b, c]]), Some(vec![0, 1]));
        // Directions are free; the chain starts at the free end of the curve picked first.
        assert_eq!(order(&[[c, b], [b, a]]), Some(vec![0, 1]));
        let d = p(2.0, 1.0);
        assert_eq!(order(&[[b, c], [a, b], [c, d]]), Some(vec![1, 0, 2]));
        // A gap, a ring, a branch and a closed curve are no open chain.
        assert_eq!(order(&[[a, b], [c, d]]), None);
        assert_eq!(order(&[[a, b], [b, c], [c, a]]), None);
        assert_eq!(order(&[[a, b], [b, c], [b, d]]), None);
        assert_eq!(order(&[[a, b], [b, b]]), None);
        // One chain beside a ring is not one chain.
        let (e, f, g) = (p(5.0, 0.0), p(6.0, 0.0), p(6.0, 1.0));
        assert_eq!(order(&[[a, b], [e, f], [f, g], [g, e]]), None);
    }

    #[test]
    fn a_ring_is_ordered_only_where_a_ring_is_allowed() {
        let (a, b, c) = ([0.0; 3], [5.0, 0.0, 0.0], [5.0, 5.0, 0.0]);
        let ring = [[a, b], [c, a], [b, c]];
        assert_eq!(order_within(&ring, 1e-3, false), None);
        assert_eq!(order_within(&ring, 1e-3, true), Some(vec![0, 2, 1]));
        // A chain beside a ring stays refused.
        let far = [[9.0; 3], [8.0; 3]];
        let with_extra = [ring[0], ring[1], ring[2], far];
        assert_eq!(order_within(&with_extra, 1e-3, true), None);
    }

    #[test]
    fn picked_3d_curves_are_put_in_traversal_order() {
        let xyz = |p: V3| json!({"x": p[0], "y": p[1], "z": p[2]});
        let line = |a: V3, b: V3| json!({"geometry": {"kind": "line", "start": xyz(a), "end": xyz(b)}});
        let (a, b, c, d) = ([0.0; 3], [5.0, 0.0, 0.0], [5.0, 5.0, 0.0], [5.0, 5.0, 5.0]);
        let (ab, cb, cd) = (line(a, b), line(c, b), line(c, d));
        // Already end to end, whichever way each curve runs.
        assert_eq!(traversal(&[&ab, &cb, &cd], "path"), Ok(None));
        assert_eq!(traversal(&[&cd, &cb, &ab], "path"), Ok(None));
        assert_eq!(traversal(&[&ab, &cd, &cb], "path"), Ok(Some(vec![0, 2, 1])));
        assert!(traversal(&[&ab, &cd], "path")
            .unwrap_err()
            .contains("not one open chain"));
        // A curve that states no ends leaves the picked order.
        let unread = json!({"geometry": {"kind": "native", "native_kind": "x"}});
        assert_eq!(traversal(&[&ab, &unread], "path"), Ok(None));
    }

    /// A flat sketch in the plane Y = 0 with one curve from (0, 0, 0) to (10, 0, 0) or, for the
    /// arc, to (10, 0, 10), and a 3D sketch with a line and a curve that go on from there.
    fn mixed(flat: Value, corner: V3) -> Value {
        let xyz = |p: V3| json!({"x": p[0], "y": p[1], "z": p[2]});
        let next = [corner[0], corner[1] + 7.0, corner[2]];
        json!({
            "sketches": [{"id": "flat", "placement": {"kind": "resolved", "frame": {
                "origin": xyz([0.0; 3]), "normal": xyz([0.0, -1.0, 0.0]),
                "u_axis": xyz([1.0, 0.0, 0.0])}}}],
            "sketch_entities": [{"id": "e1", "sketch": "flat", "geometry": flat}],
            "spatial_sketches": [{"id": "space"}],
            "spatial_sketch_entities": [
                {"id": "s1", "sketch": "space", "geometry":
                    {"kind": "line", "start": xyz(next), "end": xyz(corner)}},
                {"id": "s2", "sketch": "space", "geometry":
                    {"kind": "line", "start": xyz(next), "end": xyz([20.0, 20.0, 20.0])}}
            ]})
    }

    fn mixed_context(source: &Value, end: [f64; 2], kind: &'static str) -> Context<'_> {
        use super::super::sketch::{Curve, Mapped, Shape};
        let mut ctx = Context::testing(source);
        ctx.sketches.insert(
            "flat".into(),
            Mapped {
                feature: 1,
                normal: [0.0, -1.0, 0.0],
                origin: [0.0; 3],
                x_dir: [1.0, 0.0, 0.0],
                y_dir: [0.0, 0.0, 1.0],
                points: vec![
                    ("p1".into(), [0.0, 0.0]),
                    ("p2".into(), end),
                    ("p3".into(), [0.0, 10.0]),
                ],
                point_displacement: 0.0,
                shapes: std::collections::BTreeMap::from([(
                    "e1".to_owned(),
                    Shape::Curve(Curve {
                        pieces: Vec::new(),
                        index: 0,
                        id: "c1".into(),
                        kind,
                        start: Some(0),
                        end: Some(1),
                        center: Some(2),
                    }),
                )]),
            },
        );
        ctx.spatial.insert(
            "space".into(),
            super::super::spatial::Mapped {
                feature: 2,
                wires: std::collections::BTreeMap::from([
                    ("s1".into(), vec!["w1".into()]),
                    ("s2".into(), vec!["w2".into()]),
                ]),
            },
        );
        ctx
    }

    fn mixed_entries() -> Value {
        json!([{"sketch": "space", "curve": "s2", "spatial": true},
            {"sketch": "flat", "curve": "e1", "spatial": false},
            {"sketch": "space", "curve": "s1", "spatial": true}])
    }

    #[test]
    fn a_path_of_flat_and_3d_curves_is_drawn_whole_in_chain_order() {
        let line = json!({"kind": "line", "start": {"u": 0.0, "v": 0.0},
            "end": {"u": 10.0, "v": 0.0}});
        // A quarter circle about (0, 0, 10) from the origin to (10, 0, 10).
        let quarter = json!({"kind": "arc", "center": {"u": 0.0, "v": 10.0}, "radius": 10.0,
            "start_angle": -std::f64::consts::FRAC_PI_2, "end_angle": 0.0});
        for (flat, end, corner, kind) in [
            (line, [10.0, 0.0], [10.0, 0.0, 0.0], "line"),
            (quarter, [10.0, 10.0], [10.0, 0.0, 10.0], "arc"),
        ] {
            let source = mixed(flat, corner);
            let ctx = mixed_context(&source, end, kind);
            let path = mixed_path(Some(&mixed_entries()), &ctx).unwrap();
            // From the free end of the curve picked first: s2, s1, then the flat curve.
            assert_eq!(path.len(), 3, "{kind}");
            assert_eq!(path[0]["end"]["x"], 20.0, "{kind}");
            assert_eq!(path[1]["end"]["x"], corner[0], "{kind}");
            assert_eq!(path[2]["kind"], kind);
            let [from, to] = super::super::spatial::ends(&path[2]).unwrap().unwrap();
            assert!(meet(&from.at, &[0.0; 3], 1e-9), "{kind}: {from:?}");
            assert!(meet(&to.at, &corner, 1e-9), "{kind}: {to:?}");
            let (sketch, wires) = super::super::spatial::path_sketch(9, &path).unwrap();
            assert_eq!(wires, ["w1", "w2", "w3"]);
            assert_eq!(sketch["sketch"]["view"]["three_d"], true);
        }
    }

    #[test]
    fn a_flat_half_ellipse_keeps_its_side_when_the_mapped_axes_are_turned() {
        // Half an ellipse from the origin to (10, 0, 0) that bulges towards -Z.
        let half = json!({"kind": "ellipse", "center": {"u": 5.0, "v": 0.0}, "major_angle": 0.0,
            "major_radius": 5.0, "minor_radius": 2.0,
            "bounds": [-std::f64::consts::PI, 0.0]});
        let source = mixed(half, [10.0, 0.0, 0.0]);
        let mut ctx = mixed_context(&source, [10.0, 0.0], "ellipse");
        if let Some(flat) = ctx.sketches.get_mut("flat") {
            flat.normal = [0.0, 1.0, 0.0];
            flat.y_dir = [0.0, 0.0, -1.0];
        }
        let path = mixed_path(Some(&mixed_entries()), &ctx).unwrap();
        let (sketch, wires) = super::super::spatial::path_sketch(9, &path).unwrap();
        assert_eq!(wires.len(), 3);
        let points = sketch["sketch"]["wires"][2]["pts"].as_array().unwrap();
        let lowest = points
            .iter()
            .filter_map(|point| point[2].as_f64())
            .fold(0.0, f64::min);
        assert!((lowest + 2.0).abs() < 1e-3, "{lowest}");
    }

    #[test]
    fn only_paths_solidcraft_cannot_join_itself_are_redrawn() {
        let sweep = |path: &str, shape: &str, section: &str| {
            json!({"path": {"kind": path},
                "shape": {"kind": shape, "section": {"kind": section}}})
        };
        for (path, shape, section, expected) in [
            ("sketch_chain", "solid", "profile", false),
            ("sketch_chain", "surface", "profile", true),
            ("sketch_chain", "solid", "generated", true),
            ("mixed_chain", "solid", "profile", true),
            ("sketch_curves", "surface", "profile", false),
        ] {
            let definition = sweep(path, shape, section);
            assert_eq!(redrawn(&definition), expected, "{definition}");
            assert_eq!(path_note(&definition).is_some(), expected);
        }
    }

    #[test]
    fn a_round_section_goes_to_the_free_end_of_a_path_across_flat_sketches() {
        let xyz = |p: V3| json!({"x": p[0], "y": p[1], "z": p[2]});
        let line = |end: [f64; 2]| json!({"kind": "line", "start": {"u": 0.0, "v": 0.0},
            "end": {"u": end[0], "v": end[1]}});
        let mut source = mixed(line([10.0, 0.0]), [10.0, 0.0, 0.0]);
        // A second sketch in the plane X = 0, with a line from the origin to (0, 6, 0).
        source["sketches"] = json!([source["sketches"][0], {"id": "side", "placement":
            {"kind": "resolved", "frame": {"origin": xyz([0.0; 3]),
                "normal": xyz([1.0, 0.0, 0.0]), "u_axis": xyz([0.0, 1.0, 0.0])}}}]);
        source["sketch_entities"] = json!([source["sketch_entities"][0],
            {"id": "e2", "sketch": "side", "geometry": line([6.0, 0.0])}]);
        let mut ctx = mixed_context(&source, [10.0, 0.0], "line");
        let mut side = ctx.sketches["flat"].clone();
        side.feature = 3;
        side.normal = [1.0, 0.0, 0.0];
        side.x_dir = [0.0, 1.0, 0.0];
        side.points[1].1 = [6.0, 0.0];
        let shape = side.shapes.remove("e1").unwrap();
        side.shapes.insert("e2".into(), shape);
        ctx.sketches.insert("side".into(), side);
        let entries = json!([{"sketch": "flat", "curve": "e1"}, {"sketch": "side", "curve": "e2"}]);
        let path = mixed_path(Some(&entries), &ctx).unwrap();
        assert_eq!(path.len(), 2);
        let section = json!({"kind": "generated", "value": {"diameter": 2.0}});
        let placed =
            super::super::circular_section::place(&section, &Value::Null, Some(&path), &ctx);
        assert!(placed.is_ok(), "{placed:?}");
        // Without a joint there is no one path to place it on.
        let far = json!([{"sketch": "flat", "curve": "e1"},
            {"sketch": "space", "curve": "s2", "spatial": true}]);
        assert!(mixed_path(Some(&far), &ctx).is_err());
    }

    #[test]
    fn a_flat_curve_without_a_stated_plane_is_refused() {
        let line = json!({"kind": "line", "start": {"u": 0.0, "v": 0.0},
            "end": {"u": 10.0, "v": 0.0}});
        let mut source = mixed(line, [10.0, 0.0, 0.0]);
        source["sketches"][0]["placement"] = json!({"kind": "unresolved"});
        let ctx = mixed_context(&source, [10.0, 0.0], "line");
        assert!(mixed_path(Some(&mixed_entries()), &ctx)
            .unwrap_err()
            .contains("plane is not stated"));
    }

    #[test]
    fn a_mixed_path_with_a_gap_or_a_moved_plane_is_refused() {
        let line = json!({"kind": "line", "start": {"u": 0.0, "v": 0.0},
            "end": {"u": 10.0, "v": 0.0}});
        let source = mixed(line, [10.0, 1.0, 0.0]);
        let ctx = mixed_context(&source, [10.0, 0.0], "line");
        assert!(mixed_path(Some(&mixed_entries()), &ctx)
            .unwrap_err()
            .contains("do not meet end to end"));
        // A spline whose stated poles do not reach the mapped curve's end.
        let spline = json!({"kind": "nurbs", "curve": {"degree": 1, "knots": [0.0, 0.0, 1.0, 1.0],
            "poles": {"kind": "polynomial",
                "points": [{"u": 0.0, "v": 0.0}, {"u": 9.0, "v": 0.0}]}}});
        let source = mixed(spline, [10.0, 0.0, 0.0]);
        let ctx = mixed_context(&source, [10.0, 0.0], "spline");
        assert!(mixed_path(Some(&mixed_entries()), &ctx)
            .unwrap_err()
            .contains("could not be placed"));
    }

    #[test]
    fn a_path_across_sketches_names_the_sketch_of_each_curve_outside_the_first() {
        use super::super::sketch::{Curve, Mapped, Shape};
        // One line in each of two sketches on perpendicular planes, meeting at (10, 0, 0).
        let sketch = |feature, origin, y_dir, id: &str| Mapped {
            feature,
            normal: [0.0, 0.0, 1.0],
            origin,
            x_dir: [1.0, 0.0, 0.0],
            y_dir,
            points: vec![("p1".into(), [0.0, 0.0]), ("p2".into(), [10.0, 0.0])],
            point_displacement: 0.0,
            shapes: std::collections::BTreeMap::from([(
                id.to_owned(),
                Shape::Curve(Curve {
                    pieces: Vec::new(),
                    index: 0,
                    id: "l1".into(),
                    kind: "line",
                    start: Some(0),
                    end: Some(1),
                    center: None,
                }),
            )]),
        };
        let source = json!({});
        let mut ctx = Context::testing(&source);
        ctx.sketches.insert(
            "a".into(),
            sketch(1, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], "ea"),
        );
        ctx.sketches.insert(
            "b".into(),
            sketch(2, [10.0, 0.0, 0.0], [0.0, 0.0, 1.0], "eb"),
        );
        let entries = json!([{"sketch":"a","curve":"ea"},{"sketch":"b","curve":"eb"}]);
        assert_eq!(
            chain(Some(&entries), &ctx),
            Ok((1, vec![json!("l1"), json!({"sketch":2,"curve":"l1"})]))
        );
        // Moving the second sketch off the shared end leaves a gap.
        ctx.sketches.insert(
            "b".into(),
            sketch(2, [11.0, 0.0, 0.0], [0.0, 0.0, 1.0], "eb"),
        );
        assert!(chain(Some(&entries), &ctx)
            .unwrap_err()
            .contains("do not meet end to end"));
    }

    #[test]
    fn only_a_plane_sketch_path_is_known_to_be_flat() {
        for (kind, planar) in [
            ("sketch", true),
            ("sketch_curves", true),
            ("spatial_sketch_curves", false),
            ("historical_edges", false),
        ] {
            assert_eq!(planar_path(Some(&json!({"kind": kind}))), planar, "{kind}");
        }
        assert!(!planar_path(None));
    }

    #[test]
    fn a_picked_construction_line_still_serves_as_a_path() {
        for construction in [false, true] {
            let source = json!({"spatial_sketches":[{"id":"s"}],
                "spatial_sketch_entities":[{"id":"e","sketch":"s","construction":construction}]});
            let mut ctx = Context::testing(&source);
            ctx.spatial.insert(
                "s".into(),
                super::super::spatial::Mapped {
                    feature: 1,
                    wires: std::collections::BTreeMap::from([("e".into(), vec!["w1".into()])]),
                },
            );
            let selection = json!({"sketch":"s","curves":["e"]});
            let result = spatial_curves(Some(&selection), &ctx, "path");
            assert_eq!(result.unwrap().1, vec!["w1"]);
        }
    }
}
