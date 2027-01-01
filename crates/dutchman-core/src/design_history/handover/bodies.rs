//! Steps that act on whole bodies: combine, split, move or copy, and delete.

use serde_json::{json, Value};

use super::super::json::{kind, literal, payload, records_dependencies, text, vector};
use super::super::{body, datum, ops, split};
use super::geometry::{along, field3, P3};
use super::{faces, picks, repeat, spatial, steps, transforms, Source};

/// The bodies a selection of the design names, with the ids `bodies_before` and `effect.bodies`
/// use. Not stated, stated but not readable, and listed stay apart.
pub(super) fn bodies(source: &Source<'_>, id: &str, selection: Option<&Value>) -> Value {
    steps::effect(source, id, Some(&json!("cut")), selection)
        .get("bodies")
        .cloned()
        .unwrap_or_else(|| json!({"stated": "no"}))
}

/// A combine of bodies. `row` is the projected row, `raw` the design's operation.
pub(super) fn combine(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let operation = match text(row, "op") {
        Some(op @ ("join" | "cut" | "intersect")) => op,
        Some(_) => {
            return Err(
                "its Boolean is not a join, cut, or intersect, which dutchman.history/1 has no description for yet"
                    .to_owned(),
            )
        }
        None => return Err("which Boolean it does is not stated".to_owned()),
    };
    let keep_tools = row
        .get("keep_tools")
        .and_then(Value::as_bool)
        .ok_or("whether it keeps its tools is not stated")?;
    let raw = payload(raw);
    Ok(json!({"kind": "combine", "operation": operation,
        "target": bodies(source, id, raw.get("target")),
        "tools": bodies(source, id, raw.get("tools")),
        "keep_tools": keep_tools}))
}

/// A split of bodies by a plane, faces, bodies, or a sketch.
pub(super) fn split_body(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    // An option nobody reads can decide which pieces stay.
    if let Some(unread) = row.get("unread_options").and_then(Value::as_array) {
        let names: Vec<&str> = unread.iter().filter_map(Value::as_str).collect();
        return Err(format!(
            "it has settings that are not read, which can decide which pieces stay: {}",
            names.join(", ")
        ));
    }
    let mode = payload(raw).get("mode").unwrap_or(&Value::Null);
    let tool = row
        .get("tool")
        .ok_or("its splitting tool is not resolved")?;
    let value = payload(tool);
    // A reader of the plain form keeps every piece, leaves the tool alone, and stops at the tool's
    // edges, so a split that says otherwise is a kind of its own.
    let every_piece = row
        .get("kept")
        .is_none_or(|kept| kept.is_null() || kind(kept) == Some("all"));
    let plain = every_piece
        && row.get("consumed").is_none()
        && row.get("extend").and_then(Value::as_bool) != Some(true)
        && value.get("extend").and_then(Value::as_bool) != Some(true)
        && value.get("curves").is_none()
        && value.get("frame").is_none()
        && kind(tool) != Some("frame");
    if !plain {
        return split_and_keep(source, id, row, mode);
    }
    // The projection refuses a stated choice of kept pieces and a tool that extends.
    Ok(
        json!({"kind": "split_body", "bodies": bodies(source, id, mode.get("targets")),
        "tool": split_tool(source, id, tool, mode)?, "tool_extended": false,
        "pieces_kept": "not_stated"}),
    )
}

/// A splitting tool that both forms of a split can have.
fn split_tool(source: &Source<'_>, id: &str, tool: &Value, mode: &Value) -> Result<Value, String> {
    let value = payload(tool);
    match kind(tool) {
        Some("plane") => {
            let step = text(value, "plane").ok_or("its splitting plane is not resolved")?;
            Ok(json!({"kind": "plane", "step": step}))
        }
        Some("body") => Ok(json!({"kind": "bodies",
            "bodies": bodies(source, id, mode.pointer("/tools/tools"))})),
        Some("faces") => {
            Ok(json!({"kind": "faces", "faces": picks::of_row(source, id, value, "face")}))
        }
        Some("sketch") => {
            // A sketch is named alone, or with how far its surface runs.
            let sketch = value
                .as_str()
                .or_else(|| text(value, "sketch"))
                .ok_or("its splitting sketch is not resolved")?;
            spatial::refuse(source, Some(sketch), "a splitting tool")?;
            Ok(json!({"kind": "sketch", "sketch": sketch}))
        }
        _ => Err("its splitting tool has no description in dutchman.history/1 yet".to_owned()),
    }
}

/// A split that keeps one side, uses up its tool, runs on past the tool's edges, or cuts with
/// something the plain form has no words for.
fn split_and_keep(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    mode: &Value,
) -> Result<Value, String> {
    let tool = any_split_tool(source, id, row, mode)?;
    let kept = kept(source, id, row, mode)?;
    // A plane read from a face, and the side of one, are in the frame of that face's body.
    if kind(&kept) == Some("side") || kind(&tool) == Some("flat") {
        still_tool(source, id, mode)?;
    }
    let edgeless = matches!(kind(&tool), Some("plane" | "flat"));
    let extended = match mode.pointer("/tools/extend").and_then(kind) {
        _ if edgeless => json!(false),
        Some("off") => json!(false),
        Some("extended") => json!(true),
        // The file doesn't say.
        _ => Value::Null,
    };
    let mut out = json!({"kind": "split_and_keep",
        "bodies": bodies(source, id, mode.get("targets")), "tool": tool,
        "tool_extended": extended, "kept": kept});
    if row.get("consumed").is_some() {
        let gone = bodies(source, id, mode.pointer("/tools/tools"));
        if text(&gone, "stated") != Some("listed") {
            return Err("which surface it uses up is not known".to_owned());
        }
        if let Some(fields) = out.as_object_mut() {
            fields.insert("used_up".into(), gone);
        }
    }
    Ok(out)
}

