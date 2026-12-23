//! The model rows of a sketch whose profile is its texts.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::super::json::{kind, payload, rows, text};

/// The text rows of one sketch by entity id, when every solid entity of the sketch is a point
/// or a text that states its letters and its place, and there is such a text. A text beside a
/// curve gives none: the outlines are not known here, so neither are the regions they bound.
pub(super) fn written(entities: &[&Value], sketch: &str) -> Option<BTreeMap<String, Value>> {
    let mut texts = BTreeMap::new();
    for entity in entities {
        if entity.get("construction").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let definition = entity.get("definition")?;
        if super::is_text(entity) {
            let id = text(entity, "id")?;
            texts.insert(id.to_owned(), row(entity, entities, id, sketch)?);
        } else if kind(definition) != Some("free") || kind(payload(definition)) != Some("point") {
            return None;
        }
    }
    (!texts.is_empty()).then_some(texts)
}

/// The row of a text placed at its anchor point. A layout, or a field that is not read here,
/// gives none.
fn row(entity: &Value, entities: &[&Value], id: &str, sketch: &str) -> Option<Value> {
    let form = entity.pointer("/definition/value/form/value")?;
    let stated = |object: &Value, known: &[&str]| {
        object.as_object().is_some_and(|fields| {
            fields
                .iter()
                .all(|(key, value)| value.is_null() || known.contains(&key.as_str()))
        })
    };
    let letters = form.get("text")?;
    if !stated(form, &["text"]) || !stated(letters, &["content", "font", "height", "angle"]) {
        return None;
    }
    let literal = |value: &Value| {
        (kind(value) == Some("literal"))
            .then(|| payload(value).as_f64())
            .flatten()
    };
    let height = literal(letters.get("height")?).filter(|height| *height > 0.0)?;
    let angle = match letters.get("angle") {
        Some(angle) if !angle.is_null() => literal(angle)?,
        _ => 0.0,
    };
    let (family, bold, italic) = face(text(letters, "font")?)?;
    let mut anchors = entities.iter().filter(|point| {
        rows(point, "roles").any(|role| {
            text(role, "of") == Some(id) && role.get("role").and_then(kind) == Some("anchor")
        })
    });
    let (Some(anchor), None) = (anchors.next(), anchors.next()) else {
        return None;
    };
    let definition = anchor.get("definition")?;
    let curve = payload(definition);
    if kind(definition) != Some("free") || kind(curve) != Some("point") {
        return None;
    }
    let u = payload(curve).get("u").and_then(Value::as_f64)?;
    let v = payload(curve).get("v").and_then(Value::as_f64)?;
    let mut geometry = json!({
        "kind": "text",
        "text": text(letters, "content")?,
        "font_family": family,
        "height": height,
        "placement": {"anchor": {"u": u, "v": v}, "rotation": angle},
    });
    let fields = geometry.as_object_mut()?;
    if bold {
        fields.insert("font_weight".to_owned(), json!(700));
    }
    if italic {
        fields.insert("italic".to_owned(), json!(true));
    }
    Some(json!({
        "id": id,
        "sketch": sketch,
        "endpoint_refs": [],
        "geometry": geometry,
        "construction": false,
    }))
}

/// The family, bold and italic of a font. A font can be named by its file, as
/// `Family-Style.ttf`; SolidCraft finds an installed family by its name, spaces aside, and
/// reads a name with a font file extension as a path.
fn face(font: &str) -> Option<(&str, bool, bool)> {
    let Some((stem, extension)) = font.rsplit_once('.') else {
        return Some((font, false, false));
    };
    if !["ttf", "otf"]
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
    {
        return Some((font, false, false));
    }
    if stem.contains(['/', '\\']) {
        return None;
    }
    let Some((family, style)) = stem.rsplit_once('-') else {
        return Some((stem, false, false));
    };
    match style {
        "Regular" => Some((family, false, false)),
        "Bold" => Some((family, true, false)),
        "Italic" => Some((family, false, true)),
        "BoldItalic" => Some((family, true, true)),
        _ => None,
    }
}
