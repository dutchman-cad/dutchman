//! Internal, atomic extrusion reads. No converter calls this adapter.
use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::json::{kind, literal, number, payload, text};
use crate::input_edges::stored_state::{self, Request, State};
use crate::ir_read::{ReadView, ScopeRead, Source};

/// Mapper operands beside the original feature envelope. Keeping the envelope
/// preserves source identity, suppression and provenance without inventing defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct Extrude {
    pub feature: Value,
    pub operation: Value,
}

pub fn read(
    view: &ReadView,
    definition: &str,
    legacy: impl FnOnce(crate::ir_read::Scope<'_>) -> Vec<Extrude>,
) -> ScopeRead<Extrude, String> {
    view.read_design_first(definition, legacy, |scope, _| {
        let timeline = super::timeline::scoped::read(view, definition, |_| vec![]);
        if timeline.source != Source::Design {
            return Err(format!("extrude timeline: {:?}", timeline.fallback));
        }
        let mut budget = 1_000_000;
        let mut features = BTreeMap::new();
        for feature in scope.design.rows("features") {
            super::sketch_geometry::bounded(feature, 0, &mut budget)?;
            let id = text(feature, "id").ok_or("an extrude feature has no id")?;
            if features.insert(id, feature).is_some() {
                return Err("extrude feature identities are ambiguous".into());
            }
        }
        let mut selected = Vec::new();
        let mut positions = BTreeMap::new();
        for (position, id) in timeline
            .rows
            .iter()
            .flat_map(|row| &row.members)
            .enumerate()
        {
            positions.insert(id.as_str(), position);
        }
        let mut requests = Vec::new();
        for id in timeline.rows.iter().flat_map(|row| &row.members) {
            let feature = features
                .get(id.as_str())
                .ok_or("an extrude feature is absent")?;
            let operation = feature
                .pointer("/definition/operation")
                .ok_or("an operation is absent")?;
            if matches!(kind(operation), Some("native" | "unresolved")) {
                return Err(
                    "an unresolved operation may contain an extrude; not supported yet".into(),
                );
            }
            if kind(operation) != Some("extrude") {
                continue;
            }
            for field in ["unstated", "placement", "driven_by"] {
                if feature.get(field).is_some() {
                    return Err(format!("extrude {field} is not supported yet"));
                }
            }
            selected.push((*feature, payload(operation)));
            requests.push(Request {
                feature: id.clone(),
                input: position(id, "before"),
                result: position(id, "after"),
            });
        }
        if selected.is_empty() {
            return Ok(vec![]);
        }
        let states = stored_state::read(view, definition, None, &requests, Vec::new);
        if states.source != Source::Design {
            return Err(format!("extrude evaluations: {:?}", states.fallback));
        }
        let mut sketches = BTreeMap::new();
        for arena in ["sketches", "spatial_sketches"] {
            for sketch in scope.design.rows(arena) {
                super::sketch_geometry::bounded(sketch, 0, &mut budget)?;
                let id = text(sketch, "id").ok_or("a profile sketch has no id")?;
                if sketches.insert(id, (arena, sketch)).is_some() {
                    return Err("profile sketch identities are ambiguous".into());
                }
            }
        }
        let mut output = Vec::new();
        for ((feature, operation), state) in selected.into_iter().zip(states.rows) {
            let profile = operation.get("profile").ok_or("it states no profile")?;
            let picks = named(profile)?;
            let [pick] = picks else {
                return Err("an extrude profile must name one sketch; not supported yet".into());
            };
            if !pick.as_object().is_some_and(|fields| fields.len() == 1) {
                return Err("qualified extrude profile picks are not supported yet".into());
            }
            let target = pick.get("target").ok_or("its profile target is missing")?;
            if kind(target) != Some("sketch") {
                return Err("this extrude profile selection is not supported yet".into());
            }
            let id = payload(target)
                .as_str()
                .ok_or("its profile sketch is missing")?;
            let (arena, _) = sketches.get(id).ok_or("its profile sketch is absent")?;
            if *arena == "spatial_sketches" {
                let spatial = super::spatial::read(view, definition, |_| vec![]);
                if spatial.source != Source::Design {
                    return Err(format!("extrude spatial profile: {:?}", spatial.fallback));
                }
                // Slice 7b deliberately refuses regions until winding and frame
                // can be represented. Never turn them into whole-sketch picks.
                return Err("spatial region winding and frame are not supported yet".into());
            }
            let geometry = super::sketch_geometry::read(view, definition, |_| vec![]);
            if geometry.source != Source::Design {
                return Err(format!("extrude profile geometry: {:?}", geometry.fallback));
            }
            let available = geometry.rows.iter().any(|row| {
                text(&row.sketch, "id") == Some(id)
                    && positions
                        .get(row.owner.as_str())
                        .zip(positions.get(state.feature.as_str()))
                        .is_some_and(|(producer, consumer)| producer < consumer)
            });
            if !available {
                return Err("its input profile sketch is not available before this extrude".into());
            }
            let row = operands(operation, id, &state.input)?;
            output.push(Extrude {
                feature: feature.clone(),
                operation: row,
            });
        }
        Ok(output)
    })
}

fn position(id: &str, side: &str) -> Value {
    json!({"kind":"state","value":{"kind":side,"value":{"kind":"feature","value":id}}})
}

fn named(selection: &Value) -> Result<&[Value], String> {
    if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input")
        || selection.get("native").is_some()
        || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
    {
        return Err("an extrude selection has no resolved input picks; not supported yet".into());
    }
    selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .filter(|v| !v.is_empty() && v.len() <= 10_000)
        .map(Vec::as_slice)
        .ok_or_else(|| "extrude picks are missing or exceed the count cap".into())
}

/// Resolve each pick in the input evaluation, never in final geometry or a
/// feature-result witness arena. IDs are looked up in the composed state index.
fn targets(selection: &Value, state: &State) -> Result<Value, String> {
    let mut rows = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for pick in named(selection)? {
        if !pick.as_object().is_some_and(|fields| fields.len() == 1) {
            return Err("qualified extrude target picks are not supported yet".into());
        }
        let target = pick.get("target").ok_or("an extrude target is missing")?;
        let arena = match kind(target) {
            Some("body") => "bodies",
            Some("face") => "faces",
            Some("vertex") => "vertices",
            _ => return Err("this extrude target kind is not supported yet".into()),
        };
        let id = payload(target)
            .as_str()
            .ok_or("an extrude target has no identity")?;
        if !seen.insert((arena, id)) {
            return Err("an extrude target is repeated".into());
        }
        if !state
            .records
            .get(arena)
            .is_some_and(|rows| rows.contains_key(id))
        {
            return Err(format!(
                "extrude limit target {id} is absent from its input evaluation"
            ));
        }
        rows.push(target.clone());
    }
    Ok(json!(rows))
}

fn termination(limit: &Value, state: &State) -> Result<Value, String> {
    match kind(limit) {
        Some("amount") => Ok(json!({"kind":"blind","length":number(payload(limit))?})),
        Some("through_all") => Ok(json!({"kind":"through_all"})),
        Some("to") => {
            let target = limit
                .get("target")
                .ok_or("extrude limit target is unresolved")?;
            targets(target, state)?;
            Err(
                "extrude limit needs a historical selection witness bridge; not supported yet"
                    .into(),
            )
        }
        Some(other) => Err(format!("an extrude {other} limit is not supported yet")),
        None => Err("extrude limit is unresolved".into()),
    }
}

fn span(span: &Value, state: &State) -> Result<Value, String> {
    // Reuse the established signed blind/symmetric rules when possible.
    if let Ok((extent, false)) = super::extent::extrude(span) {
        return Ok(extent);
    }
    if kind(span) != Some("between") {
        return Err("this extrude span is not supported yet".into());
    }
    let start = span
        .get("start")
        .ok_or("extrude span start is unresolved")?;
    let end = span.get("end").ok_or("extrude span end is unresolved")?;
    let first = json!({"termination":termination(end, state)?});
    if kind(start) == Some("at_origin") {
        return Ok(json!({"kind":"one_sided","side":first}));
    }
    Ok(json!({"kind":"two_sided","first":first,"second":{"termination":termination(start,state)?}}))
}

fn operands(operation: &Value, sketch: &str, state: &State) -> Result<Value, String> {
    super::ops::refuse_stated(
        operation,
        &[
            "profile",
            "direction",
            "origin",
            "span",
            "output",
            "draft",
            "native_options",
            "source_settings",
        ],
        &[],
    )?;
    for key in ["native_options", "source_settings"] {
        if operation.get(key).is_some_and(|value| {
            !value.is_null() && value.as_object().is_none_or(|fields| !fields.is_empty())
        }) {
            return Err(format!("extrude {key} is not supported yet"));
        }
    }
    let mut row = json!({"profile":{"kind":"planar","value":{"kind":"sketch","value":sketch}}});
    let fields = row.as_object_mut().ok_or("extrude row is not an object")?;
    let direction = operation
        .get("direction")
        .ok_or("extrude direction is unresolved")?;
    if kind(direction) != Some("profile_normal") {
        return Err("this extrude direction is not supported yet".into());
    }
    let mut reversed = match direction.get("reversed") {
        None => false,
        Some(value) => literal(value)
            .and_then(Value::as_bool)
            .ok_or("extrude direction is unresolved")?,
    };

    let origin = operation
        .get("origin")
        .ok_or("extrude origin is unresolved")?;
    let start = match kind(origin) {
        Some("profile_plane") => json!({"kind":"profile_plane"}),
        Some("offset") => json!({"kind":"offset_profile_plane","offset":number(payload(origin))?}),
        _ => return Err("this extrude origin is not supported yet".into()),
    };
    fields.insert("start".into(), start);
    let source_span = operation.get("span").ok_or("extrude span is unresolved")?;
    let mut extent = match super::extent::extrude(source_span) {
        Ok((extent, against)) => {
            reversed ^= against;
            extent
        }
        Err(_) => span(source_span, state)?,
    };
    fields.insert(
        "direction".into(),
        json!({"kind":if reversed {"reversed_profile_normal"} else {"profile_normal"}}),
    );
    if let Some(draft) = operation.get("draft") {
        let angle = number(draft)?;
        let side = if kind(&extent) == Some("one_sided") {
            "side"
        } else {
            "first"
        };
        extent
            .get_mut(side)
            .and_then(Value::as_object_mut)
            .ok_or("this extrude draft is not supported yet")?
            .insert("draft".into(), json!(angle));
    }
    fields.insert("extent".into(), extent);
    let output = operation
        .get("output")
        .ok_or("extrude output is unresolved")?;
    let boolean = output
        .get("boolean")
        .ok_or("extrude boolean is unresolved")?;
    let op = match kind(boolean) {
        Some("new_body") => "new_body",
        Some("apply") => {
            let op = boolean
                .get("op")
                .and_then(kind)
                .ok_or("extrude boolean is unresolved")?;
            if !matches!(op, "join" | "cut" | "intersect") {
                return Err("this extrude boolean is not supported yet".into());
            }
            if let Some(selection) = boolean.get("targets") {
                if kind(selection) != Some("all") {
                    targets(selection, state)?;
                    return Err("extrude target bodies need the stored-body mapper bridge; not supported yet".into());
                }
            }
            op
        }
        _ => return Err("extrude boolean is unresolved".into()),
    };
    fields.insert("op".into(), json!(op));
    match output.get("body").and_then(kind) {
        Some("solid") => {
            fields.insert("solid".into(), json!(true));
        }
        Some("sheet") => {
            fields.insert("solid".into(), json!(false));
        }
        Some("thin") => {
            return Err("thin extrude thickness requires the typed design bridge; not supported yet by this reader".into());
        }
        _ => return Err("extrude body form is unresolved".into()),
    }
    Ok(json!({"kind":"extrude","value":row}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn literal(value: f64) -> Value {
        json!({"kind":"literal","value":value})
    }

    fn operation(span: Value, boolean: Value) -> Value {
        json!({"profile":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":"s"}}]}},
            "direction":{"kind":"profile_normal","reversed":literal_bool(false)},
            "origin":{"kind":"profile_plane"},"span":span,
            "output":{"body":{"kind":"solid"},"boolean":boolean}})
    }

    fn literal_bool(value: bool) -> Value {
        json!({"kind":"literal","value":value})
    }

    fn blind() -> Value {
        json!({"kind":"between","start":{"kind":"at_origin"},"end":{"kind":"amount","value":literal(6.0)}})
    }

    #[test]
    fn every_boolean_preserves_the_exact_extent_operands() {
        let spans = [
            (
                blind(),
                json!({"kind":"one_sided","side":{"termination":{"kind":"blind","length":6.0}}}),
            ),
            (
                json!({"kind":"symmetric","amount":literal(3.0),"measure":"per_side"}),
                json!({"kind":"symmetric","side":{"termination":{"kind":"blind","length":6.0}}}),
            ),
            (
                json!({"kind":"between","start":{"kind":"amount","value":literal(2.0)},"end":{"kind":"amount","value":literal(6.0)}}),
                json!({"kind":"two_sided","first":{"termination":{"kind":"blind","length":6.0}},"second":{"termination":{"kind":"blind","length":2.0}}}),
            ),
            (
                json!({"kind":"between","start":{"kind":"at_origin"},"end":{"kind":"through_all"}}),
                json!({"kind":"one_sided","side":{"termination":{"kind":"through_all"}}}),
            ),
        ];
        for op in ["new_body", "join", "cut", "intersect"] {
            let boolean = if op == "new_body" {
                json!({"kind":op})
            } else {
                json!({"kind":"apply","op":{"kind":op},"targets":{"kind":"all"}})
            };
            for (span, extent) in &spans {
                let actual = operands(
                    &operation(span.clone(), boolean.clone()),
                    "s",
                    &State::default(),
                )
                .unwrap();
                assert_eq!(
                    actual,
                    json!({"kind":"extrude","value":{
                    "profile":{"kind":"planar","value":{"kind":"sketch","value":"s"}},
                    "direction":{"kind":"profile_normal"},"start":{"kind":"profile_plane"},
                    "extent":extent,"op":op,"solid":true}})
                );
            }
        }
    }

    #[test]
    fn missing_limit_keeps_its_named_reason() {
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"face","value":"missing"}}]}});
        let limit = json!({"kind":"to","target":selection});
        let reason = termination(&limit, &State::default()).unwrap_err();
        assert!(reason.contains("missing"));
        assert!(reason.contains("input evaluation"));
    }

    #[test]
    fn target_identity_is_scoped_to_the_composed_input() {
        for (kind_name, arena) in [
            ("face", "faces"),
            ("body", "bodies"),
            ("vertex", "vertices"),
        ] {
            let mut state = State::default();
            state.records.insert(
                arena.into(),
                BTreeMap::from([("limit".into(), json!({"id":"limit"}))]),
            );
            let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":kind_name,"value":"limit"}}]}});
            assert_eq!(
                targets(&selection, &state).unwrap(),
                json!([{"kind":kind_name,"value":"limit"}])
            );
            assert!(targets(&selection, &State::default()).is_err());
            let mut wrong_position = selection.clone();
            wrong_position["at"]["kind"] = json!("result");
            assert!(targets(&wrong_position, &state).is_err());
        }
    }

    #[test]
    fn offsets_and_draft_are_not_lost() {
        let mut op = operation(blind(), json!({"kind":"new_body"}));
        op["origin"] = json!({"kind":"offset","value":literal(2.0)});
        op["draft"] = literal(0.1);
        let actual = operands(&op, "s", &State::default()).unwrap();
        assert_eq!(
            actual["value"]["start"],
            json!({"kind":"offset_profile_plane","offset":2.0})
        );
        assert_eq!(actual["value"]["extent"]["side"]["draft"], 0.1);
    }

    #[test]
    fn unsupported_values_are_not_silently_accepted() {
        for field in ["direction", "origin", "span", "output"] {
            let mut op = operation(blind(), json!({"kind":"new_body"}));
            op[field] = json!({"kind":"unresolved"});
            assert!(operands(&op, "s", &State::default()).is_err(), "{field}");
        }
        let mut op = operation(blind(), json!({"kind":"new_body"}));
        op["sheet_cut"] = json!(true);
        assert!(operands(&op, "s", &State::default())
            .unwrap_err()
            .contains("sheet_cut"));
    }

    #[test]
    fn scope_failure_preserves_the_complete_legacy_baseline() {
        let wire = json!({"design":{
            "scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"e"}]}}],
            "features":[{"id":"e","definition":{"operation":{"kind":"extrude","value":operation(blind(),json!({"kind":"new_body"}))}}}]
        }});
        let view = ReadView::from_test_document(wire);
        let baseline = vec![Extrude {
            feature: json!({"id":"e","name":"Legacy","suppressed":true}),
            operation: json!({"kind":"native"}),
        }];
        let actual = read(&view, "part", |_| baseline.clone());
        assert_eq!(actual.source, Source::Legacy);
        assert_eq!(actual.rows, baseline);
        assert!(format!("{:?}", actual.fallback).contains("stored state"));
    }
    fn document() -> Value {
        let delta = json!({"records":{},"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]});
        json!({"design":{
            "scopes":[{"definition":"part","roots":["root"]}],
            "containers":[{"kind":"ordered","value":{"id":"root","members":[{"kind":"feature","value":"sk"},{"kind":"feature","value":"e"}]}}],
            "features":[
                {"id":"e","name":"Extrude","suppressed":{"kind":"literal","value":false},"definition":{"operation":{"kind":"extrude","value":operation(blind(),json!({"kind":"new_body"}))}}},
                {"id":"sk","definition":{"operation":{"kind":"sketch","value":"s"}}}
            ],
            "sketches":[{"id":"s","owner":"sk","plane":{"kind":"placed","resolved":{"origin":[0,0,0],"x_axis":[1,0,0],"z_axis":[0,0,1]}}}],
            "sketch_entities":[],
            "evaluations":[
                {"id":"in","scope":"part","status":"current","of":position("e","before"),"content":{"base":{"kind":"empty"},"delta":delta}},
                {"id":"out","scope":"part","status":"current","of":position("e","after"),"content":{"base":{"kind":"evaluation","value":"in"},"delta":delta}}
            ]
        }})
    }

    #[test]
    fn design_only_and_dual_layer_reads_keep_the_same_envelope_and_operands() {
        let baseline = document();
        let expected_feature = baseline["design"]["features"][0].clone();
        let expected_operation = operands(
            &operation(blind(), json!({"kind":"new_body"})),
            "s",
            &State::default(),
        )
        .unwrap();
        for dual in [false, true] {
            let mut wire = baseline.clone();
            if dual {
                wire["model"] = json!({"features":[{"id":"wrong","name":"Must not be counted"}]});
            }
            let view = ReadView::from_test_document(wire);
            let result = read(&view, "part", |_| {
                panic!("complete design must not fall back")
            });
            assert_eq!(result.source, Source::Design, "{:?}", result.fallback);
            assert_eq!(
                result.rows,
                vec![Extrude {
                    feature: expected_feature.clone(),
                    operation: expected_operation.clone()
                }]
            );
        }
    }

    #[test]
    fn stale_missing_and_cyclic_evaluations_fall_back_atomically() {
        for mutation in ["stale", "missing", "cycle", "duplicate", "forward"] {
            let mut wire = document();
            match mutation {
                "stale" => wire["design"]["evaluations"][0]["status"] = json!("stale"),
                "missing" => wire["design"]["evaluations"] = json!([]),
                "cycle" => {
                    wire["design"]["evaluations"][0]["content"]["base"] =
                        json!({"kind":"evaluation","value":"out"})
                }
                "duplicate" => {
                    let row = wire["design"]["features"][0].clone();
                    wire["design"]["features"].as_array_mut().unwrap().push(row);
                }
                _ => {
                    wire["design"]["containers"][0]["value"]["members"] =
                        json!([{"kind":"feature","value":"e"},{"kind":"feature","value":"sk"}])
                }
            }
            let view = ReadView::from_test_document(wire);
            let baseline = vec![Extrude {
                feature: json!({"id":"legacy"}),
                operation: json!({"kind":"native"}),
            }];
            let result = read(&view, "part", |_| baseline.clone());
            assert_eq!(result.source, Source::Legacy, "{mutation}");
            assert_eq!(result.rows, baseline);
            assert!(result.fallback.is_some());
        }
    }

    #[test]
    fn negative_blind_reverses_only_the_requested_direction() {
        for reversed in [false, true] {
            let mut op = operation(
                json!({"kind":"between","start":{"kind":"at_origin"},"end":{"kind":"amount","value":literal(-6.0)}}),
                json!({"kind":"new_body"}),
            );
            op["direction"]["reversed"] = literal_bool(reversed);
            let actual = operands(&op, "s", &State::default()).unwrap();
            assert_eq!(
                actual["value"]["direction"]["kind"],
                if reversed {
                    "profile_normal"
                } else {
                    "reversed_profile_normal"
                }
            );
            assert_eq!(
                actual["value"]["extent"]["side"]["termination"]["length"],
                6.0
            );
        }
    }

    #[test]
    fn selection_count_and_qualifiers_are_bounded() {
        let pick = json!({"target":{"kind":"face","value":"f"}});
        let mut selection =
            json!({"at":{"kind":"input"},"picks":{"kind":"named","value":vec![pick;10_001]}});
        assert!(named(&selection).unwrap_err().contains("count cap"));
        selection["picks"]["value"] =
            json!([{"target":{"kind":"face","value":"f"},"subelement":"edge"}]);
        assert!(targets(&selection, &State::default())
            .unwrap_err()
            .contains("qualified"));
    }
}
