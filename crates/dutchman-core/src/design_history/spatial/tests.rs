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
fn refuses_regions_and_unresolved_include() {
    for case in ["region", "include", "roles", "duplicate"] {
        let mut design = design();
        match case {
            "region" => design["spatial_sketches"][0]["profiles"] = json!([{}]),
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

const FUSION: &str = "f3d:design:spatial-sketch#1";

/// [`design`] as the Fusion reader names its sketch.
fn fusion_design() -> Value {
    let mut design = design();
    design["spatial_sketches"][0]["id"] = json!(FUSION);
    design["spatial_sketch_entities"][0]["sketch"] = json!(FUSION);
    design
}

fn derived(mode: &str, source: Value) -> Value {
    json!({"kind":"defined","value":{
        "form":{"kind":"derived","value":{"mode":{"kind":mode},"source":source}},
        "solved":{"kind":"line","value":{"start":[1,2,3],"end":[4,6,9]}}}})
}

fn unread() -> Value {
    json!({"at":{"kind":"input"},"picks":{"kind":"unread"}})
}

#[test]
fn fusion_derived_curves_stay_at_their_solved_positions() {
    let complete = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
        {"target":{"kind":"native","value":{}},"native":1}]}});
    for (mode, source) in [
        ("project", complete.clone()),
        ("intersect", complete.clone()),
        ("include", complete),
        ("include", unread()),
    ] {
        let mut design = fusion_design();
        design["spatial_sketch_entities"][0]["definition"] = derived(mode, source);
        let (_, entities, _) = project(&design, FUSION).unwrap();
        assert_eq!(
            entities[0]["geometry"]["end"],
            json!({"x":4.0,"y":6.0,"z":9.0}),
            "{mode}"
        );
        assert_eq!(entities[0]["frozen"], true, "{mode}");
    }
}

#[test]
fn another_source_still_needs_a_complete_include() {
    for mode in ["project", "include"] {
        let mut design = design();
        design["spatial_sketch_entities"][0]["definition"] = derived(mode, unread());
        assert!(project(&design, "s").is_err(), "{mode}");
    }
}

#[test]
fn a_curve_a_fusion_sketch_cannot_hold_is_left_out_alone() {
    for family in ["hyperbola", "parabola"] {
        let mut design = fusion_design();
        let mut curve = design["spatial_sketch_entities"][0].clone();
        curve["id"] = json!("curve");
        curve["construction"] = Value::Null;
        curve["definition"] = json!({"kind":"free","value":{"kind":"bounded","value":{
            "carrier":{"kind":family}}}});
        design["spatial_sketch_entities"]
            .as_array_mut()
            .unwrap()
            .push(curve.clone());
        let (sketch, entities, _) = project(&design, FUSION).unwrap();
        assert_eq!(entities[0]["geometry"]["kind"], "line", "{family}");
        assert_eq!(entities[1]["geometry"]["kind"], "not_carried", "{family}");
        let why = entities[1]["geometry"]["why"].as_str().unwrap();
        assert!(why.contains(family), "{why}");
        assert!(sketch["construction_notes"].as_array().unwrap().is_empty());

        let mut other = self::design();
        curve["sketch"] = json!("s");
        other["spatial_sketch_entities"]
            .as_array_mut()
            .unwrap()
            .push(curve);
        assert!(project(&other, "s").is_err(), "{family}");
    }
}

