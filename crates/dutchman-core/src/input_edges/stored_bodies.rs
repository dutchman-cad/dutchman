//! Internal stored-body reader. No converter calls this staged adapter.
//!
//! Requests are ordered by the scoped timeline reader. A body ID is interpreted
//! only at that request's evaluation position, never as a global producer key.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::stored_state::{self, Request};
use crate::ir_read::{ReadView, ScopeRead, Source};
use crate::Model;

const LIMIT: usize = 100_000;

/// The alias is the final-body selection name, not a second topology record.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct BodyView {
    pub(super) feature: String,
    pub(super) state_of: String,
    pub(super) body: Value,
    pub(super) topology: Value,
}

pub(super) struct BodyRequest {
    pub(super) state: Request,
    pub(super) bodies: Vec<String>,
    /// Explicit per-position correspondence when a stored copy has its own ID.
    pub(super) aliases: BTreeMap<String, String>,
}

/// Read an entire scope or retain its entire legacy baseline and named reason.
/// State resolver failures must survive the second transaction unchanged.
pub(super) fn read(
    view: &ReadView,
    definition: &str,
    configuration: Option<&str>,
    requests: &[BodyRequest],
    legacy: impl FnOnce() -> Vec<BodyView>,
) -> ScopeRead<BodyView, String> {
    view.read_design_first(
        definition,
        |_| legacy(),
        |_, _| {
            if requests.len() > LIMIT {
                return Err("too many stored body requests".to_owned());
            }
            let states: Vec<_> = requests
                .iter()
                .map(|request| Request {
                    feature: request.state.feature.clone(),
                    input: request.state.input.clone(),
                    result: request.state.result.clone(),
                })
                .collect();
            let resolved = stored_state::read(view, definition, configuration, &states, Vec::new);
            if resolved.source != Source::Design {
                return Err(format!("stored bodies: {:?}", resolved.fallback));
            }
            let mut rows = Vec::new();
            let mut remaining_records = 1_000_000usize;
            for (request, state) in requests.iter().zip(resolved.rows) {
                if request.bodies.len() > LIMIT.saturating_sub(rows.len())
                    || request.aliases.len() > LIMIT
                {
                    return Err("too many stored bodies".to_owned());
                }
                if state
                    .result
                    .maps
                    .values()
                    .any(|entries| !entries.is_empty())
                {
                    return Err("stored body state-map projection is not supported yet".to_owned());
                }
                let topology: BTreeMap<_, _> = state
                    .result
                    .records
                    .iter()
                    .map(|(arena, records)| {
                        (
                            arena.clone(),
                            Value::Array(records.values().cloned().collect()),
                        )
                    })
                    .collect();
                let topology = json!(topology);
                let mut ir = cadmpeg_ir::CadIr::empty();
                ir.geometry = serde_json::from_value(topology.clone())
                    .map_err(|error| format!("stored topology is not supported yet: {error}"))?;
                let arena = cadmpeg_core::decode::DecodeArena::new();
                let policy = cadmpeg_core::decode::DecodePolicy::default();
                let context =
                    cadmpeg_core::decode::DecodeContext::for_loaded_input(&arena, &policy, 0)
                        .map_err(|error| error.to_string())?;
                let validation =
                    cadmpeg_ir::validate::validate_neutral_for_decode(&context, &ir, Vec::new())
                        .map_err(|error| error.to_string())?;
                context
                    .finish_session()
                    .map_err(|error| error.to_string())?;
                // This temporary document intentionally has no product hierarchy:
                // it validates an evaluation's topology, like a nested history body.
                // Product-hierarchy rules are inapplicable here; ownership comes
                // from the scope/configuration checked by the state resolver.
                // Geometry/reference failures still decline the complete scope.
                if let Some(finding) = validation.findings.iter().find(|finding| {
                    finding.severity >= cadmpeg_ir::report::Severity::Error
                        && !finding.rule.to_string().starts_with("products.")
                }) {
                    return Err(format!(
                        "stored topology cannot be read completely: {}",
                        finding.message
                    ));
                }
                let record_count = state
                    .result
                    .records
                    .values()
                    .map(BTreeMap::len)
                    .sum::<usize>();
                let bodies = state.result.records.get("bodies");
                let mut seen = std::collections::BTreeSet::new();
                for id in &request.bodies {
                    if !seen.insert(id) {
                        return Err("a stored body selection is repeated".to_owned());
                    }
                    let stored_id = request.aliases.get(id).unwrap_or(id);
                    let body =
                        bodies
                            .and_then(|bodies| bodies.get(stored_id))
                            .ok_or_else(|| {
                                format!("stored body {id} is absent at the requested state")
                            })?;
                    remaining_records = remaining_records
                        .checked_sub(record_count)
                        .ok_or("stored body copies exceed the work cap")?;
                    rows.push(BodyView {
                        feature: state.feature.clone(),
                        state_of: id.clone(),
                        body: body.clone(),
                        topology: topology.clone(),
                    });
                }
            }
            Ok(rows)
        },
    )
}

