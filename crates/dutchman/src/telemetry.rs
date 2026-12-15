//! Best-effort adapter: only fixed identifiers and final structured report fields enter storage.
pub use dutchman_telemetry::EntryPoint;
use serde_json::Value;
use std::{cell::Cell, path::Path, time::Instant};
thread_local! { static DEPTH: Cell<usize> = const { Cell::new(0) }; }
struct Scope;
impl Drop for Scope {
    fn drop(&mut self) {
        DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
    }
}
pub(crate) fn conversion(input: &Path, entry: EntryPoint, run: impl FnOnce() -> Value) -> Value {
    if !dutchman_telemetry::release_build()
        || std::env::var_os("DUTCHMAN_INTERNAL_TELEMETRY_PARENT").is_some_and(|v| v == "1")
    {
        return run();
    }
    DEPTH.with(|d| d.set(d.get().saturating_add(1)));
    let _scope = Scope;
    let start = Instant::now();
    let report = run();
    if DEPTH.with(|d| d.get()) == 1 {
        record_final(
            input,
            entry,
            &report,
            dutchman_telemetry::outcome(&report),
            u64::try_from(start.elapsed().as_millis()).ok(),
        );
    }
    report
}
/// Admission did not attempt a conversion, so its elapsed conversion time is unknown.
pub(crate) fn admission(input: &Path, entry: EntryPoint, report: &Value) {
    if dutchman_telemetry::release_build()
        && !std::env::var_os("DUTCHMAN_INTERNAL_TELEMETRY_PARENT").is_some_and(|v| v == "1")
        && DEPTH.with(|d| d.get()) == 0
    {
        record_final(
            input,
            entry,
            report,
            dutchman_telemetry::Outcome::Refused,
            None,
        );
    }
}
fn record_final(
    input: &Path,
    entry: EntryPoint,
    report: &Value,
    outcome: dutchman_telemetry::Outcome,
    elapsed: Option<u64>,
) {
    if let Some(env) = dutchman_telemetry::TelemetryEnv::current() {
        let format = report
            .pointer("/native_failure/input/format")
            .or_else(|| report.pointer("/input/format"))
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let format = if format == "onshape_bundle" {
            "onshape"
        } else {
            format
        };
        let codes = [
            report.get("losses"),
            report.pointer("/native_failure/losses"),
        ]
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|loss| loss.get("code").and_then(Value::as_str))
        .filter(|code| dutchman_telemetry::allowed_code(code))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .take(128)
        .collect();
        let modules = dutchman_core::module::cached_version()
            .map(|version| std::collections::BTreeMap::from([("electronics".into(), version)]))
            .unwrap_or_default();
        if let Err(error) = env.record_with_versions(
            dutchman_telemetry::Conversion {
                format,
                entry_point: entry,
                outcome,
                loss_codes: codes,
                size: std::fs::metadata(input).ok().map(|m| m.len()),
                elapsed,
            },
            &modules,
            report.pointer("/solidcraft/found").and_then(Value::as_str),
        ) {
            log::debug!("Could not update local usage statistics: {error}");
        }
    }
}

pub(crate) fn entry(input: &Path, options: &crate::ConvertOptions) -> EntryPoint {
    if options
        .telemetry_fusion_inputs
        .iter()
        .any(|root| input.starts_with(root))
    {
        EntryPoint::FusionExport
    } else {
        options.telemetry_entry.unwrap_or(EntryPoint::Cli)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn telemetry_catalog_covers_the_format_catalog() {
        for format in dutchman_core::Format::ALL {
            assert!(dutchman_telemetry::FORMATS.contains(&format.id()));
        }
    }
    #[test]
    fn mixed_fusion_and_app_sources_keep_their_entry_points() {
        let options = crate::ConvertOptions {
            telemetry_entry: Some(EntryPoint::App),
            telemetry_fusion_inputs: vec!["exported".into()],
            ..Default::default()
        };
        assert_eq!(
            entry(Path::new("exported/model.f3d"), &options),
            EntryPoint::FusionExport
        );
        assert_eq!(
            entry(Path::new("other/model.f3d"), &options),
            EntryPoint::App
        );
    }
}
