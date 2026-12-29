//! Fusion's Convert Mesh, and the steps before it that work on the mesh only.
//!
//! The reader states no mesh that doesn't last to the end of the design, so a conversion can't be
//! made again from it. The states stored around the step show the solids it made, and those come
//! over as they are stored. The steps before it that put the mesh in, move it or change it are
//! left out, each only where the stored states show that it left every solid as it was.
//!
//! No later step needs the mesh itself. A mesh has no faces or edges that a step could pick, and
//! a step that picks a whole body the reader couldn't resolve maps only where the stored states
//! show which solid that is.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::json::{kind, text};
use super::states::{Converted, MeshChange, StateIndex};
use super::Plan;

/// The step that inserts a mesh, where the mesh doesn't last to the end of the design.
const INSERTED: &str = "f3d:Base Mesh Feature";

/// Marks the row of a conversion whose solids come over as they are stored.
const CONVERTED: &str = "converted_mesh";
/// Says on that row whether the finished design still holds the solids as they were made.
const AS_IT_ENDS: &str = "as_it_ends";

/// Why a step on a mesh is left out.
const LEFT_OUT: &str =
    "it only works on a mesh and changed no solid here; the mesh isn't in the converted design";
/// The same where the design ends with a mesh, which may be the one the step works on.
const LEFT_OUT_BESIDE: &str =
    "it only works on a mesh and changed no solid here; a mesh the design ends with comes over in its final shape, any other isn't in the converted design";

/// What a step does with a mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// It makes solids of meshes.
    Converts,
    /// It inserts a mesh.
    Inserts,
    /// It changes meshes only.
    Changes,
    /// It is an operation on meshes that the reader doesn't read further.
    Unread,
    /// It moves bodies that only the source can name.
    Moves,
}

fn role(id: &str, operation: &Value) -> Option<Role> {
    if !id.starts_with("f3d:") {
        return None;
    }
    let stated = |path: &str| operation.pointer(path).and_then(Value::as_str);
    match kind(operation)? {
        "mesh" if stated("/value/kind/kind") == Some("convert") => Some(Role::Converts),
        "mesh" if stated("/value/kind/kind") == Some("native") => Some(Role::Changes),
        "native" if stated("/value/kind") == Some(INSERTED) => Some(Role::Inserts),
        "native" | "mesh" if crate::only_meshes(operation) => Some(Role::Changes),
        "unresolved" if stated("/value/family") == Some("mesh") => Some(Role::Unread),
        "transform_bodies" => operation
            .pointer("/value/bodies/picks/value")
            .and_then(Value::as_array)
            .is_some_and(|picks| !picks.is_empty() && picks.iter().all(super::body::is_unread))
            .then_some(Role::Moves),
        _ => None,
    }
}

fn role_in(plan: &Plan<'_>, id: &str) -> Option<Role> {
    let feature = plan.features.get(id)?;
    role(id, feature.pointer("/definition/operation")?)
}

/// Whether the design feature `feature` makes solids of meshes.
pub(crate) fn converts(feature: &cadmpeg_ir::design::feature::Feature) -> bool {
    use cadmpeg_ir::design::feature::FeatureOperation;
    matches!(feature.definition.operation, FeatureOperation::Mesh(_))
        && serde_json::to_value(&feature.definition.operation)
            .is_ok_and(|operation| role(feature.id.as_str(), &operation) == Some(Role::Converts))
}

/// Whether the design converts a mesh at all. Without that the states are not asked.
pub(super) fn any_conversion(plan: &Plan<'_>) -> bool {
    plan.order
        .members
        .iter()
        .any(|id| role_in(plan, id) == Some(Role::Converts))
}

/// What the stored states show of one step that works on a mesh, or that may.
pub(super) enum Shown {
    /// The solids a conversion made, or why they are not proven.
    Solids(Result<Converted, String>),
    /// What another step did to the solids, or why that is not shown.
    Change(Role, Result<MeshChange, String>),
}

/// Reads the states around `id`, when it is such a step.
pub(super) fn read(plan: &Plan<'_>, index: &StateIndex<'_>, id: &str) -> Option<Shown> {
    Some(match role_in(plan, id)? {
        Role::Converts => {
            // The states of a part cut out of a larger design name no owners. The whole design
            // was asked before, see `refused_in_part`.
            let component = plan.component(id).filter(|_| !plan.split_out);
            if component.is_none() && !plan.split_out {
                Shown::Solids(Err("the design doesn't state its component".into()))
            } else {
                Shown::Solids(index.converted_solids(id, component))
            }
        }
        role => Shown::Change(role, index.mesh_change(id)),
    })
}

/// What becomes of the steps around the conversions of a design.
#[derive(Default)]
pub(super) struct Meshes {
    /// The solids of each conversion that comes over.
    pub converted: BTreeMap<String, Converted>,
    /// The steps that are left out, each with the reason.
    pub left_out: BTreeMap<String, &'static str>,
}

