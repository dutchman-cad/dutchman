//! The steps of the history, in the source's order, and the constraints of its sketches.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use super::super::json::{kind, payload, rows, text, vector};
use super::geometry::{self, field3, number, P3};
use super::{
    bodies, coil, dress, faces, loft, loops, picks, sheet, spatial, threads, Source, Values,
};

/// Every step of the timeline. A step the projection writes no row for is still listed.
pub(super) fn list(source: &Source<'_>, projected: &Value) -> Vec<Value> {
    let plan = source.plan;
    let by_id: BTreeMap<&str, &Value> = rows(projected, "features")
        .filter_map(|row| Some((text(row, "id")?, row)))
        .collect();
    let mut steps = Vec::new();
    for id in &plan.order.members {
        // A sketch the source keeps inside this step comes first, as a step of its own.
        for sketch in plan.owned.get(id).into_iter().flatten() {
            let Some(row) = plan
                .sketch_features
                .get(sketch)
                .and_then(|id| by_id.get(id.as_str()))
            else {
                continue;
            };
            let mut step = from_row(source, row);
            if let Some(fields) = step.as_object_mut() {
                fields.insert("part_of".into(), json!(id));
            }
            steps.push(step);
        }
        match by_id.get(id.as_str()) {
            Some(row) => steps.push(from_row(source, row)),
            None => steps.push(left_out(source, id)),
        }
    }
    steps
}

/// A step the projection leaves out because it changes no shape.
fn left_out(source: &Source<'_>, id: &str) -> Value {
    let feature = source
        .plan
        .features
        .get(id)
        .copied()
        .unwrap_or(&Value::Null);
    let operation = feature
        .pointer("/definition/operation")
        .unwrap_or(&Value::Null);
    let mut step = Map::new();
    step.insert("id".into(), json!(id));
    step.insert("name".into(), json!(text(feature, "name").unwrap_or(id)));
    step.insert(
        "suppressed".into(),
        json!(super::super::suppressed(feature).ok().flatten()),
    );
    step.insert(
        "rolled_back".into(),
        json!(source.plan.order.rolled_back.contains(id)),
    );
    step.insert("operation".into(), no_shape(operation));
    Value::Object(step)
}

fn no_shape(raw: &Value) -> Value {
    json!({"kind": "no_shape", "source_kind": source_kind(raw)})
}

/// What the source or the reader calls an operation, for a message or a log.
fn source_kind(raw: &Value) -> &str {
    match kind(raw) {
        Some("native") => text(payload(raw), "kind").unwrap_or("native"),
        Some("unresolved") => text(payload(raw), "family").unwrap_or("unresolved"),
        Some(kind) => kind,
        None => "unknown",
    }
}

fn from_row(source: &Source<'_>, row: &Value) -> Value {
    let plan = source.plan;
    let id = text(row, "id").unwrap_or_default();
    let raw = plan
        .features
        .get(id)
        .and_then(|feature| feature.pointer("/definition/operation"))
        .unwrap_or(&Value::Null);
    let mut step = Map::new();
    step.insert("id".into(), json!(id));
    step.insert("name".into(), json!(text(row, "name").unwrap_or(id)));
    if let Some(part) = text(row, "product_definition") {
        step.insert("component".into(), json!(part));
    }
    step.insert(
        "suppressed".into(),
        row.get("suppressed").cloned().unwrap_or(Value::Null),
    );
    step.insert(
        "rolled_back".into(),
        json!(
            row.pointer("/source_properties/rolled_back")
                .and_then(Value::as_str)
                == Some("true")
        ),
    );
    let uses: Vec<&str> = rows(row, "dependencies")
        .filter_map(Value::as_str)
        .collect();
    if !uses.is_empty() {
        step.insert("uses".into(), json!(uses));
    }
    let mut bound = BTreeSet::new();
    parameters_of(raw, &mut bound);
    if !bound.is_empty() {
        step.insert("uses_parameters".into(), json!(bound));
    }
    if let Some(bodies) = picks::state_before(source, id).and_then(|state| state.get("bodies")) {
        step.insert("bodies_before".into(), bodies.clone());
    }
    let makes: Vec<&str> = rows(row, "outputs").filter_map(Value::as_str).collect();
    if !makes.is_empty() {
        step.insert("makes".into(), json!(makes));
    }
    let projected = row.pointer("/definition/value").unwrap_or(&Value::Null);
    let mut described = operation(source, id, projected, raw);
    if row
        .pointer("/source_properties/only_body")
        .and_then(Value::as_str)
        == Some("first")
    {
        unstated_join(&mut described);
    }
    step.insert("operation".into(), described);
    Value::Object(step)
}

/// The file doesn't state which body this step joins. The row starts a new one, which only the
/// finished shape can confirm, so it is not handed over as stated.
fn unstated_join(operation: &mut Value) {
    let first = if operation.get("sweeps").is_some() {
        "/sweeps/0/effect"
    } else {
        "/effect"
    };
    if let Some(effect) = operation.pointer_mut(first) {
        if text(effect, "result") == Some("new_body") {
            *effect = json!({"result": "not_stated", "bodies": {"stated": "no"}});
        }
    }
}

/// The parameters an operation's sizes are bound to.
fn parameters_of<'a>(value: &'a Value, found: &mut BTreeSet<&'a str>) {
    match value {
        Value::Array(list) => list.iter().for_each(|item| parameters_of(item, found)),
        Value::Object(fields) => {
            if matches!(kind(value), Some("parameter" | "negated")) {
                found.extend(payload(value).as_str());
            }
            fields.values().for_each(|item| parameters_of(item, found));
        }
        _ => {}
    }
}

fn unread(raw: &Value, reason: &str) -> Value {
    json!({"kind": "unread", "source_kind": source_kind(raw), "reason": reason})
}

fn operation(source: &Source<'_>, id: &str, row: &Value, raw: &Value) -> Value {
    let value = payload(row);
    let described = match kind(row) {
        Some("sketch") => value
            .pointer("/sketch/sketch")
            .map(|sketch| json!({"kind": "sketch", "sketch": sketch}))
            .ok_or_else(|| "its sketch is not resolved".to_owned()),
        Some("spatial_sketch") => spatial::step(source, value),
        // A reader of the plain `extrude` or `revolve` would build the first sketch only.
        Some("extrude" | "revolve") if value.get("additional_sweeps").is_some() => {
            sweeps_together(source, id, row, raw)
        }
        // A wall about the profile is its own kind: a reader of the plain `extrude` or `revolve`
        // would build a solid.
        Some("extrude") if dress::is_thin(raw) => dress::thin_extrude(source, id, value, raw),
        _ if dress::is_thin(raw) && kind(raw) == Some("revolve") => {
            dress::thin_revolve(source, id, raw)
        }
        Some("extrude") => extrude(source, id, value, raw),
        Some("revolve") => revolve(source, id, value, raw),
        Some("draft") => dress::draft(source, id, value, raw),
        // Read from the design, not from the row: a pick that finds no stored edge is handed
        // over with what is known about it, where the row would refuse the whole step.
        _ if matches!(kind(raw), Some("fillet" | "chamfer")) => blend(source, id, raw),
        // The design states a removal of bodies, but the projection has no row for it.
        _ if kind(raw) == Some("delete_bodies") => bodies::delete_bodies(source, id, raw),
        _ if matches!(
            kind(raw),
            Some("move_faces" | "offset" | "delete_faces" | "replace_faces")
        ) =>
        {
            faces::step(source, id, raw)
        }
        // A sheet's corner break is projected as the blend it is.
        Some(family @ ("fillet" | "chamfer")) if kind(raw) == Some("sheet_metal") => {
            sheet::corner_break(source, id, family, value, raw)
        }
        // The projection refuses every hem, but the design states its form and sizes.
        _ if sheet::is_hem(raw) => sheet::hem(source, id, raw),
        _ if kind(raw) == Some("thread") => threads::step(source, id, raw),
        Some("split_face") => faces::split(source, id, value, raw),
        Some("combine") => bodies::combine(source, id, value, raw),
        Some("split_body") => bodies::split_body(source, id, value, raw),
        Some("move_body") => bodies::move_bodies(source, id, value, raw),
        Some("hole") => hole(source, id, value, raw),
        Some("shell") => shell(source, id, value, raw),
        // The projection has no row for these layouts, so they are read from the design.
        _ if super::repeat::is_variant(source, raw) => super::repeat::variant(source, id, raw),
        Some("pattern") => super::repeat::step(source, id, value, raw),
        Some("sheet_metal_base_flange") => sheet::base_flange(source, id, value, raw),
        Some("sheet_metal_edge_flange") => sheet::edge_flange(source, id, value, raw),
        Some("sheet_metal_attached_plate") => sheet::attached_plate(source, id, value, raw),
        Some("sheet_metal_bend") => sheet::bend(source, id, value, raw),
        Some("sheet_metal_contour_flange") => sheet::contour_flange(source, id, value, raw),
        Some("sheet_metal_corner") => sheet::corner(value),
        Some("loft") => loft::loft(source, id, value, raw),
        Some("sweep") => loft::sweep(source, id, value, raw),
        Some("coil") => coil::coil(source, id, value, raw),
        Some("helical_sweep") => coil::helical_sweep(source, id, value, raw),
        Some("datum_plane") => value
            .get("frame")
            .and_then(geometry::frame)
            .map(|frame| json!({"kind": "plane", "plane": frame}))
            .ok_or_else(|| "its plane is not resolved".to_owned()),
        Some("datum_axis") => value
            .get("axis")
            .and_then(axis)
            .map(|axis| json!({"kind": "axis", "axis": axis}))
            .ok_or_else(|| "its axis is not resolved".to_owned()),
        Some("datum_point") => field3(value, "position")
            .map(|at| json!({"kind": "point", "at": at}))
            .ok_or_else(|| {
                if value.get("positions").is_some() {
                    "it states several points and not which one is meant, which \
                        dutchman.history/1 does not describe yet"
                        .to_owned()
                } else {
                    "its point is not resolved".to_owned()
                }
            }),
        Some("block" | "sphere" | "torus" | "primitive") => primitive(source, id, row, raw),
        Some("stored_geometry" | "base_feature") => Ok(json!({"kind": "stored_shape"})),
        Some(
            "tree_node" | "assembly_joint" | "insert_component" | "mirror_components"
            | "datum_frame" | "reference_image",
        ) => Ok(no_shape(raw)),
        Some("native") => Err(text(value, "projection_reason")
            .unwrap_or("only the source's own name for it is known")
            .to_owned()),
        Some(other) => Err(format!(
            "dutchman.history/1 has no description for this kind of step yet ({other})"
        )),
        None => Err("its operation is not stated".to_owned()),
    };
    described.unwrap_or_else(|reason| unread(raw, &reason))
}