/// The most tools a split is read with.
const LIMIT: usize = 10_000;

/// A split of bodies the projection has no row for: `row` says why. The projection refuses a
/// surface or a sketch that runs on past its edges, and picked curves of a sketch, because its
/// writer has no form for them. The design states these splits, so they are read from there, but
/// only where it also states that every piece stays.
pub(super) fn unprojected_split(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let refusal = || {
        text(row, "projection_reason")
            .unwrap_or("only the source's own name for it is known")
            .to_owned()
    };
    faces::admitted(source, id)?;
    // cadmpeg marks a feature of which it states only a part.
    let partly = source
        .plan
        .features
        .get(id)
        .is_some_and(|feature| feature.get("unstated").is_some());
    let (swept, extended) = stated_split(payload(raw))
        .filter(|_| !partly)
        .ok_or_else(refusal)?;
    let mode = payload(raw).get("mode").unwrap_or(&Value::Null);
    let cut = bodies(source, id, mode.get("targets"));
    if text(&cut, "stated") != Some("listed") {
        return Err(refusal());
    }
    let selection = mode.pointer("/tools/tools");
    let picks = selection
        .and_then(|selection| selection.pointer("/picks/value"))
        .and_then(Value::as_array)
        .filter(|picks| !picks.is_empty() && picks.len() <= LIMIT)
        .ok_or_else(refusal)?;
    let all = |test: fn(&Value) -> bool| picks.iter().all(test);
    let tool = if all(|pick| target_kind(pick) == Some("sketch_entity")) {
        // Only the projection along the sketch's normal says what surface the curves sweep.
        let (sketch, curves) = swept
            .then(|| sketch_curves(source, picks))
            .flatten()
            .ok_or_else(refusal)?;
        spatial::refuse(source, Some(sketch), "a splitting tool")?;
        json!({"kind": "curves", "sketch": sketch, "curves": curves})
    } else if all(|pick| target_kind(pick) == Some("sketch")) {
        let [pick] = picks.as_slice() else {
            return Err(refusal());
        };
        let sketch = pick
            .pointer("/target/value")
            .and_then(Value::as_str)
            .filter(|_| plain_pick(pick))
            .ok_or_else(refusal)?;
        spatial::refuse(source, Some(sketch), "a splitting tool")?;
        json!({"kind": "sketch", "sketch": sketch})
    } else {
        // A picked face would be read as the whole body it is on.
        let whole = all(|pick| body::selection_kind(pick).and_then(Value::as_str) == Some("body"));
        let named = bodies(source, id, selection);
        if swept || !whole || text(&named, "stated") != Some("listed") {
            return Err(refusal());
        }
        json!({"kind": "bodies", "bodies": named})
    };
    Ok(
        json!({"kind": "split_and_keep", "bodies": cut, "tool": tool,
        "tool_extended": extended, "kept": {"kind": "all"}}),
    )
}

/// Whether a split sweeps its tool along the normal of a sketch, and how its tool ends (`null`
/// when that isn't stated). `None` for a split that states anything else, or that doesn't state
/// that every body it makes stays.
fn stated_split(value: &Value) -> Option<(bool, Value)> {
    ops::refuse_stated(value, &["mode", "source_settings"], &[]).ok()?;
    // Any other setting can change what the split does.
    let settings = value.get("source_settings").and_then(Value::as_object);
    if settings.is_some_and(|settings| settings.keys().any(|key| !records_dependencies(key))) {
        return None;
    }
    let mode = value
        .get("mode")
        .filter(|mode| kind(mode) == Some("by_tools"))?;
    ops::refuse_stated(mode, &["kind", "targets", "tools", "method", "kept"], &[]).ok()?;
    let kept = mode.get("kept").filter(|kept| kind(kept) == Some("all"))?;
    if text(payload(kept), "form") != Some("bodies") {
        return None;
    }
    let tools = mode
        .get("tools")
        .filter(|tools| kind(tools) == Some("geometry"))?;
    ops::refuse_stated(tools, &["kind", "tools", "extend"], &[]).ok()?;
    let extended = match tools.get("extend").filter(|extend| !extend.is_null()) {
        None => Value::Null,
        Some(extend) if kind(extend) == Some("off") => json!(false),
        // A stated law of extension is more than `true` says.
        Some(extend) if kind(extend) == Some("extended") => {
            ops::refuse_stated(extend, &["kind"], &[]).ok()?;
            json!(true)
        }
        Some(_) => return None,
    };
    let swept = match mode.get("method").filter(|method| !method.is_null()) {
        None => false,
        Some(method) if kind(method) == Some("intersect") => false,
        Some(method)
            if kind(method) == Some("project")
                && kind(payload(method)) == Some("sketch_normal") =>
        {
            true
        }
        Some(_) => return None,
    };
    Some((swept, extended))
}

fn target_kind(pick: &Value) -> Option<&str> {
    pick.get("target").and_then(kind)
}

/// Whether a pick names its target and nothing else but the source's own record of it.
fn plain_pick(pick: &Value) -> bool {
    ops::refuse_stated(pick, &["target", "native"], &[]).is_ok()
}

