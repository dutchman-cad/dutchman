//! Throwaway, local only: the structure of each hole's start pick and positions. Prints keys,
//! kinds and whether ids match, never names, ids or values.
use dutchman_core::{read, Format, Report};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::Path;

fn shape(v: &Value, faces: &BTreeSet<&str>, inputs: &BTreeSet<&str>) -> String {
    match v {
        Value::Object(m) => {
            let inner: Vec<String> = m
                .iter()
                .map(|(k, v)| match (k.as_str(), v) {
                    ("kind", Value::String(s)) => format!("kind={s}"),
                    _ => format!("{k}:{}", shape(v, faces, inputs)),
                })
                .collect();
            format!("{{{}}}", inner.join(", "))
        }
        Value::Array(a) => {
            let inner: BTreeSet<String> = a.iter().map(|v| shape(v, faces, inputs)).collect();
            format!(
                "[{}x {}]",
                a.len(),
                inner.into_iter().collect::<Vec<_>>().join(" | ")
            )
        }
        Value::String(s) if inputs.contains(s.as_str()) => "<input face>".into(),
        Value::String(s) if faces.contains(s.as_str()) => "<final face>".into(),
        Value::String(_) => "<text>".into(),
        Value::Number(_) => "<number>".into(),
        other => other.to_string(),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for (n, input) in std::env::args().skip(1).enumerate() {
        let model = match read(
            Format::SolidWorksPart,
            Path::new(&input),
            &mut Report::default(),
        ) {
            Ok(model) => model,
            Err(_) => {
                println!("file {n}: not read");
                continue;
            }
        };
        let wire = dutchman_core::ir_wire::to_value(&model.ir)?;
        let empty = Vec::new();
        let rows = |v: &'_ Value| v.as_array().cloned().unwrap_or_default();
        let topologies = rows(&wire["model"]["feature_input_topologies"]);
        let evaluations = rows(&wire["design"]["evaluations"]);
        let finals = rows(&wire["model"]["faces"]);
        let faces: BTreeSet<&str> = finals.iter().filter_map(|f| f["id"].as_str()).collect();
        let keys: Vec<String> = wire["design"]
            .as_object()
            .map(|d| {
                d.iter()
                    .map(|(k, v)| format!("{k}={}", v.as_array().unwrap_or(&empty).len()))
                    .collect()
            })
            .unwrap_or_default();
        println!(
            "file {n}: final faces {}, input topologies {}, evaluations {}, {}",
            faces.len(),
            topologies.len(),
            evaluations.len(),
            keys.join(" ")
        );
        for (position, feature) in rows(&wire["design"]["features"]).iter().enumerate() {
            let operation = &feature["definition"]["operation"];
            if operation["kind"] != "hole" {
                continue;
            }
            let value = &operation["value"];
            let states: Vec<&Value> = topologies
                .iter()
                .filter(|t| t["input_of"] == feature["id"])
                .collect();
            let inputs: BTreeSet<&str> = states
                .iter()
                .flat_map(|t| t["faces"].as_array().unwrap_or(&empty))
                .filter_map(Value::as_str)
                .collect();
            println!(
                "  hole at {position}: own input states {}, input faces {}",
                states.len(),
                inputs.len()
            );
            println!("    start {}", shape(&value["start"], &faces, &inputs));
            println!(
                "    positions {}",
                shape(&value["positions"], &faces, &inputs)
            );
            println!(
                "    direction {}",
                shape(&value["direction"], &faces, &inputs)
            );
        }
    }
    Ok(())
}
