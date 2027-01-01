//! Sheet-metal steps, and the rules they share: a base flange, an edge flange, a contour flange, an
//! attached plate and its bend, a corner, and a hem. `again` has the forms the rows refuse,
//! `lines` the bends along a line, the cuts, and the seams, `partial` the flanges that stop short
//! of the ends of their edge, `convert` the solids turned into a sheet, and `allowance` the tables
//! and formulas of a rule.
//!
//! The rows come from `design_history/sheet.rs`. It refuses every hem, so a hem is read from the
//! design, and so are the rules. A step with a size, an edge, or a profile plane
//! we can't resolve is refused, so it stays `unread` with the reason and never half-described.

use serde_json::{json, Map, Value};

use super::super::json::{self as wire, kind, payload, rows, text};
use super::super::{ops, parameters};
use super::geometry::{field3, number, point2, P2, P3};
use super::{dimension, faces, loft, picks, steps, Source, Values};

mod again;
mod allowance;
mod convert;
mod lines;
mod partial;

/// The most rules handed over.
const MAX_RULES: usize = 100_000;

/// The design's own operands of the step, where its sizes are bound to parameters.
fn given(raw: &Value) -> &Value {
    payload(raw).pointer("/kind/value").unwrap_or(&Value::Null)
}

/// The projection defers options it does not read. A step that has any can't be rebuilt from
/// what is handed over.
fn complete(row: &Value) -> Result<(), String> {
    if row.get("unread_sheet_options").is_some() {
        return Err(
            "it has sheet-metal options that are not read, so it can't be rebuilt from what is stated"
                .to_owned(),
        );
    }
    Ok(())
}

/// What a sheet-metal step is called in the design.
fn sheet_kind(raw: &Value) -> Option<&str> {
    (kind(raw) == Some("sheet_metal"))
        .then(|| payload(raw).pointer("/kind/kind"))
        .flatten()
        .and_then(Value::as_str)
}

/// Whether the projection has refused a sheet-metal step that the design may still state.
pub(super) fn is_refused(row: &Value, raw: &Value) -> bool {
    kind(row) == Some("native") && sheet_kind(raw).is_some()
}

/// An existing sheet bent along a line.
pub(super) fn fold(source: &Source<'_>, row: &Value, raw: &Value) -> Result<Value, String> {
    lines::fold(source, row, raw)
}

/// A step the projection has refused: described where only its row can't hold it, and otherwise
/// left `unread` with the row's own reason.
pub(super) fn refused(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let found = if faces::admitted(source, id).is_err() {
        None
    } else {
        match sheet_kind(raw) {
            Some("wall") => again::base(source, id, raw)?,
            Some("contour_flange") => again::contour(source, id, raw)?,
            Some("bend") if given(raw).get("line").is_some() => {
                Some(lines::fold(source, row, raw)?)
            }
            Some("flange") => partial::again(source, id, raw)?,
            Some("convert") => Some(convert::convert(source, id, raw)?),
            Some("rip") => Some(lines::rip(source, id, raw)?),
            Some("corner_seam") => Some(lines::seam(source, id, raw)?),
            _ => match lines::why_unread(raw) {
                Some(why) => return Err(why),
                None => None,
            },
        }
    };
    found.ok_or_else(|| {
        text(row, "projection_reason")
            .unwrap_or("only the source's own name for it is known")
            .to_owned()
    })
}

/// A size the step must state.
fn size(
    source: &Source<'_>,
    row: &Value,
    key: &str,
    unit: &str,
    stated: Option<&Value>,
    what: &str,
) -> Result<Value, String> {
    let value = number(row, key).ok_or_else(|| format!("its {what} is not stated"))?;
    Ok(source.dimension(value, unit, stated))
}

/// A size the design may leave to the sheet's rule: `null` when it states none.
fn optional(
    source: &Source<'_>,
    row: &Value,
    key: &str,
    unit: &str,
    stated: Option<&Value>,
) -> Value {
    number(row, key).map_or(Value::Null, |value| source.dimension(value, unit, stated))
}

/// The normal of the sketch a profile lies in, which the side of a thickness is counted against.
fn normal(source: &Source<'_>, profile: &Value) -> Result<P3, String> {
    steps::profile_sketch(profile)
        .and_then(|sketch| source.sketches.get(sketch))
        .and_then(|sketch| sketch.pointer("/placement/frame"))
        .and_then(|frame| field3(frame, "normal"))
        .ok_or_else(|| "the plane of its profile is not resolved".to_owned())
}

fn side(row: &Value) -> Result<&'static str, String> {
    match text(row, "side") {
        Some("forward") => Ok("along_normal"),
        Some("reverse") => Ok("against_normal"),
        Some("symmetric") => Ok("symmetric"),
        _ => Err("which side of its profile the thickness lies on is not stated".to_owned()),
    }
}

/// The edges a step is built on. Each must be found on the stored shape before the step.
fn edges(source: &Source<'_>, id: &str, selection: Option<&Value>) -> Result<Vec<Value>, String> {
    let selection = selection.ok_or("its edges are not stated")?;
    let found = picks::of_row(source, id, selection, "edge");
    // Edges the file gives by their ends are whole, though no stored shape holds them.
    if kind(selection) == Some("stored_edges")
        && !found.is_empty()
        && found.iter().all(|e| text(e, "known") == Some("described"))
    {
        return Ok(found);
    }
    all_stored(found)
}

fn all_stored(found: Vec<Value>) -> Result<Vec<Value>, String> {
    if found.is_empty() || found.iter().any(|e| text(e, "known") != Some("stored")) {
        return Err(
            "an edge it is built on is not on the shape the file stores from before this step"
                .to_owned(),
        );
    }
    Ok(found)
}

/// `out` with the rule the step names, when it names one.
fn with_rule(mut out: Value, given: &Value) -> Value {
    if let (Some(rule), Some(fields)) = (text(given, "rule"), out.as_object_mut()) {
        fields.insert("rule".into(), json!(rule));
    }
    out
}

