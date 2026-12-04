//! Build identity shared by saved logs and reports.
use serde_json::{json, Map, Value};

pub fn commit() -> &'static str {
    option_env!("DUTCHMAN_COMMIT")
        .and_then(|value| value.get(..7).or(Some(value)))
        .unwrap_or("unknown")
}

pub fn target(report: &Value) -> Option<&str> {
    report
        .get("solidcraft_target")
        .and_then(Value::as_str)
        .or_else(|| report.pointer("/solidcraft/target").and_then(Value::as_str))
        .or_else(|| {
            report
                .get("results")
                .and_then(Value::as_array)?
                .iter()
                .find_map(target)
        })
}

pub fn fields(target: Option<&str>) -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert("version".into(), json!(crate::BUILD_VERSION));
    fields.insert("commit".into(), json!(commit()));
    fields.insert("solidcraft_target".into(), json!(target));
    fields.insert("os".into(), json!(std::env::consts::OS));
    fields.insert("arch".into(), json!(std::env::consts::ARCH));
    fields
}

pub fn add(report: &mut Value) {
    let fields = fields(target(report));
    if let Some(out) = report.as_object_mut() {
        out.extend(fields);
    }
}

pub fn header(report: &Value) -> String {
    let target = target(report).map_or_else(|| "not chosen".to_owned(), str::to_owned);
    format!(
        "Dutchman {} ({}) · SolidCraft target {} · {} {}",
        crate::BUILD_VERSION,
        commit(),
        target,
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_logs_start_with_identity() {
        for target in [None, Some("0.53")] {
            let mut report = json!({"solidcraft": {"target": target}, "results": []});
            add(&mut report);
            for key in ["version", "commit", "solidcraft_target", "os", "arch"] {
                assert!(report.get(key).is_some(), "{key}");
            }
            assert_eq!(report["solidcraft_target"], json!(target));
            for text in [
                crate::json::full_log(&report, "converted"),
                crate::batch::full_log(&report),
                crate::diagnose::text(&report),
            ] {
                assert_eq!(text.lines().next(), Some(header(&report).as_str()));
            }
        }
    }
}