fn axis(value: &Value) -> Option<Value> {
    Some(json!({"through": field3(value, "origin")?, "direction": field3(value, "direction")?}))
}

/// What a step does with its new material, and to which bodies.
pub(super) fn effect(
    source: &Source<'_>,
    id: &str,
    row_op: Option<&Value>,
    targets: Option<&Value>,
) -> Value {
    let result = row_op
        .and_then(Value::as_str)
        .filter(|op| matches!(*op, "new_body" | "join" | "cut" | "intersect"))
        .unwrap_or("not_stated");
    let mut out = json!({"result": result});
    if result == "new_body" {
        return out;
    }
    let bodies = match targets.filter(|targets| super::super::ops::stated(targets)) {
        None => json!({"stated": "no"}),
        Some(targets) if kind(targets) == Some("all") => json!({"stated": "all"}),
        Some(targets) => {
            let mut selection = targets.clone();
            if kind(targets) == Some("selected") {
                if let Some(fields) = selection.as_object_mut() {
                    fields.remove("kind");
                }
            }
            super::super::body::input_bodies(&selection, id, source.plan).map_or_else(
                |_| json!({"stated": "unread"}),
                |ids| json!({"stated": "listed", "ids": ids}),
            )
        }
    };
    if let Some(fields) = out.as_object_mut() {
        fields.insert("bodies".into(), bodies);
    }
    out
}

/// The sketch a projected profile lies in.
pub(super) fn profile_sketch(profile: &Value) -> Option<&str> {
    let value = payload(profile);
    match kind(profile)? {
        "planar" => profile_sketch(value),
        "sketch" => value.as_str(),
        _ => text(value, "sketch"),
    }
}