/// The rules of the design: the sizes that several sheet-metal steps share.
pub(super) fn rule_rows(design: &Value, values: &Values<'_>) -> Vec<Value> {
    rows(design, "sheet_metal_rules")
        .take(MAX_RULES)
        .filter_map(|rule| rule_row(design, values, rule))
        .collect()
}

/// The number of a dimension: `None` both when the design states none and when its parameter has
/// no value.
fn amount(design: &Value, stated: Option<&Value>) -> Option<f64> {
    let stated = stated.filter(|stated| !stated.is_null())?;
    match parameters::bound(design, stated).ok()? {
        Some(bound) => Some(bound.value),
        None => wire::number(stated).ok(),
    }
}

/// The cut beside a bend.
fn relief_row(design: &Value, values: &Values<'_>, relief: &Value) -> Value {
    let size = |key: &str| {
        let stated = relief.get(key);
        amount(design, stated).map(|value| dimension(values, value, "mm", stated))
    };
    let shape = relief.get("shape").filter(|v| !v.is_null());
    json!({
        "shape": match shape.map(kind) {
            None => "not_stated",
            Some(Some("obround")) => "obround",
            Some(_) => "not_described",
        },
        "width": size("width"),
        "width_in_thicknesses": amount(design, relief.get("width_ratio")),
        "depth": size("depth"),
    })
}

fn rule_row(design: &Value, values: &Values<'_>, rule: &Value) -> Option<Value> {
    let amount = |stated: Option<&Value>| amount(design, stated);
    let size =
        |stated: Option<&Value>| amount(stated).map(|value| dimension(values, value, "mm", stated));
    let bend = rule.get("bend").unwrap_or(&Value::Null);
    let radius = size(bend.get("radius"));
    let side = match text(bend, "radius_side") {
        Some(side @ ("inside" | "outside")) => side,
        _ => "not_stated",
    };
    let allowance = rule.get("allowance").filter(|v| !v.is_null());
    let by = match allowance.map(kind) {
        None => "not_stated",
        Some(Some("k_factor")) => "k_factor",
        Some(_) => "not_described",
    };
    let relief = bend
        .get("relief")
        .filter(|v| !v.is_null())
        .map(|relief| relief_row(design, values, relief));
    let mut out = Map::new();
    out.insert("id".into(), json!(text(rule, "id")?));
    if let Some(name) = text(rule, "name") {
        out.insert("name".into(), json!(name));
    }
    out.insert("thickness".into(), json!(size(rule.get("thickness"))));
    out.insert(
        "bend_radius_side".into(),
        json!(if radius.is_some() { side } else { "not_stated" }),
    );
    out.insert("bend_radius".into(), json!(radius));
    out.insert("bend_allowance".into(), json!(by));
    out.insert(
        "k_factor".into(),
        json!(allowance
            .filter(|_| by == "k_factor")
            .and_then(|k| amount(Some(payload(k))))),
    );
    // The word stays what it was, so a reader that knows no more than it still stops there.
    if let Some(spec) = allowance.and_then(|stated| allowance::spec(design, values, stated)) {
        out.insert("bend_allowance_spec".into(), spec);
    }
    out.insert("relief".into(), json!(relief));
    if let Some(names) = loft::source_options(rule) {
        out.insert("source_options".into(), json!(names));
    }
    Some(Value::Object(out))
}

/// The first sheet: a closed profile given a thickness.
pub(super) fn base_flange(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let later = match complete(row) {
        Ok(()) => Vec::new(),
        // A flat sheet has no corner between walls, so what is set for those doesn't change it.
        Err(_) => again::corner_defaults(source, raw)?,
    };
    let given = given(raw);
    let selected = row.get("profile").ok_or("its profile is not stated")?;
    let profile = steps::profile(source, id, selected)?;
    let normal = normal(source, selected)?;
    let thickness = size(
        source,
        row,
        "thickness",
        "mm",
        given.get("thickness"),
        "thickness",
    )?;
    let mut out = json!({"kind": "sheet_base", "profile": profile, "normal": normal,
        "thickness": thickness, "side": side(row)?,
        "bend_radius": optional(source, row, "bend_radius", "mm", None),
        "k_factor": number(row, "neutral_factor")});
    if let Some(fields) = out.as_object_mut().filter(|_| !later.is_empty()) {
        fields.insert("source_options".into(), json!(later));
    }
    Ok(with_rule(out, given))
}

/// A wall grown from sheet edges.
pub(super) fn edge_flange(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let spans = |count| partial::of_row(row, given(raw), count);
    flange(source, id, row, raw, spans)
}

/// A wall grown from sheet edges, of which it takes the parts that `spans` gives for their number.
fn flange<'a>(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &'a Value,
    spans: impl FnOnce(usize) -> Result<Option<Vec<partial::Span<'a>>>, String>,
) -> Result<Value, String> {
    let cut = again::cut(source, row, raw)?;
    if cut.is_none() {
        complete(row)?;
    }
    let given = given(raw);
    let edges = edges(source, id, row.get("edges"))?;
    let height = row
        .get("height")
        .filter(|height| kind(height) == Some("distance"))
        .and_then(|height| number(height, "value"))
        .ok_or("its height is not a distance")?;
    let from = match text(row, "height_datum") {
        Some("outer_faces") => "outer_sharp",
        Some("inner_faces") => "inner_sharp",
        _ => return Err("which line its height is counted from is not stated".to_owned()),
    };
    let position = match text(row, "bend_position") {
        Some("inside") => "material_inside",
        Some("outside" | "material_outside") => "material_outside",
        Some("at_edge") => "at_edge",
        Some("tangent_to_side") => {
            return Err(
                "its bend is placed tangent to the end face of the sheet, which \
                dutchman.history/1 has no description for yet"
                    .to_owned(),
            )
        }
        _ => return Err("where its bend lies against the picked edge is not stated".to_owned()),
    };
    let short = spans(edges.len())?;
    if short.is_some() && cut.is_some() {
        return Err(
            "its walls are mitered and stop short of their edges, and which ends the miter cuts \
            is not known"
                .to_owned(),
        );
    }
    again::thickness_settled(source, id, row, given)?;
    let mut out = json!({"kind": "sheet_edge_flange", "edges": edges,
        "height": source.dimension(height, "mm", given.pointer("/height/value")),
        "height_from": from,
        "angle": size(source, row, "angle", "rad", given.get("angle"), "angle")?,
        "bend_radius": size(source, row, "bend_radius", "mm", given.pointer("/bend/radius"),
            "inside bend radius")?,
        "bend_position": position,
        "thickness": optional(source, row, "thickness", "mm", None),
        "k_factor": number(row, "neutral_factor")});
    let corners = again::open_corners(&out);
    match cut {
        Some(cut) if cut.asked || !corners.is_empty() => {
            again::miter(source, id, &cut, &mut out)?;
        }
        Some(_) => complete(row)?,
        None if corners.is_empty() => {}
        None => {
            // Onshape says how its walls meet, in settings we can't read all of.
            if let Some(why) = text(row, "corner_refusal") {
                return Err(why.to_owned());
            }
            if let Some(fields) = out.as_object_mut() {
                fields.insert("corners".into(), json!(corners));
            }
        }
    }
    if let Some(short) = short {
        partial::shorten(source, row, given, &short, &mut out)?;
    }
    Ok(with_rule(out, given))
}

