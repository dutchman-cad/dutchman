//! Steps of a FreeCAD design in which one Body takes another in a Boolean.
//!
//! FreeCAD builds each Body apart, and a step changes only its own. SolidCraft keeps every body
//! in one timeline, where a join, cut, or intersection reaches all of them, and the used Body
//! stays in the design beside the result. So each step is limited to the body its own Body made.
//!
//! SolidCraft before 0.60 can't be told which body a step changes. A step that would need to be
//! told stops the history there, and the steps before it are written as for any other design.

use serde_json::{json, Value};

use super::{Context, Mapped};

const TOO_OLD: &str = "a step beside a second Body that a Boolean uses needs SolidCraft 0.60 or \
    newer; choose a newer target to keep this feature editable";

/// The Body the reader says a step belongs to.
fn container(feature: &Value) -> Option<&str> {
    feature
        .pointer("/source_properties/body_container")
        .and_then(Value::as_str)
}

/// The names of the bodies made by the Bodies a selection lists.
pub(super) fn names(
    selection: &Value,
    ctx: &Context,
) -> Result<Vec<(Option<String>, String)>, String> {
    selection
        .get("value")
        .and_then(Value::as_array)
        .filter(|ids| !ids.is_empty())
        .ok_or("it selects no bodies")?
        .iter()
        .map(|id| {
            id.as_str()
                .and_then(|id| ctx.containers.get(id))
                .map(|name| (None, name.clone()))
                .ok_or_else(|| "it uses a Body that no earlier step built".to_owned())
        })
        .collect()
}

/// Limits a mapped step, and the features written before it, to the body of its own Body.
pub(super) fn confine(
    feature: &Value,
    mut mapped: Mapped,
    ctx: &mut Context,
) -> Result<Mapped, String> {
    let Some(container) = container(feature) else {
        return Ok(mapped);
    };
    if let Mapped::Feature(built) = &mut mapped {
        let mut extra = std::mem::take(&mut ctx.extra);
        for step in extra.iter_mut().chain([built]) {
            limit(step, container, ctx)?;
        }
        ctx.extra = extra;
    }
    Ok(mapped)
}

fn limit(step: &mut Value, container: &str, ctx: &mut Context) -> Result<(), String> {
    let kind = step
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let operation = step.get("operation").and_then(Value::as_str);
    let old = ctx.target_version < crate::SolidCraftVersion::V0_60_0;
    if kind == "combine" {
        if old {
            return Err(TOO_OLD.to_owned());
        }
        // Its operands already name their Bodies.
        return Ok(());
    }
    if operation == Some("new_body") {
        if ctx.containers.contains_key(container) {
            return Err(
                "a Body made of separate solids, beside a Body that a Boolean uses, is not supported yet"
                    .to_owned(),
            );
        }
        if old {
            // Nothing is limited, so the body needs no name of ours.
            ctx.containers
                .insert(container.to_owned(), container.to_owned());
            return Ok(());
        }
        let stated = step
            .get("body_names")
            .and_then(Value::as_array)
            .map(Vec::as_slice);
        let name = match stated {
            Some([name]) => name.as_str().map(str::to_owned),
            Some(_) => None,
            None => {
                let name = free_name(container, ctx);
                if let Some(fields) = step.as_object_mut() {
                    fields.insert("body_names".to_owned(), json!([name]));
                }
                Some(name)
            }
        }
        .ok_or("the body it makes has no name of its own")?;
        ctx.containers.insert(container.to_owned(), name);
        return Ok(());
    }
    if ctx.containers.len() < 2 && ctx.containers.contains_key(container) {
        return Ok(());
    }
    let field = match (operation, kind.as_str()) {
        (Some("join" | "cut" | "intersect"), "extrude") => "targets",
        (
            Some("join" | "cut" | "intersect"),
            "cylinder" | "cone" | "sphere" | "torus" | "box" | "revolve" | "loft" | "sweep"
            | "coil",
        ) => "participants",
        (None, "hole") => "participants",
        // These act on the edges or faces they pick, which lie on one body.
        (None, "sketch" | "fillet" | "chamfer" | "draft" | "shell") => return Ok(()),
        _ => {
            return Err(format!(
                "a {} step beside a second Body that a Boolean uses is not supported yet: it could change both",
                kind.replace('_', " ")
            ))
        }
    };
    if old {
        return Err(TOO_OLD.to_owned());
    }
    let name = ctx
        .containers
        .get(container)
        .ok_or("its Body has no solid yet")?;
    if let Some(fields) = step.as_object_mut() {
        fields.insert(field.to_owned(), json!([name]));
    }
    Ok(())
}

/// A body name no earlier feature uses, from the Body's own.
fn free_name(container: &str, ctx: &Context) -> String {
    let base = container
        .rsplit_once('#')
        .map_or(container, |(_, name)| name);
    let taken = |name: &str| {
        ctx.named_bodies.iter().any(|(_, known)| known == name)
            || ctx.generated_bodies.iter().any(|(_, known)| known == name)
            || ctx.containers.values().any(|known| known == name)
    };
    let mut name = base.to_owned();
    let mut count = 2usize;
    while taken(&name) {
        name = format!("{base} {count}");
        count = count.saturating_add(1);
    }
    name
}

#[cfg(test)]
mod tests;
