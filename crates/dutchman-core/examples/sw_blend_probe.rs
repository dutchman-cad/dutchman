//! Structure-only lane diagnostic. Native decoding stays in cadmpeg.
use cadmpeg_ir::design::{
    container::Container,
    refs::{Evaluated, Member, Position},
};
use dutchman_core::{design_history, read, Format, Model, Report};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

fn rows<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}
fn contains(v: &Value, needle: &Value) -> bool {
    v == needle
        || match v {
            Value::Object(m) => m.values().any(|v| contains(v, needle)),
            Value::Array(a) => a.iter().any(|v| contains(v, needle)),
            _ => false,
        }
}
// Only schema field names, enum tags and collection sizes escape this function.
fn shape(v: &Value, path: &str, out: &mut BTreeMap<String, usize>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                let key = format!("{path}/{k}");
                if k == "kind" {
                    if let Some(tag) = v.as_str() {
                        *out.entry(format!("{key}={tag}")).or_default() += 1;
                    }
                } else {
                    shape(v, &key, out);
                }
            }
        }
        Value::Array(a) => {
            *out.entry(format!("{path}/items")).or_default() += a.len();
            for v in a {
                shape(v, path, out);
            }
        }
        _ => {
            *out.entry(format!("{path}/present")).or_default() += 1;
        }
    }
}
fn structure(v: &Value) -> Value {
    let mut out = BTreeMap::new();
    shape(v, "", &mut out);
    json!(out)
}
fn picks<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    if v.get("target").is_some() {
        out.push(v);
    }
    match v {
        Value::Object(m) => {
            for v in m.values() {
                picks(v, out);
            }
        }
        Value::Array(a) => {
            for v in a {
                picks(v, out);
            }
        }
        _ => {}
    }
}
fn probe(
    model: &Model,
    wanted: &str,
    out: &mut Vec<Value>,
) -> Result<(), Box<dyn std::error::Error>> {
    let design = serde_json::to_value(&model.ir.design)?;
    let index = design_history::states::StateIndex::new(&model.ir);
    let mut places = BTreeMap::new();
    let mut positions = BTreeMap::new();
    for container in &model.ir.design.containers {
        if let Container::Ordered { members, .. } = container {
            let id = container.id();
            positions.insert(Position::Start(id.clone()), (id.as_str(), 0));
            for (i, member) in members.iter().enumerate() {
                positions.insert(Position::After(member.clone()), (id.as_str(), i + 1));
                if let Member::Feature(f) = member {
                    places.insert(f.as_str(), (id.as_str(), i));
                }
            }
        }
    }
    for feature in rows(&design, "features") {
        if feature.get("name").and_then(Value::as_str) != Some(wanted) {
            continue;
        }
        let id = feature
            .get("id")
            .and_then(Value::as_str)
            .ok_or("feature id missing")?;
        let input = index.input_topology(id);
        let mut selected = Vec::new();
        picks(
            feature
                .pointer("/definition/operation")
                .unwrap_or(&Value::Null),
            &mut selected,
        );
        let identities: Vec<_> = selected
            .iter()
            .filter_map(|p| p.pointer("/target/value"))
            .collect();
        let stored_inputs: Vec<_> = model
            .ir
            .design
            .features
            .iter()
            .filter_map(|f| {
                let wire = serde_json::to_value(f).ok()?;
                let other = wire.get("id")?.as_str()?;
                let state = index.input_topology(other)?;
                Some(json!({"structure":structure(&state),
                "is_blend_input":other == id,
                "identities_present":identities.iter().filter(|n| contains(&state,n)).count()}))
            })
            .collect();
        let evaluations: Vec<_> = rows(&design, "evaluations")
            .iter()
            .zip(&model.ir.design.evaluations)
            .map(|(e, typed)| {
                let relation = match (&typed.of, places.get(id)) {
                    (Evaluated::Tool(f), _) if f.as_str() == id => "at_tool",
                    (Evaluated::State(p), Some((container, before))) => match positions.get(p) {
                        Some((c, rank)) if c == container => {
                            if rank < before {
                                "before"
                            } else if rank == before {
                                "input"
                            } else if *rank == before + 1 {
                                "after_blend"
                            } else {
                                "after"
                            }
                        }
                        _ => "other_container_or_unordered",
                    },
                    _ => "other",
                };
                let content = e.get("content").unwrap_or(&Value::Null);
                json!({"structure":structure(e),
                "relation":relation,
                "identities_present":identities.iter().filter(|n| contains(content,n)).count()})
            })
            .collect();
        // Include actual input materialization, not an inferred legacy state.
        out.push(json!({"feature_matches":1,"feature_structure":structure(feature),
            "pick_count":selected.len(),"pick_structure":structure(&json!(selected)),
            "input_exists":input.is_some(),"input_structure":structure(&json!(input)),
            "input_identities_present":identities.iter().filter(|n| input.as_ref().is_some_and(|s|contains(s,n))).count(),
            "stored_inputs":stored_inputs,"evaluations":evaluations,"containers":structure(design.get("containers").unwrap_or(&Value::Null))}));
    }
    if let Some(assembly) = &model.assembly {
        for part in &assembly.parts {
            probe(part, wanted, out)?;
        }
    }
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or("provide path")?;
    let wanted = args.next().ok_or("provide feature name")?;
    let format = if path.to_ascii_lowercase().ends_with(".sldasm") {
        Format::SolidWorksAssembly
    } else {
        Format::SolidWorksPart
    };
    let model = read(format, Path::new(&path), &mut Report::default())?;
    let mut out = Vec::new();
    probe(&model, &wanted, &mut out)?;
    serde_json::to_writer(
        std::io::stdout(),
        &json!({"matches":out.len(),"features":out}),
    )?;
    Ok(())
}
