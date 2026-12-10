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
