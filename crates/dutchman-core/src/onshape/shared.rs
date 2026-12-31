//! What the shared assembly route reads from an assembly bundle beside cadmpeg's model of it:
//! each Part Studio as a bundle of its own, so that its parts are read as that studio alone is,
//! and the options of its steps that cadmpeg's history leaves out.
use std::collections::BTreeSet;
use std::io::{Cursor, Read, Write};

use serde_json::{json, Value};

use crate::Error;

/// The largest JSON member read here, the bundle readers' own limit.
const JSON_BYTES: u64 = 32 << 20;

/// A step whose option cadmpeg's history leaves out.
pub(crate) struct LeftOutOption {
    /// The step's feature id in the Part Studio.
    pub feature: String,
    /// The step's name.
    pub step: String,
    pub option: &'static str,
}

fn zip_error(error: impl std::fmt::Display) -> Error {
    Error::Decode(format!(
        "the Onshape bundle cannot be read ({error}); fetch a new bundle"
    ))
}

fn json_member(bytes: &[u8], name: &str) -> Result<Option<Value>, Error> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
    let Ok(member) = zip.by_name(name) else {
        return Ok(None);
    };
    serde_json::from_reader(member.take(JSON_BYTES))
        .map(Some)
        .map_err(zip_error)
}

/// The Part Studio elements of an assembly bundle's manifest, with their ids.
pub(crate) fn studio_elements(bytes: &[u8]) -> Result<Vec<(String, Value)>, Error> {
    let manifest = json_member(bytes, "manifest.json")?.unwrap_or(Value::Null);
    let mut seen = BTreeSet::new();
    Ok(manifest
        .get("elements")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|element| element.get("type").and_then(Value::as_str) == Some("PARTSTUDIO"))
        .filter_map(|element| {
            let eid = element.get("id").and_then(Value::as_str)?;
            (!eid.is_empty()
                && eid
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                && seen.insert(eid.to_owned()))
            .then(|| (eid.to_owned(), element.clone()))
        })
        .collect())
}

/// The bundle of Part Studio `eid` alone: the assembly's bundle without its assemblies and
/// other studios, its manifest selecting this one. Referenced documents' members stay.
pub(crate) fn studio_bundle(bytes: &[u8], eid: &str, element: &Value) -> Result<Vec<u8>, Error> {
    let mut manifest = json_member(bytes, "manifest.json")?.unwrap_or(Value::Null);
    let fields = manifest
        .as_object_mut()
        .ok_or_else(|| Error::Decode("the Onshape bundle manifest is not a JSON object".into()))?;
    fields.insert("elements".into(), json!([element]));
    fields.insert("root_element".into(), json!(eid));
    let own = format!("partstudios/{eid}/");
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("manifest.json", zip::write::SimpleFileOptions::default())
        .map_err(zip_error)?;
    zip.write_all(&serde_json::to_vec(&manifest).map_err(zip_error)?)
        .map_err(zip_error)?;
    let mut written = BTreeSet::from(["manifest.json".to_owned()]);
    for index in 0..archive.len() {
        let member = archive.by_index_raw(index).map_err(zip_error)?;
        let Ok(name) = member.name().map(|name| name.into_owned()) else {
            continue;
        };
        let other_studio = name.starts_with("partstudios/") && !name.starts_with(&own);
        if other_studio || name.starts_with("assemblies/") || !written.insert(name) {
            continue;
        }
        zip.raw_copy_file(member).map_err(zip_error)?;
    }
    Ok(zip.finish().map_err(zip_error)?.into_inner())
}

/// A step of cadmpeg's history that is not converted.
pub(crate) struct UnsupportedStep {
    /// The step's feature id in its Part Studio.
    pub feature: String,
    /// The step's name.
    pub step: String,
    /// Whether it is a step of this document, not of a referenced one.
    pub own: bool,
    pub reason: &'static str,
}

