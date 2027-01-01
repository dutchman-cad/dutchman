//! The steps of the history, in the source's order, and the constraints of its sketches.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use super::super::datum;
use super::super::json::{kind, payload, rows, text, vector};
use super::geometry::{self, field3, number, P3};
use super::{
    bodies, coil, dress, faces, loft, loops, picks, repeat, sheet, spatial, threads, transforms,
    Source, Values,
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
        // The projection has one form of draft. The others are read from the design.
        Some("native") if kind(raw) == Some("draft") => dress::draft_sets(source, id, raw),
        // Read from the design, not from the row: a pick that finds no stored edge is handed
        // over with what is known about it, where the row would refuse the whole step.
        _ if matches!(kind(raw), Some("fillet" | "chamfer")) => blend(source, id, raw),
        // The design states a removal of bodies, but the projection has no row for it.
        _ if kind(raw) == Some("delete_bodies") => bodies::delete_bodies(source, id, raw),
        // A move the projection has no row for can still state its motions in order.
        Some("native") if kind(raw) == Some("transform_bodies") => {
            transforms::unprojected(source, id, value, raw)
        }
        // So can a split whose tool the projection has no form for.
        Some("native") if kind(raw) == Some("split") => {
            bodies::unprojected_split(source, id, value, raw)
        }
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
        Some("sheet_fold") => sheet::fold(source, value, raw),
        _ if sheet::is_refused(row, raw) => sheet::refused(source, id, value, raw),
        Some("loft") => loft::loft(source, id, value, raw),
        Some("sweep") => loft::sweep(source, id, value, raw),
        // A radius that changes along the helix, which the row doesn't say.
        Some("coil" | "helical_sweep" | "native") if coil::widens(source, raw) => {
            coil::widening(source, id, raw)
        }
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
    if kind(row) == Some("spatial_sketch_profiles") {
        return spatial::profile(source, payload(row));
    }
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
        .and_then(|frame| field3(frame, "normal"))
        .or_else(|| spatial::profile_normal(source, selected));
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
    "both_sides",
    "start",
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
    let both_sides = row.get("both_sides").is_some();
    if both_sides {
        drills_both_ways(row)?;
    }
    if row.get("direction_assumed").is_some() {
        return Err("which way it is drilled is not stated".to_owned());
    }
    only(row, HOLE)?;
    let start = start_datum(row)
        .map(|start| start_plane(source, id, row, start))
        .transpose()?;
    let exit = bore
        .get("far_chamfer")
        .map(|cone| exit(source, row, cone))
        .transpose()?;
    let mut out = Map::new();
    // A reader of the plain form drills one way only, and with a plain end.
    let name = match (both_sides, exit.is_some()) {
        (true, _) => "hole_both_sides",
        (false, true) => "hole_with_exit",
        (false, false) => "hole",
    };
    out.insert("kind".into(), json!(name));
    let drill = field3(row, "direction");
    let mut places = match row.get("placements").and_then(Value::as_array) {
        Some(places) => places
            .iter()
            .map(|place| {
                // An axis says where the drill runs, but not where it enters.
                Some(json!({"at": field3(place, "position")?,
                    "direction": field3(place, "direction")?}))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("the point where the hole starts is not stated")?,
        None => sketch_places(source, id, row, drill)?,
    };
    let on_a_plane = start.is_some();
    if let Some((step, origin, normal)) = start {
        onto_plane(&mut places, origin, normal)?;
        out.insert("start_plane".into(), json!({"step": step}));
    }
    out.insert("places".into(), json!(places));
    // The depth is measured from this face when the source names one.
    if let Some(face) = row.get("face").filter(|_| !on_a_plane) {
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
    if both_sides {
        // The design has one end for the hole, and both sides have it.
        if let Some(end) = out.get("end").cloned() {
            out.insert("other_end".into(), end);
        }
    }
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
    if head.is_some() && on_a_plane {
        return Err(format!(
            "{APART}, and the design does not state whether its head sits on that plane"
        ));
    }
    if let Some((name, mut sizes)) = head {
        sizes.insert("kind".into(), json!(name));
        out.insert("head".into(), Value::Object(sizes));
    }
    if let Some(exit) = exit {
        out.insert("exit".into(), exit);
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

/// Refuses a hole to both sides of its sketch unless it ends the same way on both.
fn drills_both_ways(row: &Value) -> Result<(), String> {
    let end = row.get("extent").and_then(kind);
    // The design has one depth and doesn't say how it is split between the two sides.
    if !matches!(end, Some("through_all" | "to_first" | "through_next")) {
        return Err(
            "it drills to both sides of its sketch, and how far it goes on each side is not stated"
                .to_owned(),
        );
    }
    if row.get("start").is_some() || row.get("face").is_some() {
        return Err(
            "it drills to both sides of its sketch, but starts on something apart from the sketch"
                .to_owned(),
        );
    }
    if end != Some("through_all") && row.get("bottom").and_then(kind) == Some("angled") {
        return Err(
            "it drills to both sides of its sketch, and which end has the drill point is not stated"
                .to_owned(),
        );
    }
    Ok(())
}

/// The chamfer where a hole leaves the body. The design states two of its three sizes.
fn exit(source: &Source<'_>, row: &Value, cone: &Value) -> Result<Value, String> {
    const FAR: &str = "its bore has a chamfer at the far end";
    if !matches!(
        row.get("extent").and_then(kind),
        Some("through_all" | "to_first" | "through_next")
    ) {
        return Err(format!(
            "{FAR}, and the design does not state that the bore goes through"
        ));
    }
    if row.get("both_sides").is_some() {
        return Err(format!(
            "{FAR}, and it drills to both sides, so which end is meant is not stated"
        ));
    }
    let mut out = Map::new();
    for (key, unit) in [("diameter", "mm"), ("depth", "mm"), ("angle", "rad")] {
        if let Some(stated) = cone.get(key).filter(|stated| !stated.is_null()) {
            out.insert(key.into(), source.stated(Some(stated), unit)?);
        }
    }
    if out.len() < 2 {
        return Err(format!("{FAR}, and its sizes are not completely stated"));
    }
    out.insert("kind".into(), json!("countersink"));
    Ok(Value::Object(out))
}

const APART: &str = "it starts on a plane apart from its sketch";

/// The plane a hole starts on. The row keeps a picked plane where it keeps a picked face.
fn start_datum(row: &Value) -> Option<&Value> {
    row.get("start")
        .or_else(|| row.get("face").filter(|face| kind(face) == Some("datum")))
}

/// The step of the plane a hole starts on, with a point and the normal of that plane.
fn start_plane(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    start: &Value,
) -> Result<(String, P3, P3), String> {
    if row
        .get("face")
        .is_some_and(|face| kind(face) != Some("datum"))
    {
        return Err(format!("{APART} and also on a face"));
    }
    let picked = payload(start);
    let step = text(picked, "feature")
        .filter(|_| kind(start) == Some("datum"))
        .ok_or_else(|| format!("{APART}, and which plane is not known"))?;
    if picked.get("part").is_some_and(|part| !part.is_null()) {
        return Err(format!(
            "{APART} that is only one part of an earlier step, which is not read"
        ));
    }
    let plan = source.plan;
    if plan.component(step) != plan.component(id) {
        return Err(format!("{APART} in another component"));
    }
    plan.features
        .get(step)
        .and_then(|feature| datum::project_in(feature, plan).ok())
        .and_then(|plane| {
            let frame = plane.pointer("/value/frame")?;
            let normal = field3(frame, "normal").and_then(repeat::unit)?;
            Some((step.to_owned(), field3(frame, "origin")?, normal))
        })
        .ok_or_else(|| format!("{APART}, and the place of that plane is not known"))
}

/// Moves the places of a hole along its direction to the plane it starts on.
fn onto_plane(places: &mut [Value], origin: P3, normal: P3) -> Result<(), String> {
    for place in places {
        let (at, way) = field3(place, "at")
            .zip(field3(place, "direction").and_then(repeat::unit))
            .ok_or("which way it is drilled is not stated")?;
        let facing = geometry::dot(way, normal);
        if facing.abs() < 1.0 - 1e-9 {
            return Err(format!("{APART} that it does not meet squarely"));
        }
        let apart = geometry::dot(geometry::along(origin, at, -1.0), normal) / facing;
        if let Some(fields) = place.as_object_mut() {
            fields.insert("at".into(), json!(geometry::along(at, way, apart)));
        }
    }
    Ok(())
}

/// The most points of one sketch a hole is read with.
const MOST_PLACES: usize = 10_000;

/// The points of a whole sketch that a hole is drilled at. The step states which kind of geometry
/// gives a place, so this only lists that geometry, and refuses a sketch where it isn't clear.
fn points_of_sketch<'r>(
    source: &'r Source<'_>,
    id: &str,
    row: &Value,
    sketch: &str,
) -> Result<Vec<&'r str>, String> {
    let partly = source
        .plan
        .features
        .get(id)
        .is_some_and(|feature| feature.get("unstated").is_some());
    let wanted: &[&str] = match text(row, "profile_filter") {
        Some("points") => &["point"],
        Some("circles") => &["circle"],
        Some("arcs") => &["arc"],
        Some("points_and_circles") => &["point", "circle"],
        Some("points_and_arcs") => &["point", "arc"],
        Some("circles_and_arcs") => &["circle", "arc"],
        Some("all") => &["point", "circle", "arc"],
        _ => &[],
    };
    if partly || wanted.is_empty() {
        return Err("which points of its sketch it is drilled at is not stated".to_owned());
    }
    let mut points = Vec::new();
    for entity in rows(source.design, "sketch_entities")
        .filter(|entity| text(entity, "sketch") == Some(sketch))
    {
        // Something of the sketch that is not read could be one more place.
        let (point, shape) = text(entity, "id")
            .and_then(|point| {
                let geometry = source.curves.get(point)?.get("geometry")?;
                Some((point, kind(geometry)?))
            })
            .ok_or(
                "it is drilled at every point of its sketch, and not all of that sketch is read",
            )?;
        if !wanted.contains(&shape) {
            continue;
        }
        // The end of a line is a point too, and a helper point can be left out of the holes.
        let helper = entity.get("construction").and_then(Value::as_bool) == Some(true)
            || rows(entity, "roles").next().is_some();
        if helper {
            return Err(
                "it is drilled at every point of its sketch, and whether that includes helper points and the ends and centers of curves is not stated"
                    .to_owned(),
            );
        }
        if points.len() >= MOST_PLACES {
            return Err("it is drilled at more points than we read".to_owned());
        }
        points.push(point);
    }
    if points.is_empty() {
        return Err("its sketch has no point to drill at".to_owned());
    }
    Ok(points)
}

/// The model positions of holes drilled at sketch points.
fn sketch_places(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    direction: Option<P3>,
) -> Result<Vec<Value>, String> {
    let profile = row.get("profile").unwrap_or(&Value::Null);
    let selected = payload(profile);
    let whole = kind(profile) == Some("sketch");
    let (sketch, points) = if whole {
        let sketch = selected.as_str();
        let points = points_of_sketch(source, id, row, sketch.unwrap_or_default())?;
        (sketch, points.into_iter().map(Some).collect())
    } else if kind(profile) == Some("sketch_entities") {
        let points: Vec<Option<&str>> = rows(selected, "entities").map(Value::as_str).collect();
        (text(selected, "sketch"), points)
    } else {
        return Err("the sketch points it is drilled at are not listed".to_owned());
    };
    let frame = sketch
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
    let mut flat: Vec<[f64; 2]> = Vec::with_capacity(points.len());
    for point in points {
        let geometry = point
            .and_then(|point| source.curves.get(point))
            .and_then(|row| row.get("geometry"))
            .ok_or("a sketch point it is drilled at is missing")?;
        let [u, v] = geometry
            .get("position")
            .or_else(|| geometry.get("center"))
            .and_then(geometry::point2)
            .ok_or("it is drilled at something other than a point or a center")?;
        // Circles around one center are one place of a whole sketch.
        let again = |[a, b]: &[f64; 2]| (a - u).hypot(b - v) <= 1e-6;
        if !(whole && flat.iter().any(again)) {
            flat.push([u, v]);
        }
    }
    Ok(flat
        .into_iter()
        .map(|[u, v]| {
            let at = geometry::along(geometry::along(origin, x, u), y, v);
            json!({"at": at, "direction": direction})
        })
        .collect())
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
        // A row can name the sketch's own axes and origin in the place of a curve's id.
        None => match locus.as_str() {
            Some(own @ ("origin" | "x_axis" | "y_axis")) => json!({"at": own}),
            Some(id) => json!({"curve": id}),
            None => json!({"at": "unread"}),
        },
    }
}

/// The id a constraint has inside a sketch block, when `id` is that of a copy: the block's place
/// and then the length and the id of the constraint in the block.
fn in_block(id: &str) -> Option<&str> {
    id.match_indices('/').find_map(|(at, _)| {
        let (length, name) = id.get(at + 1..)?.split_once(':')?;
        (length.parse::<usize>() == Ok(name.len())).then_some(name)
    })
}

/// Whether a row was copied from a sketch block. The design has no record of its id.
fn from_block(row: &Value) -> bool {
    text(row, "id").is_some_and(|id| in_block(id).is_some())
}

/// A row the design has no record for: a curve the source keeps as a copy of another, or a
/// constraint copied from a sketch block. What such a row leaves out is read from the constraint
/// inside the block, or named in `not_read`.
pub(super) fn copied_constraint(design: &Value, values: &Values<'_>, row: &Value) -> Value {
    let mut out = constraint(values, row);
    let key = match text(&out, "kind") {
        Some("angle") => "sector",
        Some("curvature") => "contact",
        _ => return out,
    };
    // A block can stand in another block, so the id can hold more than one copy.
    let mut id = text(row, "id");
    let record = std::iter::from_fn(|| {
        id = id.and_then(in_block);
        id
    })
    .find_map(|id| {
        rows(design, "sketch_constraints").find(|record| text(record, "id") == Some(id))
    });
    let stated = record
        .and_then(|record| record.get("relation"))
        .map(|relation| {
            payload(relation)
                .get(key)
                .filter(|stated| !stated.is_null())
        });
    // Placing a block doesn't change which angle is meant. Where its curves touch is said by the
    // block's own points, which are not the ones of this copy.
    let read = match stated {
        Some(None) => return out,
        Some(Some(stated)) if key == "sector" => sector(stated).ok(),
        _ => None,
    };
    let Some(fields) = out.as_object_mut() else {
        return out;
    };
    match read {
        Some(read) => {
            fields.insert(key.into(), read);
        }
        None => {
            if let Some(names) = fields
                .entry("not_read")
                .or_insert_with(|| json!([]))
                .as_array_mut()
            {
                names.push(json!(key));
            }
        }
    }
    out
}

const NO_WORDS: &str = "dutchman.history/1 has no words for this constraint yet";
const OWN_KIND: &str =
    "the source has its own kind for this constraint, and we don't know what it means";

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
        // The row leaves out which angle it is and where the curves touch. The design's own record
        // has both, and the caller reads that one when this says `unread`.
        "angle" | "curvature" if !from_block(row) => ("unread", pair("first", "second")),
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
        name @ ("radius" | "diameter" | "major_radius" | "minor_radius") => (name, one()),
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
        out.insert("reason".into(), json!(NO_WORDS));
    }
    if let Some(id) = text(rule, "parameter") {
        if name != "unread" {
            if let Some(value) = values.get(id) {
                let stated = json!({"kind": "parameter", "value": id});
                let mut value = super::dimension(values, *value, unit, Some(&stated));
                // A dimension of zero still belongs to its parameter.
                if let Some(fields) = value.as_object_mut() {
                    fields.insert("parameter".into(), json!(id));
                }
                out.insert("value".into(), value);
            } else {
                out.insert("not_read".into(), json!(["value"]));
            }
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
    let unread = |name: &str, reason: &str| {
        let mut on = Vec::new();
        acted_on(relation, &mut on);
        json!({"kind": "unread", "on": on, "source_kind": name, "reason": reason})
    };
    let mut out = described(design, values, relation).unwrap_or_else(|reason| {
        let native = kind(relation) == Some("native");
        let name = if native {
            text(payload(relation), "kind").unwrap_or("native")
        } else {
            kind(relation).unwrap_or("unknown")
        };
        let mut out = unread(name, &reason);
        if let (true, Some(fields)) = (native, out.as_object_mut()) {
            let stated = native_values(design, values, payload(relation));
            if !stated.is_empty() {
                fields.insert("source_values".into(), json!(stated));
            }
        }
        out
    });
    let active = match record.get("active").filter(|active| !active.is_null()) {
        None => Some(true),
        Some(stated) => switched_on(design, stated),
    };
    // Whether it is on depends on something that is not read.
    if active.is_none() {
        out = unread(
            "unknown activity",
            "whether the source has this constraint switched on is not readable",
        );
    }
    if let Some(fields) = out.as_object_mut() {
        fields.insert(
            "id".into(),
            record.get("id").cloned().unwrap_or(Value::Null),
        );
        if active == Some(false) {
            fields.insert("active".into(), json!(false));
        }
    }
    out
}

/// A flag of the design, also when a parameter holds it or its opposite.
fn switched_on(design: &Value, stated: &Value) -> Option<bool> {
    if let Some(literal) = super::super::json::literal(stated) {
        return literal.as_bool();
    }
    let id = payload(stated).as_str()?;
    let row = super::super::parameters::find(design, id).ok()?;
    let flag = row.get("value").map(payload)?.as_bool()?;
    match kind(stated)? {
        "parameter" => Some(flag),
        "negated" => Some(!flag),
        _ => None,
    }
}

/// The values of a relation of the source's own kind. What each one measures isn't known, so they
/// stay in the source's order and name no meaning.
fn native_values(design: &Value, values: &Values<'_>, native: &Value) -> Vec<Value> {
    rows(native, "values")
        .take(1_000)
        .map(|scalar| {
            let unit = match kind(scalar) {
                Some("length") => "mm",
                Some("angle") => "rad",
                Some("ratio" | "parameter_ratio") => "none",
                _ => return json!({"value": null, "unit": null}),
            };
            stated_size(design, values, Some(payload(scalar)), unit)
                .ok()
                .and_then(|(size, _)| size)
                .unwrap_or_else(|| json!({"value": null, "unit": unit}))
        })
        .collect()
}

/// A size of a constraint and whether it drives the sketch. The size is `None` when the parameter
/// it is bound to is known and holds no number.
pub(super) fn stated_size(
    design: &Value,
    values: &Values<'_>,
    stated: Option<&Value>,
    unit: &str,
) -> Result<(Option<Value>, bool), String> {
    let stated = stated
        .filter(|stated| !stated.is_null())
        .ok_or("its value is not stated")?;
    let negated = kind(stated) == Some("negated");
    let parameter = (negated || kind(stated) == Some("parameter"))
        .then(|| payload(stated).as_str())
        .flatten();
    let row = parameter.and_then(|id| super::super::parameters::find(design, id).ok());
    let drives = row.is_none_or(|row| {
        row.pointer("/definition/kind").and_then(Value::as_str) != Some("driven")
    });
    let number = match super::super::parameters::bound(design, stated) {
        Ok(Some(bound)) => bound.value,
        Ok(None) => super::super::json::number(stated)?,
        Err(_) if row.is_some() => return Ok((None, drives)),
        Err(reason) => return Err(reason),
    };
    // The design can name a parameter with or without the document it is in. The module gets the id
    // that `parameters` lists.
    let own = row.and_then(|row| text(row, "id")).or(parameter);
    let listed = own.map(|id| json!({"kind": kind(stated), "value": id}));
    let mut size = super::dimension(values, number, unit, listed.as_ref());
    // A dimension of zero still belongs to its parameter.
    if let (Some(id), Some(fields)) = (own, size.as_object_mut()) {
        fields.insert("parameter".into(), json!(id));
        if negated {
            fields.insert("factor".into(), json!(-1.0));
        }
    }
    Ok((Some(size), drives))
}

/// A relation of the design in this schema's words, or why it has none.
fn described(design: &Value, values: &Values<'_>, relation: &Value) -> Result<Value, String> {
    let value = payload(relation);
    let point = |key: &str| {
        value
            .get(key)
            .filter(|stated| !stated.is_null())
            .ok_or_else(|| "the file doesn't state everything it acts on".to_owned())
            .and_then(named_operand)
    };
    let form = kind(relation).ok_or("the file doesn't state what it is")?;
    let mut more = Map::new();
    // The field that holds its size, and the unit.
    let mut sized: Option<(&str, &str)> = None;
    let (name, on) = match form {
        "coincident" | "concentric" | "collinear" | "parallel" | "perpendicular" => {
            (form, vec![point("a")?, point("b")?])
        }
        "tangent" | "curvature" => {
            if let Some(contact) = value.get("contact").filter(|v| !v.is_null()) {
                more.insert("contact".into(), touching(contact)?);
            }
            (form, vec![point("a")?, point("b")?])
        }
        "horizontal" | "vertical" => {
            let mut on = vec![point("a")?];
            if value.get("b").is_some_and(|b| !b.is_null()) {
                on.push(point("b")?);
            }
            (form, on)
        }
        "midpoint" => (form, vec![curve_id(value.get("point"))?, point("of")?]),
        "symmetric" => (form, vec![point("a")?, point("b")?, point("about")?]),
        "equal" => (
            form,
            rows(value, "members")
                .map(named_operand)
                .collect::<Result<Vec<_>, String>>()?,
        ),
        "equal_distance" => {
            let mut on = Vec::with_capacity(4);
            for key in ["first", "second"] {
                let Some([a, b]) = value.get(key).and_then(Value::as_array).map(Vec::as_slice)
                else {
                    return Err("one of its two distances has no two ends".to_owned());
                };
                on.extend([named_operand(a)?, named_operand(b)?]);
            }
            (form, on)
        }
        "fixed" => (form, vec![point("of")?]),
        "fixed_length" | "fixed_angle" => (form, curve_ids(value.get("of"))?),
        "length" => {
            sized = Some(("value", "mm"));
            (form, curve_ids(value.get("of"))?)
        }
        "distance" => {
            sized = Some(("value", "mm"));
            let doubled = value.get("doubled").and_then(Value::as_bool) == Some(true);
            let axis = value.get("along").filter(|along| !along.is_null());
            let name = match (axis.map(|axis| kind(axis).unwrap_or_default()), doubled) {
                (None | Some("aligned"), false) => "distance",
                (None | Some("aligned"), true) => "doubled_distance",
                (Some("horizontal"), false) => "horizontal_distance",
                (Some("vertical"), false) => "vertical_distance",
                (Some(along @ ("horizontal" | "vertical")), true) => {
                    let own = if along == "horizontal" {
                        "x_axis"
                    } else {
                        "y_axis"
                    };
                    more.insert("along".into(), json!({"at": own}));
                    "doubled_distance"
                }
                (Some("along"), doubled) => {
                    let line = axis.map_or(&Value::Null, payload);
                    more.insert("along".into(), named_operand(line)?);
                    if doubled {
                        "doubled_distance"
                    } else {
                        "distance_along"
                    }
                }
                _ => return Err("the way its distance is measured is not readable".to_owned()),
            };
            (name, vec![point("a")?, point("b")?])
        }
        "radial" => {
            sized = Some(("value", "mm"));
            let name = match text(value, "measure") {
                Some(name @ ("radius" | "diameter" | "major_radius" | "minor_radius")) => name,
                _ => return Err("what its value measures is not readable".to_owned()),
            };
            (name, vec![curve_id(value.get("of"))?])
        }
        "angle" => {
            sized = Some(("value", "rad"));
            if let Some(stated) = value.get("sector").filter(|v| !v.is_null()) {
                more.insert("sector".into(), sector(stated)?);
            }
            let between = value.get("between").unwrap_or(&Value::Null);
            match kind(between) {
                Some("between") => {
                    let Some([a, b]) = payload(between).as_array().map(Vec::as_slice) else {
                        return Err("it isn't stated between two lines".to_owned());
                    };
                    ("angle", vec![named_operand(a)?, named_operand(b)?])
                }
                Some("sweep") => ("arc_angle", vec![curve_id(Some(payload(between)))?]),
                Some("points") => {
                    let on = curve_ids(Some(payload(between)))?;
                    if on.len() != 3 {
                        return Err("it isn't stated between three points".to_owned());
                    }
                    ("angle_at_point", on)
                }
                _ => return Err("what its angle is between is not readable".to_owned()),
            }
        }
        "offset" => {
            sized = Some(("distance", "mm"));
            let mut on = Vec::new();
            let mut pairs = Vec::new();
            for pair in rows(value, "pairs") {
                let Some([from, to]) = pair.as_array().map(Vec::as_slice) else {
                    return Err("one of its pairs of curves is not readable".to_owned());
                };
                let (from, to) = (curve_id(Some(from))?, curve_id(Some(to))?);
                pairs.push(json!({"source": from.get("curve"), "result": to.get("curve")}));
                on.extend([from, to]);
            }
            more.insert("pairs".into(), json!(pairs));
            (form, on)
        }
        "pattern" => copies(design, values, value, &mut more)?,
        "polygon" => {
            more.insert("center".into(), curve_id(value.get("center"))?);
            let circle = match value.get("circle").filter(|circle| !circle.is_null()) {
                Some(circle) => curve_id(Some(circle))?,
                None => Value::Null,
            };
            more.insert("circle".into(), circle);
            let touches = value
                .get("inscribed")
                .and_then(Value::as_bool)
                .map(|inscribed| if inscribed { "edges" } else { "corners" });
            more.insert("circle_touches".into(), json!(touches));
            (form, curve_ids(value.get("edges"))?)
        }
        "slot" => {
            let shape = match value.get("kind").and_then(kind) {
                Some(shape @ ("straight" | "center_straight" | "arc" | "center_arc")) => shape,
                _ => return Err("the source has its own kind of slot here".to_owned()),
            };
            more.insert("slot".into(), json!(shape));
            more.insert("centers".into(), json!(curve_ids(value.get("centers"))?));
            (form, curve_ids(value.get("edges"))?)
        }
        "pierce" => (form, vec![curve_id(value.get("point"))?, point("curve")?]),
        "weight" => {
            let pole = value.get("pole").and_then(Value::as_str);
            let helper = curve_id(value.get("pole"))?;
            // Which pole it is, when the helper says so once.
            let mut places = rows(design, "sketch_entities")
                .filter(|row| pole.is_some() && text(row, "id") == pole)
                .flat_map(|row| rows(row, "roles"))
                .filter(|role| role.get("role").and_then(kind) == Some("pole"));
            if let (Some(place), None) = (places.next(), places.next()) {
                more.insert(
                    "pole".into(),
                    json!({"curve": place.get("of"),
                        "index": place.get("role").map(payload)}),
                );
            }
            let (weight, drives) = stated_size(design, values, value.get("value"), "none")?;
            more.insert("weight".into(), without_unit(weight));
            more.insert("drives".into(), json!(drives));
            ("pole_weight", vec![helper])
        }
        "native" => return Err(OWN_KIND.to_owned()),
        _ => return Err(NO_WORDS.to_owned()),
    };
    if on.is_empty() {
        return Err("the file doesn't state what it acts on".to_owned());
    }
    let mut out = Map::new();
    out.insert("kind".into(), json!(name));
    out.insert("on".into(), json!(on));
    out.extend(more);
    if let Some((key, unit)) = sized {
        let (size, drives) = stated_size(design, values, value.get(key), unit)?;
        match size {
            Some(size) => out.insert("value".into(), size),
            None => out.insert("not_read".into(), json!(["value"])),
        };
        out.insert("drives".into(), json!(drives));
    }
    Ok(Value::Object(out))
}

/// A number that has no unit, as counts are written.
fn without_unit(size: Option<Value>) -> Value {
    let Some(mut size) = size else {
        return Value::Null;
    };
    if let Some(fields) = size.as_object_mut() {
        fields.remove("unit");
    }
    size
}

/// Where two curves touch: at a point on both, or at an end of each. The points are curves of the
/// sketch.
fn touching(contact: &Value) -> Result<Value, String> {
    let points = match (kind(contact), payload(contact)) {
        (Some("via"), id) => vec![curve_id(Some(id))?],
        (Some("ends"), ends) => curve_ids(Some(ends))?,
        _ => Vec::new(),
    };
    match points.as_slice() {
        [_] => Ok(json!({"kind": "point", "points": points})),
        [_, _] => Ok(json!({"kind": "ends", "points": points})),
        _ => Err("where its curves touch is not readable".to_owned()),
    }
}

/// Which of the angles between two directions the value is.
fn sector(stated: &Value) -> Result<Value, String> {
    let flag = |key: &str| payload(stated).get(key).and_then(Value::as_bool);
    match kind(stated) {
        Some(name @ ("minor" | "major")) => Ok(json!({"kind": name})),
        Some("directed") => flag("second_reversed")
            .zip(flag("clockwise"))
            .map(|(reversed, clockwise)| {
                json!({"kind": "directed", "second_reversed": reversed, "clockwise": clockwise})
            })
            .ok_or_else(|| "which angle it means is not readable".to_owned()),
        Some("native") => Ok(json!({"kind": "unread",
            "source_kind": payload(stated).as_str().unwrap_or("native")})),
        _ => Err("which angle it means is not readable".to_owned()),
    }
}

/// The copies a pattern in a sketch keeps in place. Returns its kind and the curves it repeats.
fn copies(
    design: &Value,
    values: &Values<'_>,
    value: &Value,
    more: &mut Map<String, Value>,
) -> Result<(&'static str, Vec<Value>), String> {
    let seeds = curve_ids(value.get("seeds"))?;
    let layout = value.get("layout").unwrap_or(&Value::Null);
    let shape = payload(layout);
    let name = match kind(layout) {
        Some("linear") => {
            let runs = rows(shape, "directions")
                .map(|axis| {
                    let mut run = Map::new();
                    let (along, reversed, angle) = match axis
                        .get("direction")
                        .filter(|direction| !direction.is_null())
                    {
                        None => (Value::Null, Value::Null, Value::Null),
                        Some(direction) => match kind(direction) {
                            Some("along") => {
                                let line = payload(direction);
                                (
                                    named_operand(line.get("line").unwrap_or(&Value::Null))?,
                                    json!(line.get("reversed").and_then(Value::as_bool)),
                                    Value::Null,
                                )
                            }
                            Some("angle") => (
                                Value::Null,
                                Value::Null,
                                stated_size(design, values, Some(payload(direction)), "rad")?
                                    .0
                                    .ok_or("the angle of its direction is not readable")?,
                            ),
                            _ => return Err("one of its directions is not readable".to_owned()),
                        },
                    };
                    run.insert("along".into(), along);
                    run.insert("reversed".into(), reversed);
                    run.insert("angle".into(), angle);
                    spaced(design, values, axis, "mm", &mut run)?;
                    Ok(Value::Object(run))
                })
                .collect::<Result<Vec<_>, String>>()?;
            if runs.is_empty() {
                return Err("the file states no direction for its copies".to_owned());
            }
            more.insert("runs".into(), json!(runs));
            "linear_pattern"
        }
        Some("circular") => {
            let center = named_operand(shape.get("center").unwrap_or(&Value::Null))?;
            more.insert("center".into(), center);
            let mut run = Map::new();
            spaced(design, values, shape, "rad", &mut run)?;
            more.insert("runs".into(), json!([run]));
            "circular_pattern"
        }
        _ => return Err("the source has its own kind of layout for its copies".to_owned()),
    };
    let instances = rows(value, "instances")
        .map(|copy| {
            let index = copy
                .get("index")
                .and_then(Value::as_array)
                .filter(|index| index.iter().all(Value::is_i64))
                .ok_or("one of its copies has no place in the pattern")?;
            let suppressed = copy.get("suppressed").and_then(Value::as_bool) == Some(true);
            // A copy the source left out has no curves.
            let curves: Vec<Value> = if suppressed {
                Vec::new()
            } else {
                curve_ids(copy.get("entities"))?
                    .iter()
                    .filter_map(|curve| curve.get("curve").cloned())
                    .collect()
            };
            if !suppressed && curves.len() != seeds.len() {
                return Err("one of its copies doesn't have every curve".to_owned());
            }
            Ok(json!({"index": index, "curves": curves, "suppressed": suppressed}))
        })
        .collect::<Result<Vec<_>, String>>()?;
    more.insert("instances".into(), json!(instances));
    Ok((name, seeds))
}

/// Adds the `count`, `spacing`, and `sides` of a run of copies. A part the file doesn't state is
/// `null`, because the copies themselves are listed with their curves.
fn spaced(
    design: &Value,
    values: &Values<'_>,
    axis: &Value,
    unit: &str,
    run: &mut Map<String, Value>,
) -> Result<(), String> {
    let (count, spacing) = spacing(design, values, axis.get("spacing"), unit)?;
    run.insert("count".into(), count);
    run.insert("spacing".into(), spacing);
    let sides = match axis.get("sides").filter(|sides| !sides.is_null()) {
        None => Value::Null,
        Some(sides) => match kind(sides) {
            Some(side @ ("one" | "against")) => json!({"kind": side}),
            Some("symmetric") => {
                let measure = |key: &str| match text(payload(sides), key) {
                    Some(of @ ("per_side" | "total")) => json!(of),
                    _ => Value::Null,
                };
                json!({"kind": "symmetric", "count_is": measure("count"),
                    "distance_is": measure("extent")})
            }
            Some("reverse") => {
                let (count, spacing) = spacing_of(design, values, payload(sides), unit)?;
                json!({"kind": "both", "count": count, "spacing": spacing})
            }
            _ => return Err("the sides its copies go to are not readable".to_owned()),
        },
    };
    run.insert("sides".into(), sides);
    Ok(())
}

fn spacing(
    design: &Value,
    values: &Values<'_>,
    stated: Option<&Value>,
    unit: &str,
) -> Result<(Value, Value), String> {
    match stated.filter(|stated| !stated.is_null()) {
        Some(stated) => spacing_of(design, values, stated, unit),
        None => Ok((Value::Null, Value::Null)),
    }
}

/// The count and the spacing of a run, in the words of the pattern steps.
fn spacing_of(
    design: &Value,
    values: &Values<'_>,
    stated: &Value,
    unit: &str,
) -> Result<(Value, Value), String> {
    let body = payload(stated);
    let part = |key: &str, unit: &str| -> Result<Value, String> {
        match body.get(key).filter(|part| !part.is_null()) {
            None => Ok(Value::Null),
            Some(part) => {
                let (size, _) = stated_size(design, values, Some(part), unit)?;
                Ok(size.unwrap_or(Value::Null))
            }
        }
    };
    let count = || part("count", "none").map(|count| without_unit(Some(count)));
    let turn = std::f64::consts::TAU;
    Ok(match kind(stated) {
        Some("pitch") => (
            count()?,
            json!({"kind": "pitch", "pitch": part("pitch", unit)?}),
        ),
        Some("span") => {
            let span = part("span", unit)?;
            let angle = number(&span, "value").filter(|_| unit == "rad");
            if angle.is_some_and(|angle| (angle + turn).abs() <= 1e-9) {
                return Err(
                    "its copies go around a full turn backward, which is not described yet"
                        .to_owned(),
                );
            }
            // Over a full turn the last copy doesn't stand on the first.
            let spacing = if angle.is_some_and(|angle| (angle - turn).abs() <= 1e-9) {
                json!({"kind": "full_turn"})
            } else {
                json!({"kind": "span", "span": span})
            };
            (count()?, spacing)
        }
        Some("pitch_span") => (
            Value::Null,
            json!({"kind": "pitch_and_span", "pitch": part("pitch", unit)?,
                "span": part("span", unit)?}),
        ),
        Some("fit") if unit == "rad" => (count()?, json!({"kind": "full_turn"})),
        Some("list") => {
            let gaps = body
                .as_array()
                .ok_or("the distances between its copies are not readable")?
                .iter()
                .map(|gap| {
                    if gap.is_null() {
                        return Ok(Value::Null);
                    }
                    stated_size(design, values, Some(gap), unit)?
                        .0
                        .ok_or_else(|| "a distance between its copies is not readable".to_owned())
                })
                .collect::<Result<Vec<_>, String>>()?;
            (Value::Null, json!({"kind": "gaps", "gaps": gaps}))
        }
        _ => return Err("the spacing of its copies has no description yet".to_owned()),
    })
}

/// A curve or a point of the sketch that a relation names by its id alone.
fn curve_id(stated: Option<&Value>) -> Result<Value, String> {
    stated
        .and_then(Value::as_str)
        .map(|id| json!({"curve": id}))
        .ok_or_else(|| "the file doesn't state everything it acts on".to_owned())
}

fn curve_ids(stated: Option<&Value>) -> Result<Vec<Value>, String> {
    stated
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|id| curve_id(Some(id)))
        .collect()
}

/// [`stated_operand`], or why the operand has no words here.
fn named_operand(operand: &Value) -> Result<Value, String> {
    stated_operand(operand).ok_or_else(|| {
        let why = if kind(operand) == Some("model") {
            "it acts on a part of the model, such as a face or an edge, that we can't name here yet"
        } else {
            "something it acts on is not readable"
        };
        why.to_owned()
    })
}

/// What a design operand names, when it is a curve or a point of the sketch, its origin, one
/// of its axes, an origin plane or axis of the model, or a curve of another sketch.
fn stated_operand(operand: &Value) -> Option<Value> {
    if kind(operand)? == "model" {
        return model_operand(payload(operand));
    }
    let named = payload(operand).as_str()?;
    match kind(operand)? {
        "entity" => Some(json!({"curve": named})),
        "frame" if matches!(named, "origin" | "x_axis" | "y_axis") => Some(json!({"at": named})),
        _ => None,
    }
}

/// One thing outside the sketch, when the selection names just that and nothing narrows it, such
/// as a placed instance or a container with an origin of its own.
fn model_operand(selection: &Value) -> Option<Value> {
    let picks = selection.get("picks")?;
    let ("named", [pick]) = (kind(picks)?, payload(picks).as_array()?.as_slice()) else {
        return None;
    };
    if ["context", "domain", "resolution"]
        .iter()
        .any(|key| pick.get(*key).is_some_and(|stated| !stated.is_null()))
    {
        return None;
    }
    let target = pick.get("target")?;
    match kind(target)? {
        "principal" => {
            let value = payload(target);
            if value.get("container").is_some_and(|own| !own.is_null()) {
                return None;
            }
            let entity = text(value, "entity").filter(|entity| *entity != "frame")?;
            Some(json!({"at": "model", "principal": entity}))
        }
        "sketch_entity" => {
            Some(json!({"at": "other_sketch", "other_curve": payload(target).as_str()?}))
        }
        _ => None,
    }
}

/// The fields of a relation that name curves by their ids alone.
const BARE: &[&str] = &[
    "center", "centers", "circle", "curve", "edges", "entities", "of", "pairs", "point", "pole",
    "seeds",
];

/// Every curve and point a relation names, for one this schema cannot describe.
fn acted_on(value: &Value, on: &mut Vec<Value>) {
    let add = |operand: Value, on: &mut Vec<Value>| {
        if on.len() < 1_000 && !on.contains(&operand) {
            on.push(operand);
        }
    };
    match value {
        Value::Array(list) => list.iter().for_each(|item| acted_on(item, on)),
        Value::Object(fields) => {
            if let Some(operand) = stated_operand(value) {
                add(operand, on);
                return;
            }
            // What a selection of the model holds are not curves of the sketch.
            if kind(value) == Some("model") {
                return;
            }
            let ids = matches!(kind(value), Some("via" | "ends" | "points" | "sweep"));
            for (key, item) in fields {
                if BARE.contains(&key.as_str()) || (ids && key == "value") {
                    let mut left = vec![item];
                    while let Some(item) = left.pop() {
                        match item {
                            Value::String(id) => add(json!({"curve": id}), on),
                            // Taken from the end, so the first one comes first.
                            Value::Array(list) => left.extend(list.iter().rev()),
                            other => acted_on(other, on),
                        }
                    }
                } else {
                    acted_on(item, on);
                }
            }
        }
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
            space: super::super::Space::default(),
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
            space: super::super::Space::default(),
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

    /// The hole `row` of a step after the plane step `p`, which lies at a height of 4.
    fn drilled_after_plane(row: &Value, normal: Value) -> Result<Value, String> {
        let mut plan = super::super::bare_plan();
        plan.features.insert(
            "p".to_owned(),
            Box::leak(Box::new(
                json!({"id": "p", "definition": {"operation": {"kind": "datum", "value": {
                    "element": {"kind": "plane", "value": {"inputs": [], "after": [],
                        "resolved_in": {}, "resolved": {
                            "origin": {"x": 9.0, "y": 9.0, "z": 4.0}, "normal": normal,
                            "x_axis": {"x": 0.0, "y": 1.0, "z": 0.0}}}},
                    "native_options": {}, "source_settings": {}}}}}),
            )),
        );
        let design = Value::Null;
        let values = BTreeMap::new();
        let unmoved = |_: &str, _: &str| true;
        let source = Source {
            space: super::super::Space::default(),
            design: &design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: BTreeMap::new(),
            curves: BTreeMap::new(),
            values: &values,
        };
        hole(&source, "f1", row, &json!({"kind": "hole", "value": {}}))
    }

    fn drill_row(extent: Value) -> Value {
        json!({"shape": {"diameter": 5.0}, "extent": extent, "placements": [
            {"position": {"x": 1.0, "y": 2.0, "z": 10.0},
                "direction": {"x": 0.0, "y": 0.0, "z": -1.0}}]})
    }

    fn up() -> Value {
        json!({"x": 0.0, "y": 0.0, "z": 1.0})
    }

    #[test]
    fn a_hole_that_starts_on_a_plane_has_its_places_on_that_plane() {
        let mut row = drill_row(json!({"kind": "blind", "length": 3.0}));
        let plain = drilled_after_plane(&row, up()).unwrap();
        assert_eq!(plain["kind"], "hole");
        assert_eq!(plain["places"][0]["at"], json!([1.0, 2.0, 10.0]));
        assert!(plain.get("start_plane").is_none() && plain.get("other_end").is_none());
        // The projection puts a picked plane where it puts a picked face.
        row["face"] = json!({"kind": "datum", "value": {"feature": "p"}});
        let mut expected = plain;
        expected["places"][0]["at"] = json!([1.0, 2.0, 4.0]);
        expected["start_plane"] = json!({"step": "p"});
        let out = drilled_after_plane(&row, up()).unwrap();
        assert_eq!(out, expected);
        assert!(out.get("start_faces").is_none());
        // Which way the plane itself faces changes nothing.
        let down = json!({"x": 0.0, "y": 0.0, "z": -1.0});
        assert_eq!(drilled_after_plane(&row, down).unwrap(), expected);
    }

    #[test]
    fn a_start_plane_that_leaves_the_start_open_is_refused() {
        let mut row = drill_row(json!({"kind": "through_all"}));
        row["face"] = json!({"kind": "datum", "value": {"feature": "p"}});
        let why = drilled_after_plane(&row, json!({"x": 0.6, "y": 0.0, "z": 0.8})).unwrap_err();
        assert!(why.contains("does not meet squarely"), "{why}");
        for (key, value, word) in [
            (
                "face",
                json!({"kind": "datum", "value": {"feature": "p", "part": "front"}}),
                "one part",
            ),
            (
                "face",
                json!({"kind": "datum", "value": {"feature": "missing"}}),
                "the place of that plane",
            ),
            (
                "shape",
                json!({"diameter": 5.0, "construction": {"kind": "form", "value": {"kind":
                    {"kind": "counterbore", "diameter": 9.0, "depth": 2.0}}}}),
                "its head",
            ),
        ] {
            let mut row = row.clone();
            row[key] = value;
            let why = drilled_after_plane(&row, up()).unwrap_err();
            assert!(why.contains(word), "{word}: {why}");
        }
        row["start"] = row["face"].take();
        row["face"] = json!({"kind": "faces", "value": ["f"]});
        let why = drilled_after_plane(&row, up()).unwrap_err();
        assert!(why.contains("also on a face"), "{why}");
    }

    /// Where a hole on the whole sketch `s` starts, or why it is refused.
    fn drilled_at_sketch(filter: &str, entities: &Value, partly: bool) -> Result<Value, String> {
        let mut plan = super::super::bare_plan();
        let mut feature = json!({"id": "f1"});
        if partly {
            feature["unstated"] = json!(["positions"]);
        }
        plan.features
            .insert("f1".to_owned(), Box::leak(Box::new(feature)));
        let design = json!({"sketch_entities": entities});
        let sketch = json!({"placement": {"kind": "resolved", "frame": {
            "origin": {"x": 0.0, "y": 0.0, "z": 5.0},
            "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
            "u_axis": {"x": 0.0, "y": 1.0, "z": 0.0}}}});
        let values = BTreeMap::new();
        let unmoved = |_: &str, _: &str| true;
        let source = Source {
            space: super::super::Space::default(),
            design: &design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: BTreeMap::from([("s", &sketch)]),
            curves: rows(&design, "sketch_entities")
                .filter(|entity| entity.get("geometry").is_some())
                .filter_map(|entity| Some((text(entity, "id")?, entity)))
                .collect(),
            values: &values,
        };
        let row = json!({"shape": {"diameter": 5.0}, "extent": {"kind": "through_all"},
            "direction": {"x": 0.0, "y": 0.0, "z": -1.0},
            "profile": {"kind": "sketch", "value": "s"}, "profile_filter": filter});
        let out = hole(&source, "f1", &row, &json!({"kind": "hole", "value": {}}))?;
        Ok(out["places"].clone())
    }

    fn sketch_point(id: &str, u: f64, v: f64) -> Value {
        json!({"id": id, "sketch": "s", "construction": false,
            "geometry": {"kind": "point", "position": {"u": u, "v": v}}})
    }

    fn sketch_circle(id: &str, u: f64, v: f64, radius: f64) -> Value {
        json!({"id": id, "sketch": "s", "construction": false,
            "geometry": {"kind": "circle", "center": {"u": u, "v": v}, "radius": radius}})
    }

    #[test]
    fn a_hole_on_a_whole_sketch_lists_the_points_that_give_its_places() {
        let mut elsewhere = sketch_point("p9", 9.0, 9.0);
        elsewhere["sketch"] = json!("t");
        let entities = json!([
            sketch_point("p1", 2.0, 0.0),
            sketch_circle("c1", 0.0, 3.0, 1.0),
            sketch_circle("c2", 0.0, 3.0, 2.0),
            elsewhere
        ]);
        let place = |at: [f64; 3]| json!({"at": at, "direction": [0.0, 0.0, -1.0]});
        // The first axis of the sketch is Y, and the second is -X.
        let point = place([0.0, 2.0, 5.0]);
        let center = place([-3.0, 0.0, 5.0]);
        for (filter, places) in [
            ("points", json!([point])),
            ("circles", json!([center])),
            ("all", json!([point, center])),
        ] {
            assert_eq!(
                drilled_at_sketch(filter, &entities, false).unwrap(),
                places,
                "{filter}"
            );
        }
        let why = drilled_at_sketch("arcs", &entities, false).unwrap_err();
        assert!(why.contains("no point to drill at"), "{why}");
        for (filter, partly) in [("points", true), ("sideways", false)] {
            let why = drilled_at_sketch(filter, &entities, partly).unwrap_err();
            assert!(why.contains("which points of its sketch"), "{why}");
        }
    }

    #[test]
    fn a_hole_on_a_whole_sketch_that_leaves_a_place_open_is_refused() {
        let mut helper = sketch_point("p2", 4.0, 0.0);
        helper["construction"] = json!(true);
        let mut end = sketch_point("p2", 4.0, 0.0);
        end["roles"] = json!([{"of": "l1", "role": {"kind": "end"}}]);
        let mut unread = sketch_point("p2", 4.0, 0.0);
        if let Some(fields) = unread.as_object_mut() {
            fields.remove("geometry");
        }
        for (other, word) in [
            (helper, "helper points"),
            (end, "helper points"),
            (unread, "not all of that sketch"),
        ] {
            let entities = json!([sketch_point("p1", 2.0, 0.0), other]);
            let why = drilled_at_sketch("points", &entities, false).unwrap_err();
            assert!(why.contains(word), "{why}");
        }
        // A helper that gives no place changes nothing.
        let mut helper = sketch_circle("c1", 4.0, 0.0, 1.0);
        helper["construction"] = json!(true);
        let entities = json!([sketch_point("p1", 2.0, 0.0), helper]);
        assert!(drilled_at_sketch("points", &entities, false).is_ok());
    }

    #[test]
    fn a_through_hole_with_a_chamfer_where_it_leaves_has_two_of_its_sizes() {
        let lit = |value: f64| json!({"kind": "literal", "value": value});
        let run = |row: &Value, cone: Value| {
            let raw = json!({"kind": "hole", "value": {"shape": {"far_chamfer": cone}}});
            with_source(|source| hole(source, "f1", row, &raw))
        };
        let mut row = drill_row(json!({"kind": "through_all"}));
        let out = run(&row, json!({"diameter": lit(8.0), "angle": lit(1.5)})).unwrap();
        assert_eq!(out["kind"], "hole_with_exit");
        assert_eq!(out["end"], json!({"kind": "through_all"}));
        assert_eq!(
            out["exit"],
            json!({"kind": "countersink", "diameter": {"value": 8.0, "unit": "mm"},
                "angle": {"value": 1.5, "unit": "rad"}})
        );
        let why = run(&row, json!({"diameter": lit(8.0)})).unwrap_err();
        assert!(why.contains("not completely stated"), "{why}");
        row["both_sides"] = json!(true);
        let sizes = json!({"diameter": lit(8.0), "depth": lit(1.0)});
        let why = run(&row, sizes.clone()).unwrap_err();
        assert!(why.contains("which end is meant"), "{why}");
        let row = drill_row(json!({"kind": "blind", "length": 3.0}));
        let why = run(&row, sizes).unwrap_err();
        assert!(why.contains("goes through"), "{why}");
    }

    #[test]
    fn a_hole_to_both_sides_has_an_end_on_each_side() {
        for (extent, end) in [("through_all", "through_all"), ("to_first", "next")] {
            let mut row = drill_row(json!({"kind": extent}));
            let mut expected = drilled_after_plane(&row, up()).unwrap();
            row["both_sides"] = json!(true);
            expected["kind"] = json!("hole_both_sides");
            expected["other_end"] = json!({"kind": end});
            assert_eq!(drilled_after_plane(&row, up()).unwrap(), expected);
        }
    }

    #[test]
    fn a_hole_to_both_sides_that_leaves_an_end_open_is_refused() {
        let both = |extent: Value| {
            let mut row = drill_row(extent);
            row["both_sides"] = json!(true);
            row
        };
        let deep = both(json!({"kind": "blind", "length": 3.0}));
        let why = drilled_after_plane(&deep, up()).unwrap_err();
        assert!(why.contains("how far it goes on each side"), "{why}");
        let mut apart = both(json!({"kind": "through_all"}));
        apart["face"] = json!({"kind": "datum", "value": {"feature": "p"}});
        let why = drilled_after_plane(&apart, up()).unwrap_err();
        assert!(why.contains("apart from the sketch"), "{why}");
        let mut pointed = both(json!({"kind": "to_first"}));
        pointed["bottom"] = json!({"kind": "angled", "included_angle": 2.0});
        let why = drilled_after_plane(&pointed, up()).unwrap_err();
        assert!(why.contains("the drill point"), "{why}");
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
            space: super::super::Space::default(),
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
    const GAP: &str = "test:design:parameter#1";
    const EMPTY: &str = "test:design:parameter#2";

    fn curve_of(n: u32) -> String {
        format!("test:design:sketch-entity#{n}")
    }

    fn whole(n: u32) -> Value {
        json!({"kind": "entity", "value": curve_of(n)})
    }

    /// What a module gets for a relation of the design. The relation has to be one the design
    /// layer can hold.
    fn related(kind: &str, value: &Value) -> Value {
        let relation = json!({"kind": kind, "value": value});
        let _: cadmpeg_ir::design::ops::sketch::SketchRelation<
            cadmpeg_ir::design::ops::sketch::Planar,
        > = serde_json::from_value(relation.clone()).unwrap();
        recorded(&json!({"id": "c", "relation": relation}))
    }

    fn recorded(record: &Value) -> Value {
        let size = |id: &str, kind: &str, value: Value| {
            json!({"id": id, "name": id, "definition": {"kind": kind}, "value": value,
                "kind": {"kind": "quantity",
                    "value": {"length": 1, "mass": 0, "angle": 0, "time": 0}}})
        };
        let design = json!({
            "parameters": [
                size(GAP, "driven", json!({"kind": "number", "value": 3.0})),
                size(EMPTY, "free", Value::Null),
                {"id": "on", "value": {"kind": "boolean", "value": true}},
            ],
            "sketch_entities": [{"id": curve_of(9),
                "roles": [{"of": curve_of(8), "role": {"kind": "pole", "value": 2}}]}]});
        let values = BTreeMap::from([(GAP, 3.0)]);
        stated_constraint(&design, &values, record)
    }

    fn lit(value: f64) -> Value {
        json!({"kind": "literal", "value": value})
    }

    #[test]
    fn relations_of_two_curves_keep_what_they_act_on() {
        let on = json!([{"curve": curve_of(1)}, {"curve": curve_of(2)}]);
        for kind in [
            "coincident",
            "concentric",
            "collinear",
            "parallel",
            "perpendicular",
            "tangent",
            "curvature",
            "horizontal",
            "vertical",
        ] {
            assert_eq!(
                related(kind, &json!({"a": whole(1), "b": whole(2)})),
                json!({"id": "c", "kind": kind, "on": on})
            );
        }
        assert_eq!(
            related("fixed", &json!({"of": whole(1)})),
            json!({"id": "c", "kind": "fixed", "on": [{"curve": curve_of(1)}]})
        );
        assert_eq!(
            related("midpoint", &json!({"point": curve_of(1), "of": whole(2)})),
            json!({"id": "c", "kind": "midpoint", "on": on})
        );
        for kind in ["fixed_length", "fixed_angle"] {
            assert_eq!(
                related(kind, &json!({"of": [curve_of(1), curve_of(2)]})),
                json!({"id": "c", "kind": kind, "on": on})
            );
        }
        assert_eq!(
            related(
                "equal_distance",
                &json!({"first": [whole(1), whole(2)], "second": [whole(3), whole(4)]})
            )["on"],
            json!([{"curve": curve_of(1)}, {"curve": curve_of(2)},
                {"curve": curve_of(3)}, {"curve": curve_of(4)}])
        );
    }

    #[test]
    fn a_point_on_an_axis_or_an_origin_plane_names_it() {
        let axis = json!({"kind": "frame", "value": "x_axis"});
        assert_eq!(
            related("coincident", &json!({"a": whole(1), "b": axis}))["on"][1],
            json!({"at": "x_axis"})
        );
        let model = |target: Value| {
            json!({"kind": "model", "value": {"at": {"kind": "input"},
                "picks": {"kind": "named", "value": [{"target": target}]}}})
        };
        let plane = model(json!({"kind": "principal", "value": {"entity": "yz_plane"}}));
        assert_eq!(
            related(
                "symmetric",
                &json!({"a": whole(1), "b": whole(2), "about": plane})
            )["on"][2],
            json!({"at": "model", "principal": "yz_plane"})
        );
        let other = model(json!({"kind": "sketch_entity", "value": curve_of(7)}));
        assert_eq!(
            related("coincident", &json!({"a": whole(1), "b": other}))["on"][1],
            json!({"at": "other_sketch", "other_curve": curve_of(7)})
        );
        let face = model(json!({"kind": "native", "value": {}}));
        let out = related("pierce", &json!({"point": curve_of(1), "curve": face}));
        assert_eq!(out["kind"], "unread");
        assert_eq!(out["source_kind"], "pierce");
        assert_eq!(out["on"], json!([{"curve": curve_of(1)}]));
        assert!(out["reason"]
            .as_str()
            .unwrap()
            .contains("part of the model"));
        assert_eq!(
            related("pierce", &json!({"point": curve_of(1), "curve": whole(2)}))["kind"],
            "pierce"
        );
    }

    #[test]
    fn a_contact_says_where_the_curves_touch() {
        let touch = |contact: Value| {
            related(
                "tangent",
                &json!({"a": whole(1), "b": whole(2), "contact": contact}),
            )["contact"]
                .clone()
        };
        assert_eq!(
            touch(json!({"kind": "via", "value": curve_of(3)})),
            json!({"kind": "point", "points": [{"curve": curve_of(3)}]})
        );
        assert_eq!(
            touch(json!({"kind": "ends", "value": [curve_of(3), curve_of(4)]})),
            json!({"kind": "ends", "points": [{"curve": curve_of(3)}, {"curve": curve_of(4)}]})
        );
    }

    #[test]
    fn a_distance_says_what_it_is_measured_along() {
        let far = |along: Value, doubled: bool| {
            related(
                "distance",
                &json!({"a": whole(1), "b": whole(2), "along": along, "doubled": doubled,
                    "value": {"kind": "negated", "value": GAP}}),
            )
        };
        let out = far(json!({"kind": "aligned"}), false);
        assert_eq!(out["kind"], "distance");
        assert_eq!(
            out["value"],
            json!({"value": -3.0, "unit": "mm", "parameter": GAP, "factor": -1.0})
        );
        assert_eq!(out["drives"], false);
        assert_eq!(
            far(json!({"kind": "vertical"}), false)["kind"],
            "vertical_distance"
        );
        let along = json!({"kind": "along", "value": whole(5)});
        let out = far(along.clone(), false);
        assert_eq!(out["kind"], "distance_along");
        assert_eq!(out["along"], json!({"curve": curve_of(5)}));
        // Twice the distance is never handed over as the distance.
        for (along, line) in [
            (json!({"kind": "aligned"}), Value::Null),
            (json!({"kind": "horizontal"}), json!({"at": "x_axis"})),
            (along, json!({"curve": curve_of(5)})),
        ] {
            let out = far(along, true);
            assert_eq!(out["kind"], "doubled_distance");
            assert_eq!(out["along"], line);
        }
    }

    #[test]
    fn an_angle_says_which_one_it_is() {
        let angle = |between: Value, sector: Value| {
            let mut value = json!({"between": between, "value": lit(1.25)});
            if !sector.is_null() {
                value["sector"] = sector;
            }
            related("angle", &value)
        };
        let lines = json!({"kind": "between", "value": [whole(1), whole(2)]});
        let out = angle(
            lines.clone(),
            json!({"kind": "directed", "value": {"second_reversed": true, "clockwise": false}}),
        );
        assert_eq!(
            out,
            json!({"id": "c", "kind": "angle", "drives": true,
                "on": [{"curve": curve_of(1)}, {"curve": curve_of(2)}],
                "value": {"value": 1.25, "unit": "rad"},
                "sector": {"kind": "directed", "second_reversed": true, "clockwise": false}})
        );
        assert_eq!(
            angle(lines.clone(), json!({"kind": "major"}))["sector"],
            json!({"kind": "major"})
        );
        assert_eq!(
            angle(lines.clone(), json!({"kind": "native", "value": "test:q3"}))["sector"],
            json!({"kind": "unread", "source_kind": "test:q3"})
        );
        assert!(angle(lines, Value::Null).get("sector").is_none());
        let swept = angle(json!({"kind": "sweep", "value": curve_of(1)}), Value::Null);
        assert_eq!(swept["kind"], "arc_angle");
        let corner = json!({"kind": "points", "value": [curve_of(1), curve_of(2), curve_of(3)]});
        let out = angle(corner, Value::Null);
        assert_eq!(out["kind"], "angle_at_point");
        assert_eq!(out["on"][1], json!({"curve": curve_of(2)}));
    }

    #[test]
    fn an_offset_keeps_its_pairs_and_the_side_it_lies_on() {
        let out = related(
            "offset",
            &json!({"pairs": [[curve_of(1), curve_of(2)]], "distance": lit(-2.5)}),
        );
        assert_eq!(
            out,
            json!({"id": "c", "kind": "offset", "drives": true,
                "on": [{"curve": curve_of(1)}, {"curve": curve_of(2)}],
                "pairs": [{"source": curve_of(1), "result": curve_of(2)}],
                "value": {"value": -2.5, "unit": "mm"}})
        );
    }

    #[test]
    fn copies_list_their_curves_and_how_they_are_laid_out() {
        let count = json!({"kind": "literal", "value": 3});
        let linear = json!({"seeds": [curve_of(1)],
            "layout": {"kind": "linear", "value": {"directions": [{
                "direction": {"kind": "along", "value": {"line": whole(5), "reversed": true}},
                "spacing": {"kind": "pitch", "value": {"count": count, "pitch": lit(4.0)}},
                "sides": {"kind": "one"}}]}},
            "instances": [{"index": [1], "entities": [curve_of(2)]},
                {"index": [2], "entities": [], "suppressed": true}]});
        assert_eq!(
            related("pattern", &linear),
            json!({"id": "c", "kind": "linear_pattern", "on": [{"curve": curve_of(1)}],
                "runs": [{"along": {"curve": curve_of(5)}, "reversed": true, "angle": null,
                    "count": {"value": 3.0},
                    "spacing": {"kind": "pitch", "pitch": {"value": 4.0, "unit": "mm"}},
                    "sides": {"kind": "one"}}],
                "instances": [{"index": [1], "curves": [curve_of(2)], "suppressed": false},
                    {"index": [2], "curves": [], "suppressed": true}]})
        );
        let circular = |layout: Value| {
            related(
                "pattern",
                &json!({"seeds": [curve_of(1)], "layout": layout,
                    "instances": [{"index": [1], "entities": [curve_of(2)]}]}),
            )
        };
        let out = circular(json!({"kind": "circular", "value": {
            "center": {"kind": "frame", "value": "origin"},
            "spacing": {"kind": "fit", "value": {"count": count}}}}));
        assert_eq!(out["kind"], "circular_pattern");
        assert_eq!(out["center"], json!({"at": "origin"}));
        assert_eq!(out["runs"][0]["spacing"], json!({"kind": "full_turn"}));
        assert_eq!(out["runs"][0]["sides"], Value::Null);
        let over = |span: f64, sides: Value| {
            circular(json!({"kind": "circular", "value": {
                "center": {"kind": "frame", "value": "origin"}, "sides": sides,
                "spacing": {"kind": "span", "value": {"count": count, "span": lit(span)}}}}))
        };
        let turn = std::f64::consts::TAU;
        let one = json!({"kind": "one"});
        let out = over(turn, one.clone());
        assert_eq!(out["runs"][0]["spacing"], json!({"kind": "full_turn"}));
        let out = over(-1.5, one.clone());
        assert_eq!(
            out["runs"][0]["spacing"],
            json!({"kind": "span", "span": {"value": -1.5, "unit": "rad"}})
        );
        // As a span, the last copy would stand on the original. As a full turn, the copies would
        // go around the other way.
        let back = json!({"kind": "reverse", "value":
            {"kind": "span", "value": {"count": count, "span": lit(-turn)}}});
        for out in [over(-turn, one), over(1.5, back)] {
            assert_eq!(out["kind"], "unread");
            assert_eq!(out["source_kind"], "pattern");
            assert!(
                out["reason"].as_str().unwrap().contains("backward"),
                "{out}"
            );
            assert!(out.get("runs").is_none(), "{out}");
        }
        let out = circular(json!({"kind": "native", "value": "test:spiral"}));
        assert_eq!(out["kind"], "unread");
        assert!(out["reason"].as_str().unwrap().contains("layout"));
    }

    #[test]
    fn polygons_slots_and_pole_weights_are_described() {
        let polygon = |inscribed: Value| {
            related(
                "polygon",
                &json!({"center": curve_of(9), "edges": [curve_of(1), curve_of(2), curve_of(3)],
                    "circle": curve_of(4), "inscribed": inscribed}),
            )
        };
        assert_eq!(polygon(json!(true))["circle_touches"], "edges");
        let out = polygon(json!(false));
        assert_eq!(out["circle_touches"], "corners");
        assert_eq!(out["center"], json!({"curve": curve_of(9)}));
        assert_eq!(out["on"].as_array().unwrap().len(), 3);
        let slot = |shape: Value| {
            related(
                "slot",
                &json!({"kind": shape, "centers": [curve_of(5), curve_of(6)],
                    "edges": [curve_of(1), curve_of(2)]}),
            )
        };
        let out = slot(json!({"kind": "center_arc"}));
        assert_eq!(
            (&out["kind"], &out["slot"]),
            (&json!("slot"), &json!("center_arc"))
        );
        assert_eq!(out["centers"][1], json!({"curve": curve_of(6)}));
        let out = slot(json!({"kind": "native", "value": "test:odd"}));
        assert_eq!(out["kind"], "unread");
        assert_eq!(out["on"].as_array().unwrap().len(), 4);
        assert_eq!(
            related("weight", &json!({"pole": curve_of(9), "value": lit(0.5)})),
            json!({"id": "c", "kind": "pole_weight", "on": [{"curve": curve_of(9)}],
                "pole": {"curve": curve_of(8), "index": 2}, "weight": {"value": 0.5},
                "drives": true})
        );
        let out = related(
            "radial",
            &json!({"of": curve_of(1), "measure": "minor_radius", "value": lit(4.0)}),
        );
        assert_eq!(out["kind"], "minor_radius");
    }

    #[test]
    fn a_kind_of_the_source_keeps_its_name_its_values_and_a_reason() {
        let out = related(
            "native",
            &json!({"kind": "test:odd", "operands": [whole(1)],
                "values": [{"kind": "length", "value": lit(2.0)}]}),
        );
        assert_eq!(
            out,
            json!({"id": "c", "kind": "unread", "source_kind": "test:odd", "reason": OWN_KIND,
                "on": [{"curve": curve_of(1)}], "source_values": [{"value": 2.0, "unit": "mm"}]})
        );
    }

    #[test]
    fn a_value_or_an_activity_we_cannot_read_is_named() {
        let out = related(
            "length",
            &json!({"of": [curve_of(1)], "value": {"kind": "parameter", "value": EMPTY}}),
        );
        assert_eq!(out["kind"], "length");
        assert_eq!(out["not_read"], json!(["value"]));
        assert!(out.get("value").is_none());
        let active = |active: Value| {
            recorded(&json!({"id": "c", "active": active,
                "relation": {"kind": "fixed", "value": {"of": whole(1)}}}))
        };
        let bound = |kind: &str, id: &str| json!({"kind": kind, "value": id});
        assert!(active(bound("parameter", "on")).get("active").is_none());
        assert_eq!(active(bound("negated", "on"))["active"], false);
        let out = active(bound("parameter", "gone"));
        assert_eq!(out["kind"], "unread");
        assert_eq!(out["source_kind"], "unknown activity");
        assert_eq!(out["on"], json!([{"curve": curve_of(1)}]));
    }

    #[test]
    fn a_parameter_is_found_with_or_without_its_document() {
        let own = "f3d:model:parameter#1";
        let design = json!({"parameters": [{"id": own, "name": "gap",
            "definition": {"kind": "driven"}, "value": {"kind": "number", "value": 3.0},
            "kind": {"kind": "quantity",
                "value": {"length": 1, "mass": 0, "angle": 0, "time": 0}}}]});
        let values = BTreeMap::from([(own, 3.0)]);
        let id = "f3d:part@model:parameter#1";
        let named = super::super::super::parameters::find(&design, id);
        assert_eq!(named.map(|row| text(row, "id")), Ok(Some(own)));
        let relation = json!({"kind": "length", "value": {"of": [curve_of(1)],
            "value": {"kind": "parameter", "value": id}}});
        let out = stated_constraint(&design, &values, &json!({"id": "c", "relation": relation}));
        assert_eq!(
            out["value"],
            json!({"value": 3.0, "unit": "mm", "parameter": own})
        );
        assert_eq!(out["drives"], false);
    }

    #[test]
    fn a_row_leaves_what_it_cannot_say_to_the_record() {
        let values = BTreeMap::from([("gap", 1.0)]);
        let row = |id: &str| {
            constraint(
                &values,
                &json!({"id": id, "definition": {"kind": "angle", "first": "a", "second": "x_axis",
                    "parameter": "gap"}}),
            )
        };
        // The caller reads the design's record instead, which can say which angle it is.
        assert_eq!(row("test:design:sketch-constraint#1")["kind"], "unread");
        // A copy out of a block has no record.
        let copied = row("block#1/11:constraint1");
        assert_eq!(copied["kind"], "angle");
        assert_eq!(copied["on"], json!([{"curve": "a"}, {"at": "x_axis"}]));
        assert_eq!(copied["value"]["value"], 1.0);
        // Without the constraint inside the block, nothing says which angle it is.
        let row = |kind: &str, id: &str| {
            json!({"id": id, "definition": {"kind": kind, "first": "a", "second": "b",
                "parameter": "gap"}})
        };
        let lost = copied_constraint(&json!({}), &values, &row("angle", "block#1/11:constraint1"));
        assert_eq!(lost["not_read"], json!(["sector"]));
        let design = json!({"sketch_constraints": [
            {"id": "one", "relation": {"kind": "angle", "value": {"sector": {"kind": "major"}}}},
            {"id": "plain", "relation": {"kind": "angle", "value": {}}},
            {"id": "bend", "relation": {"kind": "curvature", "value": {
                "contact": {"kind": "via", "value": "p"}}}}]});
        let copied = |kind: &str, id: &str| copied_constraint(&design, &values, &row(kind, id));
        let out = copied("angle", "block#1/3:one");
        assert_eq!(out["sector"], json!({"kind": "major"}));
        assert!(out.get("not_read").is_none(), "{out}");
        // A block inside a block.
        let out = copied("angle", "block#1/13:block#2/3:one");
        assert_eq!(out["sector"], json!({"kind": "major"}));
        let out = copied("angle", "block#1/5:plain");
        assert!(out.get("sector").is_none(), "{out}");
        assert!(out.get("not_read").is_none(), "{out}");
        let out = copied("curvature", "block#1/4:bend");
        assert_eq!(out["kind"], "curvature");
        assert_eq!(out["not_read"], json!(["contact"]));
        let radius = constraint(
            &values,
            &json!({"id": "c", "definition": {"kind": "major_radius", "entity": "e",
                "parameter": "missing"}}),
        );
        assert_eq!(radius["kind"], "major_radius");
        assert_eq!(radius["not_read"], json!(["value"]));
    }
}
