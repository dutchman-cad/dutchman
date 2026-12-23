//! Which solids in `shape.step` belong to which body of `history.json`.
//!
//! The STEP writer names each solid or surface model after its body and writes one for each
//! region of the body, so a body can be found by its name. Where that can't be shown for a body,
//! we say so and don't guess from the order.

use serde_json::{json, Value};

/// The items the writer makes of a body that has faces, each named after the body.
const MODELS: &[&str] = &[
    "MANIFOLD_SOLID_BREP",
    "BREP_WITH_VOIDS",
    "SHELL_BASED_SURFACE_MODEL",
];

/// Items the writer leaves unnamed or makes for other things. One of these could be a body we
/// can't tell by name, such as a surface body written as a plain geometric set.
const OTHER_MODELS: &[&str] = &[
    "GEOMETRIC_SET",
    "GEOMETRIC_CURVE_SET",
    "EDGE_BASED_WIREFRAME_MODEL",
];

/// One entity of the file's data section.
struct Item {
    entity: String,
    kind: String,
    name: String,
}

/// The models of the file, in file order, and whether it has items we can't match by name.
struct Shape {
    models: Vec<Item>,
    unnamed: bool,
}

/// Adds `shape_items` to every body of `history`. `shape` is the text of `shape.step`, or `None`
/// when no file was written.
pub fn describe_bodies(history: &mut Value, shape: Option<&str>) {
    let shape = shape.map(read);
    let Some(bodies) = history.get_mut("bodies").and_then(Value::as_array_mut) else {
        return;
    };
    let rows: Vec<Value> = (0..bodies.len())
        .map(|at| match &shape {
            Some(shape) => place(bodies, at, shape),
            None => not_stated("there is no shape.step"),
        })
        .collect();
    for (body, row) in bodies.iter_mut().zip(rows) {
        if let Some(fields) = body.as_object_mut() {
            fields.insert("shape_items".to_owned(), row);
        }
    }
}

fn not_stated(reason: &str) -> Value {
    json!({"state": "not_stated", "reason": reason})
}

/// What `shape.step` says about the body at `at`.
fn place(bodies: &[Value], at: usize, shape: &Shape) -> Value {
    let Some(body) = bodies.get(at) else {
        return not_stated("the body is not in the list");
    };
    if !matches!(
        body.get("kind").and_then(Value::as_str),
        Some("solid" | "surface")
    ) {
        return not_stated(
            "a wire or mixed body also writes items that have no name, so its items can't be told apart",
        );
    }
    let found = |items: Vec<&Item>| {
        if items.is_empty() {
            return if shape.unnamed {
                not_stated(
                    "shape.step has items without a name, and this body could be one of them",
                )
            } else {
                json!({"state": "left_out",
                    "reason": "the writer made no solid or surface model for this body"})
            };
        }
        let items: Vec<Value> = items
            .iter()
            .map(|item| json!({"entity": item.entity, "type": item.kind}))
            .collect();
        json!({"state": "found", "items": items})
    };
    // Every model of the file is one of the only body's.
    if bodies.len() == 1 {
        return found(shape.models.iter().collect());
    }
    let Some(name) = body
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
    else {
        return not_stated("the body has no name, and the writer names each solid after its body");
    };
    let Some(written) = written_name(name) else {
        return not_stated("its name has characters we don't match against the file");
    };
    let shared = bodies
        .iter()
        .enumerate()
        .any(|(other, row)| other != at && row.get("name").and_then(Value::as_str) == Some(name));
    if shared {
        return not_stated("another body has the same name");
    }
    found(
        shape
            .models
            .iter()
            .filter(|item| item.name == written)
            .collect(),
    )
}

/// A name as the file holds it once its quotes are undone: backslashes are doubled. Only
/// printable ASCII is matched; the writer spells anything else with escapes.
fn written_name(name: &str) -> Option<String> {
    name.chars()
        .all(|c| ('\u{20}'..='\u{7e}').contains(&c))
        .then(|| name.replace('\\', "\\\\"))
}

/// The solid and surface models of a STEP file, in the order they are written.
fn read(text: &str) -> Shape {
    let mut shape = Shape {
        models: Vec::new(),
        unnamed: false,
    };
    let Some((_, data)) = text.split_once("DATA;") else {
        return shape;
    };
    let (mut start, mut quoted) = (0, false);
    for (at, c) in data.char_indices() {
        match c {
            '\'' => quoted = !quoted,
            ';' if !quoted => {
                if let Some(item) = data.get(start..at).and_then(statement) {
                    if MODELS.contains(&item.kind.as_str()) {
                        shape.models.push(item);
                    } else if OTHER_MODELS.contains(&item.kind.as_str())
                        || item.kind.starts_with("TESSELLATED_")
                    {
                        shape.unnamed = true;
                    }
                }
                start = at + 1;
            }
            _ => {}
        }
    }
    shape
}

/// `#12 = TYPE('name', …)`. A complex entity, which starts with a bracket, is skipped.
fn statement(text: &str) -> Option<Item> {
    let (number, rest) = text.trim().strip_prefix('#')?.split_once('=')?;
    let (kind, args) = rest.split_once('(')?;
    let kind = kind.trim();
    if kind.is_empty() || number.trim().parse::<u64>().is_err() {
        return None;
    }
    Some(Item {
        entity: format!("#{}", number.trim()),
        kind: kind.to_owned(),
        name: first_string(args).unwrap_or_default(),
    })
}