/// The one sketch that all picked curves lie in, and the curves.
fn sketch_curves<'s, 'p>(
    source: &'s Source<'_>,
    picks: &'p [Value],
) -> Option<(&'s str, Vec<&'p str>)> {
    let mut sketch = None;
    let mut curves = Vec::with_capacity(picks.len());
    for pick in picks.iter().filter(|pick| plain_pick(pick)) {
        let curve = pick.pointer("/target/value")?.as_str()?;
        let row = source.curves.get(curve).copied()?;
        let owner = text(row, "sketch")?;
        if sketch.is_some_and(|sketch| sketch != owner) {
            return None;
        }
        sketch = Some(owner);
        curves.push(curve);
    }
    // A pick that says more, such as a part of its curve, is not that whole curve.
    (curves.len() == picks.len()).then_some((sketch?, curves))
}

/// Which pieces stay. `toward` is a direction in the model, square to the flat tool.
fn kept(source: &Source<'_>, id: &str, row: &Value, mode: &Value) -> Result<Value, String> {
    let all = json!({"kind": "all"});
    let not_stated = json!({"kind": "not_stated"});
    let Some(stated) = row.get("kept").filter(|kept| !kept.is_null()) else {
        // The row leaves out both a choice of every piece and a choice that is not stated.
        return match mode.get("kept").filter(|kept| !kept.is_null()).map(kind) {
            None => Ok(not_stated),
            Some(Some("all")) => Ok(all),
            Some(_) => Err("which pieces it keeps is not read".to_owned()),
        };
    };
    let toward = match kind(stated) {
        Some("all") => return Ok(all),
        // Only the shapes stored after the step show it. The design itself doesn't say.
        Some("stored_result") => return Ok(not_stated),
        Some("side") => {
            let other = payload(stated)
                .get("side")
                .and_then(literal)
                .and_then(Value::as_bool)
                .ok_or("which side it keeps is not a fixed value")?;
            // The side is the one the plane's own normal points to, or the other one.
            let normal = plane_normal(source, id, row)
                .ok_or("which way its splitting plane faces is not known")?;
            along([0.0; 3], normal, if other { -1.0 } else { 1.0 })
        }
        // A plane step of another component is in that component's coordinates, and so is its side.
        _ if row
            .pointer("/tool/value/plane")
            .and_then(Value::as_str)
            .is_some_and(|step| source.plan.component(step) != source.plan.component(id)) =>
        {
            return Err("which way its splitting plane faces is not known".to_owned())
        }
        // The row already turned the tool's normal to the kept side.
        _ => vector(stated)
            .and_then(repeat::unit)
            .map(|toward| along([0.0; 3], toward, 1.0))
            .ok_or("the pieces it keeps have no description in dutchman.history/1 yet")?,
    };
    Ok(json!({"kind": "side", "toward": toward}))
}

/// The normal of the plane step a split names, as that step is handed over.
/// A step of another component is in that component's coordinates, so its normal isn't used.
fn plane_normal(source: &Source<'_>, id: &str, row: &Value) -> Option<P3> {
    let plan = source.plan;
    let step = row.pointer("/tool/value/plane")?.as_str()?;
    if plan.component(step) != plan.component(id) {
        return None;
    }
    let datum = datum::project_in(plan.features.get(step)?, plan).ok()?;
    field3(datum.pointer("/value/frame")?, "normal").and_then(repeat::unit)
}

/// The tool of a split that the plain form does not describe.
fn any_split_tool(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    mode: &Value,
) -> Result<Value, String> {
    let tool = row
        .get("tool")
        .ok_or("its splitting tool is not resolved")?;
    let value = payload(tool);
    let picks = mode.pointer("/tools/tools");
    let flat = |frame: &Value| {
        let through = field3(frame, "origin");
        let normal = field3(frame, "normal").and_then(repeat::unit);
        match (through, normal) {
            (Some(through), Some(normal)) => {
                Ok(json!({"kind": "flat", "through": through, "normal": normal}))
            }
            _ => Err("its splitting plane is not placed".to_owned()),
        }
    };
    match kind(tool) {
        // An origin plane is no step.
        Some("plane") if value.get("frame").is_some() => {
            flat(value.get("frame").unwrap_or(&Value::Null))
        }
        // The row holds the plane of whatever was picked. A face or a surface ends at its edges, so
        // it is handed over as itself.
        Some("frame") if mode.get("tools").and_then(kind) == Some("geometry") => {
            let pick = picks.and_then(|picks| picks.pointer("/picks/value/0"));
            if pick
                .and_then(|pick| pick.pointer("/target/kind"))
                .and_then(Value::as_str)
                == Some("principal")
            {
                return flat(value);
            }
            let state = split::input_state(id, source.plan)?;
            let body = pick
                .zip(state.as_deref())
                .is_some_and(|(pick, state)| split::held(pick, state, "body").is_some());
            if body {
                Ok(json!({"kind": "bodies", "bodies": bodies(source, id, picks)}))
            } else {
                Ok(json!({"kind": "faces",
                    "faces": faces::picked(source, id, picks, "the faces it splits with")?}))
            }
        }
        Some("frame") => flat(value),
        Some("sketch") => {
            let mut out = split_tool(source, id, tool, mode)?;
            let surface = bodies(source, id, picks);
            if let Some(fields) = out.as_object_mut() {
                if let Some(curves) = value.get("curves") {
                    fields.insert("kind".into(), json!("curves"));
                    fields.insert("curves".into(), curves.clone());
                }
                // The source picked the surface swept from the sketch, which says how far it runs.
                if text(&surface, "stated") == Some("listed") {
                    fields.insert("surface".into(), surface);
                }
            }
            Ok(out)
        }
        _ => split_tool(source, id, tool, mode),
    }
}

