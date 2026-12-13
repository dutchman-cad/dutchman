//! Anonymous diagnostics over decoded CADIR only; never inspect native payload bytes.
use std::collections::BTreeMap;
use std::path::Path;

use dutchman_core::{ir_wire, Format, Report, Writer};
use dutchman_solidcraft::{SolidCraftWriter, Verification};
use serde_json::Value;

fn rows<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn operation(feature: &Value) -> &Value {
    feature.pointer("/definition/value").unwrap_or(&Value::Null)
}

// Never print a source-supplied string as an enum.
fn family(feature: &Value) -> &'static str {
    match operation(feature).get("kind").and_then(Value::as_str) {
        Some("base_feature") => "base_feature",
        Some("extrude") => "extrude",
        Some("revolve") => "revolve",
        Some("sweep") => "sweep",
        Some("loft") => "loft",
        Some("hole") => "hole",
        Some("fillet") => "fillet",
        Some("chamfer") => "chamfer",
        Some("shell") => "shell",
        Some("move_body") => "move_body",
        Some("move_face") => "move_face",
        Some("delete_face") => "delete_face",
        Some("split") => "split",
        Some("combine") => "combine",
        Some("pattern") => "pattern",
        Some("remove") => "remove",
        _ => "other",
    }
}

fn ordinal(row: &Value) -> Option<u64> {
    row.pointer("/state/ordinal")
        .or_else(|| row.get("ordinal"))
        .and_then(Value::as_u64)
}

fn body_count(row: &Value) -> usize {
    for pointer in [
        "/bodies",
        "/geometry/bodies",
        "/content/delta/records/bodies",
    ] {
        if let Some(bodies) = row.pointer(pointer).and_then(Value::as_array) {
            return bodies.len();
        }
    }
    usize::from(row.pointer("/topology/body").is_some())
}

fn representation(row: &Value) -> &'static str {
    let topology = row
        .get("topology")
        .or_else(|| row.get("geometry"))
        .or_else(|| row.pointer("/content/delta/records"))
        .unwrap_or(row);
    if !rows(topology, "faces").is_empty() && !rows(topology, "surfaces").is_empty() {
        // This is a record census, not a geometric completeness check.
        "brep_records_unchecked"
    } else if body_count(row) > 0 {
        "summary_or_reference"
    } else {
        "none"
    }
}

