//! Offline REST-response bundles → CADIR. This is an explicit bundle-reader exception
//! to the native-codec rule: STEP decoding remains in cadmpeg, all writer policy is shared.

mod archive;

use serde_json::Value;

use crate::{Error, Model, Progress, Report, Severity};
use archive::Bundle;

type Mapping<T> = Result<T, String>;
const ROWS: usize = 10_000;

fn text<'a>(row: &'a Value, key: &str) -> Mapping<&'a str> {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("{key} is missing"))
}

fn rows<'a>(row: &'a Value, key: &str) -> Mapping<&'a [Value]> {
    row.get(key)
        .and_then(Value::as_array)
        .filter(|a| a.len() <= ROWS)
        .map(Vec::as_slice)
        .ok_or_else(|| format!("{key} is missing or exceeds the row limit"))
}

fn optional_rows<'a>(row: &'a Value, key: &str) -> Mapping<&'a [Value]> {
    if row.get(key).is_none() {
        Ok(&[])
    } else {
        rows(row, key)
    }
}

fn microversion(row: &Value, key: &str, expected: &str) -> Mapping<()> {
    if let Some(value) = row.get(key) {
        let actual = value
            .as_str()
            .or_else(|| value.get("theId").and_then(Value::as_str));
        if actual != Some(expected) {
            return Err(format!(
                "{key} does not match the pinned microversion; fetch a new bundle"
            ));
        }
    }
    Ok(())
}

fn loss(report: &mut Report, subject: &str, reason: &str, has_step: bool, code: &str) {
    report.push_coded(
        Severity::Degraded,
        subject,
        code,
        format!(
            "{reason}; kept {}",
            if has_step {
                "the final STEP geometry"
            } else {
                "the supported sketch geometry"
            }
        ),
    );
}

