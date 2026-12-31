//! Body picks the source states only by its own name, settled by the bodies the stored states
//! on each side of the step show changed or gone. The order of the picks proves nothing, so a
//! pick is settled only when the states leave one set of bodies, or one target and its tools.
use super::super::json::{kind, text};
use super::super::states::{Shape, Shapes, Touched};
use super::super::Plan;
use super::{input_picks, is_unread, resolved_bodies};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// The input bodies of a selection and, for each pick, the body it resolves to by itself.
/// `None` is a pick that states nothing but the source's own name.
struct Picked<'a> {
    held: Vec<&'a str>,
    bodies: Vec<Option<String>>,
}

/// Whether a Boolean target or a combine operand holds a pick only the source can read, so the
/// states around the step are worth reading.
pub(in super::super) fn reads_touched_bodies(operation: &Value) -> bool {
    let paths: &[&str] = if kind(operation) == Some("combine") {
        &["/value/target/picks/value", "/value/tools/picks/value"]
    } else {
        &["/value/output/boolean/targets/picks/value"]
    };
    paths.iter().any(|path| {
        operation
            .pointer(path)
            .and_then(Value::as_array)
            .is_some_and(|picks| picks.iter().any(is_unread))
    }) || one_id_for_two_picks(operation).is_some()
}

/// Whether the shapes around `operation` are needed: a cut whose target and tool picks have one
/// body id between them, or none that can be read, where only the shapes show which of the bodies
/// the one that is left was.
pub(in super::super) fn measures_shapes(operation: &Value) -> bool {
    is_cut(operation) && one_id_for_two_picks(operation).is_some() || is_unread_cut(operation)
}

/// Whether `operation` is a cut that uses its tools up, with a target pick and a tool pick only
/// the source can read. The one body left can then carry the id of either. A tool that stays, or
/// tools that all name the bodies that went, leave the target no other body to be.
fn is_unread_cut(operation: &Value) -> bool {
    let unread = |path: &str| {
        operation
            .pointer(path)
            .and_then(Value::as_array)
            .is_some_and(|picks| picks.iter().any(is_unread))
    };
    kind(operation) == Some("combine")
        && is_cut(operation)
        && operation
            .pointer("/value/tools_after")
            .and_then(Value::as_str)
            == Some("consumed")
        && unread("/value/target/picks/value")
        && unread("/value/tools/picks/value")
}

fn is_cut(operation: &Value) -> bool {
    operation.pointer("/value/op/kind").and_then(Value::as_str) == Some("cut")
}

/// How far (mm) a stored box may reach past another and still count as inside it.
const BOX_TOLERANCE_MM: f64 = 1e-4;

/// The places in the tool list of the picks that resolve to the body the target resolves to,
/// though the source names the two picks differently. A reader that follows a consumed tool to
/// the body it became gives both the id of the body that is left. `None` when no tool shares the
/// target's body, or when one also has the target's own source name: that is one body picked as
/// both.
fn one_id_for_two_picks(operation: &Value) -> Option<Vec<usize>> {
    if kind(operation) != Some("combine") {
        return None;
    }
    let picks = |path: &str| operation.pointer(path).and_then(Value::as_array);
    let [target] = picks("/value/target/picks/value")?.as_slice() else {
        return None;
    };
    let (body, name) = named_body(target)?;
    let mut shared = Vec::new();
    for (at, tool) in picks("/value/tools/picks/value")?.iter().enumerate() {
        if resolved_body(tool) != Some(body) {
            continue;
        }
        let (_, tool) = named_body(tool)?;
        if tool == name {
            return None;
        }
        shared.push(at);
    }
    (!shared.is_empty()).then_some(shared)
}

/// The result of a cut lies inside its target and is smaller than it. The survivor's id alone
/// does not say which body is the target, so the shapes have to: the result lies inside the body
/// of that id as it was, and not inside any tool. The result always lies inside the real target,
/// so the real target is never shown to hold it outside, and when every tool is, it is none of
/// them.
fn proves_cut(touched: &Touched, target: &str, tools: &[String]) -> Result<(), String> {
    let measured = |shapes: &Shapes, body: &str| {
        shapes
            .get(body)
            .and_then(|shape| Some((*shape, shape.bounds?, shape.volume?)))
            .ok_or("the stored states give no box and volume to check its cut with")
    };
    let (result, result_box, (volume, error)) = measured(&touched.after, target)?;
    let (_, target_box, (whole, whole_error)) = measured(&touched.before, target)?;
    let inside = volume + error < whole - whole_error
        && target_box
            .inner
            .is_some_and(|inner| within(result_box.outer, inner));
    if !inside {
        return Err("the stored shapes do not show the result of its cut inside its target".into());
    }
    for tool in tools {
        let (_, tool_box, (whole, whole_error)) = measured(&touched.before, tool)?;
        if !lies_outside(result, (volume, error), tool_box.outer, whole + whole_error) {
            return Err(
                "the stored shapes of its cut fit its tool as well as its target".to_owned(),
            );
        }
    }
    Ok(())
}

