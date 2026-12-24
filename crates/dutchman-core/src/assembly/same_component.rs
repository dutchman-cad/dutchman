//! Interim guard for faces that can lie in another copy of the step's own component.
//!
//! cadmpeg names the occurrence of a face that an extrude starts or ends at only when the face is
//! in another component. For a face in another occurrence of the step's own component it names
//! nothing (seen in ec1060ba5b), and the face reads as one of the part's own. Mostly it is one, so
//! the step keeps it. Where the component is placed more than once, the step is noted here unless
//! it left a cap on the face's plane, and the report names it unless a check confirms its result.
//!
//! To be removed once the pinned cadmpeg names that occurrence: this file with its callers in
//! `assembly.rs` and `stored_states.rs`, `faces_of_own_copies` in `lib.rs`, `own_copies.rs` in
//! the SolidCraft writer, and its paragraph in `docs/fusion.md`.

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::foreign_face::{faces, plane_of};
use super::solved_plane::{Faces, Plane};
use super::MAX_DEPTH;

const ATTRIBUTE: &str = "dutchman.faces-of-own-copies";

/// Whether the extrude `definition`, a step of `component`, takes a face that can lie in another
/// copy of that component.
pub(super) fn applies(ir: &CadIr, component: Option<&str>, definition: &Value) -> bool {
    let fusion = ir
        .source
        .as_ref()
        .is_some_and(|source| source.format() == "f3d");
    fusion
        && faces(definition).iter().any(|face| !face.elsewhere())
        && component.is_some_and(|component| repeated(ir, component))
}

/// Whether `component`, or one that holds it, is placed more than once.
fn repeated(ir: &CadIr, component: &str) -> bool {
    let mut component = component;
    for _ in 0..MAX_DEPTH {
        let mut placed = ir
            .model
            .occurrences
            .iter()
            .filter(|row| row.prototype.as_str() == component);
        let Some(first) = placed.next() else {
            return false;
        };
        if placed.next().is_some() {
            return true;
        }
        let holder = ir.model.product_definitions.iter().find(|part| {
            let mut held = part.occurrences.iter();
            held.any(|id| id.as_str() == first.id.as_str())
        });
        let Some(holder) = holder else {
            return false;
        };
        component = holder.id.as_str();
    }
    false
}

/// Whether the step left a cap on the plane of every such face it takes. `drawn` is the plane of
/// its sketch, and `made` are the faces of its result, when stored.
pub(super) fn capped(definition: &Value, drawn: Option<&Plane>, made: Option<&Faces>) -> bool {
    faces(definition)
        .iter()
        .filter(|face| !face.elsewhere())
        .all(|face| {
            let plane = face.surface().and_then(plane_of);
            plane
                .zip(made)
                .is_some_and(|(plane, made)| made.show_limit(face.on_sketch, &plane, drawn))
        })
}

/// Keeps `steps` on the part, for the report of the history written from it.
pub(super) fn record(ir: &mut CadIr, steps: &BTreeSet<String>) {
    let (Some(source), Some(key), Ok(value)) = (
        ir.source.as_mut().filter(|_| !steps.is_empty()),
        NonBlankString::new(ATTRIBUTE),
        serde_json::to_string(steps),
    ) else {
        return;
    };
    source.attributes.insert(key, value);
}

/// The steps [`record`] kept on `ir`.
pub(crate) fn recorded(ir: &CadIr) -> BTreeSet<String> {
    ir.source
        .as_ref()
        .and_then(|source| source.attributes.get(&NonBlankString::new(ATTRIBUTE)?))
        .and_then(|value| serde_json::from_str(value).ok())
        .unwrap_or_default()
}
