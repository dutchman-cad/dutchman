use std::io::Write;

use dutchman_core::FeatureStatus;
use serde_json::{json, Value};

use super::*;

fn design(features: Value) -> Value {
    json!({"format": "solidcraft/98", "name": "Block", "units": "mm", "params": [],
        "features": features})
}

fn zipped(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in members {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn read_value(document: &Value) -> SavedDesign {
    read(&serde_json::to_vec(document).unwrap()).unwrap()
}

fn refusal(bytes: &[u8]) -> String {
    read(bytes).unwrap_err().to_string()
}

fn extrude(id: u64, extent: Value) -> Value {
    json!({"id": id, "name": format!("Extrude{id}"), "type": "extrude", "sketch": 1,
        "extent": extent})
}

#[test]
fn a_container_and_bare_json_read_alike() {
    let mut document = design(json!([
        {"id": 1, "name": "Block", "type": "box", "corner": [0.0, 0.0, 0.0], "length": "L",
         "width": "d3 * 2", "height": "L/2 - 10 mm", "param_names": ["d1", "d2", "d3"]}
    ]));
    document["params"] = json!([{"name": "L", "expr": "40 mm", "unit": "mm"}]);
    let bytes = serde_json::to_vec(&document).unwrap();
    let container = zipped(&[("document.json", &bytes), ("container.json", b"{}")]);
    for bytes in [bytes, container] {
        let design = read(&bytes).unwrap();
        let part = &design.parts[0];
        assert_eq!(part.mapping.features.as_ref().unwrap().len(), 1);
        assert_eq!(part.mapping.parameter_values["d1"], "40 mm");
        assert_eq!(part.mapping.parameter_values["d3"], "10 mm");
        assert_eq!(part.mapping.parameter_values["d2"], "20 mm");
        assert_eq!(part.mapping.outcomes[0].status, FeatureStatus::Mapped);
    }
}

#[test]
fn suppressed_and_rolled_back_features_are_left_out() {
    let mut document = design(json!([
        {"id": 1, "name": "A", "type": "box"},
        {"id": 2, "name": "B", "type": "box", "suppressed": true},
        {"id": 3, "name": "C", "type": "box"}
    ]));
    document["marker"] = json!(2);
    let design = read_value(&document);
    let mapping = &design.parts[0].mapping;
    assert_eq!(mapping.features.as_ref().unwrap().len(), 1);
    let statuses: Vec<_> = mapping.outcomes.iter().map(|o| o.status).collect();
    assert_eq!(
        statuses,
        [
            FeatureStatus::Mapped,
            FeatureStatus::LeftOut,
            FeatureStatus::LeftOut
        ]
    );
}

#[test]
fn expressions_follow_units_parameters_and_functions() {
    let mut document = design(json!([]));
    document["params"] = json!([
        {"name": "a", "expr": "b + 1", "unit": "mm"},
        {"name": "b", "expr": "2 in", "unit": "mm"},
        {"name": "half", "expr": "1/2 in", "unit": "mm"},
        {"name": "turn", "expr": "atan2(1; 1)", "unit": "deg"},
        {"name": "n", "expr": "floor(a / (10 mm))", "unit": ""},
        {"name": "w", "expr": "max(a, 3 cm) * cos(60)", "unit": "mm"},
        {"name": "inches", "expr": "2", "unit": "in"},
        {"name": "root", "expr": "sqrt(b^2) + if(gt(b, a), 1, 2,5)", "unit": "mm"}
    ]);
    let notes = read_value(&document).notes;
    // `if(…, 1, 2,5)` has four arguments: inside a call a comma separates them.
    assert!(notes.iter().any(|n| n.contains("\"root\"")), "{notes:?}");
    let mut sources = Vec::new();
    for row in document["params"].as_array().unwrap() {
        sources.push(expr::Source {
            name: row["name"].as_str().unwrap().to_owned(),
            expression: row["expr"].as_str().unwrap().to_owned(),
            unit: row["unit"].as_str().unwrap().to_owned(),
            model: false,
            refused: None,
        });
    }
    let values = expr::resolve(&sources, 1.0);
    let value = |name: &str, kind| expr::reported(values[name].clone().unwrap(), kind);
    assert_eq!(value("a", InputKind::Length), 51.8);
    assert_eq!(value("half", InputKind::Length), 12.7);
    assert_eq!(value("turn", InputKind::Angle), 45.0);
    assert_eq!(value("n", InputKind::Unitless), 5.0);
    assert_eq!(value("w", InputKind::Length), 25.9);
    assert_eq!(value("inches", InputKind::Length), 50.8);
}

#[test]
fn cycles_long_chains_and_deep_nesting_end() {
    let mut params = vec![
        json!({"name": "x", "expr": "y", "unit": "mm"}),
        json!({"name": "y", "expr": "x", "unit": "mm"}),
        json!({"name": "deep", "expr": format!("{}1{}", "(".repeat(500), ")".repeat(500))}),
        json!({"name": "signs", "expr": format!("{}1", "-".repeat(4000))}),
        json!({"name": "p0", "expr": "1", "unit": "mm"}),
    ];
    for i in 1..20_000 {
        params.push(json!({"name": format!("p{i}"), "expr": format!("p{} + 1", i - 1)}));
    }
    params.reverse();
    let mut document = design(json!([]));
    document["params"] = json!(params);
    // A rolled-back or empty design still reports what it could not evaluate.
    let design = read_value(&document);
    assert!(design.notes.iter().any(|n| n.contains("depends on itself")));
    assert!(design.notes.iter().any(|n| n.contains("too deeply")));
}

#[test]
fn only_expressions_read_bare_numbers_in_the_design_unit() {
    // The sizes are the ones `solidcraft-cli eval` gives: 2 by 26.4 by 2 mm, and 76.2 mm.
    let mut document = design(json!([
        {"id": 1, "name": "A", "type": "box", "length": "2", "width": "1 + 1 mm",
         "height": "d1", "param_names": ["d1", "d2", "d3"]},
        {"id": 2, "name": "B", "type": "box", "length": "P", "width": "5 mm", "height": "2"}
    ]));
    document["units"] = json!("in");
    document["params"] = json!([{"name": "P", "expr": "3", "unit": ""}]);
    let design = read_value(&document);
    let part = &design.parts[0];
    let rows = part.mapping.features.as_ref().unwrap();
    let rows = evaluated_rows(rows, &part.parameters).unwrap();
    let size = |row: usize| {
        ["length", "width", "height"].map(|key| rows[row][key].as_str().unwrap().to_owned())
    };
    assert_eq!(size(0), ["2 mm", "26.4 mm", "2 mm"]);
    assert_eq!(size(1), ["76.2 mm", "5 mm", "2 mm"]);
    let value = |name: &str| {
        part.parameters
            .iter()
            .find(|p| p.name == name)
            .unwrap()
            .value
    };
    assert_eq!(value("d1"), Some(2.0));
    assert_eq!(value("d2"), Some(26.4));
}

#[test]
fn literals_are_told_from_expressions() {
    for text in ["2", "-1.5 in", ",5", "2 1/8\"", "=20", "3 mm"] {
        assert!(expr::is_literal(text), "{text}");
    }
    for text in ["1 + 1 mm", "d1", "5' 3\"", "w = 4", "2 3", ""] {
        assert!(!expr::is_literal(text), "{text}");
    }
}

fn length(text: &str) -> Result<f64, String> {
    expr::evaluate(text, &|_| None, InputKind::Length, 1.0).map(expr::rounded)
}

#[test]
fn mixed_numbers_feet_and_leading_commas_are_read() {
    assert_eq!(length("2 1/8\""), Ok(53.975));
    assert_eq!(length("5' 3\""), Ok(1600.2));
    assert_eq!(length("5 ft 3 1/2 in"), Ok(1612.9));
    assert_eq!(length(",5"), Ok(0.5));
    assert_eq!(length("2 * ,5 cm"), Ok(10.0));
    assert_eq!(length("max(1,5)"), Ok(5.0));
    assert_eq!(length("L = 4 mm"), Ok(4.0));
    assert_eq!(length("=2 3"), Ok(6.0));
}

#[test]
fn comparisons_see_close_values_as_equal() {
    let holds = |text: &str| expr::evaluate(text, &|_| None, InputKind::Unitless, 1.0).unwrap();
    assert_eq!(holds("lt(1000000000, 1000000000.5)"), 0.0);
    assert_eq!(holds("le(0.0000000001, 0)"), 1.0);
    assert_eq!(holds("gt(0.0000000001, 0)"), 0.0);
    assert_eq!(holds("ge(0, 0.0000000001)"), 1.0);
    assert_eq!(holds("eq(1, 1.0000000001)"), 1.0);
    assert_eq!(holds("ne(1, 1.0000000001)"), 0.0);
}

#[test]
fn named_inputs_of_references_hardware_and_placements_are_matched() {
    let reference = |d: &str| json!({"edge": [0, 0, 0], "distance": d});
    let mut document = design(json!([
        {"id": 1, "name": "H", "type": "hole", "diameter": "3", "hole": {"type": "simple"},
         "references": [reference("4 mm"), reference("5 mm")],
         "hardware": {"length": "6 mm"},
         "far": {"type": "counterbore", "cb_diameter": "7 mm", "cb_depth": "8 mm"},
         "param_names": ["h1", "h2", "h3", "h4", "h5", "h6"]},
        {"id": 2, "name": "C", "type": "cylinder", "radius": "1", "height": "2",
         "references": [reference("9 mm")], "param_names": ["c1", "c2", "c3"]},
        {"id": 3, "name": "K", "type": "cone", "radius": "1", "top_radius": "1", "height": "2",
         "references": [reference("10 mm")], "param_names": ["k1", "k2", "k3", "k4"]},
        {"id": 4, "name": "M", "type": "combine",
         "placement": [{"type": "rigid", "offset": "11 mm", "angle": "12 deg"}],
         "param_names": ["m1", "m2"]},
        {"id": 5, "name": "F", "type": "sheet_hem", "length": "13 mm", "param_names": ["f1"]},
        {"id": 6, "name": "Z", "type": "from_the_future", "size": "1", "param_names": ["z1"]}
    ]));
    document["params"] = json!([{"name": "uses", "expr": "z1 + 1 mm", "unit": "mm"}]);
    let design = read_value(&document);
    let values = &design.parts[0].mapping.parameter_values;
    for (name, value) in [
        ("h3", "5 mm"),
        ("h4", "6 mm"),
        ("h6", "8 mm"),
        ("c3", "9 mm"),
        ("k4", "10 mm"),
        ("m1", "11 mm"),
        ("m2", "12 deg"),
        ("f1", "13 mm"),
    ] {
        assert_eq!(values[name], value, "{name}");
    }
    let why = "from_the_future feature, which is not supported yet";
    assert!(
        design.notes.iter().any(|n| n.contains(why)),
        "{:?}",
        design.notes
    );
}

#[test]
fn a_frame_member_names_its_profile_dimensions_in_name_order() {
    let document = design(json!([
        {"id": 1, "name": "Rail", "type": "frame_member", "gap": "1.5", "angle": "15",
         "profile": {"source": "library", "profile": {"kind": "channel", "width": "21",
             "height": "40", "web": "4", "flange": "5", "flange_slope": "6"}},
         "param_names": ["d1", "d2", "d3", "d4", "d5", "d6", "d7"]}
    ]));
    let design = read_value(&document);
    let parameters = &design.parts[0].parameters;
    for (name, unit, value) in [
        ("d1", "mm", 5.0),
        ("d2", "deg", 6.0),
        ("d3", "mm", 40.0),
        ("d4", "mm", 4.0),
        ("d5", "mm", 21.0),
        ("d6", "mm", 1.5),
        ("d7", "deg", 15.0),
    ] {
        let parameter = parameters.iter().find(|p| p.name == name).unwrap();
        assert_eq!(parameter.unit, unit, "{name}");
        assert_eq!(parameter.value, Some(value), "{name}");
    }
}

#[test]
fn a_new_component_takes_its_sketch_with_it() {
    let mut document = design(json!([
        {"id": 1, "name": "S", "type": "sketch"},
        {"id": 2, "name": "E", "type": "extrude", "sketch": 1, "component": 7,
         "started_component": 7, "extent": {"distance": "5"}}
    ]));
    document["components"] = json!([{"id": 7, "name": "Component1", "parent": 0}]);
    let design = read_value(&document);
    assert_eq!(design.parts.len(), 1);
    assert_eq!(design.parts[0].name, "Component1");
    let mapping = &design.parts[0].mapping;
    assert_eq!(mapping.features.as_ref().unwrap().len(), 2);
    assert_eq!(mapping.outcomes.len(), 2);
}

#[test]
fn parts_share_the_parameters_and_components_are_capped() {
    let mut document = design(json!([
        {"id": 1, "name": "A", "type": "box", "length": "L"},
        {"id": 2, "name": "B", "type": "box", "component": 5, "length": "W"}
    ]));
    document["params"] = json!([
        {"name": "L", "expr": "1", "unit": "mm"}, {"name": "W", "expr": "2", "unit": "mm"}
    ]);
    let design = read_value(&document);
    assert!(std::sync::Arc::ptr_eq(
        &design.parts[0].parameters,
        &design.parts[1].parameters
    ));
    let read: Vec<_> = design.parts[1].mapping.parameter_values.keys().collect();
    assert_eq!(read, ["W"]);

    let many: Vec<Value> = (1..=1001)
        .map(|i| json!({"id": i, "type": "box", "component": i}))
        .collect();
    let many = serde_json::to_vec(&self::design(json!(many))).unwrap();
    assert!(refusal(&many).contains("1000 components"));
}

#[test]
fn older_formats_keep_what_their_rows_meant() {
    let mut document = design(json!([
        {"id": 1, "name": "S", "type": "sketch", "plane": {"type": "origin", "name": "XZ"}},
        extrude(2, json!({"distance": "1", "distance2": "2", "direction": "negative"})),
        extrude(3, json!({"distance": "-1", "distance2": "2", "direction": "positive"}))
    ]));
    document["format"] = json!("solvecraft/1");
    let design = read_value(&document);
    let mapping = &design.parts[0].mapping;
    assert_eq!(mapping.sketches[0]["plane"]["type"], "custom");
    assert_eq!(
        mapping.sketches[0]["plane"]["plane"]["y_dir"],
        json!([0, 0, 1])
    );
    // The second side followed a negative first distance; today's rows say that by the
    // direction, and SolidCraft's two extents stay where they were.
    let rows = mapping.features.as_ref().unwrap();
    assert_eq!(rows[1]["extent"]["direction"], "positive");
    assert_eq!(rows[2]["extent"]["distance"], "1");
    assert_eq!(rows[2]["extent"]["distance2"], "2");
    assert_eq!(rows[2]["extent"]["direction"], "negative");
    assert!(rows[2]["extent"].get("second_follows_first").is_none());

    document["format"] = json!("solidcraft/98");
    let current = read_value(&document);
    let rows = current.parts[0].mapping.features.as_ref().unwrap();
    assert_eq!(rows[0]["plane"]["type"], "origin");
    assert_eq!(rows[1]["extent"]["direction"], "negative");

    document["format"] = json!("solidcraft/9000");
    assert!(read_value(&document).notes[0].contains("newer SolidCraft"));
}

#[test]
fn several_components_and_moved_ones_are_named() {
    let mut document = design(json!([
        {"id": 1, "name": "A", "type": "box"},
        {"id": 2, "name": "B", "type": "box", "component": 5}
    ]));
    document["components"] = json!([{"id": 5, "name": "Lid", "parent": 0}]);
    let identity = json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]);
    document["occurrences"] = json!([{"id": 6, "component": 5, "transform": identity}]);
    let design = read_value(&document);
    assert_eq!(design.parts.len(), 2);
    assert_eq!(design.parts[1].name, "Lid");
    assert!(design.parts[1].mapping.features.is_ok());
    let (mapping, _) = design.history().unwrap();
    assert!(mapping.features.unwrap_err().contains("several components"));
    assert_eq!(mapping.outcomes[1].name.as_deref(), Some("Lid: B"));

    // Saved matrices are columns: the translation is the last one.
    document["occurrences"][0]["transform"][3][0] = json!(10);
    let moved = read_value(&document);
    assert!(moved.parts[1].mapping.features.is_ok());
    assert_eq!(moved.parts[1].placements[0].transform[0][3], 10.0);
    assert!(!moved.parts[1].stands_in_place());

    document["features"] = json!([{"id": 2, "name": "B", "type": "box", "component": 5}]);
    let (mapping, _) = read_value(&document).history().unwrap();
    assert!(mapping.features.unwrap_err().contains("moved components"));

    document["occurrences"][0]["transform"][0][0] = json!(2);
    let scaled = read_value(&document);
    let why = scaled.parts[0].mapping.features.as_ref().unwrap_err();
    assert!(why.contains("scale or a mirror"));
}