/// A corner break of a sheet, which the projection gives as a fillet or a chamfer of the edges
/// that cross its thickness.
pub(super) fn corner_break(
    source: &Source<'_>,
    id: &str,
    family: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    complete(row)?;
    let stated = given(raw).get("size");
    let sets = rows(row, "groups")
        .map(|group| {
            let (kind_of_size, value) = if family == "fillet" {
                ("radius", group.pointer("/radius/radius"))
            } else {
                ("distance", group.pointer("/spec/distance"))
            };
            let value = value
                .and_then(Value::as_f64)
                .ok_or("its size is not a number")?;
            let mut size = Map::new();
            size.insert("kind".into(), json!(kind_of_size));
            size.insert(kind_of_size.into(), source.dimension(value, "mm", stated));
            Ok(json!({"edges": edges(source, id, group.get("edges"))?,
                "along_tangent_edges": false, "size": size}))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if sets.is_empty() {
        return Err("its corners are not stated".to_owned());
    }
    Ok(json!({"kind": family, "sets": sets}))
}

/// A sheet from an open profile: a bend at each of its corners, extruded along the sketch normal
/// and thickened to one side.
pub(super) fn contour_flange(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    contour(source, id, row, raw, &again::Beyond::default())
}

/// A contour flange with what its row can't hold. The plain form is `sheet_contour_flange`. A
/// reader of that would build another shape from the rest, so the rest is a kind of its own.
fn contour(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
    beyond: &again::Beyond,
) -> Result<Value, String> {
    let own_factor = if row.pointer("/construction/edges").is_some() {
        again::attached_factor(source, row, raw)?
    } else {
        complete(row)?;
        None
    };
    let given = given(raw);
    let row = row
        .get("construction")
        .ok_or("its construction is not stated")?;
    let selected = row.get("profile").ok_or("its profile is not stated")?;
    let profile = steps::profile(source, id, selected)?;
    let curves = profile
        .get("curves")
        .and_then(Value::as_array)
        .filter(|curves| !curves.is_empty())
        .ok_or("its profile is not a chain of curves")?;
    let walk = if walk_settled(source, curves) {
        "as_listed"
    } else {
        "not_stated"
    };
    let side = match text(row, "side") {
        Some(_) if beyond.both_sides => "both",
        Some(side @ ("left" | "right")) => side,
        _ => return Err("which side of its profile the thickness lies on is not stated".into()),
    };
    let thickness = beyond
        .thickness
        .or_else(|| number(row, "thickness"))
        .ok_or("its thickness is not stated")?;
    let normal = normal(source, selected)?;
    let mut run = Map::new();
    let attached = row.get("edges");
    if attached.is_some() {
        run.insert("kind".into(), json!("along_edges"));
        run.insert("edges".into(), json!(edges(source, id, attached)?));
    } else {
        let direction = field3(row, "direction").ok_or("the way it is extruded is not resolved")?;
        run.insert("direction".into(), json!(direction));
        let extent = row.get("extent").ok_or("how far it goes is not stated")?;
        // Which way an offset from an end plane counts is not proven here, so such an end is
        // refused.
        steps::ends(
            source,
            id,
            extent,
            given.get("extent"),
            None,
            None,
            &mut run,
        )?;
    }
    let corners = beyond.corner_radii(source, id, steps::profile_sketch(selected), curves)?;
    let mut out = json!({"profile": profile, "normal": normal,
        "thickness": source.dimension(thickness, "mm", again::contour_thickness(given)),
        "side": {"side": side, "walk": walk},
        "bend_radius": size(source, row, "inside_radius", "mm", given.pointer("/bend/radius"),
            "inside bend radius")?,
        "k_factor": own_factor.or_else(|| number(row, "neutral_factor"))});
    let fields = out
        .as_object_mut()
        .ok_or("its construction is not stated")?;
    if attached.is_none() && !beyond.both_sides && corners.is_empty() {
        fields.insert("kind".into(), json!("sheet_contour_flange"));
        fields.extend(run);
    } else {
        run.entry("kind").or_insert_with(|| json!("extruded"));
        fields.insert("kind".into(), json!("sheet_profile_flange"));
        fields.insert("run".into(), Value::Object(run));
        fields.insert("corner_radii".into(), json!(corners));
        let relief = given
            .pointer("/bend/relief")
            .filter(|relief| ops::stated(relief))
            .map(|relief| again::own_relief(source, relief));
        fields.insert("relief".into(), json!(relief));
    }
    Ok(with_rule(out, given))
}

/// The two ends of a straight or round sketch curve, in the order the curve runs.
fn curve_ends(source: &Source<'_>, curve: &Value) -> Option<[P2; 2]> {
    let shape = source.curves.get(curve.as_str()?)?.get("geometry")?;
    match kind(shape)? {
        "line" => Some([point2(shape.get("start")?)?, point2(shape.get("end")?)?]),
        "arc" => {
            let [u, v] = point2(shape.get("center")?)?;
            let radius = number(shape, "radius")?;
            let at = |angle: f64| [u + radius * angle.cos(), v + radius * angle.sin()];
            Some([
                at(number(shape, "start_angle")?),
                at(number(shape, "end_angle")?),
            ])
        }
        _ => None,
    }
}

/// Whether the walk along a chain is settled. It starts along the first curve's own direction, so
/// with more curves that one has to end where the second one is.
fn walk_settled(source: &Source<'_>, curves: &[Value]) -> bool {
    let [first, second, ..] = curves else {
        return true;
    };
    let Some(([_, [u, v]], next)) = curve_ends(source, first).zip(curve_ends(source, second))
    else {
        return false;
    };
    next.iter().any(|[x, y]| (x - u).hypot(y - v) <= 1e-6)
}

/// A corner that the source keeps as a step although it leaves the shape as it is.
pub(super) fn corner(row: &Value) -> Result<Value, String> {
    complete(row)?;
    if text(row, "effect") != Some("unchanged") {
        return Err("what it does to the corner is not known".to_owned());
    }
    let bend = text(row, "bend").ok_or("the bend it belongs to is not stated")?;
    Ok(json!({"kind": "sheet_corner", "bend": bend, "changes_shape": false}))
}

/// Whether the step is a hem, which the projection has no row for.
pub(super) fn is_hem(raw: &Value) -> bool {
    sheet_kind(raw) == Some("hem")
}

/// The option that keeps the bend radius of the rule beside a hem. It is not the hem's own radius.
const RULE_RADIUS: &str = "f3d:hem_rule_radius";

/// The sheet folded back over itself at edges.
pub(super) fn hem(source: &Source<'_>, id: &str, raw: &Value) -> Result<Value, String> {
    faces::admitted(source, id)?;
    let value = payload(raw);
    ops::refuse_stated(value, &["kind", "native_options", "source_settings"], &[])?;
    let unread = loft::source_options(value)
        .into_iter()
        .flatten()
        .any(|name| name != RULE_RADIUS);
    if unread {
        return Err(
            "it has sheet-metal options that are not read, so it can't be rebuilt from what is stated"
                .to_owned(),
        );
    }
    let given = given(raw);
    ops::refuse_stated(given, &["edges", "form", "side", "position", "rule"], &[])?;
    let form = hem_form(source, given.get("form").ok_or("its form is not stated")?)?;
    let selection = given.get("edges").ok_or("its edges are not stated")?;
    let (edges, spreads) = picks::blend_edges(source, id, selection);
    if spreads {
        return Err("the edges it folds are not listed".to_owned());
    }
    let mut out = json!({"kind": "sheet_hem", "edges": all_stored(edges)?, "form": form,
    "over": match text(given, "side") {
        None => "not_stated",
        Some("selected_edge_face") => "face_of_picked_edge",
        Some("opposite_face") => "opposite_face",
        Some(_) => return Err("which face it folds over is not known".to_owned()),
    },
    "fold_position": match text(given, "position") {
        None => "not_stated",
        Some(at @ ("at_edge" | "tangent_to_side")) => at,
        Some(_) => return Err("where its fold lies against the edge is not known".to_owned()),
    }});
    let radius = value
        .get("native_options")
        .and_then(|options| options.get(RULE_RADIUS));
    if let (Some(radius), Some(fields)) = (radius, out.as_object_mut()) {
        let radius = source
            .stated(Some(payload(radius)), "mm")
            .map_err(|why| format!("the bend radius of its rule: {why}"))?;
        fields.insert("rule_bend_radius".into(), radius);
    }
    Ok(with_rule(out, given))
}

/// The form of a hem with its sizes. A size it can't be built without is refused when missing.
fn hem_form(source: &Source<'_>, form: &Value) -> Result<Value, String> {
    let value = payload(form);
    let size = |key: &str, unit: &str| {
        source
            .stated(value.get(key), unit)
            .map_err(|why| format!("its hem {key}: {why}"))
    };
    let gap = || match value.get("gap").filter(|v| !v.is_null()) {
        None => Ok(Value::Null),
        Some(_) => size("gap", "mm"),
    };
    let from = || match text(value, "length_basis") {
        None => Ok("not_stated"),
        Some(from @ ("outer_apex" | "developed")) => Ok(from),
        Some(_) => Err("how its length is measured is not known".to_owned()),
    };
    let straight = &["length", "length_basis", "gap"][..];
    Ok(match kind(form) {
        Some(shape @ ("flat" | "open" | "flat_or_open")) => {
            ops::refuse_stated(value, straight, &[])?;
            json!({"kind": shape, "length": size("length", "mm")?, "length_from": from()?,
                "gap": if shape == "open" { size("gap", "mm")? } else { gap()? }})
        }
        Some("teardrop") => {
            ops::refuse_stated(value, &["radius", "length", "gap"], &[])?;
            json!({"kind": "teardrop", "inside_radius": size("radius", "mm")?,
                "length": size("length", "mm")?, "length_from": "outer_apex",
                "gap": size("gap", "mm")?})
        }
        Some("rolled") => {
            ops::refuse_stated(value, &["radius", "angle"], &[])?;
            json!({"kind": "rolled", "inside_radius": size("radius", "mm")?,
                "angle": size("angle", "rad")?})
        }
        _ => return Err("the form of the hem is not known".to_owned()),
    })
}

/// A flat plate to be joined to sheet edges by the bend that follows it.
pub(super) fn attached_plate(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    complete(row)?;
    let selected = row.get("profile").ok_or("its profile is not stated")?;
    let profile = steps::profile(source, id, selected)?;
    let normal = normal(source, selected)?;
    let thickness = size(
        source,
        row,
        "thickness",
        "mm",
        given(raw).get("thickness"),
        "thickness",
    )?;
    Ok(
        json!({"kind": "sheet_attached_plate", "profile": profile, "normal": normal,
        "thickness": thickness, "side": side(row)?,
        "edges": edges(source, id, row.get("attachment"))?}),
    )
}

/// The bend that joins an attached plate to sheet edges.
pub(super) fn bend(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    complete(row)?;
    let given = given(raw);
    let plate = text(row, "plate").ok_or("the plate it joins is not stated")?;
    let relief = match row.get("relief") {
        None => Value::Null,
        Some(relief) => {
            let form = text(relief, "form").ok_or("the form of its relief is not stated")?;
            let mut sizes = serde_json::Map::new();
            sizes.insert("form".into(), json!(form));
            for (key, what) in [
                ("width", "relief width"),
                ("depth", "relief depth"),
                ("minimum_remnant", "relief remnant"),
                ("seam_gap", "relief seam gap"),
            ] {
                let stated = given.pointer(&format!("/relief/{key}"));
                sizes.insert(key.into(), size(source, relief, key, "mm", stated, what)?);
            }
            Value::Object(sizes)
        }
    };
    let transition = match row.get("transition") {
        None => Value::Null,
        Some(transition) => {
            let form =
                text(transition, "form").ok_or("the form of its transition is not stated")?;
            let radius = size(
                source,
                transition,
                "radius",
                "mm",
                given.get("transition_radius"),
                "transition radius",
            )?;
            json!({"form": form, "radius": radius})
        }
    };
    Ok(json!({"kind": "sheet_bend", "plate": plate,
        "edges": edges(source, id, row.get("attachment"))?,
        "inside_radius": size(source, row, "inside_radius", "mm", given.get("inside_radius"),
            "inside bend radius")?,
        "relief": relief, "transition": transition}))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::super::Plan;
    use super::*;
    use std::collections::BTreeMap;

    pub(super) const STEP: &str = "step";

    pub(super) fn plan(with_edge: bool) -> Plan<'static> {
        let mut plan = super::super::bare_plan();
        let mut state = json!({"id":"state","input_of":STEP,"edges":["e1"]});
        if with_edge {
            state["edge_geometry"] = json!([{"edge":"e1","curve_kind":"line",
                "start":{"x":0.0,"y":0.0,"z":0.0},"end":{"x":10.0,"y":0.0,"z":0.0},
                "tangent":{"x":1.0,"y":0.0,"z":0.0},"interior":{"x":5.0,"y":0.0,"z":0.0},
                "faces":[]}]);
        }
        plan.input_topologies.push(state);
        plan
    }

    pub(super) fn with_source<T>(plan: &Plan, run: impl FnOnce(&Source<'_>) -> T) -> T {
        with_design(&Value::Null, plan, run)
    }

    pub(super) fn with_design<T>(
        design: &Value,
        plan: &Plan,
        run: impl FnOnce(&Source<'_>) -> T,
    ) -> T {
        let values = BTreeMap::from([("h", 12.0)]);
        let unmoved = |_: &str, _: &str| true;
        let sketch = json!({"id":"s1","placement":{"frame":{
            "origin":{"x":0.0,"y":0.0,"z":0.0},"normal":{"x":0.0,"y":0.0,"z":1.0},
            "u_axis":{"x":1.0,"y":0.0,"z":0.0}}}});
        // `a` runs into `b`, and `c` starts where `a` does.
        let line = |from: [f64; 2], to: [f64; 2]| {
            json!({"geometry":{"kind":"line","start":{"u":from[0],"v":from[1]},
                "end":{"u":to[0],"v":to[1]}}})
        };
        let a = line([0.0, 0.0], [20.0, 0.0]);
        let b = line([20.0, 0.0], [20.0, 15.0]);
        let c = line([0.0, 0.0], [0.0, 15.0]);
        let source = Source {
            space: super::super::Space::default(),
            design,
            plan,
            unmoved: &unmoved,
            sketches: BTreeMap::from([("s1", &sketch)]),
            curves: BTreeMap::from([("a", &a), ("b", &b), ("c", &c)]),
            values: &values,
        };
        run(&source)
    }

    pub(super) fn lit(value: f64) -> Value {
        json!({"kind":"literal","value":value})
    }

    pub(super) fn edges() -> Value {
        json!({"kind":"historical","value":{"state":"state","edges":["e1"]}})
    }

    fn base_row() -> Value {
        json!({"profile":{"kind":"sketch_entities","value":{"sketch":"s1","entities":["c"]}},
            "thickness":1.5,"side":"reverse","bend_radius":2.0,"neutral_factor":0.4})
    }

    pub(super) fn flange_row() -> Value {
        json!({"edges":edges(),"height":{"kind":"distance","value":12.0},"angle":1.5,
            "width":{"kind":"full_edge"},"height_datum":"inner_faces","bend_position":"inside",
            "bend_radius":2.0})
    }

    pub(super) fn raw(kind: &str, value: Value) -> Value {
        json!({"kind":"sheet_metal","value":{"kind":{"kind":kind,"value":value}}})
    }

    #[test]
    fn a_base_flange_states_its_thickness_side_and_rule_values() {
        let raw = raw(
            "wall",
            json!({"thickness":{"kind":"parameter","value":"t"}}),
        );
        let out = with_source(&plan(true), |s| base_flange(s, STEP, &base_row(), &raw)).unwrap();
        assert_eq!(out["kind"], "sheet_base");
        assert_eq!(out["normal"], json!([0.0, 0.0, 1.0]));
        assert_eq!(out["side"], "against_normal");
        assert_eq!(out["thickness"]["value"], 1.5);
        assert_eq!(out["bend_radius"]["value"], 2.0);
        assert_eq!(out["k_factor"], 0.4);
        assert_eq!(out["profile"]["kind"], "curves");
        // A rule that states nothing leaves null, not a guess.
        let mut row = base_row();
        for key in ["bend_radius", "neutral_factor"] {
            row.as_object_mut().unwrap().remove(key);
        }
        let out = with_source(&plan(true), |s| base_flange(s, STEP, &row, &raw)).unwrap();
        assert_eq!(out["bend_radius"], Value::Null);
        assert_eq!(out["k_factor"], Value::Null);
    }

    #[test]
    fn a_base_flange_refuses_what_it_cannot_state() {
        let raw = raw("wall", json!({}));
        for (key, value, reason) in [
            ("thickness", Value::Null, "thickness"),
            ("side", Value::Null, "side"),
            ("unread_sheet_options", json!(true), "options"),
            (
                "profile",
                json!({"kind":"sketch_entities","value":{"sketch":"other","entities":[]}}),
                "plane",
            ),
        ] {
            let mut row = base_row();
            if value.is_null() {
                row.as_object_mut().unwrap().remove(key);
            } else {
                row[key] = value;
            }
            let why = with_source(&plan(true), |s| base_flange(s, STEP, &row, &raw)).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
    }

    #[test]
    fn an_edge_flange_says_what_its_height_and_bend_are_measured_from() {
        let raw = raw(
            "flange",
            json!({"height":{"kind":"distance","value":
            {"kind":"parameter","value":"h"}},"angle":lit(1.5)}),
        );
        let out = with_source(&plan(true), |s| edge_flange(s, STEP, &flange_row(), &raw)).unwrap();
        assert_eq!(out["kind"], "sheet_edge_flange");
        assert_eq!(out["edges"][0]["known"], "stored");
        assert_eq!(out["height"]["value"], 12.0);
        assert_eq!(out["height"]["parameter"], "h");
        assert_eq!(out["height_from"], "inner_sharp");
        assert_eq!(out["bend_position"], "material_inside");
        assert_eq!(out["angle"], json!({"value":1.5,"unit":"rad"}));
        assert_eq!(out["bend_radius"]["value"], 2.0);
        assert_eq!(out["thickness"], Value::Null);
        assert_eq!(out["k_factor"], Value::Null);
        let mut row = flange_row();
        row["height_datum"] = json!("outer_faces");
        row["bend_position"] = json!("outside");
        row["neutral_factor"] = json!(0.33);
        let out = with_source(&plan(true), |s| edge_flange(s, STEP, &row, &raw)).unwrap();
        assert_eq!(out["height_from"], "outer_sharp");
        assert_eq!(out["bend_position"], "material_outside");
        assert_eq!(out["k_factor"], 0.33);
    }

    #[test]
    fn an_edge_flange_refuses_a_missing_size_edge_or_rule() {
        let raw = raw("flange", json!({}));
        for key in [
            "height",
            "angle",
            "width",
            "height_datum",
            "bend_position",
            "bend_radius",
        ] {
            let mut row = flange_row();
            row.as_object_mut().unwrap().remove(key);
            assert!(
                with_source(&plan(true), |s| edge_flange(s, STEP, &row, &raw)).is_err(),
                "{key}"
            );
        }
        let mut row = flange_row();
        row["unread_sheet_options"] = json!(true);
        assert!(with_source(&plan(true), |s| edge_flange(s, STEP, &row, &raw)).is_err());
        // The stored shape holds no geometry for the picked edge.
        let why =
            with_source(&plan(false), |s| edge_flange(s, STEP, &flange_row(), &raw)).unwrap_err();
        assert!(why.contains("edge"), "{why}");
    }

    #[test]
    fn an_attached_plate_and_its_bend_name_each_other() {
        let plate_row = json!({"profile":{"kind":"sketch","value":"s1"},"thickness":2.0,
            "side":"forward","attachment":edges()});
        let out = with_source(&plan(true), |s| {
            attached_plate(s, STEP, &plate_row, &raw("attached_plate", json!({})))
        });
        // The sketch row of the test has no closed boundaries, so the plate is refused whole.
        assert!(out.is_err());
        let bend_row = json!({"plate":"plate-1","attachment":edges(),"inside_radius":1.0,
            "relief":{"form":"style_default","width":2.0,"depth":3.0,"minimum_remnant":0.5,
                "seam_gap":0.1},
            "transition":{"form":"style_default","radius":0.0}});
        let out = with_source(&plan(true), |s| {
            bend(s, STEP, &bend_row, &raw("attached_bend", json!({})))
        })
        .unwrap();
        assert_eq!(out["kind"], "sheet_bend");
        assert_eq!(out["plate"], "plate-1");
        assert_eq!(out["inside_radius"]["value"], 1.0);
        assert_eq!(out["relief"]["depth"]["value"], 3.0);
        assert_eq!(out["relief"]["form"], "style_default");
        assert_eq!(out["transition"]["radius"]["value"], 0.0);
        let mut row = bend_row.clone();
        row["relief"].as_object_mut().unwrap().remove("seam_gap");
        assert!(with_source(&plan(true), |s| bend(
            s,
            STEP,
            &row,
            &raw("attached_bend", json!({}))
        ))
        .is_err());
        let mut row = bend_row;
        row.as_object_mut().unwrap().remove("plate");
        assert!(with_source(&plan(true), |s| bend(
            s,
            STEP,
            &row,
            &raw("attached_bend", json!({}))
        ))
        .is_err());
    }

    pub(super) fn contour() -> (Value, Value) {
        let row = json!({"construction":{"profile":{"kind":"sketch_entities",
            "value":{"sketch":"s1","entities":["a","b"]}},"direction":{"x":0.0,"y":0.0,"z":-1.0},
            "extent":{"kind":"one_sided","side":{"termination":{"kind":"blind","length":12.0}}},
            "thickness":2.0,"inside_radius":3.0,"side":"right","neutral_factor":0.4}});
        let given = json!({"rule":"r1","extent":{"kind":"between","start":{"kind":"amount",
                "value":{"kind":"parameter","value":"h"}},"end":{"kind":"at_origin"}},
            "thickness":{"kind":"one_side","value":{"value":lit(2.0),"side":{"kind":"right"}}},
            "bend":{"radius":lit(3.0),"radius_side":"inside"}});
        (row, raw("contour_flange", given))
    }

    #[test]
    fn a_contour_flange_states_its_chain_travel_side_and_rule() {
        let (mut row, raw) = contour();
        let run = |row: &Value| with_source(&plan(true), |s| contour_flange(s, STEP, row, &raw));
        let out = run(&row).unwrap();
        assert_eq!(out["kind"], "sheet_contour_flange");
        assert_eq!(out["profile"]["curves"], json!(["a", "b"]));
        assert_eq!(out["direction"], json!([0.0, 0.0, -1.0]));
        assert_eq!(out["first"]["distance"]["value"], 12.0);
        assert_eq!(out["first"]["distance"]["parameter"], "h");
        assert!(out.get("second").is_none());
        assert_eq!(out["side"], json!({"side":"right","walk":"as_listed"}));
        assert_eq!(out["bend_radius"]["value"], 3.0);
        assert_eq!(out["k_factor"], 0.4);
        assert_eq!(out["rule"], "r1");
        // One curve is walked along its own direction.
        row["construction"]["profile"]["value"]["entities"] = json!(["a"]);
        assert_eq!(run(&row).unwrap()["side"]["walk"], "as_listed");
        // The first curve runs away from the second.
        row["construction"]["profile"]["value"]["entities"] = json!(["a", "c"]);
        assert_eq!(run(&row).unwrap()["side"]["walk"], "not_stated");
        for (key, reason) in [
            ("profile", "profile"),
            ("direction", "extruded"),
            ("extent", "how far"),
            ("thickness", "thickness"),
            ("inside_radius", "bend radius"),
            ("side", "side"),
        ] {
            let mut row = contour().0;
            row["construction"].as_object_mut().unwrap().remove(key);
            let why = run(&row).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
        let mut row = contour().0;
        row["unread_sheet_options"] = json!(true);
        assert!(run(&row).unwrap_err().contains("options"));
    }

    #[test]
    fn a_corner_names_its_bend_and_changes_nothing() {
        let out = corner(&json!({"bend":"bend-1","effect":"unchanged"})).unwrap();
        assert_eq!(
            out,
            json!({"kind":"sheet_corner","bend":"bend-1","changes_shape":false})
        );
        assert!(corner(&json!({"effect":"unchanged"})).is_err());
        assert!(corner(&json!({"bend":"bend-1","effect":"other"})).is_err());
    }

    /// A hem on the stored edge, and what its step says.
    fn hem_of(form: Value, change: impl FnOnce(&mut Value)) -> Result<Value, String> {
        let mut raw = raw(
            "hem",
            json!({"form":form,"side":"opposite_face","position":"at_edge","rule":"r1",
                "edges":{"at":{"kind":"input"},"picks":{"kind":"named","value":[
                    {"target":{"kind":"edge","value":"e1"}}]}}}),
        );
        raw["value"]["native_options"] = json!({});
        raw["value"]["source_settings"] = json!({});
        change(&mut raw["value"]);
        let mut plan = plan(true);
        plan.features.insert(
            STEP.to_owned(),
            Box::leak(Box::new(json!({"id":STEP,"definition":{"operation":&raw}}))),
        );
        with_source(&plan, |s| hem(s, STEP, &raw))
    }

    fn open_hem() -> Value {
        json!({"kind":"open","value":{"length":lit(8.0),"length_basis":"outer_apex","gap":lit(1.0)}})
    }

    #[test]
    fn a_hem_states_its_form_and_what_its_length_is_measured_from() {
        let out = hem_of(open_hem(), |sheet| {
            sheet["native_options"][RULE_RADIUS] = json!({"kind":"length","value":lit(1.5)});
        })
        .unwrap();
        assert_eq!(out["kind"], "sheet_hem");
        assert_eq!(out["edges"][0]["known"], "stored");
        assert_eq!(out["form"]["kind"], "open");
        assert_eq!(out["form"]["length_from"], "outer_apex");
        assert_eq!(out["form"]["gap"]["value"], 1.0);
        assert_eq!(out["over"], "opposite_face");
        assert_eq!(out["fold_position"], "at_edge");
        assert_eq!(out["rule"], "r1");
        assert_eq!(out["rule_bend_radius"]["value"], 1.5);
        // What a flat hem doesn't state stays open.
        let flat = json!({"kind":"flat","value":{"length":lit(8.0)}});
        let out = hem_of(flat, |sheet| {
            let given = sheet["kind"]["value"].as_object_mut().unwrap();
            given.remove("side");
            given.remove("position");
        })
        .unwrap();
        assert_eq!(out["form"]["gap"], Value::Null);
        assert_eq!(out["form"]["length_from"], "not_stated");
        assert_eq!(out["over"], "not_stated");
        assert_eq!(out["fold_position"], "not_stated");
        let rolled = json!({"kind":"rolled","value":{"radius":lit(2.0),"angle":lit(4.0)}});
        let out = hem_of(rolled, |_| {}).unwrap();
        assert_eq!(out["form"]["angle"], json!({"value":4.0,"unit":"rad"}));
        let drop =
            json!({"kind":"teardrop","value":{"radius":lit(2.0),"length":lit(9.0),"gap":lit(0.5)}});
        assert_eq!(
            hem_of(drop, |_| {}).unwrap()["form"]["inside_radius"]["value"],
            2.0
        );
    }

    #[test]
    fn a_hem_refuses_what_it_cannot_state() {
        for (form, reason) in [
            (json!({"kind":"native","value":"x"}), "form"),
            (
                json!({"kind":"open","value":{"length":lit(8.0)}}),
                "hem gap",
            ),
            (
                json!({"kind":"flat","value":{"gap":lit(0.0)}}),
                "hem length",
            ),
            (
                json!({"kind":"rolled","value":{"radius":lit(2.0)}}),
                "hem angle",
            ),
        ] {
            let why = hem_of(form, |_| {}).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
        let why = hem_of(open_hem(), |sheet| {
            sheet["native_options"]["test:other"] = json!({"kind":"bool","value":true});
        })
        .unwrap_err();
        assert!(why.contains("options"), "{why}");
        let why = hem_of(open_hem(), |sheet| {
            sheet["kind"]["value"]["edges"]["picks"]["value"][0]["target"]["value"] = json!("gone");
        })
        .unwrap_err();
        assert!(why.contains("stores from before"), "{why}");
    }

    #[test]
    fn the_rules_keep_what_the_design_leaves_open() {
        let design = json!({"sheet_metal_rules":[
            {"id":"r1","name":"Steel","thickness":lit(1.5),
                "bend":{"radius":lit(2.0),"radius_side":"inside","relief":{
                    "shape":{"kind":"obround"},"width_ratio":lit(1.2),"depth":lit(3.0)}},
                "allowance":{"kind":"k_factor","value":lit(0.44)},
                "native_options":{"test:x":1},"source_settings":{}},
            {"id":"r2","bend":{"radius":lit(2.0)},"allowance":{"kind":"table","value":{}},
                "native_options":{},"source_settings":{}},
            {"id":"r3","bend":{},"native_options":{},"source_settings":{}}]});
        let rules = rule_rows(&design, &BTreeMap::new());
        assert_eq!(
            rules[0],
            json!({"id":"r1","name":"Steel","thickness":{"value":1.5,"unit":"mm"},
                "bend_radius":{"value":2.0,"unit":"mm"},"bend_radius_side":"inside",
                "bend_allowance":"k_factor","k_factor":0.44,
                "relief":{"shape":"obround","width":null,"width_in_thicknesses":1.2,
                    "depth":{"value":3.0,"unit":"mm"}},
                "source_options":["test:x"]})
        );
        assert_eq!(rules[1]["bend_radius_side"], "not_stated");
        assert_eq!(rules[1]["bend_allowance"], "not_described");
        assert_eq!(rules[1]["k_factor"], Value::Null);
        assert_eq!(
            rules[2],
            json!({"id":"r3","thickness":null,"bend_radius":null,"bend_radius_side":"not_stated",
                "bend_allowance":"not_stated","k_factor":null,"relief":null})
        );
        assert!(rule_rows(&json!({}), &BTreeMap::new()).is_empty());
    }

    #[test]
    fn a_step_names_its_rule_and_keeps_its_own_radius() {
        let named = raw("flange", json!({"rule":"r1","bend":{"radius":lit(2.0)}}));
        let out =
            with_source(&plan(true), |s| edge_flange(s, STEP, &flange_row(), &named)).unwrap();
        assert_eq!(out["rule"], "r1");
        assert_eq!(out["bend_radius"]["value"], 2.0);
        let none = raw("flange", json!({}));
        let out = with_source(&plan(true), |s| edge_flange(s, STEP, &flange_row(), &none)).unwrap();
        assert!(out.get("rule").is_none());
    }

    #[test]
    fn an_attached_plate_states_its_normal_and_side() {
        let row = json!({"profile":{"kind":"sketch_entities","value":{"sketch":"s1","entities":["c"]}},
            "thickness":2.0,"side":"symmetric","attachment":edges()});
        let out = with_source(&plan(true), |s| {
            attached_plate(s, STEP, &row, &raw("attached_plate", json!({})))
        })
        .unwrap();
        assert_eq!(out["kind"], "sheet_attached_plate");
        assert_eq!(out["side"], "symmetric");
        assert_eq!(out["thickness"]["value"], 2.0);
        assert_eq!(out["edges"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn an_edge_flange_takes_the_newer_bend_positions_and_refuses_a_miter_of_one_wall() {
        let raw = raw("flange", json!({}));
        for position in ["material_outside", "at_edge"] {
            let mut row = flange_row();
            row["bend_position"] = json!(position);
            let out = with_source(&plan(true), |s| edge_flange(s, STEP, &row, &raw)).unwrap();
            assert_eq!(out["bend_position"], position);
        }
        let mut row = flange_row();
        row["bend_position"] = json!("tangent_to_side");
        let why = with_source(&plan(true), |s| edge_flange(s, STEP, &row, &raw)).unwrap_err();
        assert!(why.contains("tangent to the end face"), "{why}");
        // One edge alone meets no other wall.
        let mut row = flange_row();
        row["angle"] = json!(std::f64::consts::FRAC_PI_2);
        row["miter_gap"] = json!(0.5);
        let why = with_source(&plan(true), |s| edge_flange(s, STEP, &row, &raw)).unwrap_err();
        assert!(why.contains("no two of their edges meet"), "{why}");
    }

    #[test]
    fn a_flange_edge_given_by_its_ends_is_described() {
        let mut row = flange_row();
        row["edges"] = json!({"kind":"stored_edges","value":[
            {"start":{"x":0.0,"y":0.0,"z":0.0},"end":{"x":10.0,"y":0.0,"z":0.0}}]});
        let raw = raw("flange", json!({}));
        let out = with_source(&plan(false), |s| edge_flange(s, STEP, &row, &raw)).unwrap();
        assert_eq!(out["edges"][0]["known"], "described");
        assert_eq!(out["edges"][0]["edge"]["middle"], json!([5.0, 0.0, 0.0]));
    }

    #[test]
    fn a_corner_break_is_handed_over_as_its_blend() {
        let edges = json!({"kind":"historical","value":{"state":"state","edges":["e1"]}});
        let row = json!({"groups":[{"edges":edges,"radius":{"kind":"constant","radius":1.5}}]});
        let raw = raw("break_corner", json!({"size":lit(1.5)}));
        let out =
            with_source(&plan(true), |s| corner_break(s, STEP, "fillet", &row, &raw)).unwrap();
        assert_eq!(out["kind"], "fillet");
        assert_eq!(out["sets"][0]["edges"][0]["known"], "stored");
        assert_eq!(out["sets"][0]["size"]["kind"], "radius");
        assert_eq!(out["sets"][0]["size"]["radius"]["value"], 1.5);
        let row = json!({"groups":[{"edges":edges,"spec":{"kind":"distance","distance":2.0}}]});
        let out = with_source(&plan(true), |s| {
            corner_break(s, STEP, "chamfer", &row, &raw)
        })
        .unwrap();
        assert_eq!(out["sets"][0]["size"]["distance"]["value"], 2.0);
    }
}