/// Decides on the steps `shown` lists. A conversion comes over as its stored solids; a step that
/// only works on a mesh is left out when a conversion that does comes after it in the same
/// component. Any other keeps the answer it had, or says why it stops.
pub(super) fn settle(plan: &mut Plan<'_>, shown: &BTreeMap<String, Shown>) {
    if shown.is_empty() {
        return;
    }
    let active = |id: &str| {
        plan.features.get(id).is_some_and(|feature| {
            matches!(super::suppressed(feature), Ok(None | Some(false)))
                && super::unsupported_envelope(feature).is_none()
        }) && !plan.order.rolled_back.contains(id)
            && !plan.order.refusals.contains_key(id)
    };
    let mut found = Meshes::default();
    let mut stops: BTreeMap<String, String> = BTreeMap::new();
    let stays = keeps_a_mesh(plan);
    for scope in &plan.order.scopes {
        // The components with a conversion that comes over later in this timeline.
        let mut later: BTreeSet<Option<&str>> = BTreeSet::new();
        for id in scope.members.iter().rev().filter(|id| active(id)) {
            match shown.get(id) {
                Some(Shown::Solids(Ok(solids))) => {
                    later.insert(plan.component(id));
                    found.converted.insert(id.clone(), solids.clone());
                }
                Some(Shown::Solids(Err(why))) => {
                    stops.insert(
                        id.clone(),
                        format!("the solid it makes of a mesh can't be taken from the file: {why}"),
                    );
                }
                Some(Shown::Change(role, change)) if later.contains(&plan.component(id)) => {
                    match left_out(*role, change.as_ref(), stays) {
                        Some(Ok(reason)) if plan.owned.get(id).is_none_or(Vec::is_empty) => {
                            found.left_out.insert(id.clone(), reason);
                        }
                        Some(Err(reason)) => {
                            stops.insert(id.clone(), reason);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    for (id, solids) in &found.converted {
        let row = json!({"kind": "base_feature", "value": {
            "bodies": {"kind": "resolved",
                "value": {"bodies": solids.bodies, "native": "design stored bodies"}},
            CONVERTED: true, AS_IT_ENDS: solids.as_it_ends}});
        plan.imported.insert(id.clone(), Ok(row));
    }
    for (id, reason) in stops {
        plan.imported.insert(id, Err(reason));
    }
    plan.meshes = found;
}

/// The reason a step on a mesh is left out, or why it stops the history instead. `None` when it
/// may be a step on solids, which has its own answer.
fn left_out(
    role: Role,
    change: Result<&MeshChange, &String>,
    stays: bool,
) -> Option<Result<&'static str, String>> {
    let moves = role == Role::Moves;
    let change = match change {
        Ok(change) if !change.changes => change,
        _ if moves => return None,
        Ok(_) => {
            return Some(Err(
                "it works on a mesh, but the stored states show it changing a solid too, which is not supported yet"
                    .into(),
            ))
        }
        Err(why) => {
            return Some(Err(format!(
                "it works on a mesh, and the file doesn't show that it left every solid as it was: {why}"
            )))
        }
    };
    // What such a step does isn't known from its kind, so a carried state proves nothing where
    // there is a solid it may have worked on.
    if change.carried && (role == Role::Unread || moves && change.beside) {
        return Some(Err(if moves {
            "it may move a solid or a mesh: the file doesn't say which, and stores no state for it; this is not supported yet"
        } else {
            "it works on a mesh in a way that isn't read, and the file stores no state for it; this is not supported yet"
        }
        .into()));
    }
    if moves && stays {
        return Some(Err(
            "it may move a mesh that the design ends with, which is not supported yet".into(),
        ));
    }
    Some(Ok(if stays && role != Role::Inserts {
        LEFT_OUT_BESIDE
    } else {
        LEFT_OUT
    }))
}

/// Whether a step of the design holds a mesh that lasts to its end.
fn keeps_a_mesh(plan: &Plan<'_>) -> bool {
    plan.features.values().any(|feature| {
        matches!(super::suppressed(feature), Ok(None | Some(false)))
            && feature
                .pointer("/definition/operation")
                .filter(|operation| kind(operation) == Some("stored"))
                .and_then(|operation| operation.pointer("/value/tessellations"))
                .and_then(Value::as_array)
                .is_some_and(|meshes| !meshes.is_empty())
    })
}

/// Why a part doesn't take a conversion that the history of the whole design, whose row for it is
/// `row`, didn't take. The states of the part alone could accept a solid of another component.
pub(crate) fn refused_in_part(row: &Value) -> Option<&'static str> {
    let off = row.get("suppressed").and_then(Value::as_bool) == Some(true)
        || row.pointer("/source_properties/rolled_back").is_some();
    let taken = row
        .pointer("/definition/value")
        .and_then(|operation| text(operation, "kind"))
        == Some("base_feature");
    (!off && !taken).then_some(
        "the stored states of the whole design don't prove which solid this conversion of a mesh made in this part, which is not supported yet",
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests;