/// Build lookup tables once per successfully read scope. None records an
/// ambiguous binding, so a repeated producer never silently selects a nest.
pub(super) struct BodyIndex<'a> {
    producers: BTreeMap<&'a str, Option<&'a BodyView>>,
    outputs: BTreeMap<&'a str, BTreeMap<&'a str, Option<&'a BodyView>>>,
}
impl<'a> BodyIndex<'a> {
    pub(super) fn new(rows: &'a [BodyView]) -> Self {
        let mut index = Self {
            producers: BTreeMap::new(),
            outputs: BTreeMap::new(),
        };
        for row in rows {
            index
                .producers
                .entry(&row.feature)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(row));
            let outputs = index.outputs.entry(&row.feature).or_default();
            outputs
                .entry(&row.state_of)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(row));
            if let Some(id) = row
                .body
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| *id != row.state_of)
            {
                outputs
                    .entry(id)
                    .and_modify(|entry| *entry = None)
                    .or_insert(Some(row));
            }
        }
        index
    }
}

pub(super) fn produced<'a>(index: &BodyIndex<'a>, feature: &str) -> Option<&'a BodyView> {
    index.producers.get(feature).copied().flatten()
}

pub(super) fn history_body<'a>(
    index: &BodyIndex<'a>,
    feature: &str,
    outputs: &[&str],
) -> Option<&'a BodyView> {
    if outputs.len() != 1 {
        return None;
    }
    produced(index, feature)
}

/// Current geometry wins even on older writers. The caller supplies the existing
/// ScopedBodies version gate; unsupported targets keep their geometry fallback.
pub(super) fn output_body<'a>(
    current: &'a BTreeMap<String, Value>,
    index: &BodyIndex<'a>,
    feature: &str,
    id: &str,
    scoped_supported: bool,
) -> Option<&'a Value> {
    if let Some(body) = current.get(id) {
        return Some(body);
    }
    if !scoped_supported {
        return None;
    }
    index.outputs.get(feature)?.get(id)?.map(|row| &row.body)
}

/// Preserve the source and tolerances while isolating the stored body's closure.
/// This is the staged equivalent of base::nested_model, never a current-body
/// substitution when a stored reference cannot be resolved.
pub(super) fn nested_model(
    model: &Model,
    row: &BodyView,
    name: &str,
    history_supported: bool,
) -> Result<Model, String> {
    if !history_supported {
        return Err("history bodies need SolidCraft 0.40 or newer".to_owned());
    }
    let id = row
        .body
        .get("id")
        .and_then(Value::as_str)
        .ok_or("the stored body has no identity")?;
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.source.clone_from(&model.ir.source);
    ir.tolerances.clone_from(&model.ir.tolerances);
    ir.geometry = serde_json::from_value(row.topology.clone())
        .map_err(|error| format!("stored topology is not supported yet: {error}"))?;
    let part = Model {
        ir,
        fidelity: None,
        name: name.to_owned(),
        source_file: None,
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        preview: None,
        merge_bodies: false,
        openscad: None,
    };
    crate::with_bodies(&part, &[id], name.to_owned())
}

#[cfg(test)]
mod tests;