/// Refuses a tool that lies on a body the source keeps moved. Its stored surface is in the
/// body's own frame, so the plane and its sides are not known in the model.
fn still_tool(source: &Source<'_>, id: &str, mode: &Value) -> Result<(), String> {
    let Some(state) = split::input_state(id, source.plan)? else {
        return Ok(());
    };
    let moved = [
        "/tools/tools/picks/value/0",
        "/tools/inputs/0/reference/value/picks/value/0",
    ]
    .iter()
    .filter_map(|at| mode.pointer(at))
    .filter_map(|pick| {
        split::held(pick, &state, "body").or_else(|| {
            split::held(pick, &state, "face").and_then(|face| split::owner(&state, face))
        })
    })
    .any(|body| !(source.unmoved)(id, body));
    if moved {
        return Err(
            "its splitting tool lies on a moved body, so its place is not known".to_owned(),
        );
    }
    Ok(())
}

/// A move or a copy of bodies.
pub(super) fn move_bodies(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    let raw = payload(raw);
    let copies = row
        .get("copies")
        .and_then(Value::as_u64)
        .ok_or("how many copies it makes is not stated")?;
    let by = row
        .get("translation")
        .and_then(vector)
        .ok_or("its translation is not resolved")?;
    let motion = match row.get("rotation") {
        Some(turn) => {
            // One turn or one shift doesn't say which comes first, so this is a kind of its own.
            if by.iter().any(|n| *n != 0.0) {
                return transforms::in_order(source, id, row, raw, copies);
            }
            let angle = turn
                .get("angle")
                .and_then(Value::as_f64)
                .ok_or("its rotation angle is not a number")?;
            let stated = raw
                .pointer("/transformation/steps")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|step| kind(step) == Some("rotate"))
                .and_then(|step| payload(step).get("angle"));
            let (Some(through), Some(direction)) = (
                turn.get("origin").and_then(vector),
                turn.get("direction").and_then(vector),
            ) else {
                return Err("the axis it turns about is not resolved".to_owned());
            };
            json!({"kind": "rotate",
                "axis": {"through": through, "direction": direction},
                "angle": source.dimension(angle, "rad", stated)})
        }
        None => json!({"kind": "translate", "by": by}),
    };
    let mut out = json!({"kind": "move_bodies", "bodies": bodies(source, id, raw.get("bodies")),
        "copy": copies > 0, "motion": motion});
    if let (true, Some(fields)) = (copies > 0, out.as_object_mut()) {
        fields.insert("copies".into(), json!(copies));
    }
    Ok(out)
}

