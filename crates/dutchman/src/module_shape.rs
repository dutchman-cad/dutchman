//! Which solids in `shape.step` belong to which body of `history.json`.
//!
//! The STEP writer names each solid or surface model after its body and writes one for each
//! region of the body, so a body can be found by its name. Only a solid body becomes a solid, so
//! a solid and a surface with one name can be told apart too. The writer names no wires, so those
//! are known only when the design has one body. Where that can't be shown for a body, we say so
//! and don't guess from the order.

use serde_json::{json, Value};

/// What the writer makes of a region with faces when it's not a closed solid.
const SURFACE: &str = "SHELL_BASED_SURFACE_MODEL";

/// The items the writer makes of a body that has faces, each named after the body.
const MODELS: &[&str] = &["MANIFOLD_SOLID_BREP", "BREP_WITH_VOIDS", SURFACE];

/// What the writer makes of the edges of a body, without a name.
const WIRES: &str = "EDGE_BASED_WIREFRAME_MODEL";

/// Items the writer leaves unnamed or makes for other things. One of these could be a body we
/// can't tell by name, such as a surface body written as a plain geometric set.
const LOOSE: &[&str] = &["GEOMETRIC_SET", "GEOMETRIC_CURVE_SET"];

/// One entity of the file's data section.
struct Item {
    /// Where in the file it is.
    at: usize,
    entity: String,
    kind: String,
    /// `None` when the file spells the name in a way we can't read.
    name: Option<String>,
}

/// The items of the file that can be a body, in file order.
struct Shape {
    models: Vec<Item>,
    wires: Vec<Item>,
    /// Whether it has other items that could be a body or a part of one.
    loose: bool,
}

