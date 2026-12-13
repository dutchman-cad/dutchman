//! Lane diagnostic: decoded IR stays in a pipe; stdout contains anonymized structure only.
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn run() -> Result<(), ()> {
    let mut args = std::env::args().skip(1);
    let input = args.next().ok_or(())?;
    let report = args.next().ok_or(())?;
    let script = args.next().ok_or(())?;
    let log = args.next().ok_or(())?;
    let log_file = std::fs::File::open(log).map_err(|_| ())?;
    if log_file.metadata().map_err(|_| ())?.len() > 64 * 1024 * 1024 {
        return Err(());
    }
    let mut log = String::new();
    std::io::Read::read_to_string(
        &mut std::io::Read::take(log_file, 64 * 1024 * 1024),
        &mut log,
    )
    .map_err(|_| ())?;
    let proofs: Vec<serde_json::Value> = log
        .lines()
        .filter_map(|line| line.strip_prefix("HOLE_SUPPORT_PROBE "))
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let model = dutchman_core::read(
        dutchman_core::Format::FusionArchive,
        Path::new(&input),
        &mut dutchman_core::Report::default(),
    )
    .map_err(|_| ())?;
    let wire = dutchman_core::ir_wire::to_value(&model.ir).map_err(|_| ())?;
    let report = std::fs::File::open(report).map_err(|_| ())?;
    if report.metadata().map_err(|_| ())?.len() > 64 * 1024 * 1024 {
        return Err(());
    }
    let report: serde_json::Value =
        serde_json::from_reader(std::io::Read::take(report, 64 * 1024 * 1024)).map_err(|_| ())?;
    let mut evidence = serde_json::Map::new();
    let design = wire.get("design").unwrap_or(&serde_json::Value::Null);
    let features = wire
        .pointer("/model/features")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    for feature in features {
        let Some(id) = feature.get("id").and_then(serde_json::Value::as_str) else {
            continue;
        };
        // The probe audits saved face selections only; one entry is sufficient.
        let definition = feature.pointer("/definition/value/value");
        let selection = definition.and_then(|d| d.get("face"));
        let faces = selection.and_then(|s| s.get("value")).and_then(|v| {
            v.as_array()
                .or_else(|| v.get("faces").and_then(serde_json::Value::as_array))
        });
        let Some([face]) = faces.map(Vec::as_slice) else {
            continue;
        };
        let Some(face) = face.as_str() else {
            continue;
        };
        evidence.insert(
            id.to_owned(),
            serde_json::to_value(dutchman_core::design_history::input_evaluation::face(
                design, features, id, face,
            ))
            .map_err(|_| ())?,
        );
    }
    let mut child = Command::new("python3")
        .arg(script)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|_| ())?;
    let result = match child.stdin.take() {
        Some(mut pipe) => serde_json::to_writer(
            &mut pipe,
            &serde_json::json!({"wire": wire, "report": report, "proofs": proofs, "evaluation_evidence": evidence}),
        )
        .map_err(|_| ())
        .and_then(|()| pipe.flush().map_err(|_| ())),
        None => Err(()),
    };
    let status = child.wait().map_err(|_| ())?;
    result?;
    if status.success() {
        Ok(())
    } else {
        Err(())
    }
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(()) => {
            eprintln!("Anonymized hole probe unavailable; check the input and conversion report.");
            std::process::ExitCode::FAILURE
        }
    }
}