#[test]
fn an_unreadable_relation_does_not_drop_fusion_curves() {
    for (relation, family) in [
        (
            json!({"kind":"native","value":{"kind":"f3d:fixed","operands":[]}}),
            "fixed",
        ),
        (json!({"kind":"midpoint","value":{}}), "midpoint"),
    ] {
        let constraint = |sketch: &str| {
            json!([{"id":"c","sketch":sketch,"relation":relation,
                "native_options":{"f3d:state":1},"source_settings":{}}])
        };
        let mut fusion = fusion_design();
        fusion["spatial_sketch_constraints"] = constraint(FUSION);
        let (_, entities, constraints) = project(&fusion, FUSION).unwrap();
        assert_eq!(entities.len(), 1);
        assert_eq!(
            constraints,
            [json!({"id":"c","sketch":FUSION,"definition":{"kind":family}})]
        );
        // Another source counts the relation by its kind.
        let mut other = design();
        other["spatial_sketch_constraints"] = constraint("s");
        let (_, _, constraints) = project(&other, "s").unwrap();
        assert_eq!(constraints.len(), 1, "{family}");
        assert!(
            constraints[0]["definition"].get("entity").is_none(),
            "{family}"
        );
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

fn ellipse_curve(range: Option<Value>) -> Value {
    let mut out = json!({"kind":"bounded","value":{"carrier":{"kind":"ellipse",
        "center":{"x":1.0,"y":2.0,"z":3.0},"axis":{"x":1.0,"y":0.0,"z":0.0},
        "major_direction":{"x":0.0,"y":0.0,"z":1.0},"major_radius":8.0,"minor_radius":5.0}}});
    if let Some(range) = range {
        out["value"]["range"] = range;
    }
    out
}

#[test]
fn ellipses_keep_their_axes_and_interval() {
    let full = curve(&ellipse_curve(None)).unwrap();
    assert_eq!(full["kind"], "ellipse");
    assert_eq!(full["normal"], json!({"x":1.0,"y":0.0,"z":0.0}));
    assert_eq!(full["major_direction"], json!({"x":0.0,"y":0.0,"z":1.0}));
    assert_eq!(full["major_radius"], 8.0);
    assert_eq!(full["minor_radius"], 5.0);
    assert!(full.get("start_angle").is_none());
    let part = curve(&ellipse_curve(Some(json!([0.5, 2.0])))).unwrap();
    assert_eq!(part["start_angle"], 0.5);
    assert_eq!(part["end_angle"], 2.0);
    for range in [json!([2.0, 0.5]), json!([0.5]), json!(["a", 1.0])] {
        assert!(curve(&ellipse_curve(Some(range))).is_err());
    }
}

#[test]
fn a_trimmed_spline_states_its_interval() {
    let carrier = json!({"kind":"nurbs","degree":1,"knots":[0.0,0.0,1.0,1.0],
        "poles":{"kind":"polynomial","points":[]},"periodic":false});
    let whole = curve(&json!({"kind":"bounded","value":{"carrier":carrier}})).unwrap();
    assert!(whole.get("range").is_none());
    let part =
        curve(&json!({"kind":"bounded","value":{"carrier":carrier,"range":[0.25,0.5]}})).unwrap();
    assert_eq!(part["range"], json!([0.25, 0.5]));
    assert_eq!(part["curve"], whole["curve"]);
}

#[test]
fn a_spline_through_fit_points_is_the_curve_it_was_solved_to() {
    for family in ["interpolated", "conic"] {
        let mut source = design();
        let mut spline = source["spatial_sketch_entities"][0].clone();
        spline["id"] = json!("spline");
        spline["definition"] = json!({"kind":"defined","value":{
            "form":{"kind":family,"value":{}},"solved":ellipse_curve(None)}});
        let mut fit = source["spatial_sketch_entities"][0].clone();
        fit["id"] = json!("fit");
        fit["definition"] = json!({"kind":"free","value":{"kind":"point","value":[1,2,3]}});
        fit["roles"] = json!([{"of":"spline","role":{"kind":"fit","value":0}}]);
        let rows = source["spatial_sketch_entities"].as_array_mut().unwrap();
        rows.push(spline);
        rows.push(fit);
        let (_, entities, _) = project(&source, "s").unwrap();
        assert_eq!(entities[1]["geometry"]["kind"], "ellipse", "{family}");
        assert!(entities[1].get("frozen").is_none());
        assert_eq!(entities[2]["geometry"]["kind"], "point");

        // Without the solved curve, its points do not say which curve was drawn.
        source["spatial_sketch_entities"][1]["definition"]["value"]["solved"] = Value::Null;
        assert!(project(&source, "s")
            .unwrap_err()
            .contains("without its solved shape"));
    }
}

#[test]
fn a_straight_distance_between_two_points_keeps_its_parameter() {
    let mut source = related();
    let mut second = source["spatial_sketch_entities"][1].clone();
    second["id"] = json!("q");
    source["spatial_sketch_entities"]
        .as_array_mut()
        .unwrap()
        .push(second);
    source["spatial_sketch_constraints"][1]["relation"]["value"]["b"]["value"] = json!("q");
    let (_, _, constraints) = project(&source, "s").unwrap();
    assert_eq!(
        constraints[1]["definition"],
        json!({"kind":"point_distance","first":"p","second":"q","parameter":"d"})
    );
    // A distance along one axis is not the straight one.
    source["spatial_sketch_constraints"][1]["relation"]["value"]["along"] =
        json!({"kind":"horizontal"});
    let (_, _, constraints) = project(&source, "s").unwrap();
    assert_eq!(constraints[1]["definition"], json!({"kind":"distance"}));
}

#[test]
fn full_circles_retain_their_parameter_zero() {
    let direction = json!({"x":0.0,"y":-1.0,"z":0.0});
    let projected = curve(&json!({"kind":"bounded","value":{"carrier":{
        "kind":"circle","center":{"x":1.0,"y":2.0,"z":3.0},
        "axis":{"x":0.0,"y":0.0,"z":1.0},"ref_direction":direction,"radius":4.0
    }}}))
    .unwrap();
    assert_eq!(projected["kind"], "circle");
    assert_eq!(projected["reference_direction"], direction);
}

#[test]
fn an_unread_native_curve_keeps_its_identity_and_the_solved_neighbors() {
    let mut source = design();
    source["spatial_sketch_entities"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "id":"unread","sketch":"s","construction":false,"roles":[],
            "definition":{"kind":"defined","value":{"form":{"kind":"native","value":"Helix"}}}
        }));
    let (_, entities, _) = project(&source, "s").unwrap();
    assert_eq!(entities.len(), 2);
    assert_eq!(entities[0]["geometry"]["kind"], "line");
    assert_eq!(entities[1]["id"], "unread");
    assert_eq!(
        entities[1]["geometry"],
        json!({"kind":"native","native_kind":"Helix"})
    );
}