/// A Part Studio is one design: its parts share one feature list and one frame. Its STEP
/// export still states each part as a root product of its own, which would convert as an
/// assembly whose parts hold none of that history. Parts that are each placed once, at the
/// identity, become the design's own bodies, held by the root definition, unless anything
/// else names those placements.
fn part_studio_bodies(model: &mut Model) {
    use cadmpeg_ir::products::Storage;
    let rows = &model.ir.model;
    if rows.occurrences.len() < 2 {
        return;
    }
    let mut roots = rows.product_definitions.iter().filter(|d| d.is_root());
    let Some(root) = roots.next() else {
        return;
    };
    if roots.next().is_some()
        || !root.bodies.is_empty()
        || rows.tessellations.iter().any(|mesh| {
            matches!(&mesh.of, cadmpeg_ir::tessellation::Meshed::Display { definition } if *definition == root.id)
        })
        || !root.instance_bodies.is_empty()
        || root.occurrences.len() != rows.occurrences.len()
    {
        return;
    }
    let mut placed = std::collections::BTreeSet::new();
    for occurrence in &rows.occurrences {
        if !root.occurrences.contains(&occurrence.id)
            || occurrence.transform != Some(cadmpeg_ir::transform::Transform::identity())
            || occurrence.suppressed == Some(true)
            || occurrence.visible == Some(false)
            || !occurrence.overrides.is_empty()
            || !placed.insert(occurrence.prototype.as_str())
        {
            return;
        }
    }
    if rows.product_definitions.len() != placed.len().saturating_add(1)
        || rows.product_definitions.iter().any(|definition| {
            definition.id != root.id
                && (!placed.contains(definition.id.as_str())
                    || !matches!(definition.storage, Storage::Embedded)
                    || !definition.occurrences.is_empty()
                    || !definition.instance_bodies.is_empty())
        })
    {
        return;
    }
    // Each placement is named by its row and its owner; any other mention keeps the
    // product structure as decoded. The file wrapper must also have no other users.
    let Ok(text) = crate::ir_wire::to_string(&model.ir) else {
        return;
    };
    let named = |id: &str| text.matches(&format!("\"{id}\"")).count();
    if rows
        .occurrences
        .iter()
        .any(|occurrence| named(occurrence.id.as_str()) != 2)
        || named(root.id.as_str()) != 1
        || placed.iter().any(|id| named(id) != 2)
    {
        return;
    }
    // The decode's root file is the design's one product: it takes over every part's bodies,
    // sketches and tessellations, so the document keeps the root definition it must state
    // and the design stays one product scope. The STEP export names each part on its
    // product. A body that is its product's only body and has no name of its own takes the
    // part's name, which the written body keeps.
    let root_id = root.id.clone();
    let names: std::collections::BTreeMap<String, String> = rows
        .product_definitions
        .iter()
        .filter(|definition| definition.id != root_id)
        .filter_map(|definition| {
            let [body] = definition.bodies.as_slice() else {
                return None;
            };
            let name = definition
                .label
                .as_ref()
                .or(definition.source_name.as_ref())
                .filter(|name| !name.trim().is_empty())?;
            Some((body.as_str().to_owned(), name.clone()))
        })
        .collect();
    let mut bodies = Vec::new();
    for definition in model
        .ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.id != root_id)
    {
        bodies.extend(definition.bodies.iter().cloned());
    }
    model.ir.model.occurrences.clear();
    // A mesh names the definition it shows or is; the parts' meshes now belong to the root.
    for mesh in &mut model.ir.model.tessellations {
        match &mut mesh.of {
            cadmpeg_ir::tessellation::Meshed::Display { definition }
            | cadmpeg_ir::tessellation::Meshed::Definition { definition, .. } => {
                *definition = root_id.clone();
            }
            _ => {}
        }
    }
    model
        .ir
        .model
        .product_definitions
        .retain(|definition| definition.id == root_id);
    if let Some(root) = model.ir.model.product_definitions.first_mut() {
        root.occurrences.clear();
        root.bodies.extend(bodies);
    }
    for body in &mut model.ir.geometry.bodies {
        if body.name.as_ref().is_none_or(|name| name.trim().is_empty()) {
            if let Some(name) = names.get(body.id.as_str()) {
                body.name = Some(name.clone());
            }
        }
    }
}

pub(super) fn read(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    path: &std::path::Path,
    bytes: &[u8],
    report: &mut Report,
    progress: Option<&Progress<'_>>,
) -> Result<Model, Error> {
    let mut bundle = Bundle::open(ctx, bytes)?;
    let mid = text(
        bundle
            .json("manifest.json")?
            .get("document")
            .unwrap_or(&Value::Null),
        "microversion",
    )
    .map_err(Error::Decode)?
    .to_owned();
    bundle.validate_microversions(&mid);
    bundle.admit_topology(ctx)?;
    bundle.admit_records();
    bundle.report_losses(report);
    let manifest = bundle.json("manifest.json")?;
    let mut reference_budget = 256 << 20;
    read_studio(
        ctx,
        path,
        &bundle,
        manifest,
        "",
        0,
        &mut reference_budget,
        report,
        progress,
    )
}

