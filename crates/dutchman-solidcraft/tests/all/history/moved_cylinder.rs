//! Offset Faces of a hole's wall and a round boss's, on a synthetic tube built in code.

use super::*;

const WALL: &str = "test:face:historical-face#target";
const NOT_PLANAR: &str = "a face that is not planar cannot be moved yet";

/// Replaces the cube's geometry with a tube about Z from 0 to 10.
fn set_tube(g: &mut Value, outer: f64, inner: f64) {
    let shell = g["shells"][0]["id"].clone();
    for arena in [
        "faces", "loops", "coedges", "edges", "vertices", "points", "surfaces", "curves", "pcurves",
    ] {
        g[arena] = json!([]);
    }
    let id = |kind: &str, n: usize| format!("synthetic:tube:{kind}#{n}");
    let mut push = |arena: &str, row: Value| g[arena].as_array_mut().unwrap().push(row);
    let z_axis = json!({"x":0,"y":0,"z":1});
    let x_axis = json!({"x":1,"y":0,"z":0});
    // Surfaces 0 and 1 are the end planes, 2 the outer wall and 3 the bore.
    for (end, z) in [(0, 0), (1, 10)] {
        push(
            "surfaces",
            json!({"id":id("surface",end),"geometry":{"kind":"solved","value":{
            "kind":"plane","origin":{"x":0,"y":0,"z":z},"normal":z_axis,"u_axis":x_axis}}}),
        );
    }
    for (side, radius) in [(0, outer), (1, inner)] {
        push(
            "surfaces",
            json!({"id":id("surface",2 + side),"geometry":{"kind":"solved","value":{
            "kind":"cylinder","origin":{"x":0,"y":0,"z":0},"axis":z_axis,
            "ref_direction":x_axis,"radius":radius}}}),
        );
        for (end, z) in [(0, 0), (1, 10)] {
            let n = 2 * side + end;
            push(
                "curves",
                json!({"id":id("curve",n),"geometry":{"kind":"solved","value":{
                "kind":"circle","center":{"x":0,"y":0,"z":z},"axis":z_axis,
                "ref_direction":x_axis,"radius":radius}}}),
            );
            push(
                "points",
                json!({"id":id("point",n),"position":{"x":radius,"y":0,"z":z}}),
            );
            push(
                "vertices",
                json!({"id":id("vertex",n),"point":id("point",n)}),
            );
            push(
                "edges",
                json!({"id":id("edge",n),
                "carrier":{"curve":id("curve",n),"param_range":[0,std::f64::consts::TAU]},
                "ends":{"start":id("vertex",n),"end":id("vertex",n)}}),
            );
            // Coedge and loop n are on the end face, n + 4 on the wall.
            for wall in [false, true] {
                let k = n + if wall { 4 } else { 0 };
                let forward = ((end == 0) == wall) == (side == 0);
                push(
                    "coedges",
                    json!({"id":id("coedge",k),"edge":id("edge",n),"owner_loop":id("loop",k),
                    "radial_next":id("coedge",(k + 4) % 8),
                    "sense":if forward {"forward"} else {"reversed"},"pcurves":[]}),
                );
                push(
                    "loops",
                    json!({"id":id("loop",k),"face":id("face",if wall {2 + side} else {end}),
                    "boundary":{"kind":"ring","coedges":[id("coedge",k)],"vertex_uses":[]}}),
                );
            }
        }
    }
    // The end faces hold both walls' loops, and each wall both ends'.
    for (face, loops, sense) in [
        (0, [0, 2], "reversed"),
        (1, [1, 3], "forward"),
        (2, [4, 5], "forward"),
        (3, [6, 7], "reversed"),
    ] {
        push(
            "faces",
            json!({"id":id("face",face),"shell":shell,"surface":id("surface",face),"sense":sense,
            "loops":{"kind":"unspecified","loops":[id("loop",loops[0]),id("loop",loops[1])]}}),
        );
    }
    g["shells"][0]["members"] = json!([]);
}

const OUTSIDE: &str = "test:face:historical-face#outside";
const UNCONFIRMED: &str = "could not be confirmed against the source's stored bodies";

/// A wall the input topology states: rims of `radius` about an axis `x` along X, `height` apart.
#[derive(Clone, Copy)]
struct Wall {
    face: &'static str,
    hole: bool,
    radius: f64,
    height: f64,
    x: f64,
}

const BORE: Wall = Wall {
    face: WALL,
    hole: true,
    radius: 3.0,
    height: 10.0,
    x: 0.0,
};
const BOSS: Wall = Wall {
    face: OUTSIDE,
    hole: false,
    radius: 5.0,
    ..BORE
};