#[test]
fn unknown_construction_is_profile_when_picked_and_construction_when_unused() {
    for selected in [None, Some("other"), Some("e"), Some("s")] {
        let mut d = design();
        d["spatial_sketch_entities"][0]["construction"] = Value::Null;
        d["features"] = json!([{"definition":{"operation":{"kind":"sweep","value":{"path":{"picks":{"kind":"named","value":selected.into_iter().map(|id| json!({"target":{"kind":"spatial_sketch_entity","value":id}})).collect::<Vec<_>>()}}}}}}]);
        let result = project(&d, "s");
        if matches!(selected, Some("e" | "s")) {
            let (sketch, entities, _) = result.unwrap();
            assert_eq!(entities[0]["construction"], false);
            assert_eq!(sketch["construction_stated"], false);
            assert!(sketch["construction_notes"].as_array().unwrap().is_empty());
        } else {
            let (sketch, entities, _) = result.unwrap();
            assert_eq!(entities[0]["construction"], true);
            assert_eq!(sketch["construction_notes"].as_array().unwrap().len(), 1);
        }
    }
}

#[test]
fn refused_spatial_carriers_name_the_curve_kind() {
    for family in ["parabola", "hyperbola"] {
        let source = json!({"kind":"bounded","value":{
            "carrier":{"kind":family},"range":[0.,1.]}});
        let reason = curve(&source).unwrap_err();
        assert!(reason.contains(family), "{reason}");
        assert!(reason.contains("bounded"), "{reason}");
    }
}

#[test]
fn spatial_construction_unknown_is_profile_geometry() {
    for state in [Value::Null, json!(false), json!(true)] {
        let mut source = design();
        source["spatial_sketch_entities"][0]["construction"] = state.clone();
        source["features"] = json!([{"selected":"e"}]);
        let (sketch, entities, _) = project(&source, "s").unwrap();
        assert_eq!(entities[0]["construction"], json!(state == json!(true)));
        assert_eq!(sketch.get("construction_stated").is_some(), state.is_null());
    }
}

#[test]
fn mixed_unstated_entities_keep_unused_helpers_and_mark_the_picked_sketch() {
    let mut source = design();
    source["spatial_sketch_entities"][0]["construction"] = Value::Null;
    let mut helper = source["spatial_sketch_entities"][0].clone();
    helper["id"] = json!("helper");
    source["spatial_sketch_entities"]
        .as_array_mut()
        .unwrap()
        .push(helper);
    source["features"] = json!([{"selected":"e"}]);
    let (sketch, entities, _) = project(&source, "s").unwrap();
    assert_eq!(entities[0]["construction"], false);
    assert_eq!(entities[1]["construction"], true);
    assert_eq!(sketch["construction_stated"], false);
    assert_eq!(sketch["construction_notes"].as_array().unwrap().len(), 1);
}

#[test]
fn fixed_relations_keep_only_proven_solved_entities() {
    let mut source = design();
    source["spatial_sketch_constraints"] = json!([{
        "id":"c","sketch":"s","relation":{"kind":"fixed","value":{
            "of":{"kind":"entity","value":"e"}}}
    }]);
    let (_, entities, constraints) = project(&source, "s").unwrap();
    assert_eq!(entities[0]["geometry"]["kind"], "line");
    assert_eq!(
        constraints[0]["definition"],
        json!({"kind":"fixed","entity":"e"})
    );
    source["spatial_sketch_entities"][0]["definition"] = json!({
        "kind":"defined","value":{"form":{"kind":"native","value":"Curve"}}
    });
    assert!(project(&source, "s")
        .unwrap_err()
        .contains("solved geometry"));
    source["spatial_sketch_constraints"][0]["relation"]["value"]["of"]["value"] = json!("missing");
    assert!(project(&source, "s").is_err());
}

