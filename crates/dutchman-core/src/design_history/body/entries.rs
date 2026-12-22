//! Body picks that resolve to several entries.
//!
//! The design layer lets one pick resolve to any number of entities of its anchored state. A
//! body pick can then list a body beside its own faces or edges, or list several bodies. Each
//! entry is followed to its body in the consumer's input state on its own: the pick's
//! witness, target, and native name describe the pick as a whole, so they never stand in for
//! an entry that state does not hold.
use super::super::json::{kind, payload, text};
use serde_json::Value;
use std::collections::BTreeSet;

/// The most entries one pick may state.
const LIMIT: usize = 10_000;

/// Whether any named pick of `selection` resolves to more than one entry.
pub(super) fn several(selection: &Value) -> bool {
    selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|pick| pick.get("resolved")?.as_array())
        .any(|entries| entries.len() > 1)
}

/// The body that owns `face` in `state`.
pub(super) fn face_body<'a>(face: &Value, state: &'a Value) -> Option<&'a str> {
    state
        .get("face_owners")?
        .as_array()?
        .iter()
        .find(|row| row.get("face") == Some(face))
        .and_then(|row| text(row, "body"))
}

/// The one body that owns the faces beside `edge` in `state`.
pub(super) fn edge_body<'a>(edge: &str, state: &'a Value) -> Option<&'a str> {
    let faces = state
        .get("edge_geometry")?
        .as_array()?
        .iter()
        .find(|row| text(row, "edge") == Some(edge))?
        .get("faces")?
        .as_array()?;
    let owners: BTreeSet<_> = state
        .get("face_owners")?
        .as_array()?
        .iter()
        .filter(|row| row.get("face").is_some_and(|face| faces.contains(face)))
        .filter_map(|row| text(row, "body"))
        .collect();
    let mut owners = owners.into_iter();
    owners.next().filter(|_| owners.next().is_none())
}

/// The bodies `entries` lead to in `state`, each once, in the order the pick states them.
/// Every entry must lead to a body that `held`, the state's body list, contains.
pub(super) fn bodies<'a>(
    entries: &'a [Value],
    state: &'a Value,
    held: &[Value],
) -> Result<Vec<&'a str>, String> {
    if entries.is_empty() {
        return Err("its body pick resolves to no body".into());
    }
    if entries.len() > LIMIT {
        return Err("its body pick resolves to more entries than the selection limit".into());
    }
    let holds = |id: &&str| held.iter().any(|body| body.as_str() == Some(*id));
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for entry in entries {
        let body = match kind(entry) {
            Some("body") => payload(entry).as_str().filter(holds).ok_or(
                "its body pick resolves to several entries, and one is a body that the stored state before this feature does not hold; nothing proves which input body it is, so this is not supported yet",
            )?,
            Some(part @ ("face" | "edge")) => {
                let owner = if part == "face" {
                    face_body(payload(entry), state)
                } else {
                    payload(entry)
                        .as_str()
                        .and_then(|edge| edge_body(edge, state))
                };
                owner.filter(holds).ok_or_else(|| format!(
                    "its body pick resolves to several entries, and one is {} that does not lead to exactly one body in the stored state before this feature; this is not supported yet",
                    if part == "face" { "a face" } else { "an edge" }
                ))?
            }
            other => {
                return Err(format!(
                    "its body pick resolves to several entries, and one ({}) is not a body, face, or edge; this is not supported yet",
                    other.unwrap_or("no kind stated")
                ))
            }
        };
        if seen.insert(body) {
            found.push(body);
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