/// A removal of bodies, read from the design: the projection has no row for it.
pub(super) fn delete_bodies(source: &Source<'_>, id: &str, raw: &Value) -> Result<Value, String> {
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
    let value = payload(raw);
    super::super::ops::refuse_stated(value, &["bodies", "retain"], &[])?;
    let removes = match value.get("retain") {
        None | Some(Value::Null) => "not_stated",
        Some(Value::String(retain)) if retain == "delete_selected" => "selected",
        Some(Value::String(retain)) if retain == "keep_selected" => "all_unselected",
        Some(_) => return Err("which bodies it removes is not readable".to_owned()),
    };
    Ok(
        json!({"kind": "delete_bodies", "bodies": bodies(source, id, value.get("bodies")),
        "removes": removes}),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::super::Plan;
    use super::*;
    use std::collections::BTreeMap;

    fn plan() -> Plan<'static> {
        let mut plan = super::super::bare_plan();
        plan.input_topologies
            .push(json!({"input_of":"step","bodies":["b1","b2"]}));
        plan
    }

    fn pick(body: &str) -> Value {
        json!({"target":{"kind":"feature_result","value":"earlier"},
            "resolved":[{"kind":"body","value":body}]})
    }

    fn selection(bodies: &[&str]) -> Value {
        json!({"at":{"kind":"input"},
            "picks":{"kind":"named","value":bodies.iter().map(|b| pick(b)).collect::<Vec<_>>()}})
    }

    fn with_source<T>(plan: &Plan, run: impl FnOnce(&Source<'_>) -> T) -> T {
        let design = Value::Null;
        let values = BTreeMap::new();
        let unmoved = |_: &str, _: &str| false;
        let source = Source {
            space: super::super::Space::default(),
            design: &design,
            plan,
            unmoved: &unmoved,
            sketches: BTreeMap::new(),
            curves: BTreeMap::new(),
            values: &values,
        };
        run(&source)
    }

    #[test]
    fn a_combine_lists_target_and_tools_by_the_ids_of_the_bodies_before() {
        let plan = plan();
        let raw = json!({"kind":"combine","value":{"target":selection(&["b1"]),
            "tools":selection(&["b2"])}});
        let row = json!({"op":"cut","keep_tools":true});
        let out = with_source(&plan, |source| combine(source, "step", &row, &raw)).unwrap();
        assert_eq!(
            out,
            json!({"kind":"combine","operation":"cut",
                "target":{"stated":"listed","ids":["b1"]},
                "tools":{"stated":"listed","ids":["b2"]},"keep_tools":true})
        );
    }

    #[test]
    fn a_combine_tells_a_missing_target_from_an_unreadable_one() {
        let plan = plan();
        let row = json!({"op":"join","keep_tools":false});
        // No target stated, and tools named at a state that is not the input.
        let mut tools = selection(&["b2"]);
        tools["at"] = json!({"kind":"current"});
        let raw = json!({"kind":"combine","value":{"tools":tools}});
        let out = with_source(&plan, |source| combine(source, "step", &row, &raw)).unwrap();
        assert_eq!(out["target"], json!({"stated":"no"}));
        assert_eq!(out["tools"], json!({"stated":"unread"}));
    }

    #[test]
    fn a_combine_refuses_what_it_cannot_describe() {
        let plan = plan();
        let raw = json!({"kind":"combine","value":{}});
        for (row, reason) in [
            (
                json!({"op":"assemble","keep_tools":true}),
                "join, cut, or intersect",
            ),
            (json!({"keep_tools":true}), "not stated"),
            (json!({"op":"join"}), "keeps its tools"),
        ] {
            let why = with_source(&plan, |source| combine(source, "step", &row, &raw)).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
    }

    #[test]
    fn a_split_by_a_plane_names_the_plane_step_and_the_bodies() {
        let plan = plan();
        let raw = json!({"kind":"split","value":{"mode":{"kind":"by_tools",
            "targets":selection(&["b1"])}}});
        let row = json!({"tool":{"kind":"plane","value":{"plane":"datum-1"}}});
        let out = with_source(&plan, |source| split_body(source, "step", &row, &raw)).unwrap();
        assert_eq!(
            out,
            json!({"kind":"split_body","bodies":{"stated":"listed","ids":["b1"]},
                "tool":{"kind":"plane","step":"datum-1"},"tool_extended":false,
                "pieces_kept":"not_stated"})
        );
    }

    #[test]
    fn a_split_by_bodies_or_a_sketch_keeps_the_tool() {
        let plan = plan();
        let raw = json!({"kind":"split","value":{"mode":{"kind":"by_tools",
            "targets":selection(&["b1"]),"tools":{"kind":"geometry","tools":selection(&["b2"])}}}});
        let row = json!({"tool":{"kind":"body","value":{"kind":"bodies","value":["b2"]}}});
        let out = with_source(&plan, |source| split_body(source, "step", &row, &raw)).unwrap();
        assert_eq!(
            out["tool"],
            json!({"kind":"bodies","bodies":{"stated":"listed","ids":["b2"]}})
        );
        let row = json!({"tool":{"kind":"sketch","value":"sketch-1"}});
        let out = with_source(&plan, |source| split_body(source, "step", &row, &raw)).unwrap();
        assert_eq!(out["tool"], json!({"kind":"sketch","sketch":"sketch-1"}));
        let row = json!({"tool":{"kind":"path","value":{}}});
        assert!(with_source(&plan, |source| split_body(source, "step", &row, &raw)).is_err());
        let row =
            json!({"tool":{"kind":"sketch","value":"sketch-1"},"unread_options":["test:side"]});
        let why = with_source(&plan, |source| split_body(source, "step", &row, &raw)).unwrap_err();
        assert!(why.contains("test:side"), "{why}");
    }

    #[test]
    fn a_move_and_a_copy_say_which_and_how_far() {
        let plan = plan();
        let raw = json!({"kind":"transform_bodies","value":{"bodies":selection(&["b1"])}});
        let moved = json!({"copies":0,"translation":{"x":1.0,"y":0.0,"z":-2.5}});
        let out = with_source(&plan, |source| move_bodies(source, "step", &moved, &raw)).unwrap();
        assert_eq!(
            out,
            json!({"kind":"move_bodies","bodies":{"stated":"listed","ids":["b1"]},
                "copy":false,"motion":{"kind":"translate","by":[1.0,0.0,-2.5]}})
        );
        let copied = json!({"copies":3,"translation":{"x":10.0,"y":0.0,"z":0.0}});
        let out = with_source(&plan, |source| move_bodies(source, "step", &copied, &raw)).unwrap();
        assert_eq!(out["copy"], json!(true));
        assert_eq!(out["copies"], json!(3));
    }

    #[test]
    fn a_turn_keeps_its_axis_and_a_turn_with_a_shift_needs_its_order() {
        let plan = plan();
        let raw = json!({"kind":"transform_bodies","value":{"bodies":selection(&["b1"]),
            "transformation":{"steps":[{"kind":"rotate","value":{
                "angle":{"kind":"parameter","value":"turn"}}}]}}});
        let turn = json!({"origin":{"x":0.0,"y":0.0,"z":0.0},
            "direction":{"x":0.0,"y":0.0,"z":1.0},"angle":1.5});
        let row = json!({"copies":0,"translation":{"x":0.0,"y":0.0,"z":0.0},"rotation":turn});
        let out = with_source(&plan, |source| move_bodies(source, "step", &row, &raw)).unwrap();
        assert_eq!(
            out["motion"]["axis"],
            json!({"through":[0.0,0.0,0.0],"direction":[0.0,0.0,1.0]})
        );
        assert_eq!(out["motion"]["angle"]["value"], json!(1.5));
        assert_eq!(out["motion"]["angle"]["unit"], json!("rad"));
        let shifted = json!({"copies":0,"translation":{"x":1.0,"y":0.0,"z":0.0},"rotation":turn});
        let why =
            with_source(&plan, |source| move_bodies(source, "step", &shifted, &raw)).unwrap_err();
        // The design's own list names no axis here, so its order can't be checked.
        assert!(
            why.contains("the axis it turns about is not stated"),
            "{why}"
        );
        let row = json!({"copies":0,"translation":{"x":0.0,"y":0.0,"z":0.0},
            "rotation":{"angle":1.5,"origin":{"x":0.0,"y":0.0,"z":0.0}}});
        let why = with_source(&plan, |source| move_bodies(source, "step", &row, &raw)).unwrap_err();
        assert!(why.contains("axis"), "{why}");
    }

    fn deleting(retain: Option<Value>) -> (Plan<'static>, Value) {
        let mut plan = plan();
        let mut value =
            json!({"bodies":selection(&["b2"]),"native_options":{},"source_settings":{}});
        if let Some(retain) = retain {
            value["retain"] = retain;
        }
        let raw = json!({"kind":"delete_bodies","value":value});
        plan.features.insert(
            "step".to_owned(),
            Box::leak(Box::new(
                json!({"id":"step","definition":{"operation":raw}}),
            )),
        );
        (plan, raw)
    }

    #[test]
    fn a_delete_says_whether_it_removes_or_keeps_the_picked_bodies() {
        for (retain, removes) in [
            (None, "not_stated"),
            (Some(json!("delete_selected")), "selected"),
            (Some(json!("keep_selected")), "all_unselected"),
        ] {
            let (plan, raw) = deleting(retain);
            let out = with_source(&plan, |source| delete_bodies(source, "step", &raw)).unwrap();
            assert_eq!(out["removes"], json!(removes));
            assert_eq!(out["bodies"], json!({"stated":"listed","ids":["b2"]}));
        }
        let (plan, raw) = deleting(Some(json!("sideways")));
        assert!(with_source(&plan, |source| delete_bodies(source, "step", &raw)).is_err());
        let (plan, mut raw) = deleting(None);
        raw["value"]["native_options"] = json!({"x":1});
        let why = with_source(&plan, |source| delete_bodies(source, "step", &raw)).unwrap_err();
        assert!(why.contains("native_options"), "{why}");
    }

    fn split_raw(tools: Value, kept: Option<Value>) -> Value {
        let mut mode = json!({"kind":"by_tools","targets":selection(&["b1"]),"tools":tools});
        if let Some(kept) = kept {
            mode["kept"] = kept;
        }
        json!({"kind":"split","value":{"mode":mode}})
    }

    fn split_with(plan: &Plan, row: &Value, raw: &Value) -> Result<Value, String> {
        with_source(plan, |source| split_body(source, "step", row, raw))
    }

    #[test]
    fn a_split_keeps_its_plain_form_until_it_says_more() {
        let plan = plan();
        let raw = split_raw(json!({"kind":"geometry","extend":{"kind":"off"}}), None);
        let plain = json!({"tool":{"kind":"sketch","value":{"sketch":"s","extend":false}}});
        let expected = json!({"kind":"split_body","bodies":{"stated":"listed","ids":["b1"]},
            "tool":{"kind":"sketch","sketch":"s"},"tool_extended":false,
            "pieces_kept":"not_stated"});
        assert_eq!(split_with(&plan, &plain, &raw).unwrap(), expected);
        // Every piece stays, which is how a reader of the plain form takes it.
        let mut every = plain;
        every["kept"] = json!({"kind":"all","value":{"form":"bodies"}});
        assert_eq!(split_with(&plan, &every, &raw).unwrap(), expected);
    }

    fn target(kind: &str, value: &str) -> Value {
        json!({"target":{"kind":kind,"value":value}})
    }

    /// A split the projection has no row for: a split of `b1` by `picks` that keeps every body.
    fn refused_split(picks: Vec<Value>, extend: Value, method: Value) -> Value {
        let mut raw = split_raw(
            json!({"kind":"geometry","extend":extend,
                "tools":{"at":{"kind":"input"},"picks":{"kind":"named","value":picks}}}),
            Some(json!({"kind":"all","value":{"form":"bodies"}})),
        );
        raw["value"]["mode"]["method"] = method;
        raw["value"]["native_options"] = json!({});
        raw["value"]["source_settings"] = json!({});
        raw
    }

    fn without_row(raw: &Value) -> Result<Value, String> {
        without_row_of(raw, |_| {})
    }

    fn without_row_of(raw: &Value, change: impl FnOnce(&mut Value)) -> Result<Value, String> {
        let mut plan = plan();
        let mut feature = json!({"id":"step","definition":{"operation":raw}});
        change(&mut feature);
        plan.features
            .insert("step".to_owned(), Box::leak(Box::new(feature)));
        let design = json!({});
        let values = BTreeMap::new();
        let unmoved = |_: &str, _: &str| true;
        let curves = [
            json!({"id":"c1","sketch":"s"}),
            json!({"id":"c2","sketch":"s"}),
            json!({"id":"d1","sketch":"other"}),
        ];
        let source = Source {
            space: super::super::Space::default(),
            design: &design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: BTreeMap::new(),
            curves: curves
                .iter()
                .filter_map(|row| Some((text(row, "id")?, row)))
                .collect(),
            values: &values,
        };
        let row = json!({"projection_reason":"the row's own reason"});
        unprojected_split(&source, "step", &row, raw)
    }

    fn sketch_normal() -> Value {
        json!({"kind":"project","value":{"kind":"sketch_normal"}})
    }

    #[test]
    fn a_split_without_a_row_is_read_from_the_design() {
        let extended = || json!({"kind":"extended"});
        let split = |tool: Value, extended: Value| {
            json!({"kind":"split_and_keep","bodies":{"stated":"listed","ids":["b1"]},
                "tool":tool,"tool_extended":extended,"kept":{"kind":"all"}})
        };
        let surface = json!({"kind":"bodies","bodies":{"stated":"listed","ids":["b2"]}});
        for method in [Value::Null, json!({"kind":"intersect"})] {
            let raw = refused_split(vec![pick("b2")], extended(), method);
            assert_eq!(
                without_row(&raw).unwrap(),
                split(surface.clone(), json!(true))
            );
        }
        let raw = refused_split(vec![target("sketch", "s")], extended(), Value::Null);
        assert_eq!(
            without_row(&raw).unwrap(),
            split(json!({"kind":"sketch","sketch":"s"}), json!(true))
        );
        let curves = || vec![target("sketch_entity", "c1"), target("sketch_entity", "c2")];
        for (extend, stated) in [
            (json!({"kind":"off"}), json!(false)),
            (Value::Null, Value::Null),
        ] {
            let raw = refused_split(curves(), extend, sketch_normal());
            assert_eq!(
                without_row(&raw).unwrap(),
                split(
                    json!({"kind":"curves","sketch":"s","curves":["c1","c2"]}),
                    stated
                )
            );
        }
    }

    #[test]
    fn a_split_without_a_row_keeps_its_reason_when_the_design_leaves_something_open() {
        let off = || json!({"kind":"off"});
        let curve = |id: &str| target("sketch_entity", id);
        let mut part = curve("c1");
        part["domain"] = json!({"kind":"containing","value":{"x":0.0,"y":0.0,"z":0.0}});
        let face = json!({"target":{"kind":"feature_result","value":"earlier"},
            "resolved":[{"kind":"face","value":"f1"}]});
        for (picks, extend, method) in [
            // Nothing says what surface these curves sweep.
            (vec![curve("c1")], off(), Value::Null),
            (vec![curve("c1"), curve("d1")], off(), sketch_normal()),
            (vec![curve("gone")], off(), sketch_normal()),
            (vec![part], off(), sketch_normal()),
            (vec![curve("c1"), pick("b2")], off(), sketch_normal()),
            (
                vec![target("sketch", "s"), target("sketch", "t")],
                off(),
                Value::Null,
            ),
            // A face is not the whole body it is on.
            (vec![face], json!({"kind":"extended"}), Value::Null),
            (
                vec![pick("b2")],
                json!({"kind":"extended","method":{"kind":"tangent"}}),
                Value::Null,
            ),
            (vec![], off(), Value::Null),
        ] {
            let raw = refused_split(picks, extend, method);
            assert_eq!(
                without_row(&raw).unwrap_err(),
                "the row's own reason",
                "{raw}"
            );
        }
        let whole = || refused_split(vec![pick("b2")], off(), Value::Null);
        assert!(without_row(&whole()).is_ok());
        for (at, value) in [
            ("/value/native_options", json!({"test:side":1})),
            ("/value/source_settings", json!({"test:side":1})),
            ("/value/mode/kept", Value::Null),
            (
                "/value/mode/kept",
                json!({"kind":"all","value":{"form":"faces"}}),
            ),
            ("/value/mode/targets/picks", json!({"kind":"unread"})),
        ] {
            let mut raw = whole();
            *raw.pointer_mut(at).unwrap() = value;
            let why = without_row(&raw).unwrap_err();
            assert_eq!(why, "the row's own reason", "{at}");
        }
        let partly = without_row_of(&whole(), |feature| feature["unstated"] = json!("members"));
        assert_eq!(partly.unwrap_err(), "the row's own reason");
    }

    #[test]
    fn a_split_that_keeps_one_side_says_where_that_side_is() {
        let plan = plan();
        let raw = split_raw(
            json!({"kind":"geometry","extend":{"kind":"off"},"tools":selection(&[])}),
            Some(json!({"kind":"side","value":{"side":{"kind":"literal","value":true}}})),
        );
        let row = json!({"tool":{"kind":"plane","value":{"plane":"datum-1"}},
            "kept":{"x":0.0,"y":0.0,"z":-2.0}});
        assert_eq!(
            split_with(&plan, &row, &raw).unwrap(),
            json!({"kind":"split_and_keep","bodies":{"stated":"listed","ids":["b1"]},
                "tool":{"kind":"plane","step":"datum-1"},"tool_extended":false,
                "kept":{"kind":"side","toward":[0.0,0.0,-1.0]}})
        );
        for kept in [
            json!({"kind":"pieces","value":{}}),
            json!({"x":0.0,"y":0.0,"z":0.0}),
        ] {
            let mut row = row.clone();
            row["kept"] = kept;
            let why = split_with(&plan, &row, &raw).unwrap_err();
            assert!(why.contains("the pieces it keeps"), "{why}");
        }
        // A plane step of another component has its side in that component's coordinates.
        let mut apart = self::plan();
        apart
            .owners
            .insert("datum-1".to_owned(), Some("other".to_owned()));
        let why = split_with(&apart, &row, &raw).unwrap_err();
        assert!(why.contains("which way its splitting plane faces"), "{why}");
        // A side of the plane's own normal needs that normal, and this plane step is not there.
        let mut row = row;
        row["kept"] = json!({"kind":"side","value":{"side":{"kind":"literal","value":false}}});
        let why = split_with(&plan, &row, &raw).unwrap_err();
        assert!(why.contains("which way its splitting plane faces"), "{why}");
        row["kept"] = json!({"kind":"side","value":{"side":{"kind":"parameter","value":"p"}}});
        let why = split_with(&plan, &row, &raw).unwrap_err();
        assert!(why.contains("not a fixed value"), "{why}");
    }

    #[test]
    fn a_side_of_a_plane_step_follows_the_normal_of_that_step() {
        let mut plan = plan();
        plan.features.insert(
            "datum-1".to_owned(),
            Box::leak(Box::new(
                json!({"id":"datum-1","definition":{"operation":{"kind":"datum","value":{
                    "element":{"kind":"plane","value":{"inputs":[],"after":[],"resolved_in":{},
                        "resolved":{"origin":{"x":0.0,"y":0.0,"z":4.0},
                            "normal":{"x":0.0,"y":0.0,"z":1.0},
                            "x_axis":{"x":1.0,"y":0.0,"z":0.0}}}},
                    "native_options":{},"source_settings":{}}}}}),
            )),
        );
        let raw = split_raw(json!({"kind":"plane"}), None);
        for (other, z) in [(false, 1.0), (true, -1.0)] {
            let row = json!({"tool":{"kind":"plane","value":{"plane":"datum-1"}},
                "kept":{"kind":"side","value":{"side":{"kind":"literal","value":other}}}});
            let out = split_with(&plan, &row, &raw).unwrap();
            assert_eq!(out["kept"], json!({"kind":"side","toward":[0.0,0.0,z]}));
        }
    }

    #[test]
    fn a_split_with_an_extended_or_used_up_tool_says_so() {
        let plan = plan();
        let all = || Some(json!({"kind":"all","value":{"form":"bodies"}}));
        let extended =
            json!({"kind":"geometry","extend":{"kind":"extended"},"tools":selection(&["b2"])});
        let raw = split_raw(extended, all());
        let row = json!({"tool":{"kind":"sketch","value":{"sketch":"s","extend":true}}});
        let surface = json!({"stated":"listed","ids":["b2"]});
        assert_eq!(
            split_with(&plan, &row, &raw).unwrap(),
            json!({"kind":"split_and_keep","bodies":{"stated":"listed","ids":["b1"]},
                "tool":{"kind":"sketch","sketch":"s","surface":surface},"tool_extended":true,
                "kept":{"kind":"all"}})
        );
        let row = json!({"tool":{"kind":"sketch","value":{"sketch":"s","curves":["c"]}}});
        assert_eq!(
            split_with(&plan, &row, &raw).unwrap()["tool"],
            json!({"kind":"curves","sketch":"s","curves":["c"],"surface":surface})
        );
        let mut used = json!({"tool":{"kind":"sketch","value":{"sketch":"s","extend":false}},
            "consumed":{}});
        let off = json!({"kind":"geometry","extend":{"kind":"off"},"tools":selection(&["b2"])});
        let out = split_with(&plan, &used, &split_raw(off, all())).unwrap();
        assert_eq!(out["used_up"], surface);
        assert_eq!(out["tool_extended"], json!(false));
        // Without the picked surface, nothing says which body is gone.
        let none = json!({"kind":"geometry","extend":{"kind":"off"}});
        let why = split_with(&plan, &used, &split_raw(none, all())).unwrap_err();
        assert!(why.contains("uses up"), "{why}");
        used["unread_options"] = json!(["test:side"]);
        let why = split_with(&plan, &used, &raw).unwrap_err();
        assert!(why.contains("test:side"), "{why}");
    }

    #[test]
    fn a_split_the_file_leaves_open_or_does_not_read_says_which() {
        let plan = plan();
        let row = json!({"tool":{"kind":"sketch","value":"s"},"kept":{"kind":"stored_result"}});
        let raw = split_raw(json!({"kind":"geometry"}), None);
        let out = split_with(&plan, &row, &raw).unwrap();
        assert_eq!(out["kept"], json!({"kind":"not_stated"}));
        assert_eq!(out["tool_extended"], Value::Null);
        let row = json!({"tool":{"kind":"sketch","value":{"sketch":"s","extend":true}}});
        let raw = split_raw(
            json!({"kind":"geometry","extend":{"kind":"extended"}}),
            Some(json!({"kind":"pieces","value":{}})),
        );
        let why = split_with(&plan, &row, &raw).unwrap_err();
        assert!(why.contains("which pieces it keeps is not read"), "{why}");
    }

    #[test]
    fn a_split_by_an_origin_plane_has_the_plane_itself() {
        let plan = plan();
        let frame = json!({"origin":{"x":0.0,"y":0.0,"z":3.0},"normal":{"x":0.0,"y":0.0,"z":2.0}});
        let flat = json!({"kind":"flat","through":[0.0,0.0,3.0],"normal":[0.0,0.0,1.0]});
        let all = || Some(json!({"kind":"all"}));
        let raw = split_raw(json!({"kind":"plane"}), all());
        for tool in [
            json!({"kind":"frame","value":frame}),
            json!({"kind":"plane","value":{"frame":frame}}),
        ] {
            let out = split_with(&plan, &json!({"tool":tool}), &raw).unwrap();
            assert_eq!(out["tool"], flat);
            assert_eq!(out["tool_extended"], json!(false));
        }
        let mut plane = json!({});
        plane["target"] = json!({"kind":"principal","value":{"entity":"xy_plane"}});
        let picked = |pick: Value| {
            split_raw(
                json!({"kind":"geometry","extend":{"kind":"off"},"tools":{"at":{"kind":"input"},
                    "picks":{"kind":"named","value":[pick]}}}),
                all(),
            )
        };
        let row = json!({"tool":{"kind":"frame","value":frame}});
        let out = split_with(&plan, &row, &picked(plane)).unwrap();
        assert_eq!(out["tool"], flat);
        // A picked surface ends at its edges, so it is not handed over as a whole plane.
        let out = split_with(&plan, &row, &picked(pick("b2"))).unwrap();
        assert_eq!(
            out["tool"],
            json!({"kind":"bodies","bodies":{"stated":"listed","ids":["b2"]}})
        );
        // The side of a surface the source keeps moved is not known in the model.
        let mut side = row;
        side["kept"] = json!({"x":0.0,"y":0.0,"z":1.0});
        let why = split_with(&plan, &side, &picked(pick("b2"))).unwrap_err();
        assert!(why.contains("a moved body"), "{why}");
    }
}