impl Shape {
    /// Whether it has items that could be a body and don't say which.
    fn unnamed(&self) -> bool {
        self.loose || !self.wires.is_empty()
    }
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

fn listed(items: &[&Item]) -> Vec<Value> {
    items
        .iter()
        .map(|item| json!({"entity": item.entity, "type": item.kind}))
        .collect()
}

/// The answer when these are all the solids and surface models of a body, or none are.
fn found(items: &[&Item], shape: &Shape) -> Value {
    if !items.is_empty() {
        json!({"state": "found", "items": listed(items)})
    } else if shape.unnamed() {
        not_stated("shape.step has items without a name, and this body could be one of them")
    } else {
        json!({"state": "left_out",
            "reason": "the writer made no solid or surface model for this body"})
    }
}

/// [`found`], for a body whose wires can be in the file too, without a name.
fn found_with_wires(items: &[&Item], shape: &Shape, only: bool) -> Value {
    if only {
        // Only bodies become wires, so all of them are the only body's.
        let mut all: Vec<&Item> = items.iter().copied().chain(&shape.wires).collect();
        all.sort_by_key(|item| item.at);
        if all.is_empty() || !shape.loose {
            return found(&all, shape);
        }
        return found_in_part(
            &all,
            "shape.step has loose points or curves without a name, and some could be this body's",
        );
    }
    if items.is_empty() || !shape.unnamed() {
        return found(items, shape);
    }
    found_in_part(
        items,
        "shape.step has wires or points without a name, and some could be this body's",
    )
}

fn found_in_part(items: &[&Item], reason: &str) -> Value {
    json!({"state": "found_in_part", "items": listed(items), "reason": reason})
}

fn kind(body: &Value) -> Option<&str> {
    body.get("kind").and_then(Value::as_str)
}

/// The name the writer gives the items of a body: its own, or an empty one when it has none.
fn name(body: &Value) -> &str {
    body.get("name").and_then(Value::as_str).unwrap_or_default()
}

/// What `shape.step` says about the body at `at`.
fn place(bodies: &[Value], at: usize, shape: &Shape) -> Value {
    let Some(body) = bodies.get(at) else {
        return not_stated("the body is not in the list");
    };
    let wired = !matches!(kind(body), Some("solid" | "surface"));
    // Every model of the file is one of the only body's.
    if bodies.len() == 1 {
        let models: Vec<&Item> = shape.models.iter().collect();
        return if wired {
            found_with_wires(&models, shape, true)
        } else {
            found(&models, shape)
        };
    }
    if shape.models.iter().any(|item| item.name.is_none()) {
        return not_stated("shape.step has a name we can't read, and it could be this body's");
    }
    let own = name(body);
    let mut same: Vec<&Item> = shape
        .models
        .iter()
        .filter(|item| item.name.as_deref().map(plain) == Some(plain(own)))
        .collect();
    // Only a solid body is ever written as a solid.
    let solid = kind(body) == Some("solid");
    if !solid {
        same.retain(|item| item.kind == SURFACE);
    }
    let sharing: Vec<&Value> = bodies
        .iter()
        .enumerate()
        .filter(|(other, row)| *other != at && plain(name(row)) == plain(own))
        .map(|(_, row)| row)
        .collect();
    let only_solid = solid
        && sharing.iter().all(|row| kind(row) != Some("solid"))
        && same.iter().all(|item| item.kind != SURFACE);
    if sharing.is_empty() || only_solid || same.is_empty() {
        return if wired {
            found_with_wires(&same, shape, false)
        } else {
            found(&same, shape)
        };
    }
    json!({"state": "not_stated", "among": listed(&same), "reason": if own.is_empty() {
        "another body has no name either, so we can't tell whose items these are"
    } else {
        "another body has the same name, so we can't tell whose items these are"
    }})
}

/// A name without its control characters: a file can break a line anywhere in a string, so they
/// don't count in it.
fn plain(name: &str) -> String {
    name.chars().filter(|c| !c.is_ascii_control()).collect()
}

/// The text a string of the file stands for, once its quotes are undone. The writer doubles a
/// backslash and spells what isn't printable ASCII by its code, as `\X2\00E9\X0\` or, past four
/// digits, `\X4\0001F527\X0\`. `None` for any other escape.
fn unescaped(written: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = written;
    while let Some((before, after)) = rest.split_once('\\') {
        out.push_str(before);
        if let Some(after) = after.strip_prefix('\\') {
            out.push('\\');
            rest = after;
            continue;
        }
        let (width, codes) = match (after.strip_prefix("X2\\"), after.strip_prefix("X4\\")) {
            (Some(codes), _) => (4, codes),
            (_, Some(codes)) => (8, codes),
            _ => return None,
        };
        let (codes, after) = codes.split_once("\\X0\\")?;
        out.push_str(&coded(codes, width)?);
        rest = after;
    }
    out.push_str(rest);
    Some(out)
}

/// The characters of a run of hexadecimal codes, each `width` digits long.
fn coded(codes: &str, width: usize) -> Option<String> {
    let digits = codes.as_bytes();
    if digits.is_empty()
        || !digits.len().is_multiple_of(width)
        || !digits.iter().all(u8::is_ascii_hexdigit)
    {
        return None;
    }
    let values = digits
        .chunks(width)
        .map(|code| u32::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok());
    if width == 8 {
        return values.map(|value| char::from_u32(value?)).collect();
    }
    // Four digits are a unit of UTF-16, so two of them can be one character.
    let units = values
        .map(|value| u16::try_from(value?).ok())
        .collect::<Option<Vec<u16>>>()?;
    String::from_utf16(&units).ok()
}

/// The items of a STEP file that can be a body, in the order they are written.
fn read(text: &str) -> Shape {
    let mut shape = Shape {
        models: Vec::new(),
        wires: Vec::new(),
        loose: false,
    };
    let Some((_, data)) = text.split_once("DATA;") else {
        return shape;
    };
    let (mut start, mut quoted) = (0, false);
    for (at, c) in data.char_indices() {
        match c {
            '\'' => quoted = !quoted,
            ';' if !quoted => {
                if let Some(item) = data.get(start..at).and_then(|text| statement(text, at)) {
                    if MODELS.contains(&item.kind.as_str()) {
                        shape.models.push(item);
                    } else if item.kind == WIRES {
                        shape.wires.push(item);
                    } else if LOOSE.contains(&item.kind.as_str())
                        || item.kind.starts_with("TESSELLATED_")
                    {
                        shape.loose = true;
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
fn statement(text: &str, at: usize) -> Option<Item> {
    let (number, rest) = text.trim().strip_prefix('#')?.split_once('=')?;
    let (kind, args) = rest.split_once('(')?;
    let kind = kind.trim();
    if kind.is_empty() || number.trim().parse::<u64>().is_err() {
        return None;
    }
    Some(Item {
        at,
        entity: format!("#{}", number.trim()),
        kind: kind.to_owned(),
        name: unescaped(&first_string(args).unwrap_or_default()),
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

    fn entities(row: &Value) -> Vec<&str> {
        let list = row.get("items").or_else(|| row.get("among"));
        list.unwrap()
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["entity"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn a_name_is_found_by_the_codes_the_writer_spells_it_with() {
        let mut history = history(json!([
            {"id": "b1", "kind": "solid", "name": "Caf\u{e9}"},
            {"id": "b2", "kind": "solid", "name": "\u{1f527} \\X2\\"},
            {"id": "b3", "kind": "solid", "name": "Cafe"},
        ]));
        let text = step(&[
            "MANIFOLD_SOLID_BREP('Cafe',#1)",
            r"MANIFOLD_SOLID_BREP('\X4\0001F527\X0\ \\X2\\',#2)",
            r"MANIFOLD_SOLID_BREP('Caf\X2\00E9\X0\',#3)",
        ]);
        describe_bodies(&mut history, Some(&text));
        let rows = items(&history);
        assert_eq!(entities(rows[0]), ["#12"]);
        assert_eq!(entities(rows[1]), ["#11"]);
        assert_eq!(entities(rows[2]), ["#10"]);
    }

    #[test]
    fn codes_are_read_as_characters_or_not_at_all() {
        assert_eq!(unescaped(r"a\\b").as_deref(), Some(r"a\b"));
        assert_eq!(
            unescaped(r"\X2\00E900DF\X0\!").as_deref(),
            Some("\u{e9}\u{df}!")
        );
        assert_eq!(unescaped(r"\X2\D83DDD27\X0\").as_deref(), Some("\u{1f527}"));
        for odd in [
            r"\X2\00E9",
            r"\X2\00E\X0\",
            r"\X2\\X0\",
            r"\X2\00G9\X0\",
            r"\X2\D83D\X0\",
            r"\X4\00110000\X0\",
            r"\X\E9",
            r"\S\i",
            r"end\",
        ] {
            assert_eq!(unescaped(odd), None, "{odd}");
        }
    }

    #[test]
    fn a_name_that_cannot_be_read_could_be_any_body() {
        let mut history = history(json!([
            {"id": "b1", "kind": "solid", "name": "A"},
            {"id": "b2", "kind": "solid", "name": "B"},
        ]));
        let text = step(&[
            "MANIFOLD_SOLID_BREP('A',#1)",
            r"MANIFOLD_SOLID_BREP('\S\i',#2)",
        ]);
        describe_bodies(&mut history, Some(&text));
        for row in items(&history) {
            assert_eq!(row["state"], "not_stated");
            assert!(row["reason"].as_str().unwrap().contains("can't read"));
        }
    }

    #[test]
    fn a_solid_and_a_surface_with_one_name_are_told_apart_by_the_solid() {
        let bodies = json!([
            {"id": "b1", "kind": "solid", "name": "Twin"},
            {"id": "b2", "kind": "surface", "name": "Twin"},
        ]);
        let mut clear = history(bodies.clone());
        let text = step(&["MANIFOLD_SOLID_BREP('Twin',#1)"]);
        describe_bodies(&mut clear, Some(&text));
        assert_eq!(items(&clear)[0]["state"], "found");
        assert_eq!(entities(items(&clear)[0]), ["#10"]);
        assert_eq!(items(&clear)[1]["state"], "left_out");
        // An open solid is written as a surface model too, so that one could be either's.
        let mut open = history(bodies);
        let text = step(&[
            "MANIFOLD_SOLID_BREP('Twin',#1)",
            "SHELL_BASED_SURFACE_MODEL('Twin',(#2))",
        ]);
        describe_bodies(&mut open, Some(&text));
        let rows = items(&open);
        assert_eq!(rows[0]["state"], "not_stated");
        assert_eq!(entities(rows[0]), ["#10", "#11"]);
        assert_eq!(rows[1]["state"], "not_stated");
        assert_eq!(entities(rows[1]), ["#11"]);
    }

    #[test]
    fn two_solids_with_one_name_list_what_they_are_among() {
        let mut history = history(json!([
            {"id": "b1", "kind": "solid", "name": "Twin"},
            {"id": "b2", "kind": "solid", "name": "Twin"},
            {"id": "b3", "kind": "solid", "name": "Other"},
        ]));
        let text = step(&[
            "MANIFOLD_SOLID_BREP('Twin',#1)",
            "MANIFOLD_SOLID_BREP('Other',#2)",
            "MANIFOLD_SOLID_BREP('Twin',#3)",
        ]);
        describe_bodies(&mut history, Some(&text));
        let rows = items(&history);
        for row in rows.iter().take(2) {
            assert_eq!(row["state"], "not_stated");
            assert_eq!(entities(row), ["#10", "#12"]);
            assert!(row["reason"].as_str().unwrap().contains("the same name"));
        }
        assert_eq!(entities(rows[2]), ["#11"]);
    }

    #[test]
    fn the_only_body_without_a_name_has_the_items_without_one() {
        let mut one = history(json!([
            {"id": "b1", "kind": "solid"},
            {"id": "b2", "kind": "solid", "name": "Lid"},
        ]));
        let text = step(&[
            "MANIFOLD_SOLID_BREP('Lid',#1)",
            "MANIFOLD_SOLID_BREP('',#2)",
        ]);
        describe_bodies(&mut one, Some(&text));
        assert_eq!(items(&one)[0]["state"], "found");
        assert_eq!(entities(items(&one)[0]), ["#11"]);
        let mut two =
            history(json!([{"id": "b1", "kind": "solid"}, {"id": "b2", "kind": "solid"}]));
        describe_bodies(&mut two, Some(&step(&["MANIFOLD_SOLID_BREP('',#1)"])));
        for row in items(&two) {
            assert_eq!(row["state"], "not_stated");
            assert!(row["reason"].as_str().unwrap().contains("no name either"));
        }
    }

    #[test]
    fn the_wires_of_the_only_body_are_its_own() {
        let mut wire = history(json!([{"id": "b1", "kind": "wire"}]));
        let wires = "EDGE_BASED_WIREFRAME_MODEL('',(#1))";
        describe_bodies(&mut wire, Some(&step(&[wires])));
        assert_eq!(
            items(&wire)[0],
            &json!({"state": "found",
                "items": [{"entity": "#10", "type": "EDGE_BASED_WIREFRAME_MODEL"}]})
        );
        let mut mixed = history(json!([{"id": "b1", "kind": "mixed", "name": "Frame"}]));
        let text = step(&[
            wires,
            "SHELL_BASED_SURFACE_MODEL('Frame',(#2))",
            "GEOMETRIC_CURVE_SET('',(#3))",
        ]);
        describe_bodies(&mut mixed, Some(&text));
        let row = items(&mixed)[0];
        assert_eq!(row["state"], "found_in_part");
        assert_eq!(entities(row), ["#10", "#11"]);
        assert!(row["reason"].as_str().unwrap().contains("loose points"));
    }

    #[test]
    fn the_faces_of_a_mixed_body_are_found_by_name_and_its_wires_are_not() {
        let bodies = json!([
            {"id": "b1", "kind": "mixed", "name": "Frame"},
            {"id": "b2", "kind": "solid", "name": "Block"},
            {"id": "b3", "kind": "wire", "name": "Path"},
        ]);
        let faces = "SHELL_BASED_SURFACE_MODEL('Frame',(#1))";
        let block = "MANIFOLD_SOLID_BREP('Block',#2)";
        let mut some = history(bodies.clone());
        let text = step(&[faces, block, "EDGE_BASED_WIREFRAME_MODEL('',(#3))"]);
        describe_bodies(&mut some, Some(&text));
        let rows = items(&some);
        assert_eq!(rows[0]["state"], "found_in_part");
        assert_eq!(entities(rows[0]), ["#10"]);
        assert_eq!(rows[1]["state"], "found");
        assert_eq!(rows[2]["state"], "not_stated");
        // Without any wires in the file, nothing of them is missing here.
        let mut none = history(bodies);
        describe_bodies(&mut none, Some(&step(&[faces, block])));
        let rows = items(&none);
        assert_eq!(rows[0]["state"], "found");
        assert_eq!(rows[2]["state"], "left_out");
    }
}