/// The wire of a tube of radii 5 and 3 extruded 10 mm, then an offset of `walls` by
/// `distance`. The source's own body is a tube of the radii `result`.
fn offset_wire(walls: &[Wall], distance: f64, result: (f64, f64)) -> Value {
    let selected: Vec<&str> = walls.iter().map(|wall| wall.face).collect();
    // Every row is edited before the first design projection.
    let mut wire = face_wire_with_history(true, |definition| {
        *definition = json!({"kind": "move_face", "value": {"faces": {"kind": "historical", "value": {
            "state": "test:face:feature-input#3", "faces": selected, "native": "synthetic selection"}},
            "motion": {"kind": "offset", "distance": distance}}});
    });
    wire["model"]["sketch_constraints"] = json!([]);
    wire["model"]["sketch_entities"] =
        json!([circle(1, [0.0, 0.0], 5.0), circle(2, [0.0, 0.0], 3.0)]);
    wire["model"]["sketches"][0]["profiles"] = json!([
        [{"entity":"f3d:model:sketch-entity#1","reversed":false}],
        [{"entity":"f3d:model:sketch-entity#2","reversed":false}]
    ]);
    wire["model"]["features"][1]["definition"]["value"]["value"]["profile"] = json!({
        "kind":"planar",
        "value":{"kind":"sketch_selection","value":{
            "sketch":SKETCH,"selections":["inventor:native:profile-selection#1"]}}
    });
    let mut edges = Vec::new();
    let mut rows = Vec::new();
    let mut geometry = Vec::new();
    for (n, wall) in walls.iter().enumerate() {
        for (i, z) in [0.0, wall.height].into_iter().enumerate() {
            let edge = format!("rim{n}{i}");
            let at = |x: f64| json!({"x":wall.x + x,"y":0.0,"z":z});
            rows.push(json!({"edge":edge,"faces":[wall.face],"supports":[],
                "start":at(wall.radius),"end":at(wall.radius),"interior":at(-wall.radius),
                "tangent":{"x":0.0,"y":1.0,"z":0.0}}));
            edges.push(edge);
        }
        let surface = json!({"kind":"cylinder","origin":{"x":wall.x,"y":0,"z":0},
            "axis":{"x":0,"y":0,"z":1},"ref_direction":{"x":1,"y":0,"z":0},"radius":wall.radius});
        geometry.push(json!({"face":wall.face,"surface":surface,"reversed":wall.hole}));
    }
    let state = &mut wire["model"]["feature_input_topologies"][0];
    state["edges"] = json!(edges);
    state["faces"] = json!(selected);
    state["edge_geometry"] = json!(rows);
    state["face_geometry"] = json!(geometry);
    set_tube(&mut wire["geometry"], result.0, result.1);
    wire
}

fn offset_tube(walls: &[Wall], distance: f64, result: (f64, f64)) -> Model {
    cube_model(&offset_wire(walls, distance, result))
}

/// The bore offset by 1 mm, then a step no release writes. `stored` states the body the source
/// keeps right after the offset.
fn offset_then_unsupported(stored: bool) -> Model {
    let mut wire = offset_wire(&[BORE], 1.0, (5.0, 2.0));
    wire["model"]["features"]
        .as_array_mut()
        .unwrap()
        .push(json!({
        "id": "f3d:model:feature#4", "ordinal": 3, "name": "Later", "suppressed": false,
        "dependencies": ["f3d:model:feature#3"], "outputs": [], "source_properties": {},
        "source_content": [], "definition": {"kind": "operation", "value": {"kind": "native",
            "value": {"kind": "Reference blocker", "parameters": {}}}}}));
    let mut model = cube_model(&wire);
    if !stored {
        return model;
    }
    let mut wire = serde_json::to_value(&model.ir).unwrap();
    let records = serde_json::to_value(&model.ir.geometry).unwrap();
    let scope = wire["design"]["scopes"][0]["definition"].clone();
    let offset = wire["design"]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|feature| feature["name"] == "Face extrude")
        .unwrap()["id"]
        .clone();
    let position = json!({"kind":"after","value":{"kind":"feature","value":offset}});
    let evaluations = wire["design"]["evaluations"].as_array_mut().unwrap();
    evaluations.retain(|evaluation| evaluation["of"]["value"] != position);
    evaluations.push(
        json!({"id":"test:offset:evaluation#0","scope":scope,"status":"current",
        "of":{"kind":"state","value":position},
        "content":{"base":{"kind":"empty"},"delta":{"records":records,"removed":[],"names":[],
            "owners":{},"members":{},"instance_bodies":[],"poses":[]}}}),
    );
    evaluations.sort_by_key(|row| row["id"].as_str().unwrap().to_owned());
    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    // Stored states are read from Fusion designs only.
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/generated_unit_cube.f3d");
    let format = dutchman_core::Format::FusionArchive;
    let source = dutchman_core::read(format, &fixture, &mut Report::default()).unwrap();
    model.ir.source.clone_from(&source.ir.source);
    model
}

fn has(document: &Value, kind: &str) -> bool {
    document["features"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["type"] == kind && f["suppressed"] != true)
}

fn kept(document: &Value) -> bool {
    has(document, "offset_face")
}

