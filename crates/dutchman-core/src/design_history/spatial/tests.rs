use super::*;

fn design() -> Value {
    json!({"spatial_sketches":[{"id":"s","owner":"f","profiles":[]}],
        "spatial_sketch_entities":[{"id":"e","sketch":"s","construction":false,
            "roles":[],"definition":{"kind":"free","value":{"kind":"line","value":{
                "start":[1,2,3],"end":[4,6,9]}}}}]})
}

#[test]
fn preserves_solved_line_coordinates() {
    let (_, entities, constraints) = project(&design(), "s").unwrap();
    assert_eq!(
        entities[0]["geometry"]["start"],
        json!({"x":1.0,"y":2.0,"z":3.0})
    );
    assert!(constraints.is_empty());
}

#[test]
fn refuses_regions_unknown_construction_and_unresolved_include() {
    for case in ["region", "construction", "include", "roles", "duplicate"] {
        let mut design = design();
        match case {
            "region" => design["spatial_sketches"][0]["profiles"] = json!([{}]),
            "construction" => design["spatial_sketch_entities"][0]["construction"] = Value::Null,
            "include" => {
                design["spatial_sketch_entities"][0]["definition"] = json!({"kind":"include"})
            }
            "roles" => design["spatial_sketch_entities"][0]["roles"] = json!([{}]),
            _ => {
                let entity = design["spatial_sketch_entities"][0].clone();
                design["spatial_sketch_entities"]
                    .as_array_mut()
                    .unwrap()
                    .push(entity);
            }
        }
        assert!(project(&design, "s").is_err(), "{case}");
    }
}

#[test]
fn parameter_dimensions_keep_their_spatial_operands() {
    let ids = BTreeSet::from([
        "test:design:spatial-sketch-entity#1",
        "test:design:spatial-sketch-entity#2",
    ]);
    let a = "test:design:spatial-sketch-entity#1";
    let b = "test:design:spatial-sketch-entity#2";
    let parameter = json!({"kind":"parameter","value":"test:design:parameter#1"});
    for (relation, family) in [
        (
            json!({"kind":"length","value":{"of":[a],"value":parameter}}),
            "line_length",
        ),
        (
            json!({"kind":"distance","value":{"a":{"kind":"entity","value":a},"b":{"kind":"entity","value":b},"value":parameter}}),
            "point_distance",
        ),
    ] {
        let row = json!({"id":"test:design:constraint#1","relation":relation});
        let projected = constraint_row(&row, "test:design:sketch#1", &ids).unwrap();
        assert_eq!(projected["definition"]["kind"], family);
        assert_eq!(
            projected["definition"]["parameter"],
            "test:design:parameter#1"
        );
        let mut directed = row.clone();
        directed["relation"]["value"]["along"] = json!({"kind":"native"});
        if family == "point_distance" {
            assert!(constraint_row(&directed, "test:design:sketch#1", &ids).is_err());
        }
    }
}