pub(super) fn profile(source: &Source<'_>, id: &str, row: &Value) -> Result<Value, String> {
    spatial::refuse(source, profile_sketch(row), "a profile")?;
    let value = payload(row);
    let each = |rings: Vec<&Value>, hole: bool| -> Result<Vec<Value>, String> {
        rings
            .into_iter()
            .map(|ring| loops::boundary(source, ring, hole))
            .collect()
    };
    // The closed boundaries of a whole sketch, by position.
    let ring = |sketch: &str, at: &Value| -> Result<&Value, String> {
        at.as_u64()
            .and_then(|at| usize::try_from(at).ok())
            .and_then(|at| source.sketches.get(sketch)?.get("profiles")?.get(at))
            .ok_or_else(|| "its profile names a boundary the sketch does not state".to_owned())
    };
    match kind(row) {
        Some("planar") => profile(source, id, value),
        Some("sketch") => {
            let sketch = value.as_str().ok_or("its profile sketch is not stated")?;
            let rings = source
                .sketches
                .get(sketch)
                .and_then(|row| row.get("profiles"))
                .and_then(Value::as_array)
                .filter(|rings| !rings.is_empty())
                .ok_or("the closed boundaries of its profile sketch are not known")?;
            Ok(
                json!({"kind": "boundaries", "sketch": sketch, "whole_sketch": true,
                "boundaries": each(rings.iter().collect(), false)?}),
            )
        }
        Some("sketch_profiles") => {
            let sketch = text(value, "sketch").ok_or("its profile sketch is not stated")?;
            let rings = rows(value, "profiles")
                .map(|at| ring(sketch, at))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(
                json!({"kind": "boundaries", "sketch": sketch, "whole_sketch": false,
                "boundaries": each(rings, false)?}),
            )
        }
        Some("sketch_regions") => {
            let sketch = text(value, "sketch").ok_or("its profile sketch is not stated")?;
            let areas = rows(value, "regions")
                .map(|region| {
                    if kind(region) == Some("unresolved") {
                        return Err(text(region, "reason")
                            .or_else(|| text(payload(region), "reason"))
                            .unwrap_or("one of its profile areas is not resolved")
                            .to_owned());
                    }
                    let (outer, holes) = if kind(region) == Some("trimmed") {
                        (
                            region
                                .get("outer_boundary")
                                .ok_or("a profile area has no outer boundary")?,
                            rows(region, "hole_boundaries").collect(),
                        )
                    } else {
                        (
                            ring(sketch, region.get("outer").unwrap_or(&Value::Null))?,
                            rows(region, "holes")
                                .map(|at| ring(sketch, at))
                                .collect::<Result<Vec<_>, _>>()?,
                        )
                    };
                    Ok(json!({"outer": loops::boundary(source, outer, false)?,
                        "holes": each(holes, true)?}))
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok(json!({"kind": "areas", "sketch": sketch, "areas": areas}))
        }
        Some("sketch_entities") => {
            let sketch = text(value, "sketch").ok_or("its profile sketch is not stated")?;
            Ok(json!({"kind": "curves", "sketch": sketch,
                "curves": value.get("entities").cloned().unwrap_or(json!([]))}))
        }
        Some("historical" | "faces") => {
            Ok(json!({"kind": "faces", "faces": picks::of_row(source, id, row, "face")}))
        }
        _ => Err("the profile it uses is not known".to_owned()),
    }
}

/// Refuses what an extrusion or a revolve leaves for its writer to settle.
fn settled(row: &Value) -> Result<(), String> {
    if row.get("open_side").is_some() {
        return Err(
            "its profile is open and takes the material to one side of it, which \
            dutchman.history/1 has no description for yet"
                .to_owned(),
        );
    }
    // The angle is a reading to be proven on the rebuilt body.
    if row.get("draft_proof").is_some() {
        return Err("the way its draft angle runs is not stated".to_owned());
    }
    Ok(())
}

/// One step that sweeps several sketches: the row is the first sweep, and lists the others.
fn sweeps_together(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    if dress::is_thin(raw) {
        return Err(
            "it sweeps several sketches as walls, which dutchman.history/1 has no \
            description for yet"
                .to_owned(),
        );
    }
    let value = payload(row);
    let one = |row: &Value, value: &Value| match kind(row) {
        Some("extrude") => extrude(source, id, value, raw),
        Some("revolve") => revolve(source, id, value, raw),
        _ => Err("one of its sweeps is of a kind that is not known".to_owned()),
    };
    let mut sweeps = vec![one(row, value)?];
    for more in rows(value, "additional_sweeps") {
        sweeps.push(one(more, payload(more))?);
    }
    Ok(json!({"kind": "sweeps_together", "sweeps": sweeps}))
}

/// The plane an extrusion ends at, moved by the offset the end states along its `travel`.
fn end_plane(stop: &Value, travel: Option<P3>) -> Result<Value, String> {
    let plane = stop.get("plane");
    let mut frame = plane
        .and_then(geometry::frame)
        .ok_or("the plane it ends at is not resolved")?;
    let offset = number(stop, "offset").unwrap_or(0.0);
    if offset != 0.0 {
        let origin = plane.and_then(|plane| field3(plane, "origin"));
        let normal = plane.and_then(|plane| field3(plane, "normal"));
        let (Some(origin), Some(normal), Some(travel)) = (origin, normal, travel) else {
            return Err("the way its end offset runs is not known".to_owned());
        };
        if geometry::dot(normal, travel).abs() < 1.0 - 1e-9 {
            return Err(
                "it ends at an offset from a plane that is not parallel to its sketch".to_owned(),
            );
        }
        if let Some(fields) = frame.as_object_mut() {
            fields.insert(
                "origin".into(),
                json!(geometry::along(origin, travel, offset)),
            );
        }
    }
    Ok(frame)
}

/// One end of an extrusion. `stated` is the design's own limit for this end, and `travel` the
/// unit direction this end is reached in.
fn end(
    source: &Source<'_>,
    id: &str,
    side: &Value,
    stated: Option<&Value>,
    taper: Option<&Value>,
    travel: Option<P3>,
) -> Result<Value, String> {
    let stop = side
        .get("termination")
        .ok_or("where it ends is not stated")?;
    if stop.get("offset_side").is_some() {
        return Err("the side its end offset runs to is not stated".to_owned());
    }
    if stop.get("extend").and_then(Value::as_bool) == Some(true) {
        return Err("it continues the face it ends at past its edges, which \
            dutchman.history/1 has no description for yet"
            .to_owned());
    }
    // An end offset is along the travel. One measured square to the face is another place.
    if stop.get("offset_kind").is_some() && number(stop, "offset").is_some_and(|by| by != 0.0) {
        return Err("its end offset is measured square to the face, which \
            dutchman.history/1 has no description for yet"
            .to_owned());
    }
    only(side, &["termination", "draft"])?;
    let mut known = TERMINATION.to_vec();
    // How an offset is measured says nothing when there is none.
    if number(stop, "offset").is_none_or(|by| by == 0.0) {
        known.push("offset_kind");
    }
    only(stop, &known)?;
    let amount = stated
        .filter(|limit| kind(limit) == Some("amount"))
        .map(payload);
    let mut out = match kind(stop) {
        Some("blind") => {
            let length = number(stop, "length").ok_or("its length is not a number")?;
            json!({"kind": "distance", "distance": source.dimension(length, "mm", amount)})
        }
        Some("through_all") => json!({"kind": "through_all"}),
        Some("through_next") => json!({"kind": "next"}),
        Some("to_plane") => {
            json!({"kind": "plane", "plane": end_plane(stop, travel)?})
        }
        Some("to_vertex") => {
            let at = stop
                .pointer("/vertex/value")
                .and_then(vector)
                .ok_or("the point it ends at is not resolved")?;
            json!({"kind": "point", "at": at})
        }
        Some(shape @ ("to_face" | "to_shape")) => {
            let key = if shape == "to_face" { "face" } else { "target" };
            let selection = stop.get(key).unwrap_or(&Value::Null);
            let mut out = json!({"kind": "face",
                "faces": picks::of_row(source, id, selection, "face")});
            if let (Some(offset), Some(fields)) = (number(stop, "offset"), out.as_object_mut()) {
                fields.insert("offset".into(), source.dimension(offset, "mm", None));
            }
            out
        }
        _ => return Err("where it ends is not known".to_owned()),
    };
    if let (Some(angle), Some(fields)) = (number(side, "draft"), out.as_object_mut()) {
        // A positive taper grows the section outward, away from the profile plane.
        fields.insert("taper".into(), source.dimension(angle, "rad", taper));
    }
    Ok(out)
}

pub(super) fn extrude(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let raw = payload(raw);
    settled(row)?;
    only(row, EXTRUDE)?;
    if text(row, "inner_wire_taper") == Some("unstated") {
        return Err("whether its holes taper with its outside is not stated".to_owned());
    }
    let outside = row.get("outside").filter(|outside| !outside.is_null());
    if outside.is_some_and(|outside| super::super::json::literal(outside) != Some(&json!(false))) {
        return Err(
            "it fills the outside of its profile, which dutchman.history/1 has no description for yet"
                .to_owned(),
        );
    }
    let selected = row.get("profile").ok_or("its profile is not stated")?;
    let section = profile(source, id, selected)?;
    let mut out = Map::new();
    out.insert("kind".into(), json!("extrude"));
    out.insert("profile".into(), section);

    let normal = profile_sketch(selected)
        .and_then(|sketch| source.sketches.get(sketch))
        .and_then(|sketch| sketch.pointer("/placement/frame"))
        .and_then(|frame| field3(frame, "normal"));
    let sign = match row.get("direction").and_then(kind) {
        Some("profile_normal") => Some(1.0),
        Some("reversed_profile_normal") => Some(-1.0),
        _ => None,
    };
    let direction: Option<P3> = normal
        .zip(sign)
        .map(|(normal, sign)| geometry::along([0.0; 3], normal, sign));
    out.insert("direction".into(), json!(direction));
    out.insert("start".into(), start(source, id, row, raw)?);

    let extent = row.get("extent").ok_or("how far it goes is not stated")?;
    ends(
        source,
        id,
        extent,
        raw.get("span"),
        raw.get("draft"),
        direction,
        &mut out,
    )?;
    if let Some(solid) = row.get("solid") {
        out.insert("solid".into(), solid.clone());
    }
    if row.get("inner_wire_taper").is_some() {
        out.insert("holes_taper_with_outside".into(), json!(true));
    }
    out.insert(
        "effect".into(),
        effect(
            source,
            id,
            row.get("op"),
            raw.pointer("/output/boolean/targets"),
        ),
    );
    Ok(Value::Object(out))
}

/// Writes how far an extrusion goes: `first`, `second`, and `symmetric`. `span` and `draft` are
/// what the design states for it, and `direction` the unit direction it runs in, when known.
pub(super) fn ends(
    source: &Source<'_>,
    id: &str,
    extent: &Value,
    span: Option<&Value>,
    draft: Option<&Value>,
    direction: Option<P3>,
    out: &mut Map<String, Value>,
) -> Result<(), String> {
    only(extent, EXTENT)?;
    let span = span.unwrap_or(&Value::Null);
    let taper = |key: &str| draft.and_then(|draft| draft.get(key));
    let side = |key: &str| {
        extent
            .get(key)
            .ok_or_else(|| "how far it goes is not stated".to_owned())
    };
    match kind(extent) {
        Some("one_sided") => {
            // The design may state the length at either end of its span.
            let backward = span.pointer("/end/kind").and_then(Value::as_str) == Some("at_origin");
            let key = if backward { "start" } else { "end" };
            out.insert(
                "first".into(),
                end(
                    source,
                    id,
                    side("side")?,
                    span.get(key),
                    taper(key),
                    direction,
                )?,
            );
        }
        Some("two_sided") => {
            out.insert(
                "first".into(),
                end(
                    source,
                    id,
                    side("first")?,
                    span.get("end"),
                    taper("end"),
                    direction,
                )?,
            );
            out.insert(
                "second".into(),
                end(
                    source,
                    id,
                    side("second")?,
                    span.get("start"),
                    taper("start"),
                    direction.map(|direction| geometry::along([0.0; 3], direction, -1.0)),
                )?,
            );
        }
        Some("symmetric") => {
            // The row states the whole length; each end gets its half.
            let whole = side("side")?;
            let mut half = whole.clone();
            if let Some(length) = half.pointer_mut("/termination/length") {
                *length = json!(length.as_f64().ok_or("its length is not a number")? / 2.0);
            }
            let amount = span
                .get("amount")
                .map(|amount| json!({"kind": "amount", "value": amount}));
            let one = end(source, id, &half, amount.as_ref(), taper("end"), direction)?;
            out.insert("first".into(), one.clone());
            out.insert("second".into(), one);
            out.insert("symmetric".into(), json!(true));
        }
        _ => return Err("how far it goes is not known".to_owned()),
    }
    Ok(())
}

/// Where an extrusion starts.
fn start(source: &Source<'_>, id: &str, row: &Value, raw: &Value) -> Result<Value, String> {
    let from = row.get("start").ok_or("where it starts is not stated")?;
    only(from, START)?;
    match kind(from) {
        Some("profile_plane") => Ok(json!({"kind": "profile"})),
        Some("offset_profile_plane") => {
            let offset = number(from, "offset").ok_or("its start offset is not a number")?;
            Ok(json!({"kind": "offset", "distance":
                source.dimension(offset, "mm", raw.pointer("/origin/value"))}))
        }
        Some("from_face") => {
            let faces = picks::of_row(source, id, from.get("face").unwrap_or(&Value::Null), "face");
            let offset = number(from, "offset").unwrap_or(0.0);
            Ok(json!({"kind": "face", "faces": faces, "offset":
                source.dimension(offset, "mm", raw.pointer("/origin/value/offset"))}))
        }
        Some("from_plane") => from
            .get("plane")
            .and_then(geometry::frame)
            .map(|plane| json!({"kind": "plane", "plane": plane}))
            .ok_or_else(|| "the plane it starts at is not resolved".to_owned()),
        _ => Err("where it starts is not stated".to_owned()),
    }
}

pub(super) fn revolve(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let raw = payload(raw);
    settled(row)?;
    only(row, REVOLVE)?;
    let built = row
        .pointer("/construction/value")
        .ok_or("its construction is not stated")?;
    let mut known = REVOLVED.to_vec();
    // The areas between nested boundaries, as we hand them over.
    if text(built, "face_maker_class") == Some("Part::FaceMakerBullseye") {
        known.push("face_maker_class");
    }
    only(built, &known)?;
    let section = profile(
        source,
        id,
        built.get("profile").ok_or("its profile is not stated")?,
    )?;
    let around = built
        .get("axis")
        .and_then(axis)
        .ok_or("its axis is not resolved")?;
    let extent = built
        .get("extent")
        .ok_or("how far it turns is not stated")?;
    let span = raw.get("span").unwrap_or(&Value::Null);
    let turn = |stop: Option<&Value>, stated: Option<&Value>, half: bool| match stop.and_then(kind)
    {
        Some("angle") => {
            let angle = stop
                .and_then(|stop| number(stop, "angle"))
                .ok_or("its angle is not a number")?;
            let angle = if half { angle / 2.0 } else { angle };
            Ok(json!({"kind": "angle", "angle": source.dimension(angle, "rad", stated)}))
        }
        Some("to_first") => Ok(json!({"kind": "next"})),
        _ => Err("where it stops turning has no description in dutchman.history/1 yet"),
    };
    let amount = |key: &str| {
        span.get(key)
            .filter(|limit| kind(limit) == Some("amount"))
            .map(payload)
    };
    let mut out = Map::new();
    out.insert("kind".into(), json!("revolve"));
    out.insert("profile".into(), section);
    out.insert("axis".into(), around);
    match kind(extent) {
        Some("one_sided") => {
            out.insert(
                "first".into(),
                turn(extent.get("termination"), amount("end"), false)?,
            );
        }
        Some("two_sided") => {
            out.insert(
                "first".into(),
                turn(extent.get("first"), amount("end"), false)?,
            );
            out.insert(
                "second".into(),
                turn(extent.get("second"), amount("start"), false)?,
            );
        }
        Some("symmetric") => {
            let one = turn(extent.get("termination"), span.get("amount"), true)?;
            out.insert("first".into(), one.clone());
            out.insert("second".into(), one);
            out.insert("symmetric".into(), json!(true));
        }
        _ => return Err("how far it turns is not known".to_owned()),
    }
    if let Some(solid) = built.get("solid") {
        out.insert("solid".into(), solid.clone());
    }
    out.insert(
        "effect".into(),
        effect(
            source,
            id,
            row.get("op"),
            raw.pointer("/output/boolean/targets"),
        ),
    );
    Ok(Value::Object(out))
}

/// What the row of an extrusion states that we hand over, read, or can leave out: which limits
/// were settled by a stored point or plane, notes, the lists its writer needs, and the other
/// sweeps of the step, which `sweeps_together` hands over.
const EXTRUDE: &[&str] = &[
    "profile",
    "direction",
    "start",
    "extent",
    "op",
    "targets",
    "proven_target",
    "solid",
    "outside",
    "inner_wire_taper",
    "every_input_body",
    "source_vertex_limit",
    "source_plane_limit",
    "construction_notes",
    "additional_sweeps",
];
const EXTENT: &[&str] = &["kind", "side", "first", "second"];
/// `native` and `source` say where an end plane was read.
const TERMINATION: &[&str] = &[
    "kind", "length", "plane", "vertex", "face", "target", "offset", "native", "source",
];
const START: &[&str] = &[
    "kind",
    "offset",
    "face",
    "plane",
    "parameter",
    "parameter_negated",
];
const REVOLVE: &[&str] = &[
    "construction",
    "op",
    "targets",
    "proven_target",
    "every_input_body",
    "additional_sweeps",
];
/// The fuse order and the policy for several faces don't change the result.
const REVOLVED: &[&str] = &[
    "kind",
    "profile",
    "axis",
    "extent",
    "solid",
    "fuse_order",
    "allow_multi_profile_faces",
];
/// The `infer_` and `prove_` fields say what the writer still has to find, such as the body it
/// cuts. The step's `effect` says itself what the source states about that.
const HOLE: &[&str] = &[
    "direction",
    "placements",
    "profile",
    "profile_filter",
    "face",
    "shape",
    "extent",
    "bottom",
    "targets",
    "infer_target_body",
    "infer_target_face",
    "prove_design_entry",
];
const SHELL: &[&str] = &["removed_faces", "thickness", "outward", "join"];

/// Refuses anything `value` states beyond `known`: leaving it out silently would hand over a
/// different step.
fn only(value: &Value, known: &[&str]) -> Result<(), String> {
    let other = value
        .as_object()
        .ok_or("its operation is not readable")?
        .iter()
        .find(|(key, value)| {
            // A switch stated as off is the same as one that is not stated.
            let off = value.as_bool() == Some(false)
                || super::super::json::literal(value) == Some(&json!(false));
            !known.contains(&key.as_str()) && !off && super::super::ops::stated(value)
        });
    match other {
        Some((key, _)) => Err(format!(
            "it states \"{key}\", which dutchman.history/1 has no description for yet"
        )),
        None => Ok(()),
    }
}

/// A fillet or chamfer, set by set, with each picked edge as far as it is known.
fn blend(source: &Source<'_>, id: &str, raw: &Value) -> Result<Value, String> {
    let family = kind(raw).ok_or("its kind is not stated")?;
    // The design is read past the row here, so what refuses the row for a reason other than its
    // edges refuses it here as well.
    let feature = source.plan.features.get(id).ok_or("it is not stated")?;
    super::super::suppressed(feature)?;
    if let Some(reason) = source
        .plan
        .order
        .refusals
        .get(id)
        .cloned()
        .or_else(|| super::super::unsupported_envelope(feature))
    {
        return Err(reason);
    }
    let operation = payload(raw);
    if let Some(spreads) = operation.pointer("/source_settings/dutchman:tangent_propagation") {
        if !matches!(
            spreads.pointer("/value/value").and_then(Value::as_str),
            Some("off" | "resolved")
        ) {
            return Err("which edges it runs on along is not completely known".to_owned());
        }
    }
    let mut known = vec!["sets", "controls", "native_options", "source_settings"];
    let rolls = |stated: &Value| stated.get("corner_style").and_then(kind) == Some("rolling_ball");
    if family == "fillet" && rolls(operation) {
        known.push("corner_style");
    }
    only(operation, &known)?;
    if let Some(controls) = operation.get("controls").filter(|v| !v.is_null()) {
        let mut known = Vec::new();
        // The plain treatment of corners and of running over an edge is what a fillet does.
        if family == "fillet" && rolls(controls) {
            known.push("corner_style");
        }
        if controls.get("overflow").and_then(kind) == Some("default") {
            known.push("overflow");
        }
        only(controls, &known)?;
    }
    let sets = operation
        .get("sets")
        .and_then(Value::as_array)
        .filter(|sets| !sets.is_empty() && sets.len() <= 256)
        .ok_or("its edge sets are not stated")?;
    let sets = sets
        .iter()
        .map(|set| {
            let face_blend = family == "fillet" && kind(set).is_some_and(|kind| kind != "edges");
            if face_blend {
                return Err(
                    "a fillet between faces has no description in dutchman.history/1 yet"
                        .to_owned(),
                );
            }
            if family == "fillet" {
                // Two empty places for hold lines are how the design says there are none.
                if rows(set, "hold").any(|line| !line.is_null()) {
                    return Err(
                        "it is held by lines, which dutchman.history/1 has no description for yet"
                            .to_owned(),
                    );
                }
                only(set, &["kind", "edges", "section", "hold"])?;
            } else {
                let mut known = vec!["edges", "size", "flip"];
                // Distances along the faces are what `size` means.
                if set.get("measure").and_then(kind) == Some("along_faces") {
                    known.push("measure");
                }
                only(set, &known)?;
            }
            let edges = set.get("edges").ok_or("its edges are not stated")?;
            let (edges, spreads) = picks::blend_edges(source, id, edges);
            let mut out = Map::new();
            out.insert("edges".into(), json!(edges));
            out.insert("along_tangent_edges".into(), json!(spreads));
            let size = if family == "fillet" {
                let section = set.get("section").ok_or("its size is not stated")?;
                if section
                    .get("profile")
                    .is_some_and(|profile| kind(profile) != Some("circular"))
                {
                    return Err("its section is not a circular arc, which \
                        dutchman.history/1 has no description for yet"
                        .to_owned());
                }
                // A weight of 1 is the circular arc itself.
                let mut known = vec!["size", "profile"];
                if section
                    .get("weight")
                    .and_then(super::super::json::literal)
                    .and_then(Value::as_f64)
                    == Some(1.0)
                {
                    known.push("weight");
                }
                only(section, &known)?;
                section.get("size")
            } else {
                set.get("size")
            };
            let size =
                match size.filter(|size| family == "fillet" && kind(size) == Some("variable")) {
                    Some(size) => dress::variable_radius(source, id, set.get("edges"), size)?,
                    None => blend_size(source, size)?,
                };
            out.insert("size".into(), size);
            if let Some(flip) = set.get("flip").filter(|flip| !flip.is_null()) {
                let flip = super::super::json::literal(flip)
                    .and_then(Value::as_bool)
                    .ok_or("which side it measures from is bound to a parameter")?;
                out.insert("flipped".into(), json!(flip));
            }
            Ok(Value::Object(out))
        })
        .collect::<Result<Vec<_>, String>>()?;
    // A changing radius is its own kind: a reader of the plain `fillet` would round every edge
    // with a constant radius.
    let changing = sets
        .iter()
        .any(|set| set.pointer("/size/kind").and_then(Value::as_str) == Some("variable"));
    let family = if changing { "variable_fillet" } else { family };
    Ok(json!({"kind": family, "sets": sets}))
}

fn blend_size(source: &Source<'_>, size: Option<&Value>) -> Result<Value, String> {
    let size = size.ok_or("its size is not stated")?;
    let value = payload(size);
    let mm = |key: &str| source.stated(value.get(key), "mm");
    match kind(size) {
        Some("radius") => Ok(json!({"kind": "radius",
            "radius": source.stated(Some(value), "mm")?})),
        Some("chord") => Ok(json!({"kind": "chord",
            "length": source.stated(Some(value), "mm")?})),
        Some("distance") => Ok(json!({"kind": "distance",
            "distance": source.stated(Some(value), "mm")?})),
        Some("distances" | "offsets") => Ok(json!({"kind": "two_distances",
            "first": mm("first")?, "second": mm("second")?})),
        Some("distance_angle") => Ok(json!({"kind": "distance_and_angle",
            "distance": mm("distance")?, "angle": source.stated(value.get("angle"), "rad")?})),
        Some("variable") => Err(
            "a radius that changes along the edge has no description in dutchman.history/1 yet"
                .to_owned(),
        ),
        _ => Err("its size is stated in a form that is not known".to_owned()),
    }
}

fn hole(source: &Source<'_>, id: &str, row: &Value, raw: &Value) -> Result<Value, String> {
    let raw = payload(raw);
    let bore = raw.get("shape").unwrap_or(&Value::Null);
    // Taper: the design states the angle and that a positive one narrows toward the bottom, but
    // not at which end the stated diameter is measured. Without it the bore can't be rebuilt.
    if row.get("taper_angle").is_some_and(|angle| !angle.is_null()) {
        return Err(
            "its bore is tapered, and the design does not state at which end of the bore its diameter is measured"
                .to_owned(),
        );
    }
    if row.get("both_sides").is_some() {
        return Err(
            "it drills to both sides of its sketch, which dutchman.history/1 has no description for yet"
                .to_owned(),
        );
    }
    if row.get("direction_assumed").is_some() {
        return Err("which way it is drilled is not stated".to_owned());
    }
    if row.get("start").is_some() {
        return Err(
            "it starts on a plane apart from its sketch, which dutchman.history/1 has no description for yet"
                .to_owned(),
        );
    }
    if bore.get("far_chamfer").is_some() {
        return Err(
            "its bore has a chamfer at the far end, which dutchman.history/1 has no description for yet"
                .to_owned(),
        );
    }
    only(row, HOLE)?;
    let mut out = Map::new();
    out.insert("kind".into(), json!("hole"));
    let drill = field3(row, "direction");
    let places = match row.get("placements").and_then(Value::as_array) {
        Some(places) => places
            .iter()
            .map(|place| {
                // An axis says where the drill runs, but not where it enters.
                Some(json!({"at": field3(place, "position")?,
                    "direction": field3(place, "direction")?}))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("the point where the hole starts is not stated")?,
        None => sketch_places(source, row, drill)?,
    };
    out.insert("places".into(), json!(places));
    // The depth is measured from this face when the source names one.
    if let Some(face) = row.get("face") {
        out.insert(
            "start_faces".into(),
            json!(picks::of_row(source, id, face, "face")),
        );
    }
    let shape = row.get("shape").unwrap_or(&Value::Null);
    if let Some(diameter) = number(shape, "diameter") {
        out.insert(
            "diameter".into(),
            source.dimension(diameter, "mm", bore.get("diameter")),
        );
    }
    let extent = row.get("extent").ok_or("how deep it goes is not stated")?;
    out.insert(
        "end".into(),
        match kind(extent) {
            Some("blind") => {
                let depth = number(extent, "length").ok_or("its depth is not a number")?;
                json!({"kind": "distance",
                    "distance": source.dimension(depth, "mm", raw.pointer("/extent/value"))})
            }
            Some("through_all") => json!({"kind": "through_all"}),
            Some("to_first" | "through_next") => json!({"kind": "next"}),
            _ => {
                return Err("where it ends has no description in dutchman.history/1 yet".to_owned())
            }
        },
    );
    let form = shape
        .pointer("/construction/value/kind")
        .unwrap_or(&Value::Null);
    let head = |keys: [(&str, &str); 2]| -> Result<Map<String, Value>, String> {
        let stated = bore
            .get("head")
            .or_else(|| bore.get("near_chamfer"))
            .map(|head| {
                if kind(head).is_some() {
                    payload(head)
                } else {
                    head
                }
            });
        keys.into_iter()
            .map(|(key, unit)| {
                let value = number(form, key).ok_or("a size of its head is not a number")?;
                Ok((
                    key.to_owned(),
                    source.dimension(value, unit, stated.and_then(|head| head.get(key))),
                ))
            })
            .collect()
    };
    let head = match kind(form) {
        Some("simple" | "simple_drilled") | None => None,
        Some("counterbore") => Some(("counterbore", head([("diameter", "mm"), ("depth", "mm")])?)),
        Some("countersink" | "chamfer") => {
            Some(("countersink", head([("diameter", "mm"), ("angle", "rad")])?))
        }
        Some(_) => return Err("the form of its head is not completely known".to_owned()),
    };
    if let Some((name, mut sizes)) = head {
        sizes.insert("kind".into(), json!(name));
        out.insert("head".into(), Value::Object(sizes));
    }
    if let Some(bottom) = row.get("bottom") {
        let mut point = Map::new();
        if kind(bottom) == Some("angled") {
            point.insert("kind".into(), json!("cone"));
            if let Some(angle) = number(bottom, "included_angle") {
                point.insert(
                    "angle".into(),
                    source.dimension(angle, "rad", bore.pointer("/bottom/value/angle")),
                );
            }
            if let Some(tip) = bottom.get("depth_to_tip") {
                point.insert("depth_includes_cone".into(), tip.clone());
            }
        } else {
            point.insert("kind".into(), json!("flat"));
        }
        out.insert("bottom".into(), Value::Object(point));
    }
    if raw.get("thread").is_some_and(|thread| !thread.is_null()) {
        // The bore is complete without it, so the step is described and says what is missing.
        out.insert("thread".into(), json!("not_described"));
    }
    if let Some(spec) = threads::of_hole(source, id, raw) {
        out.insert("thread_spec".into(), spec);
    }
    out.insert(
        "effect".into(),
        effect(source, id, Some(&json!("cut")), raw.get("targets")),
    );
    Ok(Value::Object(out))
}

/// The model positions of holes drilled at sketch points.
fn sketch_places(
    source: &Source<'_>,
    row: &Value,
    direction: Option<P3>,
) -> Result<Vec<Value>, String> {
    let selected = row
        .get("profile")
        .filter(|profile| kind(profile) == Some("sketch_entities"))
        .map(payload)
        .ok_or("the sketch points it is drilled at are not listed")?;
    let frame = text(selected, "sketch")
        .and_then(|sketch| source.sketches.get(sketch))
        .and_then(|sketch| sketch.pointer("/placement/frame"))
        .ok_or("the sketch it is drilled from has no known plane")?;
    let (origin, normal, x) = field3(frame, "origin")
        .zip(field3(frame, "normal"))
        .zip(field3(frame, "u_axis"))
        .map(|((origin, normal), x)| (origin, normal, x))
        .ok_or("the sketch it is drilled from has no known plane")?;
    let y = geometry::cross(normal, x);
    let direction = direction.ok_or("which way it is drilled is not stated")?;
    rows(selected, "entities")
        .map(|id| {
            let geometry = id
                .as_str()
                .and_then(|id| source.curves.get(id))
                .and_then(|row| row.get("geometry"))
                .ok_or("a sketch point it is drilled at is missing")?;
            let [u, v] = geometry
                .get("position")
                .or_else(|| geometry.get("center"))
                .and_then(geometry::point2)
                .ok_or("it is drilled at something other than a point or a center")?;
            let at = geometry::along(geometry::along(origin, x, u), y, v);
            Ok(json!({"at": at, "direction": direction}))
        })
        .collect()
}

fn shell(source: &Source<'_>, id: &str, row: &Value, raw: &Value) -> Result<Value, String> {
    // Only the plain form is described: one thickness, on a stated side, of every body.
    if text(row, "mode") == Some("both_sides") {
        return Err(
            "it thickens both sides, which dutchman.history/1 has no description for yet"
                .to_owned(),
        );
    }
    if row.get("bodies").is_some() {
        return Err(
            "it hollows chosen bodies, which dutchman.history/1 has no description for yet"
                .to_owned(),
        );
    }
    if row.get("face_thickness").is_some() {
        return Err(
            "some of its faces have their own thickness, which dutchman.history/1 has no \
             description for yet"
                .to_owned(),
        );
    }
    only(row, SHELL)?;
    let thickness = number(row, "thickness")
        .ok_or("its thickness has no description in dutchman.history/1 yet")?;
    let outward = row
        .get("outward")
        .and_then(Value::as_bool)
        .ok_or("which side it thickens is not stated")?;
    // Any other selection names several faces at once, and would be handed over as one.
    if row
        .get("removed_faces")
        .is_some_and(|faces| !matches!(kind(faces), Some("historical" | "faces")))
    {
        return Err("the faces it opens are not listed one by one".to_owned());
    }
    let removed = row
        .get("removed_faces")
        .map(|faces| picks::of_row(source, id, faces, "face"))
        .ok_or("the faces it opens are not stated")?;
    let stated = raw.pointer("/value/thickness/value/value");
    let mut out = json!({"kind": "shell", "outward": outward, "open_faces": removed,
        "thickness": source.dimension(thickness, "mm", stated)});
    if let (Some("intersection"), Some(fields)) = (text(row, "join"), out.as_object_mut()) {
        fields.insert("corners".into(), json!("sharp"));
    }
    Ok(out)
}

fn primitive(source: &Source<'_>, id: &str, row: &Value, raw: &Value) -> Result<Value, String> {
    let value = payload(row);
    let raw = payload(raw);
    let stated = raw.pointer("/shape/value").unwrap_or(&Value::Null);
    let mm = |value: f64, stated: Option<&Value>| source.dimension(value, "mm", stated);
    let size = |from: &Value, key: &str| {
        number(from, key).ok_or_else(|| format!("its {key} is not a number"))
    };
    // A radius or diameter names which of the two it is around the number itself.
    let radius = |at: &str| stated.pointer(at).map(payload);
    let mut out = match kind(row) {
        Some("block") => {
            let sizes = rows(value, "dimensions")
                .enumerate()
                .map(|(at, size)| {
                    let stated = stated.pointer(&format!("/size/{at}"));
                    size.as_f64().map(|size| mm(size, stated))
                })
                .collect::<Option<Vec<_>>>()
                .ok_or("a side of the box is not a number")?;
            json!({"kind": "box", "size": sizes, "frame": matrix_frame(value)?})
        }
        Some("sphere") => json!({"kind": "sphere", "center": field3(value, "center"),
            "radius": mm(size(value, "radius")?, radius("/radius"))}),
        Some("torus") => json!({"kind": "torus", "center": field3(value, "center"),
            "axis": field3(value, "axis"),
            "major_radius": mm(size(value, "major_radius")?, radius("/radii/0")),
            "minor_radius": mm(size(value, "minor_radius")?, radius("/radii/1"))}),
        _ => {
            let solid = value.get("solid").ok_or("its solid is not stated")?;
            let height = mm(size(solid, "height")?, stated.get("height"));
            let angle = source.dimension(size(solid, "angle")?, "rad", stated.get("angle"));
            let frame = matrix_frame(value)?;
            match kind(solid) {
                Some("cylinder") => json!({"kind": "cylinder", "height": height, "angle": angle,
                    "radius": mm(size(solid, "radius")?, radius("/radius")), "frame": frame}),
                Some("cone") => json!({"kind": "cone", "height": height, "angle": angle,
                    "bottom_radius": mm(size(solid, "radius1")?, radius("/radii/0")),
                    "top_radius": mm(size(solid, "radius2")?, radius("/radii/1")),
                    "frame": frame}),
                _ => {
                    return Err("this solid has no description in dutchman.history/1 yet".to_owned())
                }
            }
        }
    };
    if let Some(fields) = out.as_object_mut() {
        fields.insert(
            "effect".into(),
            effect(
                source,
                id,
                value.get("op"),
                raw.pointer("/output/boolean/targets"),
            ),
        );
    }
    Ok(out)
}

/// A frame from a row's 3 by 4 placement.
fn matrix_frame(value: &Value) -> Result<Value, String> {
    let column = |at: usize| -> Option<P3> {
        let list = value.get("placement")?.as_array()?;
        let [a, b, c] = list.as_slice() else {
            return None;
        };
        Some([
            a.get(at)?.as_f64()?,
            b.get(at)?.as_f64()?,
            c.get(at)?.as_f64()?,
        ])
    };
    column(3)
        .zip(column(0))
        .zip(column(1).zip(column(2)))
        .map(|((origin, x), (y, z))| {
            json!({"origin": origin, "x_axis": x, "y_axis": y, "normal": z})
        })
        .ok_or_else(|| "its placement is not resolved".to_owned())
}

/// A point or curve a constraint acts on.
fn operand(locus: &Value) -> Value {
    match kind(locus) {
        Some("origin") => json!({"at": "origin"}),
        Some(place @ ("start" | "end" | "center")) => {
            json!({"curve": payload(locus), "at": place})
        }
        Some(_) => json!({"curve": payload(locus)}),
        None if locus.is_string() => json!({"curve": locus}),
        None => json!({"at": "unread"}),
    }
}

/// A sketch constraint or dimension.
pub(super) fn constraint(values: &Values<'_>, row: &Value) -> Value {
    let rule = row.get("definition").unwrap_or(&Value::Null);
    let native = kind(rule).unwrap_or("unknown");
    let pair = |first: &str, second: &str| -> Vec<Value> {
        [first, second]
            .into_iter()
            .filter_map(|key| rule.get(key))
            .map(operand)
            .collect()
    };
    let one = || -> Vec<Value> { rule.get("entity").map(operand).into_iter().collect() };
    let entities = || -> Vec<Value> { rows(rule, "entities").map(operand).collect() };
    let mut unit = "mm";
    let (name, on) = match native {
        "coincident_loci" => ("coincident", rows(rule, "loci").map(operand).collect()),
        "point_coordinate_values" => {
            let mut on: Vec<Value> = rule.get("point").map(operand).into_iter().collect();
            on.push(json!({"at": "origin"}));
            ("coincident", on)
        }
        "same_coordinate" => {
            let relation = rule.get("relation").unwrap_or(&Value::Null);
            let on = ["first", "second"]
                .into_iter()
                .filter_map(|key| relation.get(key))
                .map(operand)
                .collect();
            let name = if text(relation, "axis") == Some("u") {
                "vertical"
            } else {
                "horizontal"
            };
            (name, on)
        }
        "tangent_loci" => ("tangent", pair("first", "second")),
        name @ ("horizontal" | "vertical" | "fixed") => (name, one()),
        name @ ("parallel" | "perpendicular" | "concentric" | "collinear" | "tangent" | "equal"
        | "curvature") => (name, pair("first", "second")),
        "midpoint" => ("midpoint", pair("point", "entity")),
        "projected_copy" => ("copy_of", pair("result", "source")),
        // The row lists curves only for a length, which is the sum over all of them.
        "distance" => ("length", entities()),
        "distance_loci" => ("distance", pair("first", "second")),
        name @ ("horizontal_distance" | "vertical_distance") => (name, pair("first", "second")),
        name @ ("radius" | "diameter") => (name, one()),
        "angle" => {
            unit = "rad";
            ("angle", pair("first", "second"))
        }
        _ => ("unread", entities()),
    };
    let mut out = Map::new();
    out.insert("id".into(), row.get("id").cloned().unwrap_or(Value::Null));
    out.insert("kind".into(), json!(name));
    out.insert("on".into(), json!(on));
    if name == "unread" {
        let label = text(rule, "native_kind").unwrap_or(native);
        out.insert("source_kind".into(), json!(label));
    }
    if let Some(id) = text(rule, "parameter") {
        if let (Some(value), true) = (values.get(id), name != "unread") {
            let stated = json!({"kind": "parameter", "value": id});
            let mut value = super::dimension(values, *value, unit, Some(&stated));
            // A dimension of zero still belongs to its parameter.
            if let Some(fields) = value.as_object_mut() {
                fields.insert("parameter".into(), json!(id));
            }
            out.insert("value".into(), value);
        }
        out.insert(
            "drives".into(),
            json!(row.get("driving").and_then(Value::as_bool) != Some(false)),
        );
    }
    if row.get("active").and_then(Value::as_bool) == Some(false) {
        out.insert("active".into(), json!(false));
    }
    Value::Object(out)
}

/// A constraint the projection has no row for, read from the design itself: what it is and what it
/// acts on when the schema has words for it, and otherwise an `unread` entry, so none is lost.
pub(super) fn stated_constraint(design: &Value, values: &Values<'_>, record: &Value) -> Value {
    let relation = record.get("relation").unwrap_or(&Value::Null);
    let mut out = described(design, values, relation).unwrap_or_else(|| {
        let mut on = Vec::new();
        acted_on(relation, &mut on);
        let name = match kind(relation) {
            Some("native") => text(payload(relation), "kind").unwrap_or("native"),
            Some(kind) => kind,
            None => "unknown",
        };
        json!({"kind": "unread", "on": on, "source_kind": name})
    });
    if let Some(fields) = out.as_object_mut() {
        fields.insert(
            "id".into(),
            record.get("id").cloned().unwrap_or(Value::Null),
        );
        match record.get("active").map(super::super::json::literal) {
            None | Some(Some(Value::Bool(true))) => {}
            Some(Some(Value::Bool(false))) => {
                fields.insert("active".into(), json!(false));
            }
            // Whether it is on depends on something that is not read.
            Some(_) => {
                fields.insert("kind".into(), json!("unread"));
                fields.insert("source_kind".into(), json!("unknown activity"));
                fields.remove("value");
                fields.remove("drives");
            }
        }
    }
    out
}

fn described(design: &Value, values: &Values<'_>, relation: &Value) -> Option<Value> {
    let value = payload(relation);
    let point = |key: &str| stated_operand(value.get(key)?);
    let size = |unit: &str| {
        let stated = value.get("value")?;
        let number = match super::super::parameters::bound(design, stated).ok()? {
            Some(bound) => bound.value,
            None => super::super::json::number(stated).ok()?,
        };
        Some(super::dimension(values, number, unit, Some(stated)))
    };
    let (name, on, size) = match kind(relation)? {
        "symmetric" => (
            "symmetric",
            vec![point("a")?, point("b")?, point("about")?],
            None,
        ),
        "equal" => (
            "equal",
            rows(value, "members")
                .map(stated_operand)
                .collect::<Option<Vec<_>>>()?,
            None,
        ),
        "length" => {
            let on = rows(value, "of")
                .map(|id| id.as_str().map(|id| json!({"curve": id})))
                .collect::<Option<Vec<_>>>()?;
            ("length", on, Some(size("mm")?))
        }
        // A doubled distance is measured to a mirrored copy, which has no words here yet.
        "distance" if value.get("doubled").and_then(Value::as_bool) != Some(true) => {
            let name = match value.get("along").filter(|along| !along.is_null()) {
                None => "distance",
                Some(along) => match kind(along)? {
                    "aligned" => "distance",
                    "horizontal" => "horizontal_distance",
                    "vertical" => "vertical_distance",
                    _ => return None,
                },
            };
            (name, vec![point("a")?, point("b")?], Some(size("mm")?))
        }
        "radial" => {
            let name = match text(value, "measure")? {
                "radius" => "radius",
                "diameter" => "diameter",
                _ => return None,
            };
            let on = json!({"curve": value.get("of")?.as_str()?});
            (name, vec![on], Some(size("mm")?))
        }
        "angle" => {
            let on = value
                .pointer("/between/value")?
                .as_array()
                .filter(|on| on.len() == 2)?
                .iter()
                .map(stated_operand)
                .collect::<Option<Vec<_>>>()?;
            ("angle", on, Some(size("rad")?))
        }
        _ => return None,
    };
    if on.is_empty() {
        return None;
    }
    let mut out = json!({"kind": name, "on": on});
    if let (Some(mut size), Some(fields)) = (size, out.as_object_mut()) {
        let parameter = value
            .get("value")
            .filter(|stated| kind(stated) == Some("parameter"))
            .and_then(|stated| payload(stated).as_str());
        // A dimension of zero still belongs to its parameter.
        if let (Some(id), Some(size)) = (parameter, size.as_object_mut()) {
            size.insert("parameter".into(), json!(id));
        }
        let driven = parameter
            .and_then(|id| rows(design, "parameters").find(|row| text(row, "id") == Some(id)))
            .is_some_and(|row| {
                row.pointer("/definition/kind").and_then(Value::as_str) == Some("driven")
            });
        fields.insert("value".into(), size);
        fields.insert("drives".into(), json!(!driven));
    }
    Some(out)
}

/// What a design operand names, when it is a curve or a point of the sketch, its origin, or one
/// of its axes.
fn stated_operand(operand: &Value) -> Option<Value> {
    let named = payload(operand).as_str()?;
    match kind(operand)? {
        "entity" => Some(json!({"curve": named})),
        "frame" if matches!(named, "origin" | "x_axis" | "y_axis") => Some(json!({"at": named})),
        _ => None,
    }
}

/// Every curve and point a relation names, for one this schema cannot describe.
fn acted_on(value: &Value, on: &mut Vec<Value>) {
    match value {
        Value::Array(list) => list.iter().for_each(|item| acted_on(item, on)),
        Value::Object(fields) => match stated_operand(value) {
            Some(operand) => {
                if on.len() < 1_000 && !on.contains(&operand) {
                    on.push(operand);
                }
            }
            None => fields.values().for_each(|item| acted_on(item, on)),
        },
        _ => {}
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::super::Plan;
    use super::*;

    /// Hands over one step whose row is `row`, in a design without sketches.
    fn handed(family: &str, row: &Value) -> Value {
        let design = json!({"scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","kind":"timeline","members":[]}}]});
        let plan = Plan::new(&design).unwrap();
        let values = BTreeMap::new();
        let unmoved = |_: &str, _: &str| false;
        let source = Source {
            design: &design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: BTreeMap::new(),
            curves: BTreeMap::new(),
            values: &values,
        };
        let raw = json!({"kind": family, "value": {}});
        operation(&source, "f1", &json!({"kind": family, "value": row}), &raw)
    }

    fn extrusion() -> Value {
        json!({"profile": {"kind": "faces", "value": {}}, "op": "new_body",
            "direction": {"kind": "profile_normal"}, "start": {"kind": "profile_plane"},
            "extent": {"kind": "one_sided",
                "side": {"termination": {"kind": "blind", "length": 3.0}}}})
    }

    fn turned() -> Value {
        json!({"op": "new_body", "construction": {"kind": "resolved", "value": {
            "profile": {"kind": "faces", "value": {}}, "fuse_order": "base_first",
            "axis": {"origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                "direction": {"x": 0.0, "y": 0.0, "z": 1.0}},
            "extent": {"kind": "one_sided", "termination": {"kind": "angle", "angle": 1.0}}}}})
    }

    fn drilled() -> Value {
        json!({"placements": [{"kind": "directed", "position": {"x": 0.0, "y": 0.0, "z": 0.0},
                "direction": {"x": 0.0, "y": 0.0, "z": -1.0}}],
            "shape": {"diameter": 4.0}, "extent": {"kind": "blind", "length": 5.0},
            "infer_target_body": true})
    }

    fn hollowed() -> Value {
        json!({"thickness": 1.0, "outward": false,
            "removed_faces": {"kind": "faces", "value": {}}})
    }

    /// `row` is handed over as it is, and is unread for `word` once `at` states `value`.
    fn unread_with(family: &str, row: &Value, at: &str, key: &str, value: Value, word: &str) {
        let plain = handed(family, row);
        assert_eq!(plain["kind"], family, "{plain}");
        let mut row = row.clone();
        row.pointer_mut(at).unwrap()[key] = value;
        let out = handed(family, &row);
        assert_eq!(out["kind"], "unread", "{key}: {out}");
        assert!(out["reason"].as_str().unwrap().contains(word), "{out}");
    }

    #[test]
    fn an_open_profile_is_unread() {
        let (key, word) = ("open_side", "its profile is open");
        unread_with("extrude", &extrusion(), "", key, json!("left"), word);
        unread_with("revolve", &turned(), "", key, json!("left"), word);
    }

    #[test]
    fn a_draft_left_to_be_proven_is_unread() {
        let (key, value) = ("draft_proof", json!("stored_result"));
        unread_with("extrude", &extrusion(), "", key, value, "draft angle");
    }

    #[test]
    fn a_taper_that_may_leave_the_holes_out_is_unread() {
        let (key, value) = ("inner_wire_taper", json!("unstated"));
        unread_with("extrude", &extrusion(), "", key, value, "holes taper");
    }

    #[test]
    fn an_end_offset_measured_square_to_its_face_is_unread() {
        let mut row = extrusion();
        row["extent"]["side"]["termination"] =
            json!({"kind": "to_face", "face": {"kind": "faces", "value": {}}, "offset": 1.0});
        let at = "/extent/side/termination";
        unread_with(
            "extrude",
            &row,
            at,
            "offset_kind",
            json!("distance"),
            "square to the face",
        );
        // Without an offset there is nothing to measure.
        row["extent"]["side"]["termination"]["offset"] = json!(0.0);
        row["extent"]["side"]["termination"]["offset_kind"] = json!("distance");
        assert_eq!(handed("extrude", &row)["kind"], "extrude");
    }

    #[test]
    fn an_end_past_the_edges_of_its_face_is_unread() {
        let mut row = extrusion();
        row["extent"]["side"]["termination"] =
            json!({"kind": "to_face", "face": {"kind": "faces", "value": {}}});
        let at = "/extent/side/termination";
        unread_with("extrude", &row, at, "extend", json!(true), "past its edges");
    }

    #[test]
    fn a_revolve_of_other_profile_areas_is_unread() {
        let mut row = turned();
        let at = "/construction/value";
        let key = "face_maker_class";
        row.pointer_mut(at).unwrap()[key] = json!("Part::FaceMakerBullseye");
        unread_with(
            "revolve",
            &row,
            at,
            key,
            json!("Part::FaceMakerSimple"),
            key,
        );
    }

    #[test]
    fn a_hole_drilled_an_assumed_way_is_unread() {
        let key = "direction_assumed";
        unread_with("hole", &drilled(), "", key, json!(true), "which way");
    }

    #[test]
    fn a_hole_to_both_sides_is_unread() {
        let key = "both_sides";
        unread_with("hole", &drilled(), "", key, json!(true), "both sides");
    }

    #[test]
    fn a_hole_that_starts_apart_from_its_sketch_is_unread() {
        let plane = json!({"kind": "from_plane"});
        unread_with("hole", &drilled(), "", "start", plane, "starts on a plane");
    }

    #[test]
    fn a_field_nobody_told_the_export_about_makes_its_step_unread() {
        for (family, row) in [
            ("extrude", extrusion()),
            ("revolve", turned()),
            ("hole", drilled()),
            ("shell", hollowed()),
        ] {
            unread_with(family, &row, "", "added_later", json!("x"), "added_later");
        }
    }

    #[test]
    fn a_tapered_bore_is_unread_until_the_end_of_its_diameter_is_stated() {
        let plan = super::super::bare_plan();
        let design = Value::Null;
        let values = BTreeMap::new();
        let unmoved = |_: &str, _: &str| false;
        let source = Source {
            design: &design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: BTreeMap::new(),
            curves: BTreeMap::new(),
            values: &values,
        };
        let raw = json!({"kind":"hole","value":{"shape":{"taper":{"kind":"literal","value":0.1}}}});
        let row = json!({"taper_angle":0.1,"shape":{"diameter":4.0}});
        let why = hole(&source, "step", &row, &raw).unwrap_err();
        assert!(why.contains("tapered") && why.contains("diameter"), "{why}");
        // A straight hole does not reach the taper refusal.
        let raw = json!({"kind":"hole","value":{"shape":{}}});
        let row = json!({"shape":{"diameter":4.0}});
        let why = hole(&source, "step", &row, &raw).unwrap_err();
        assert!(!why.contains("tapered"), "{why}");
        let raw = json!({"kind":"hole","value":{"shape":{"far_chamfer":{}}}});
        let why = hole(&source, "step", &row, &raw).unwrap_err();
        assert!(why.contains("far end"), "{why}");
    }

    fn stop(normal: [f64; 3], offset: Option<f64>) -> Value {
        let [x, y, z] = normal;
        let mut stop = json!({"kind":"to_plane","plane":{"origin":{"x":1.0,"y":2.0,"z":10.0},
            "normal":{"x":x,"y":y,"z":z},"u_axis":{"x":1.0,"y":0.0,"z":0.0}}});
        if let Some(offset) = offset {
            stop["offset"] = json!(offset);
        }
        stop
    }

    #[test]
    fn a_plane_end_moves_by_its_offset_along_the_travel() {
        let (up, down) = ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]);
        for looks in [up, down] {
            for (travel, offset, z) in [(up, 2.0, 12.0), (up, -2.0, 8.0), (down, 2.0, 8.0)] {
                let plane = end_plane(&stop(looks, Some(offset)), Some(travel)).unwrap();
                assert_eq!(plane["origin"], json!([1.0, 2.0, z]));
            }
        }
        let still = end_plane(&stop(up, None), None).unwrap();
        assert_eq!(still["origin"], json!([1.0, 2.0, 10.0]));
    }

    #[test]
    fn a_plane_end_offset_without_a_known_way_is_refused() {
        let up = [0.0, 0.0, 1.0];
        assert!(end_plane(&stop(up, Some(2.0)), None).is_err());
        let slanted = stop([0.0, 0.6, 0.8], Some(2.0));
        assert!(end_plane(&slanted, Some(up)).is_err());
    }

    use super::super::loft::tests::with_source;

    fn swept(sketch: &str, op: &str) -> Value {
        json!({"profile": {"kind": "sketch", "value": sketch},
            "direction": {"kind": "profile_normal"}, "start": {"kind": "profile_plane"},
            "extent": {"kind": "one_sided",
                "side": {"termination": {"kind": "blind", "length": 3.0}}},
            "op": op})
    }

    fn extruded(value: &Value) -> Value {
        let row = json!({"kind": "extrude", "value": value});
        let raw = json!({"kind": "extrude", "value": {}});
        with_source(|source| operation(source, "f1", &row, &raw))
    }

    #[test]
    fn several_sketches_in_one_step_are_all_handed_over() {
        let mut row = swept("s1", "new_body");
        row["additional_sweeps"] = json!([{"kind": "extrude", "value": swept("s2", "join")}]);
        let out = extruded(&row);
        assert_eq!(out["kind"], "sweeps_together");
        assert_eq!(out["sweeps"][0]["profile"]["sketch"], "s1");
        assert_eq!(out["sweeps"][1]["profile"]["sketch"], "s2");
        assert_eq!(out["sweeps"][1]["effect"]["result"], "join");
    }

    #[test]
    fn an_extrusion_left_for_its_writer_to_settle_is_unread() {
        assert_eq!(extruded(&swept("s1", "new_body"))["kind"], "extrude");
        for (key, value, word) in [
            ("open_side", json!("left"), "open"),
            ("draft_proof", json!("stored_result"), "draft"),
            ("inner_wire_taper", json!("unstated"), "holes"),
        ] {
            let mut row = swept("s1", "new_body");
            row[key] = value;
            let out = extruded(&row);
            assert_eq!(out["kind"], "unread", "{key}");
            assert!(out["reason"].as_str().unwrap().contains(word), "{out}");
        }
        for (stop, word) in [
            (json!({"kind": "to_face", "extend": true}), "past its edges"),
            (
                json!({"kind": "to_face", "offset": 1.0, "offset_kind": "distance"}),
                "square to the face",
            ),
        ] {
            let mut row = swept("s1", "new_body");
            row["extent"]["side"]["termination"] = stop;
            let out = extruded(&row);
            assert!(out["reason"].as_str().unwrap().contains(word), "{out}");
        }
    }

    #[test]
    fn a_hole_or_a_shell_the_document_cannot_state_is_refused() {
        let raw = json!({"kind": "hole", "value": {}});
        for (key, word) in [
            ("both_sides", "both sides"),
            ("direction_assumed", "which way"),
            ("start", "starts on a plane"),
        ] {
            let why = with_source(|source| hole(source, "f1", &json!({ key: true }), &raw));
            assert!(why.unwrap_err().contains(word), "{key}");
        }
        let row = json!({"thickness": 1.0, "outward": false,
            "removed_faces": {"kind": "produced", "value": {}}});
        let why = with_source(|source| shell(source, "f1", &row, &json!({})));
        assert!(why.unwrap_err().contains("one by one"));
    }

    #[test]
    fn an_unresolved_area_gives_its_own_reason() {
        let row = json!({"kind": "sketch_regions", "value": {"sketch": "s1",
            "regions": [{"kind": "unresolved", "reason": "the area is open"}]}});
        let why = with_source(|source| profile(source, "f1", &row));
        assert_eq!(why.unwrap_err(), "the area is open");
    }

    #[test]
    fn a_new_body_the_file_does_not_state_is_not_handed_over_as_one() {
        let mut out = extruded(&swept("s1", "new_body"));
        assert_eq!(out["effect"]["result"], "new_body");
        unstated_join(&mut out);
        assert_eq!(
            out["effect"],
            json!({"result": "not_stated", "bodies": {"stated": "no"}})
        );
        let mut joined = extruded(&swept("s1", "join"));
        let stated = joined.clone();
        unstated_join(&mut joined);
        assert_eq!(joined, stated);
    }

    /// The fillet or chamfer `raw` of the step `f1`.
    fn blended(raw: &Value) -> Result<Value, String> {
        let mut plan = super::super::bare_plan();
        plan.features.insert(
            "f1".to_owned(),
            Box::leak(Box::new(
                json!({"id": "f1", "definition": {"operation": raw}}),
            )),
        );
        let design = Value::Null;
        let values = BTreeMap::new();
        let unmoved = |_: &str, _: &str| false;
        let source = Source {
            design: &design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: BTreeMap::new(),
            curves: BTreeMap::new(),
            values: &values,
        };
        blend(&source, "f1", raw)
    }

    #[test]
    fn a_blend_takes_only_the_settings_that_are_the_plain_form() {
        let size = json!({"kind": "radius", "value": {"kind": "literal", "value": 2.0}});
        let fillet = |style: &str| {
            json!({"kind": "fillet", "value": {
                "sets": [{"kind": "edges", "edges": {}, "section": {"size": size}}],
                "corner_style": {"kind": style}}})
        };
        assert_eq!(blended(&fillet("rolling_ball")).unwrap()["kind"], "fillet");
        let why = blended(&fillet("setback")).unwrap_err();
        assert!(why.contains("corner_style"), "{why}");

        let distance = json!({"kind": "distance", "value": {"kind": "literal", "value": 1.0}});
        let chamfer = |measure: &str| {
            json!({"kind": "chamfer", "value": {"sets": [{"edges": {}, "size": distance,
                "measure": {"kind": measure}}]}})
        };
        assert_eq!(blended(&chamfer("along_faces")).unwrap()["kind"], "chamfer");
        let why = blended(&chamfer("offset_faces")).unwrap_err();
        assert!(why.contains("measure"), "{why}");
    }
}