/// Whether the result of volume `volume` and error `error` can't lie inside a body of at most
/// `most` volume within the box `outer`: it is not smaller, or it reaches out of the box.
fn lies_outside(
    result: Shape,
    (volume, error): (f64, f64),
    outer: ([f64; 3], [f64; 3]),
    most: f64,
) -> bool {
    volume - error >= most
        || result
            .bounds
            .and_then(|bounds| bounds.inner)
            .is_some_and(|inner| !within(inner, outer))
}

/// Whether the box from `low` to `high` lies in the box from `min` to `max`.
fn within((low, high): ([f64; 3], [f64; 3]), (min, max): ([f64; 3], [f64; 3])) -> bool {
    low.iter()
        .zip(min)
        .all(|(at, edge)| *at >= edge - BOX_TOLERANCE_MM)
        && high
            .iter()
            .zip(max)
            .all(|(at, edge)| *at <= edge + BOX_TOLERANCE_MM)
}

/// The one body a pick resolves to.
fn resolved_body(pick: &Value) -> Option<&str> {
    match pick.get("resolved")?.as_array()?.as_slice() {
        [entry] if kind(entry) == Some("body") => entry.get("value")?.as_str(),
        _ => None,
    }
}

/// The one body a native pick resolves to and the source's own name for the pick, when the pick
/// states nothing else.
fn named_body(pick: &Value) -> Option<(&str, &Value)> {
    let body = resolved_body(pick)?;
    let name = pick
        .get("native")
        .filter(|name| super::super::ops::stated(name))?;
    (pick.pointer("/target/kind").and_then(Value::as_str) == Some("native")
        && ["witness", "context", "domain"]
            .iter()
            .all(|key| !pick.get(*key).is_some_and(super::super::ops::stated)))
    .then_some((body, name))
}

/// The target and the tools of a combine whose target and tool picks have one body id between
/// them, told apart by the stored states around the step: the target changed and stayed, and
/// the tools went. `None` when the picks do not share an id.
pub(super) fn told_apart(
    operation: &Value,
    feature: &str,
    plan: &Plan,
) -> Option<Result<(String, Vec<String>), String>> {
    let shared = one_id_for_two_picks(operation)?;
    let settle = || -> Result<(String, Vec<String>), String> {
        let touched = plan
            .touched_bodies
            .get(feature)
            .ok_or("its input or output state is missing")?
            .as_ref()
            .map_err(Clone::clone)?;
        // An id two picks share proves neither on its own, so the target has to show its change.
        if touched.changed.is_empty() {
            return Err("the stored states show no body changed by this step".to_owned());
        }
        let mut operation = operation.clone();
        let tools = operation
            .pointer_mut("/value/tools/picks/value")
            .and_then(Value::as_array_mut)
            .ok_or("its combine operand is missing")?;
        for at in shared {
            if let Some(pick) = tools.get_mut(at).and_then(Value::as_object_mut) {
                pick.remove("resolved");
            }
        }
        let (target, tools) = combine(&operation, touched, feature, plan)?;
        if is_cut(&operation) {
            proves_cut(touched, &target, &tools)?;
        }
        Ok((target, tools))
    };
    Some(settle().map_err(|why: String| {
        format!("the file gives its target and a tool the same body, though they are two different picks, and nothing else tells the two apart: {why}; this is not supported yet")
    }))
}

/// The bodies of `value` as the states prove them, when it is the target list of a Boolean or an
/// operand of a combine. `None` when this proof does not apply to it.
pub(super) fn proven(
    value: &Value,
    feature: &str,
    plan: &Plan,
) -> Option<Result<Vec<String>, String>> {
    let touched = plan.touched_bodies.get(feature)?;
    let operation = plan
        .features
        .get(feature)?
        .pointer("/definition/operation")?;
    let picks = value.pointer("/picks/value")?.as_array()?;
    let states = |path: &str| operation.pointer(path).and_then(Value::as_array) == Some(picks);
    let touched = touched.as_ref().map_err(Clone::clone);
    if kind(operation) == Some("combine") {
        let target = states("/value/target/picks/value");
        if !target && !states("/value/tools/picks/value") {
            return None;
        }
        Some(
            touched
                .and_then(|touched| {
                    let (body, tools) = combine(operation, touched, feature, plan)?;
                    if is_unread_cut(operation) {
                        proves_cut(touched, &body, &tools)?;
                    }
                    Ok((body, tools))
                })
                .map(|(body, tools)| if target { vec![body] } else { tools }),
        )
    } else {
        states("/value/output/boolean/targets/picks/value")
            .then(|| touched.and_then(|touched| targets(value, touched, feature, plan)))
    }
}