/// Every captured Part Studio feature list that reads, and whether one does not. A list that
/// does not read states steps nothing can check.
fn feature_lists(bytes: &[u8]) -> Result<(Vec<(String, Value)>, bool), Error> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(zip_error)?;
    let mut names = Vec::new();
    for index in 0..archive.len() {
        let member = archive.by_index_raw(index).map_err(zip_error)?;
        let Ok(name) = member.name().map(|name| name.into_owned()) else {
            continue;
        };
        if name.contains("partstudios/") && name.ends_with("/features.json") {
            names.push(name);
        }
    }
    let mut lists = Vec::new();
    let mut unread = false;
    for name in names {
        match json_member(bytes, &name) {
            Ok(Some(list)) => lists.push((name, list)),
            Ok(None) | Err(_) => unread = true,
        }
    }
    Ok((lists, unread))
}

/// Whether a Part Studio feature list does not read, so that only Dutchman's own reader, which
/// leaves such a list out by name, can be trusted with the bundle.
pub(crate) fn feature_list_unread(bytes: &[u8]) -> Result<bool, Error> {
    Ok(feature_lists(bytes)?.1)
}

/// The unsuppressed steps of every captured feature list that are not converted.
pub(crate) fn unsupported_steps(bytes: &[u8]) -> Result<Vec<UnsupportedStep>, Error> {
    let mut steps = Vec::new();
    for (list, response) in feature_lists(bytes)?.0 {
        for feature in response
            .get("features")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|feature| super::suppression(feature) != Ok(true))
        {
            let Some(reason) = super::features::not_converted(feature) else {
                continue;
            };
            let text = |key| {
                feature
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            steps.push(UnsupportedStep {
                feature: text("featureId"),
                step: text("name"),
                own: list.starts_with("partstudios/"),
                reason,
            });
        }
    }
    Ok(steps)
}

/// The first step of the design's own studios whose list says it is off while its state depends on
/// the configuration. The list keeps the state of the last edit, which can be the one of another
/// configuration than the saved one.
pub(crate) fn step_off_by_last_edit(bytes: &[u8]) -> Result<Option<String>, Error> {
    let configured = |feature: &Value| {
        feature
            .pointer("/suppressionState/btType")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.starts_with("BTMSuppressionStateConfigured-"))
    };
    Ok(feature_lists(bytes)?
        .0
        .iter()
        .filter(|(list, _)| list.starts_with("partstudios/"))
        .filter_map(|(_, response)| response.get("features")?.as_array())
        .flatten()
        .find(|feature| configured(feature) && super::suppression(feature) == Ok(true))
        .map(|feature| {
            let text = |key| feature.get(key).and_then(Value::as_str);
            text("name")
                .or_else(|| text("featureId"))
                .unwrap_or_default()
                .to_owned()
        }))
}

/// The unsuppressed steps of Part Studio `eid` with an option that cadmpeg's history leaves
/// out while it still states the step.
pub(crate) fn options_left_out(bytes: &[u8], eid: &str) -> Result<Vec<LeftOutOption>, Error> {
    // A list that does not read is named by the reader of its studio.
    let Ok(Some(response)) = json_member(bytes, &format!("partstudios/{eid}/features.json")) else {
        return Ok(Vec::new());
    };
    Ok(response
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|feature| super::suppression(feature) != Ok(true))
        .filter_map(|feature| {
            let option = super::features::dropped_by_codec(feature)?;
            let text = |key| {
                feature
                    .get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            Some(LeftOutOption {
                feature: text("featureId"),
                step: text("name"),
                option,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::io::{Cursor, Write};

    use super::{feature_list_unread, unsupported_steps};

    #[test]
    fn a_list_that_does_not_read_is_left_out_and_noticed() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in [
            (
                "partstudios/a/features.json",
                r#"{"features":[{"featureType":"extrude","featureId":"w","name":"Wall",
                    "parameters":[{"parameterId":"bodyType","value":"THIN"}]},
                    {"featureType":"loft","featureId":"l","name":"Loft"}]}"#,
            ),
            ("references/d/v/e/partstudios/b/features.json", "{"),
            (
                "assemblies/c/features.json",
                r#"{"features":[{"featureType":"mate"}]}"#,
            ),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(data.as_bytes()).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        assert!(feature_list_unread(&bytes).unwrap());
        let steps = unsupported_steps(&bytes).unwrap();
        assert_eq!(steps.len(), 1);
        assert!(steps.iter().all(|step| step.own && step.step == "Wall"));
    }
}