fn probe(document: &Value, report: &Report) {
    let model = document.get("model").unwrap_or(&Value::Null);
    let features = rows(model, "features");
    let mut evaluations: Vec<&Value> = rows(model, "evaluations").iter().collect();
    evaluations.extend(rows(
        document.get("design").unwrap_or(&Value::Null),
        "evaluations",
    ));
    // Design evaluations can anchor to a feature rather than repeat its ordinal.
    let evaluation_at = |row: &Value| {
        ordinal(row).or_else(|| {
            let id = row
                .pointer("/of/value/value/value")
                .and_then(Value::as_str)?;
            features
                .iter()
                .find(|feature| feature.get("id").and_then(Value::as_str) == Some(id))
                .and_then(ordinal)
        })
    };
    for base in features.iter().filter(|row| family(row) == "base_feature") {
        let at = ordinal(base);
        let ids = operation(base)
            .pointer("/value/bodies/value/bodies")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        let own: Vec<_> = evaluations
            .iter()
            .copied()
            .filter(|row| at.is_some() && evaluation_at(row) == at)
            .collect();
        let first = evaluations
            .iter()
            .copied()
            .filter(|row| {
                evaluation_at(row).zip(at).is_some_and(|(row, at)| row > at) && body_count(row) > 0
            })
            .min_by_key(|row| evaluation_at(row));
        let nests: Vec<_> = rows(model, "history_bodies")
            .iter()
            .filter(|row| base.get("id").is_some() && row.get("produced_by") == base.get("id"))
            .collect();
        let consumed = rows(model, "history_bodies")
            .iter()
            .filter(|nest| {
                nest.get("produced_by").is_none_or(Value::is_null)
                    && nest.get("state_of").is_some_and(|id| ids.contains(id))
            })
            .count();
        let mut changes = BTreeMap::<&str, usize>::new();
        for later in features.iter().filter(|row| {
            ordinal(row).zip(at).is_some_and(|(row, at)| row > at)
                && row.get("suppressed").and_then(Value::as_bool) != Some(true)
                && rows(row, "outputs").iter().any(|id| ids.contains(id))
        }) {
            *changes.entry(family(later)).or_default() += 1;
        }
        let decoded = match nests.as_slice() {
            [nest] => representation(nest),
            [] => "none",
            _ => "ambiguous",
        };
        // A native selection/source-content reference is not an exposed body payload.
        let opaque = !rows(base, "source_content").is_empty()
            || operation(base)
                .pointer("/value/bodies/value/native")
                .is_some();
        let check = report
            .outcome()
            .and_then(|outcome| {
                let name = base.get("name").and_then(Value::as_str)?;
                let mut matches = outcome
                    .features
                    .iter()
                    .filter(|f| f.name.as_deref() == Some(name));
                let feature = matches.next()?;
                if matches.next().is_some() {
                    return Some("ambiguous_report_match");
                }
                Some(match feature.reason.as_deref() {
                    Some(reason) if reason.contains("stored only as the design ends") => {
                        "place_later_changes"
                    }
                    Some(reason) if reason.contains("selection") => "body_selection",
                    Some(_) => "other_mapping_check",
                    None if feature.status == dutchman_core::FeatureStatus::Mapped => "mapped",
                    None => "no_reported_refusal",
                })
            })
            .unwrap_or("not_reported");
        let evidence_gate = if nests.len() > 1 {
            "unique_produced_body"
        } else if nests.len() == 1 {
            "decoded_produced_body_available"
        } else if at.is_none() {
            "timeline_ordinal_missing"
        } else if changes.is_empty() {
            "no_output_changes_found"
        } else {
            "place_later_changes_or_preconsumer_proof_required"
        };
        let first_at = first
            .and_then(evaluation_at)
            .map_or_else(|| "none".to_owned(), |v| v.to_string());
        let first_rep = first.map_or("none", representation);
        println!("base_feature bodies={} ordinal={} own_evaluations={} evaluations_without_ordinal={} own_body_evaluations={} own_brep_evaluations={} first_body_evaluation={} first_body_representation={} decoded_produced_bodies={} decoded_preconsumer_candidates={} decoded_representation={} payload={} output_change_candidates={} evidence_gate={} check={}",
            ids.len(), at.map_or_else(|| "none".to_owned(), |v| v.to_string()), own.len(), evaluations.iter().filter(|row| evaluation_at(row).is_none()).count(),
            own.iter().filter(|row| body_count(row) > 0).count(),
            own.iter().filter(|row| representation(row) == "brep_records_unchecked").count(), first_at, first_rep,
            nests.len(), consumed, decoded, if opaque { "opaque_reference" } else { "not_exposed" },
            changes.values().sum::<usize>(), evidence_gate, check);
        for (kind, count) in changes {
            println!("later_kind={kind} count={count}");
        }
    }
}

fn main() {
    for argument in std::env::args_os().skip(1) {
        let path = Path::new(&argument);
        let mut report = Report::default();
        let result = Format::from_path(path)
            .ok_or(())
            .and_then(|format| dutchman_core::read(format, path, &mut report).map_err(|_| ()))
            .and_then(|model| {
                let document = ir_wire::to_value(&model.ir).map_err(|_| ())?;
                let mut mapped = Report::default();
                let _ = SolidCraftWriter::new()
                    .verification(Verification::Off)
                    .write(&model, &mut std::io::sink(), &mut mapped);
                Ok((document, mapped))
            });
        match result {
            Ok((document, mapped)) => probe(&document, &mapped),
            Err(()) => println!("probe=decode_unavailable"),
        }
    }
}