/// A SolidCraft that can replay the default target these cases use.
fn solidcraft_069() -> Option<PathBuf> {
    solidcraft().filter(|cli| {
        dutchman_solidcraft::SolidCraftVersion::detected(&Verification::With(cli.clone()))
            >= "0.69.0".parse().unwrap()
    })
}

fn checked(cli: &Path, model: &Model, target: &str) -> (Value, Report) {
    let writer = SolidCraftWriter::new()
        .target_version(Some(target.parse().unwrap()))
        .verification(Verification::With(cli.to_owned()))
        .replay(Verification::With(cli.to_owned()));
    convert(model, &writer)
}

#[test]
fn an_offset_cylinder_stays_blocked_without_a_replay() {
    let _integration_test = crate::parallel_test();
    let (document, report) = convert(
        &offset_tube(&[BORE], 1.0, (5.0, 2.0)),
        &SolidCraftWriter::new()
            .target_version(Some("0.69.0".parse().unwrap()))
            .verification(Verification::Off)
            .replay(Verification::Off),
    );
    assert!(!kept(&document), "{document}");
    assert!(history_line(&report).contains(NOT_PLANAR), "{report:?}");
}

#[test]
fn a_distance_that_closes_a_hole_is_refused_before_any_other_way_to_offset_it() {
    let _integration_test = crate::parallel_test();
    // The bore has a radius of 3 mm.
    let (document, report) = convert(
        &offset_tube(&[BORE], 3.0, (5.0, 3.0)),
        &SolidCraftWriter::new()
            .target_version(Some("0.69.0".parse().unwrap()))
            .verification(Verification::Off)
            .replay(Verification::Off),
    );
    assert!(!kept(&document), "{document}");
    assert!(
        history_line(&report).contains("its distance would close the hole"),
        "{report:?}"
    );
}

#[test]
fn a_positive_offset_shrinks_a_hole_and_grows_a_boss() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft_069() else { return };
    // The bore or the outside, the distance, the radii that agree, and those of the other sign.
    for (hole, distance, right, wrong) in [
        (true, 1.0, (5.0, 2.0), (5.0, 4.0)),
        (true, -1.0, (5.0, 4.0), (5.0, 2.0)),
        (false, 1.0, (6.0, 3.0), (4.0, 3.0)),
        (false, -1.0, (4.0, 3.0), (6.0, 3.0)),
    ] {
        let wall = if hole { BORE } else { BOSS };
        for (result, agrees) in [(right, true), (wrong, false)] {
            let model = offset_tube(&[Wall { face: WALL, ..wall }], distance, result);
            let (document, report) = checked(&cli, &model, "0.69.0");
            let case = format!("hole={hole} distance={distance} result={result:?}");
            assert_eq!(kept(&document), agrees, "{case}: {report:?} {document}");
            // A result that differs costs the offset and nothing before it.
            assert!(has(&document, "extrude"), "{case}: {report:?} {document}");
            assert_eq!(
                history_line(&report).contains("verified against the original in SolidCraft"),
                agrees,
                "{case}: {report:?}"
            );
        }
    }
}

#[test]
fn an_offset_cylinder_needs_its_radius_and_both_ends_in_the_replay() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft_069() else { return };
    // The replayed bore has radius 3 and runs from 0 to 10.
    for wall in [
        Wall {
            radius: 3.5,
            ..BORE
        },
        Wall {
            height: 5.0,
            ..BORE
        },
        Wall { x: 0.5, ..BORE },
    ] {
        let model = offset_tube(&[wall], 1.0, (5.0, 2.0));
        let (document, report) = checked(&cli, &model, "0.69.0");
        let case = (wall.radius, wall.height, wall.x);
        assert!(!kept(&document), "{case:?}: {report:?}");
        assert!(history_line(&report).contains(NOT_PLANAR), "{report:?}");
    }
    let model = offset_tube(&[BORE], 1.0, (5.0, 2.0));
    let (document, report) = checked(&cli, &model, "0.68.0");
    assert!(!kept(&document), "{report:?}");
    assert!(
        history_line(&report)
            .contains("offsetting a whole cylindrical face needs SolidCraft 0.69 or newer"),
        "{report:?}"
    );
}

#[test]
fn a_hole_and_a_boss_offset_together_both_move_outward() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft_069() else { return };
    let model = offset_tube(&[BORE, BOSS], 1.0, (6.0, 2.0));
    let (document, report) = checked(&cli, &model, "0.69.0");
    assert!(kept(&document), "{report:?} {document}");
}

#[test]
fn a_history_that_stops_later_keeps_an_offset_only_where_a_stored_state_confirms_it() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = solidcraft_069() else { return };
    for stored in [false, true] {
        let model = offset_then_unsupported(stored);
        let (document, report) = checked(&cli, &model, "0.69.0");
        assert_eq!(kept(&document), stored, "{report:?} {document}");
        assert!(has(&document, "extrude"), "{report:?} {document}");
        assert_eq!(
            format!("{report:?}").contains(UNCONFIRMED),
            !stored,
            "{report:?}"
        );
    }
}
