//! Steps that act on whole bodies: combine, split, move or copy, and delete.

use serde_json::{json, Value};

use super::super::json::{kind, payload, text, vector};
use super::{picks, spatial, steps, Source};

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
    // The pieces on one side only, or a surface the split uses up.
    if row
        .get("kept")
        .is_some_and(|kept| kind(kept) != Some("all"))
    {
        return Err(
            "it keeps only some of the pieces, which dutchman.history/1 has no description for yet"
                .to_owned(),
        );
    }
    if row.get("consumed").is_some() {
        return Err(
            "it uses up its splitting surface, which dutchman.history/1 has no description for yet"
                .to_owned(),
        );
    }
    let mode = payload(raw).get("mode").unwrap_or(&Value::Null);
    let tool = row
        .get("tool")
        .ok_or("its splitting tool is not resolved")?;
    let tool = match kind(tool) {
        Some("plane") => {
            let step = text(payload(tool), "plane").ok_or("its splitting plane is not resolved")?;
            json!({"kind": "plane", "step": step})
        }
        Some("body") => json!({"kind": "bodies",
            "bodies": bodies(source, id, mode.pointer("/tools/tools"))}),
        Some("faces") => {
            json!({"kind": "faces", "faces": picks::of_row(source, id, payload(tool), "face")})
        }
        Some("sketch") => {
            // A sketch is named alone, or with how far its surface runs.
            let value = payload(tool);
            if value.get("extend").and_then(Value::as_bool) == Some(true) {
                return Err(
                    "its splitting tool is extended, which dutchman.history/1 has no description for yet"
                        .to_owned(),
                );
            }
            if value.get("curves").is_some() {
                return Err(
                    "it splits with picked curves of a sketch, which is not described yet"
                        .to_owned(),
                );
            }
            let sketch = value
                .as_str()
                .or_else(|| text(value, "sketch"))
                .ok_or("its splitting sketch is not resolved")?;
            spatial::refuse(source, Some(sketch), "a splitting tool")?;
            json!({"kind": "sketch", "sketch": sketch})
        }
        _ => {
            return Err(
                "its splitting tool has no description in dutchman.history/1 yet".to_owned(),
            )
        }
    };
    // The projection refuses a stated choice of kept pieces and a tool that extends.
    Ok(
        json!({"kind": "split_body", "bodies": bodies(source, id, mode.get("targets")),
        "tool": tool, "tool_extended": false, "pieces_kept": "not_stated"}),
    )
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
            // A turn followed by a shift can't be told from the shift first, so it is not handed over.
            if by.iter().any(|n| *n != 0.0) {
                return Err(
                    "it turns and shifts the bodies, which dutchman.history/1 has no description for yet"
                        .to_owned(),
                );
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
    fn a_turn_keeps_its_axis_and_a_turn_with_a_shift_is_refused() {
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
        assert!(why.contains("turns and shifts"), "{why}");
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

    #[test]
    fn a_split_that_drops_pieces_or_its_tool_is_refused() {
        let plan = plan();
        let raw = json!({"kind":"split","value":{"mode":{"kind":"by_tools",
            "targets":selection(&["b1"])}}});
        let plain = json!({"tool":{"kind":"sketch","value":{"sketch":"s","extend":false}}});
        let out = with_source(&plan, |source| split_body(source, "step", &plain, &raw)).unwrap();
        assert_eq!(out["tool"], json!({"kind":"sketch","sketch":"s"}));
        for (key, value, word) in [
            ("kept", json!({"x":0.0,"y":0.0,"z":1.0}), "only some"),
            ("consumed", json!({}), "uses up"),
            (
                "tool",
                json!({"kind":"sketch","value":{"sketch":"s","extend":true}}),
                "extended",
            ),
            (
                "tool",
                json!({"kind":"sketch","value":{"sketch":"s","curves":["c"]}}),
                "picked curves",
            ),
        ] {
            let mut row = plain.clone();
            row[key] = value;
            let why = with_source(&plan, |source| split_body(source, "step", &row, &raw));
            assert!(why.unwrap_err().contains(word), "{key}");
        }
    }
}
