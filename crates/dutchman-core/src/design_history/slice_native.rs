//! The FreeCAD native records a component slice keeps.
//!
//! A slice leaves native records with the document it was cut from, but what a sketch projects
//! from the model, which sketch a copied dimension comes from, and whether a pad's end at a
//! face is offset are found through a few of them. Those go with the slice, in a namespace of their own: whatever reads a document's
//! `fcstd` records sees none of them.

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::native::{NativeNamespace, NativeRecord};
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::{external_geometry, sketch_copy};

const DOCUMENT: &str = "fcstd";
const SLICE: &str = "fcstdslice";

/// The FreeCAD records of a document, or the ones a slice of it kept.
pub(crate) fn records(ir: &CadIr) -> Option<&NativeNamespace> {
    ir.native
        .namespace(DOCUMENT)
        .or_else(|| ir.native.namespace(SLICE))
}

fn field(record: &NativeRecord, name: &str) -> Option<String> {
    record.field(name)?.as_str().map(str::to_owned)
}

/// Gives `slice`, cut from `source`, the records its sketches are read with.
pub(crate) fn keep(slice: &mut CadIr, source: &CadIr) {
    let Some(native) = records(source) else {
        return;
    };
    let arena = |name: &str| native.arenas().get(name).into_iter().flatten();
    // The names of the edges and corners of each result a sketch projects from.
    let objects = projected_objects(slice);
    // Nothing projected leaves the properties unread: there is one of these calls per component.
    let shapes: Vec<NativeRecord> = arena("properties")
        .take(if objects.is_empty() { 0 } else { usize::MAX })
        .filter(|property| {
            field(property, "name").as_deref() == Some("Shape")
                && field(property, "owner").is_some_and(|owner| objects.contains(&owner))
        })
        .cloned()
        .collect();
    let ids: BTreeSet<String> = shapes.iter().map(|shape| shape.id().to_owned()).collect();
    let maps: Vec<NativeRecord> = arena("element_maps")
        .filter(|map| field(map, "property").is_some_and(|id| ids.contains(&id)))
        .cloned()
        .collect();
    // The constraint lists the slice's dimensions are stored in, and whose they are, where one
    // of its sketches is a copy that names another's by position.
    let copied = sketch_copy::names_positions(slice);
    let stored: BTreeSet<&str> = slice
        .design
        .parameters
        .iter()
        .filter(|_| copied)
        .filter_map(|parameter| parameter.native_ref.as_ref())
        .map(|property| property.as_str())
        .collect();
    let lists: Vec<NativeRecord> = arena("properties")
        .take(if stored.is_empty() { 0 } else { usize::MAX })
        .filter(|property| {
            stored.contains(property.id())
                && field(property, "name").as_deref() == Some("Constraints")
        })
        .cloned()
        .collect();
    let owners: BTreeSet<String> = lists
        .iter()
        .filter_map(|property| field(property, "owner"))
        .collect();
    let sketches: Vec<NativeRecord> = arena("objects")
        .filter(|object| owners.contains(object.id()))
        .cloned()
        .collect();
    // The offsets of the pads and pockets whose ends the design states without one.
    let ended = objects_ending_without_offset(slice);
    let offsets: Vec<NativeRecord> = arena("properties")
        .take(if ended.is_empty() { 0 } else { usize::MAX })
        .filter(|property| {
            matches!(
                field(property, "name").as_deref(),
                Some("Offset" | "Offset2" | "Type")
            ) && field(property, "owner").is_some_and(|owner| ended.contains(&owner))
        })
        .cloned()
        .collect();
    // An arena is kept in the order of its record ids.
    let mut properties = shapes;
    properties.extend(offsets);
    properties.extend(lists);
    properties.sort_by(|a, b| a.id().cmp(b.id()));
    put(slice, "element_maps", maps);
    put(slice, "objects", sketches);
    put(slice, "properties", properties);
}

fn put(slice: &mut CadIr, arena: &str, records: Vec<NativeRecord>) {
    let Some(arena) = NonBlankString::new(arena).filter(|_| !records.is_empty()) else {
        return;
    };
    slice
        .native
        .namespace_mut(cadmpeg_ir::codec_id!("fcstdslice"))
        .arenas_mut()
        .insert(arena, records);
}

/// The native objects of the extrusions in `slice` with an end at the first face, the last
/// face, or a shape that states no offset.
fn objects_ending_without_offset(slice: &CadIr) -> BTreeSet<String> {
    slice
        .design
        .features
        .iter()
        .filter_map(|feature| serde_json::to_value(feature).ok())
        .filter(|feature| {
            ["start", "end"].iter().any(|end| {
                let limit = feature.pointer(&format!("/definition/operation/value/span/{end}"));
                limit.is_some_and(|limit| match limit.get("kind").and_then(Value::as_str) {
                    Some("next" | "last") => true,
                    Some("to_geometry") => {
                        limit.pointer("/value/offset").is_none_or(Value::is_null)
                    }
                    _ => false,
                })
            })
        })
        .filter_map(|feature| Some(feature.get("native_ref")?.as_str()?.to_owned()))
        .collect()
}

/// The native objects of the features `slice`'s sketches project from.
fn projected_objects(slice: &CadIr) -> BTreeSet<String> {
    let features: BTreeSet<String> = slice
        .design
        .sketch_entities
        .iter()
        .filter(|entity| {
            entity
                .source_settings
                .get(external_geometry::LINK_PROPERTY)
                .is_some()
        })
        .filter_map(|entity| serde_json::to_value(entity).ok())
        .flat_map(|entity| external_geometry::picked_features(&entity))
        .collect();
    if features.is_empty() {
        return BTreeSet::new();
    }
    slice
        .design
        .features
        .iter()
        .filter_map(|feature| serde_json::to_value(feature).ok())
        .filter(|feature| {
            feature
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| features.contains(id))
        })
        .filter_map(|feature| Some(feature.get("native_ref")?.as_str()?.to_owned()))
        .collect()
}

#[cfg(all(test, feature = "freecad"))]
mod tests {
    use super::*;

    #[test]
    fn a_slice_keeps_the_offset_and_type_of_a_pad_that_ends_up_to_last() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/freecad-partdesign/pad_up_to_last.FCStd");
        let mut report = crate::Report::default();
        let model = crate::read(crate::Format::FreeCadDocument, &path, &mut report).unwrap();
        let mut slice = CadIr::empty();
        slice.design = model.ir.design.clone();

        keep(&mut slice, &model.ir);

        let pad = slice
            .design
            .features
            .iter()
            .filter_map(|feature| serde_json::to_value(feature).ok())
            .find(|feature| feature.get("name").and_then(Value::as_str) == Some("Bar"))
            .and_then(|feature| Some(feature.get("native_ref")?.as_str()?.to_owned()))
            .unwrap();
        let kept: BTreeSet<String> = records(&slice)
            .and_then(|native| native.arenas().get("properties"))
            .into_iter()
            .flatten()
            .filter(|property| field(property, "owner").as_deref() == Some(pad.as_str()))
            .filter_map(|property| field(property, "name"))
            .collect();
        assert!(kept.contains("Offset"), "{kept:?}");
        assert!(kept.contains("Type"), "{kept:?}");
    }
}