/// A line, a point, and the relations SolidWorks states on them: a native along-Z relation
/// with its operand kinds as options, and a dimension from a point to a line.
fn related() -> Value {
    let mut source = design();
    source["spatial_sketch_entities"]
        .as_array_mut()
        .unwrap()
        .push(
            json!({"id":"p","sketch":"s","construction":false,"roles":[],
            "definition":{"kind":"free","value":{"kind":"point","value":[1,2,9]}}}),
        );
    source["spatial_sketch_constraints"] = json!([
        {"id":"along","sketch":"s","relation":{"kind":"native","value":{
            "kind":"sldprt:along_z","operands":[{"kind":"entity","value":"e"}],"values":[]}},
            "native_options":{"sldprt:operand.0.kind":{"kind":"text",
                "value":{"kind":"literal","value":"line"}}},"source_settings":{}},
        {"id":"dimension","sketch":"s","relation":{"kind":"distance","value":{
            "a":{"kind":"entity","value":"p"},"b":{"kind":"entity","value":"e"},
            "along":{"kind":"aligned"},"value":{"kind":"parameter","value":"d"}}},
            "native_options":{},"source_settings":{}}
    ]);
    source
}

#[test]
fn relations_with_no_projected_form_leave_only_their_kind() {
    let (_, entities, constraints) = project(&related(), "s").unwrap();
    assert_eq!(entities.len(), 2);
    // Neither row names the dimension's parameter, so nothing can take it as editable.
    assert_eq!(
        constraints,
        vec![
            json!({"id":"along","sketch":"s",
                "definition":{"kind":"native","native_kind":"sldprt:along_z"}}),
            json!({"id":"dimension","sketch":"s","definition":{"kind":"distance"}}),
        ]
    );
}

#[test]
fn options_drop_only_the_relation_that_holds_them() {
    let mut source = related();
    let mut length = json!({"id":"length","sketch":"s","relation":{"kind":"length","value":{
        "of":["e"],"value":{"kind":"parameter","value":"d"}}}});
    source["spatial_sketch_constraints"]
        .as_array_mut()
        .unwrap()
        .push(length.clone());
    length["id"] = json!("optioned");
    length["native_options"] = json!({"sldprt:flag":{}});
    source["spatial_sketch_constraints"]
        .as_array_mut()
        .unwrap()
        .push(length);
    let (_, _, constraints) = project(&source, "s").unwrap();
    assert_eq!(constraints.len(), 4);
    assert_eq!(
        constraints[2]["definition"],
        json!({"kind":"line_length","entity":"e","parameter":"d"})
    );
    assert_eq!(constraints[3]["definition"], json!({"kind":"length"}));
}

#[test]
fn a_native_relation_name_that_is_not_a_plain_label_is_left_out() {
    let mut source = related();
    source["spatial_sketch_constraints"][0]["relation"]["value"]["kind"] = json!("a/b \"c\"");
    let (_, _, constraints) = project(&source, "s").unwrap();
    assert_eq!(constraints[0]["definition"], json!({"kind":"native"}));
}

#[test]
fn a_sketch_with_a_missing_point_is_still_refused() {
    let mut absent = related();
    absent["spatial_sketch_entities"]
        .as_array_mut()
        .unwrap()
        .retain(|entity| entity["id"] != "p");
    assert!(project(&absent, "s").unwrap_err().contains("p is missing"));

    let mut unread = related();
    unread["spatial_sketch_entities"][1]["definition"]["value"] = json!({"kind":"point"});
    assert_eq!(
        project(&unread, "s").unwrap_err(),
        "a spatial point is missing"
    );

    // Fields that hold an entity id without an operand tag are checked too.
    for relation in [
        json!({"kind":"midpoint","value":{"point":"gone","of":{"kind":"entity","value":"e"}}}),
        json!({"kind":"fixed_length","value":{"of":["e","gone"]}}),
        json!({"kind":"tangent","value":{"a":{"kind":"entity","value":"e"},
            "b":{"kind":"entity","value":"e"},"contact":{"kind":"via","value":"gone"}}}),
    ] {
        let mut source = related();
        source["spatial_sketch_constraints"][0]["relation"] = relation.clone();
        let reason = project(&source, "s").unwrap_err();
        assert!(reason.contains("gone is missing"), "{relation}: {reason}");
    }
}

#[test]
fn a_relation_to_model_geometry_does_not_look_like_a_missing_entity() {
    let mut source = related();
    source["spatial_sketch_constraints"][0]["relation"]["value"]["operands"][0] = json!({
        "kind":"model","value":{"at":{"kind":"input"},"picks":{"kind":"named","value":[
            {"target":{"kind":"native","value":{}}}]}}});
    let (_, _, constraints) = project(&source, "s").unwrap();
    assert_eq!(constraints[0]["definition"]["kind"], "native");
}