#[test]
fn rows_can_be_given_as_values() {
    let parameters = vec![SavedParameter {
        name: "L".into(),
        expression: "40 mm".into(),
        unit: "mm".into(),
        value: Some(40.0),
        model: false,
        comment: String::new(),
    }];
    let rows = [json!({"type": "box", "name": "A", "corner": ["L/4", 0, 0],
        "length": "L", "width": "L/2 - 10 mm", "height": "3"})];
    let rows = evaluated_rows(&rows, &parameters).unwrap();
    assert_eq!(rows[0]["corner"][0], json!(10.0));
    assert_eq!(rows[0]["length"], "40 mm");
    assert_eq!(rows[0]["width"], "10 mm");
    assert_eq!(rows[0]["height"], "3 mm");
    let unknown = [json!({"type": "box", "name": "A", "length": "missing"})];
    assert!(evaluated_rows(&unknown, &parameters)
        .unwrap_err()
        .contains("missing"));
}

#[test]
fn hostile_files_are_refused() {
    assert!(refusal(b"not a design").contains("could not be read"));
    assert!(refusal(b"{}").contains("not a SolidCraft design"));
    assert!(refusal(b"PK\x03\x04 broken").contains("could not be opened"));
    assert!(refusal(&zipped(&[("other.json", b"{}")])).contains("no document.json"));
    let bomb = vec![b' '; 8 << 20];
    assert!(refusal(&zipped(&[("document.json", &bomb)])).contains("packed more tightly"));
    let deep = format!("{{\"features\": {}{}}}", "[".repeat(5000), "]".repeat(5000));
    assert!(refusal(deep.as_bytes()).contains("could not be read"));
    let twice = design(json!([{"id": 1, "type": "box"}, {"id": 1, "type": "box"}]));
    assert!(refusal(&serde_json::to_vec(&twice).unwrap()).contains("two features"));
    let mut same = design(json!([]));
    same["params"] = json!([{"name": "a", "expr": "1"}, {"name": "a", "expr": "2"}]);
    assert!(refusal(&serde_json::to_vec(&same).unwrap()).contains("two parameters"));
    let cycle = json!({"format": "solidcraft/98", "features": [{"id": 1, "component": 2}],
        "components": [{"id": 2, "parent": 3}, {"id": 3, "parent": 2}]});
    let design = read_value(&cycle);
    assert!(design.parts[0].mapping.features.is_err());
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn the_finished_shape_is_the_sum_of_its_solids() {
    let solid = |volume: f64, x: f64| {
        json!({"closed": true, "volume_mm3": volume, "area_mm2": 6.0, "faces": 6,
            "center_of_mass": [x, 0, 0], "bbox": {"min": [x - 1.0, -1, -1], "max": [x + 1.0, 1, 1]}})
    };
    let surface = json!({"closed": false, "area_mm2": 50.0, "faces": 1});
    let measured = json!({"bodies": [solid(1.0, 0.0), solid(3.0, 4.0), surface]});
    let shape = super::finished::measure("STEP".into(), &measured).unwrap();
    assert_eq!(shape.volume_mm3, 4.0);
    assert_eq!(shape.area_mm2, 12.0);
    assert_eq!(shape.center_mm, [3.0, 0.0, 0.0]);
    assert_eq!((shape.bodies, shape.faces), (2, 12));
    assert_eq!(shape.bbox_mm, [[-1.0, -1.0, -1.0], [5.0, 1.0, 1.0]]);
    let failed = json!({"evaluation_failed": "no"});
    assert!(super::finished::measure(String::new(), &failed).is_err());
    assert!(super::finished::measure(String::new(), &json!({"bodies": []})).is_err());
}

#[test]
fn every_active_step_is_measured_unless_it_cannot_be() {
    use super::finished::{commands, step_measures, wanted};
    let document = json!({"marker": 4, "features": [
        {"id": 1, "name": "S"},
        {"id": 2, "name": "Off", "suppressed": true},
        {"id": 3, "name": "Box"},
        {"id": 4, "name": "Bad"},
        {"id": 5, "name": "Later"}
    ]});
    let steps = wanted(&document);
    let positions: Vec<usize> = steps.iter().map(|step| step.0).collect();
    assert_eq!(positions, [1, 3, 4]);
    assert_eq!(commands(&steps)[2]["params"]["position"], 3);
    let body = json!({"closed": true, "volume_mm3": 8.0, "area_mm2": 24.0, "faces": 6,
        "center_of_mass": [0, 0, 0], "bbox": {"min": [-1, -1, -1], "max": [1, 1, 1]}});
    let answer = |bodies: Value, error: Value| json!({"bodies": bodies, "timeline": [{"id": 1, "error": error}]});
    let results = [
        json!({}),
        answer(json!([]), Value::Null),
        json!({}),
        answer(json!([body]), Value::Null),
        json!({}),
        answer(json!([body]), json!("it failed")),
    ];
    let measured = step_measures(&steps, &results);
    assert_eq!(measured.len(), 2);
    assert_eq!((measured[0].bodies, measured[0].volume_mm3), (0, 0.0));
    assert_eq!((measured[1].id, measured[1].volume_mm3), (3, 8.0));
    assert!(step_measures(&steps, &results[..4]).is_empty());
    let unmeasured = [json!({}), answer(json!([{"closed": true}]), Value::Null)];
    assert!(step_measures(&steps[..1], &unmeasured).is_empty());
}

#[test]
fn a_sketch_two_components_use_is_listed_once_in_timeline_order() {
    let extrude = |id: u64, component: u64| {
        json!({"id": id, "name": format!("E{id}"), "type": "extrude", "sketch": 2,
            "component": component, "extent": {"distance": "5"}})
    };
    let mut document = design(json!([
        {"id": 1, "name": "Root", "type": "box"},
        {"id": 2, "name": "Shared", "type": "sketch"},
        extrude(3, 7),
        extrude(4, 8),
        {"id": 5, "name": "Last", "type": "sketch", "component": 7}
    ]));
    document["components"] =
        json!([{"id": 7, "name": "A", "parent": 0}, {"id": 8, "name": "B", "parent": 0}]);
    let (mapping, _) = read_value(&document).history().unwrap();
    let ids: Vec<_> = mapping
        .outcomes
        .iter()
        .map(|o| o.source_id.as_deref())
        .collect();
    assert_eq!(ids, ["1", "2", "3", "4", "5"].map(Some));
    let sketches: Vec<_> = mapping.sketches.iter().map(|row| &row["id"]).collect();
    assert_eq!(sketches, [2, 5]);
}

/// The values `solidcraft-cli` gives, which the Fusion script is held to as well.
#[test]
fn the_shared_table_of_expressions_holds() {
    let table: Value = serde_json::from_str(include_str!("../../tests/expressions.json")).unwrap();
    let source = |name: &str, row: &Value| expr::Source {
        name: name.to_owned(),
        expression: row["expression"].as_str().unwrap().to_owned(),
        unit: row["unit"].as_str().unwrap().to_owned(),
        model: false,
        refused: None,
    };
    let mut wrong = Vec::new();
    for case in table["cases"].as_array().unwrap() {
        let mut sources: Vec<_> = table["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| source(p["name"].as_str().unwrap(), p))
            .collect();
        sources.push(source("case under test", case));
        let unit = case["unit"].as_str().unwrap();
        let found = expr::resolve(&sources, 1.0)["case under test"]
            .as_ref()
            .ok()
            .map(|value| expr::reported(*value, expr::kind_of_unit(unit)));
        let same = match (found, case.get("value").and_then(Value::as_f64)) {
            (Some(found), Some(value)) => (found - value).abs() <= 1e-9 * value.abs().max(1.0),
            (found, value) => found.is_none() && value.is_none(),
        };
        if !same {
            wrong.push(format!("{} in {unit:?}: {found:?}", case["expression"]));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn full_width_forms_read_as_ascii() {
    assert!(expr::is_literal("\u{ff12}\u{3000}mm"));
    assert!(!expr::is_literal("\u{ff11} \u{ff0b} \u{ff12}"));
    assert_eq!(length("\u{ff11} \u{ff0b} \u{ff12} mm"), Ok(3.0));
}

fn at(x: f64, y: f64, z: f64) -> Value {
    json!([[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [x, y, z, 1]])
}

fn nested() -> Value {
    let mut document = design(json!([
        {"id": 1, "name": "Base", "type": "box", "body_names": ["Body1"]},
        {"id": 2, "name": "Plate", "type": "box", "component": 10, "body_names": ["Body2"]},
        {"id": 3, "name": "Pin", "type": "box", "component": 11, "body_names": ["Body3"]},
        {"id": 4, "name": "Copies", "type": "pattern", "components": [10], "features": [],
         "occurrences": [22]},
        {"id": 5, "name": "More", "type": "pattern", "components": [10], "features": [],
         "occurrences": [23], "suppressed": true}
    ]));
    document["components"] = json!([
        {"id": 10, "name": "Lid", "parent": 0}, {"id": 11, "name": "Pin", "parent": 10}
    ]);
    document["occurrences"] = json!([
        {"id": 20, "component": 10, "parent": 0, "name": "Lid:1", "transform": at(5.0, 0.0, 0.0)},
        {"id": 21, "component": 11, "parent": 10, "name": "Pin:1", "transform": at(0.0, 2.0, 0.0)},
        {"id": 22, "component": 10, "parent": 0, "name": "Lid:2", "transform": at(9.0, 0.0, 0.0)},
        {"id": 23, "component": 10, "parent": 0, "name": "Lid:3", "transform": at(7.0, 0.0, 0.0)}
    ]);
    document
}

#[test]
fn each_component_is_a_part_with_its_places() {
    let design = read_value(&nested());
    let parts = &design.parts;
    assert_eq!(parts.len(), 3);
    assert!(parts[0].stands_in_place());
    assert!(parts.iter().all(|part| part.mapping.features.is_ok()));
    let places = |index: usize| -> Vec<(&str, [f64; 2])> {
        parts[index]
            .placements
            .iter()
            .map(|p| (p.name.as_str(), [p.transform[0][3], p.transform[1][3]]))
            .collect()
    };
    assert_eq!(places(1), [("Lid:1", [5.0, 0.0]), ("Lid:2", [9.0, 0.0])]);
    assert_eq!(
        places(2),
        [("Lid:1/Pin:1", [5.0, 2.0]), ("Lid:2/Pin:1", [9.0, 2.0])]
    );
    // The component patterns are steps, but no part's history.
    assert_eq!(parts[0].mapping.features.as_ref().unwrap().len(), 1);
    let statuses: Vec<_> = parts[0].mapping.outcomes.iter().map(|o| o.status).collect();
    assert_eq!(
        statuses,
        [
            FeatureStatus::Mapped,
            FeatureStatus::LeftOut,
            FeatureStatus::LeftOut
        ]
    );
    assert_eq!(design.part_number("Lid"), Ok(2));
    assert_eq!(design.part_number("3"), Ok(3));
    assert!(design
        .part_number("4")
        .unwrap_err()
        .contains("there is no part 4: this design has 3 parts"));
    let mut twice = nested();
    twice["components"][1]["name"] = json!("Lid");
    assert!(read_value(&twice)
        .part_number("Lid")
        .unwrap_err()
        .contains("2 parts are named"));
}

#[test]
fn a_step_that_reaches_into_another_component_is_named() {
    let why = |step: Value| {
        let mut document = nested();
        let mut step = step;
        step["id"] = json!(9);
        step["name"] = json!("Reach");
        step["component"] = json!(10);
        document["features"].as_array_mut().unwrap().push(step);
        let design = read_value(&document);
        design.parts[1].mapping.features.clone().err()
    };
    assert_eq!(why(json!({"type": "fillet", "body": "Body2"})), None);
    for step in [
        json!({"type": "fillet", "body": "Body1"}),
        json!({"type": "combine", "operation": "join", "target": "Body2", "tools": ["Body3"]}),
        json!({"type": "hole", "participants": ["Body1"]}),
        json!({"type": "cylinder", "operation": "cut", "participants": ["*"]}),
        json!({"type": "pattern", "features": [1]}),
    ] {
        let why = why(step.clone()).unwrap_or_default();
        assert!(why.starts_with("feature \"Reach\": it "), "{step}: {why}");
    }
}

#[test]
fn a_shared_sketch_must_stand_where_the_feature_reads_it() {
    let document = |frame: Option<Value>| {
        let mut extrude = json!({"id": 2, "name": "E", "type": "extrude", "sketch": 1,
            "component": 10, "extent": {"distance": "5"}});
        if let Some(frame) = frame {
            extrude["profile_frame"] = frame;
        }
        let mut document = design(json!([{"id": 1, "name": "S", "type": "sketch"}, extrude]));
        document["components"] = json!([{"id": 10, "name": "Lid", "parent": 0}]);
        document["occurrences"] =
            json!([{"id": 20, "component": 10, "name": "Lid:1", "transform": at(50.0, 0.0, 0.0)}]);
        read_value(&document)
    };
    // Made before the component moved: the shape moved with it.
    assert!(document(Some(at(0.0, 0.0, 0.0))).parts[0]
        .mapping
        .features
        .is_ok());
    let apart = document(None);
    let why = apart.parts[0].mapping.features.as_ref().unwrap_err();
    assert!(why.contains("stands elsewhere"), "{why}");
}

#[test]
fn a_body_moved_between_components_is_refused_by_name() {
    let mut document = nested();
    document["features"].as_array_mut().unwrap().push(
        json!({"id": 9, "name": "Transfer", "type": "body_transfer", "bodies": ["Body1"],
            "from": 0, "to": 10, "component": 10}),
    );
    let design = read_value(&document);
    for part in &design.parts[..2] {
        let why = part.mapping.features.as_ref().unwrap_err();
        assert!(why.contains("body \"Body1\" was moved"), "{why}");
    }
    assert!(design.parts[2].mapping.features.is_ok());
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn a_component_alone_is_a_design_without_components() {
    let mut document = nested();
    document["marker"] = json!(2);
    let alone = super::finished::isolated(&document, 11).unwrap();
    assert!(alone.get("components").is_none() && alone.get("occurrences").is_none());
    assert_eq!(alone["features"].as_array().unwrap().len(), 1);
    assert!(alone["features"][0].get("component").is_none());
    // The pin comes after the marker, so the design alone is rolled back before it too.
    assert_eq!(alone["marker"], 0);
}

#[test]
fn parts_add_up_to_the_whole_as_often_as_they_stand() {
    let shape = |volume: f64, bodies: usize| Finished {
        step: String::new(),
        volume_mm3: volume,
        area_mm2: volume * 6.0,
        bbox_mm: [[0.0; 3]; 2],
        center_mm: [0.0; 3],
        bodies,
        faces: 6 * bodies,
        steps: Vec::new(),
    };
    let (one, whole) = (shape(2.0, 1), shape(6.0, 3));
    assert!(parts_add_up(&whole, &[(&one, 3)]));
    assert!(!parts_add_up(&whole, &[(&one, 2)]));
}

#[test]
fn sheet_steps_carry_the_thickness_and_bend_radius_of_their_rule() {
    let mut document = design(json!([
        {"id": 1, "name": "Base", "type": "sheet_base", "sketch": 1, "rule": "Thin"},
        {"id": 2, "name": "Up", "type": "sheet_flange", "height": "20", "angle": "90"}
    ]));
    document["sheet"] = json!({"active": "Thick", "rules": [
        {"name": "Thin", "thickness": "1", "bend_radius": "Thickness"},
        {"name": "Thick", "thickness": "3", "bend_radius": "3"}]});
    let design = read_value(&document);
    let rows = design.parts[0].mapping.features.as_ref().unwrap();
    let thin = json!({"thickness": "1", "bend_radius": "Thickness"});
    assert_eq!(rows[0]["sheet_rule"], thin);
    assert_eq!(rows[1]["sheet_rule"], thin);
}

#[test]
fn a_sheet_rule_in_inches_is_not_carried() {
    let mut document = design(json!([
        {"id": 1, "name": "Base", "type": "sheet_base", "sketch": 1, "rule": "Thin"}
    ]));
    document["sheet"] = json!({"rules": [
        {"name": "Thin", "thickness": "0.04", "bend_radius": "0.04", "units": "in"}]});
    let design = read_value(&document);
    let rows = design.parts[0].mapping.features.as_ref().unwrap();
    assert!(rows[0].get("sheet_rule").is_none());
}

#[test]
fn thickness_inside_a_sheet_rule_is_the_rules_own() {
    let rows = [
        json!({"id": 1, "name": "Up", "type": "sheet_flange", "height": "20",
        "angle": "90", "sheet_rule": {"thickness": "1.5", "bend_radius": "Thickness * 2"}}),
    ];
    let rows = evaluated_rows(&rows, &[]).unwrap();
    assert_eq!(rows[0]["sheet_rule"]["thickness"], "1.5 mm");
    assert_eq!(rows[0]["sheet_rule"]["bend_radius"], "3 mm");
}