fn picked<'a>(value: &'a Value, feature: &str, plan: &'a Plan) -> Result<Picked<'a>, String> {
    let (_, held, picks) = input_picks(value, feature, plan)?;
    let held: Vec<&str> = held.iter().filter_map(Value::as_str).collect();
    let mut names = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut bodies = Vec::with_capacity(picks.len());
    for pick in picks {
        if is_unread(pick) {
            super::super::ops::refuse_stated(pick, &["target", "native"], &[])?;
            if !names.insert(pick.get("native").map(Value::to_string)) {
                return Err("its body selection names one body twice".into());
            }
            bodies.push(None);
            continue;
        }
        let mut alone = value.clone();
        if let Some(list) = alone.pointer_mut("/picks/value") {
            *list = json!([pick]);
        }
        let found = resolved_bodies(&alone, feature, plan, false)
            .map_err(|_| "a pick beside the unread ones is not resolved either")?;
        let [body] = found.as_slice() else {
            return Err("a pick beside the unread ones does not name one body".into());
        };
        if !seen.insert(body.clone()) {
            return Err("its body selection names one body twice".into());
        }
        bodies.push(Some(body.clone()));
    }
    Ok(Picked { held, bodies })
}

/// The changed and gone bodies, all of which the step's input has to hold.
fn changed_or_gone<'a>(touched: &'a Touched, held: &[&str]) -> Result<BTreeSet<&'a str>, String> {
    let found: BTreeSet<&str> = touched
        .changed
        .iter()
        .chain(&touched.gone)
        .map(String::as_str)
        .collect();
    if found.iter().any(|body| !held.contains(body)) {
        return Err("a body the stored states show changed is not in this step's input".into());
    }
    Ok(found)
}

/// A step changes only its targets. Picks that are as many as the input bodies name all of them.
fn targets(
    value: &Value,
    touched: &Touched,
    feature: &str,
    plan: &Plan,
) -> Result<Vec<String>, String> {
    let picked = picked(value, feature, plan)?;
    let found = changed_or_gone(touched, &picked.held)?;
    let every = picked.bodies.len() == picked.held.len();
    if every {
        if touched.made && found.is_empty() {
            return Err(
                "the stored states show a new body beside input bodies this step did not change"
                    .into(),
            );
        }
        if !picked
            .held
            .iter()
            .all(|body| touched.held.iter().any(|id| id == body))
        {
            return Err("the stored states do not hold every input body of this step".into());
        }
    } else if found.len() != picked.bodies.len() {
        return Err(format!(
            "the stored states show {} input bodies changed or consumed by this step where it picks {}",
            found.len(),
            picked.bodies.len()
        ));
    }
    let bodies: Vec<&str> = picked
        .held
        .iter()
        .copied()
        .filter(|body| every || found.contains(body))
        .collect();
    if picked
        .bodies
        .iter()
        .flatten()
        .any(|body| !bodies.contains(&body.as_str()))
    {
        return Err("the stored states show no change to a body one of its picks names".into());
    }
    Ok(bodies.into_iter().map(str::to_owned).collect())
}

/// The one target and the tools of a combine. The target is the one input body that changed and
/// stayed. Consumed tools are the bodies that went; kept tools show only as the other bodies.
fn combine(
    operation: &Value,
    touched: &Touched,
    feature: &str,
    plan: &Plan,
) -> Result<(String, Vec<String>), String> {
    let operand = |side: &str| {
        let value = operation
            .pointer(side)
            .ok_or("its combine operand is missing")?;
        picked(value, feature, plan)
    };
    let target = operand("/value/target")?;
    let tools = operand("/value/tools")?;
    let [named_target] = target.bodies.as_slice() else {
        return Err("its combine does not pick exactly one target".into());
    };
    let kept = match text(
        operation.get("value").unwrap_or(&Value::Null),
        "tools_after",
    ) {
        Some("kept") => true,
        Some("consumed") => false,
        _ => return Err("whether it keeps its tools is not stated".into()),
    };
    changed_or_gone(touched, &target.held)?;
    if touched.made {
        return Err("the stored states show a new body made by this combine".into());
    }
    let body = match (named_target, touched.changed.as_slice()) {
        (Some(named), []) => named.clone(),
        (Some(named), [changed]) if named == changed => named.clone(),
        (None, [changed]) => changed.clone(),
        _ => {
            return Err(format!(
                "the stored states show {} bodies changed and kept, which does not single out its target",
                touched.changed.len()
            ))
        }
    };
    let found: Vec<String> = if kept {
        if !touched.gone.is_empty() {
            return Err("the stored states show a body consumed, though it keeps its tools".into());
        }
        target
            .held
            .iter()
            .filter(|id| **id != body)
            .map(|id| (*id).to_owned())
            .collect()
    } else {
        touched.gone.clone()
    };
    if found.len() != tools.bodies.len() || found.contains(&body) {
        return Err(format!(
            "the stored states leave {} bodies for its tools where it picks {}",
            found.len(),
            tools.bodies.len()
        ));
    }
    if tools.bodies.iter().flatten().any(|id| !found.contains(id)) {
        return Err("the stored states contradict a body one of its tool picks names".into());
    }
    Ok((body, found))
}