#[allow(clippy::too_many_arguments)]
fn read_studio(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    path: &std::path::Path,
    bundle: &Bundle,
    manifest: &Value,
    folder: &str,
    _depth: usize,
    _reference_budget: &mut usize,
    report: &mut Report,
    progress: Option<&Progress<'_>>,
) -> Result<Model, Error> {
    if !archive::supported_schema(manifest.get("schema").and_then(Value::as_str)) {
        return Err(Error::Decode(
            "Onshape bundle schema is not supported yet; fetch a format 1 bundle".into(),
        ));
    }
    match manifest.get("consistent") {
        Some(Value::Bool(false)) => return Err(Error::Decode(
            "Onshape bundle is marked inconsistent: its files do not reflect one microversion; fetch it again, or use a version link".into(),
        )),
        Some(Value::Bool(true)) | None => {},
        Some(_) => return Err(Error::Decode(
            "Onshape bundle consistency flag must be true or false; fetch a new bundle".into(),
        )),
    }
    let document = manifest.get("document").unwrap_or(&Value::Null);
    text(document, "microversion").map_err(Error::Decode)?;
    let elements = rows(manifest, "elements").map_err(Error::Decode)?;
    let root = manifest
        .get("root_element")
        .map(|value| {
            value
                .as_str()
                .filter(|root| !root.is_empty())
                .ok_or_else(|| {
                    Error::Decode(
                        "Onshape bundle root element has no identity; fetch a new bundle".into(),
                    )
                })
        })
        .transpose()?;
    if elements.is_empty()
        || elements
            .iter()
            .any(|e| e.get("type").and_then(Value::as_str) != Some("PARTSTUDIO"))
        || (elements.len() > 1 && root.is_none())
    {
        return Err(Error::Decode("Onshape bundles with assemblies or no root Part Studio are not supported yet; fetch one Part Studio".into()));
    }
    let mut ids = std::collections::BTreeSet::new();
    for element in elements {
        if !ids.insert(text(element, "id").map_err(Error::Decode)?) {
            return Err(Error::Decode(
                "Onshape element ids repeat; fetch a new bundle".into(),
            ));
        }
    }
    let element = elements
        .iter()
        .find(|e| root.is_none_or(|root| e.get("id").and_then(Value::as_str) == Some(root)))
        .ok_or_else(|| {
            Error::Decode("Onshape bundle has no root Part Studio; fetch a new bundle".into())
        })?;
    let eid = text(element, "id").map_err(Error::Decode)?;
    if !eid
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(Error::Decode(
            "Onshape element id cannot name a bundle folder; fetch a new bundle".into(),
        ));
    }
    let prefix = format!("{folder}partstudios/{eid}");
    let features = match bundle
        .json(&format!("{prefix}/features.json"))
        .map_err(|e| e.to_string())
        .and_then(|response| rows(response, "features"))
    {
        Ok(features) => features,
        Err(reason) => {
            loss(
                report,
                "Onshape history",
                &reason,
                false,
                "onshape/history.not-supported",
            );
            &[]
        }
    };
    let step_path = format!("{prefix}/export.step");
    let empty = || Model {
        ir: cadmpeg_ir::CadIr::empty(),
        fidelity: None,
        name: path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Onshape sketches")
            .to_owned(),
        source_file: path.file_name().map(|s| s.to_string_lossy().into_owned()),
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: None,
    };
    let mut model = if bundle.contains(&step_path) {
        let source = bundle.bytes(&step_path)?;
        let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::decode::onshape_step(ctx, path, source, report, progress)
        }))
        .unwrap_or_else(|_| {
            Err(Error::Decode(
                "the Onshape STEP member decoder failed unexpectedly; fetch a new bundle".into(),
            ))
        });
        match decoded {
            Ok(mut model) => {
                model.source_step = match String::from_utf8(source.to_vec()) {
                    Ok(text) => Some(text),
                    Err(_) => {
                        loss(
                            report,
                            "Onshape STEP export",
                            "the STEP text is not UTF-8; fetch a new bundle",
                            false,
                            "onshape/member.not-supported",
                        );
                        None
                    }
                };
                part_studio_bodies(&mut model);
                model
            }
            Err(error) => {
                if let Some(resource) = ctx.resource_refusal() {
                    return Err(Error::Decode(format!(
                        "{error} during {}",
                        resource.operation
                    )));
                }
                loss(
                    report,
                    "Onshape STEP export",
                    &error.to_string(),
                    false,
                    "onshape/member.not-supported",
                );
                empty()
            }
        }
    } else {
        empty()
    };
    if !features.is_empty() {
        loss(
            report,
            "Onshape history",
            "the Part Studio's feature history is not read through the design layer yet",
            model.source_step.is_some(),
            "onshape/history.not-supported",
        );
    }
    model.ir.finalize();
    Ok(model)
}
