//! Internal, atomic extrusion reads. No converter calls this adapter.
mod resolved;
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
    /// Position-specific geometry, Boolean targets and typed thin facts.
    pub evidence: Value,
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
            resolved::bounded(feature, 0, &mut budget)?;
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
            let _: cadmpeg_ir::design::ops::swept::Extrude = serde_json::from_value(payload(operation).clone())
                .map_err(|error|format!("extrude operands are not completely readable: {error}"))?;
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
        let datums = super::datum::read(view, definition, |_| vec![]);
        if datums.source != Source::Design && !matches!(datums.fallback, Some(crate::ir_read::Fallback::EmptyDesign)) {
            return Err(format!("extrude datums: {:?}", datums.fallback));
        }
        let datum_index: BTreeMap<_, _> = datums.rows.iter().filter_map(|row| Some((text(&row.feature,"id")?, row))).collect();
        let geometry = super::sketch_geometry::read(view, definition, |_| vec![]);
        if geometry.source != Source::Design {
            return Err(format!("extrude profile geometry: {:?}", geometry.fallback));
        }
        let geometry_index: BTreeMap<_,_> = geometry.rows.iter().filter_map(|row| Some((text(&row.sketch,"id")?,row))).collect();
        let entity_sketches: BTreeMap<_, _> = scope.design.rows("sketch_entities").iter()
            .filter_map(|row| Some((text(row,"id")?, text(row,"sketch")?))).collect();
        let mut output = Vec::new();
        for ((feature, operation), state) in selected.into_iter().zip(states.rows) {
            let profile = operation.get("profile").ok_or("it states no profile")?;
            let picks = named(profile)?;
            let mut profile_sketch = None;
            let mut entities = Vec::new();
            for pick in picks {
                if !pick.as_object().is_some_and(|fields| fields.keys().all(|key| matches!(key.as_str(),"target"|"native"|"witness"|"resolved"))) {
                    return Err("qualified extrude profile picks are not supported yet".into());
                }
                let target = pick.get("target").ok_or("its profile target is missing")?;
                let target_id = payload(target).as_str().ok_or("its profile identity is missing")?;
                let sketch = match kind(target) {
                    Some("sketch") if picks.len() == 1 => target_id,
                    Some("sketch_entity") => {
                        entities.push(target_id);
                        entity_sketches.get(target_id).copied().ok_or("its profile entity is absent")?
                    }
                    _ => return Err("this extrude profile selection is not supported yet".into()),
                };
                if profile_sketch.is_some_and(|previous| previous != sketch) {
                    return Err("an extrude profile spans multiple sketches".into());
                }
                profile_sketch = Some(sketch);
            }
            let id = profile_sketch.ok_or("its profile sketch is missing")?;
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
            let geometry = geometry_index.get(id).ok_or("extrude profile geometry is missing")?;
            if !positions.get(geometry.owner.as_str()).zip(positions.get(state.feature.as_str())).is_some_and(|(producer,consumer)|producer<consumer) {
                return Err("its input profile sketch is not available before this extrude".into());
            }
            let normal = geometry.sketch.pointer("/placement/frame/normal").and_then(super::json::vector).ok_or("extrude profile normal is unresolved")?;
            let context = resolved::Context {
                names: resolved::name_index(&state.input)?, side:1., body_faces: resolved::body_faces(&state.input)?, state: &state.input, normal, datums: &datum_index, positions: &positions,
                consumer: positions.get(state.feature.as_str()).copied().ok_or("extrude position is missing")? };
            let mut row = resolved::operands(operation, id, &context)?;
            if !entities.is_empty() {
                let profile = json!({"kind":"planar","value":{"kind":"sketch_entities","value":{"sketch":id,"entities":entities}}});
                *row.pointer_mut("/value/profile").ok_or("extrude profile is missing")? = profile;
            }
            let _: cadmpeg_ir::features::FeatureOperation = serde_json::from_value(row.clone())
                .map_err(|error|format!("extrude normalized operands are not supported yet: {error}"))?;
            let output_topology: BTreeMap<_,_> = state.result.records.iter().map(|(arena,rows)| (arena, rows.values().collect::<Vec<_>>())).collect();
            let bodies = resolved::bodies(view, definition, &state.feature, operation, &context)?;
            let topology: BTreeMap<_,_> = state.input.records.iter().map(|(arena,rows)| (arena, rows.values().collect::<Vec<_>>())).collect();
            output.push(Extrude {
                feature: feature.clone(), operation: row,
                evidence: json!({"input_geometry":topology,"target_bodies":bodies,
                    "output_geometry":output_topology,"input_maps":state.input.maps,"output_maps":state.result.maps,"output_bodies":state.result.records.get("bodies"),"thin":operation.pointer("/output/body").filter(|body| kind(body)==Some("thin"))}),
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
#[cfg(test)]
fn targets(selection: &Value, state: &State) -> Result<Value, String> {
    resolved::selected(selection, state, &resolved::name_index(state)?)
}

#[cfg(test)]
fn termination(limit: &Value, state: &State) -> Result<Value, String> {
    resolved::termination(limit, &resolved::Context::test(state))
}
#[cfg(test)]
fn operands(operation: &Value, sketch: &str, state: &State) -> Result<Value, String> {
    resolved::operands(operation, sketch, &resolved::Context::test(state))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(kind_name: &str, id: &str) -> Value {
        json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[{
            "target":{"kind":"entity","value":{"kind":"generated","value":{"kind":kind_name,"feature":"synthetic:model:feature#1","index":0}}},
            "resolved":[{"kind":kind_name,"value":id}]}]}})
    }
    fn literal(value: f64) -> Value {
        json!({"kind":"literal","value":value})
    }

    fn operation(span: Value, boolean: Value) -> Value {
        json!({"profile":{"at":{"kind":"input"},"picks":{"kind":"named","value":[{"target":{"kind":"sketch","value":"synthetic:model:sketch#1"}}]}},
            "direction":{"kind":"profile_normal","reversed":literal_bool(false)},
            "origin":{"kind":"profile_plane"},"span":span,
            "output":{"body":{"kind":"solid"},"boolean":boolean},"native_options":{},"source_settings":{}})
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
                    "synthetic:model:sketch#1",
                    &State::default(),
                )
                .unwrap();
                assert_eq!(
                    actual,
                    json!({"kind":"extrude","value":{
                    "profile":{"kind":"planar","value":{"kind":"sketch","value":"synthetic:model:sketch#1"}},
                    "direction":{"kind":"profile_normal"},"start":{"kind":"profile_plane"},
                    "extent":extent,"op":op,"solid":true}})
                );
            }
        }
    }

    #[test]
    fn missing_limit_keeps_its_named_reason() {
        let selection = selection("face", "missing");
        let limit = json!({"kind":"to_geometry","value":{"target":selection}});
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
            let selection = selection(kind_name, "limit");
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
        op["draft"] = json!({"end":literal(0.1)});
        let actual = operands(&op, "synthetic:model:sketch#1", &State::default()).unwrap();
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
            assert!(
                operands(&op, "synthetic:model:sketch#1", &State::default()).is_err(),
                "{field}"
            );
        }
        let mut op = operation(blind(), json!({"kind":"new_body"}));
        op["sheet_cut"] = json!(true);
        assert!(operands(&op, "synthetic:model:sketch#1", &State::default())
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
            evidence: Value::Null,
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
                {"id":"sk","definition":{"operation":{"kind":"sketch","value":"synthetic:model:sketch#1"}}}
            ],
            "sketches":[{"id":"synthetic:model:sketch#1","owner":"sk","plane":{"kind":"placed","resolved":{"origin":[0,0,0],"x_axis":[1,0,0],"z_axis":[0,0,1]}}}],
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
            "synthetic:model:sketch#1",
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
                    evidence: result.rows[0].evidence.clone(),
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
                evidence: Value::Null,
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
            let actual = operands(&op, "synthetic:model:sketch#1", &State::default()).unwrap();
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
    #[test]
    fn construction_depth_and_total_values_have_independent_caps() {
        let mut value = json!(0);
        for _ in 0..65 {
            value = json!([value]);
        }
        assert!(resolved::bounded(&value, 0, &mut 1_000_000)
            .unwrap_err()
            .contains("depth cap"));
        assert!(resolved::bounded(&json!([1, 2, 3, 4]), 0, &mut 4)
            .unwrap_err()
            .contains("too many"));
        assert!(resolved::bounded(&json!([1, 2, 3, 4]), 0, &mut 5).is_ok());
    }
}