/// The first argument of an entity when it is a string, with its doubled quotes undone.
fn first_string(args: &str) -> Option<String> {
    let mut chars = args.trim_start().strip_prefix('\'')?.chars().peekable();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        if c != '\'' {
            out.push(c);
        } else if chars.peek() == Some(&'\'') {
            chars.next();
            out.push('\'');
        } else {
            return Some(out);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(items: &[&str]) -> String {
        let mut text = String::from("ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n");
        for (index, item) in items.iter().enumerate() {
            text.push_str(&format!("#{} = {item};\n", index + 10));
        }
        text.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        text
    }

    fn history(bodies: Value) -> Value {
        json!({"bodies": bodies})
    }

    fn items(history: &Value) -> Vec<&Value> {
        history["bodies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|body| &body["shape_items"])
            .collect()
    }

    #[test]
    fn one_body_has_the_one_solid_even_without_a_name() {
        let mut history = history(json!([{"id": "b1", "kind": "solid"}]));
        let text = step(&[
            "CARTESIAN_POINT('',(0.,0.,0.))",
            "MANIFOLD_SOLID_BREP('',#9)",
            "GEOMETRIC_SET('',(#10))",
        ]);
        describe_bodies(&mut history, Some(&text));
        assert_eq!(
            items(&history)[0],
            &json!({"state": "found",
                "items": [{"entity": "#11", "type": "MANIFOLD_SOLID_BREP"}]})
        );
    }

    #[test]
    fn several_bodies_are_found_by_name_and_a_split_body_lists_every_solid() {
        let mut history = history(json!([
            {"id": "b1", "kind": "solid", "name": "Base"},
            {"id": "b2", "kind": "solid", "name": "Lid; 'a' \\ b"},
            {"id": "b3", "kind": "solid", "name": "Pin"},
        ]));
        let text = step(&[
            "MANIFOLD_SOLID_BREP('Lid; ''a'' \\\\ b',#1)",
            "MANIFOLD_SOLID_BREP('Base',#2)",
            "BREP_WITH_VOIDS('Pin',#3,(#4))",
            "MANIFOLD_SOLID_BREP('Pin',#5)",
        ]);
        describe_bodies(&mut history, Some(&text));
        let rows = items(&history);
        assert_eq!(
            rows[0]["items"],
            json!([{"entity": "#11", "type": "MANIFOLD_SOLID_BREP"}])
        );
        assert_eq!(
            rows[1]["items"],
            json!([{"entity": "#10", "type": "MANIFOLD_SOLID_BREP"}])
        );
        assert_eq!(
            rows[2]["items"],
            json!([
                {"entity": "#12", "type": "BREP_WITH_VOIDS"},
                {"entity": "#13", "type": "MANIFOLD_SOLID_BREP"}
            ])
        );
    }

    #[test]
    fn a_surface_body_is_found_as_a_surface_model() {
        let mut history = history(json!([
            {"id": "b1", "kind": "solid", "name": "Block"},
            {"id": "b2", "kind": "surface", "name": "Skin"},
        ]));
        let text = step(&[
            "MANIFOLD_SOLID_BREP('Block',#1)",
            "SHELL_BASED_SURFACE_MODEL('Skin',(#2))",
        ]);
        describe_bodies(&mut history, Some(&text));
        assert_eq!(
            items(&history)[1]["items"],
            json!([{"entity": "#11", "type": "SHELL_BASED_SURFACE_MODEL"}])
        );
    }

    #[test]
    fn a_body_the_writer_leaves_out_says_so() {
        let mut history = history(json!([
            {"id": "b1", "kind": "solid", "name": "Block"},
            {"id": "b2", "kind": "solid", "name": "Gone"},
        ]));
        let text = step(&["MANIFOLD_SOLID_BREP('Block',#1)"]);
        describe_bodies(&mut history, Some(&text));
        let rows = items(&history);
        assert_eq!(rows[0]["state"], "found");
        assert_eq!(rows[1]["state"], "left_out");
        assert!(!rows[1]["reason"].as_str().unwrap().is_empty());
    }

    #[test]
    fn what_cannot_be_shown_is_not_stated() {
        let mut history = history(json!([
            {"id": "b1", "kind": "solid", "name": "Twin"},
            {"id": "b2", "kind": "solid", "name": "Twin"},
            {"id": "b3", "kind": "solid"},
            {"id": "b4", "kind": "mixed", "name": "Frame"},
            {"id": "b5", "kind": "surface", "name": "Skin"},
            {"id": "b6", "kind": "solid", "name": "Caf\u{e9}"},
        ]));
        let text = step(&["MANIFOLD_SOLID_BREP('Twin',#1)", "GEOMETRIC_SET('',(#2))"]);
        describe_bodies(&mut history, Some(&text));
        for (at, row) in items(&history).iter().enumerate() {
            assert_eq!(row["state"], "not_stated", "{at}: {row}");
            assert!(!row["reason"].as_str().unwrap().is_empty());
        }
    }

    #[test]
    fn a_design_without_a_shape_file_states_nothing() {
        let mut history = history(json!([{"id": "b1", "kind": "solid", "name": "A"}]));
        describe_bodies(&mut history, None);
        assert_eq!(items(&history)[0]["state"], "not_stated");
    }
}
