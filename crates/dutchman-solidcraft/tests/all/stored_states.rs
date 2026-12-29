//! Whole conversions of a synthetic Fusion design that stops part way, against the bodies it
//! stores after each step. The design is built in code over cadmpeg's 10 mm example cube.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use dutchman_core::{FeatureStatus, Format, Model, Report, Writer};
use dutchman_solidcraft::{SolidCraftEvaluator, SolidCraftWriter, Verification};
use serde_json::{json, Value};
use zip::ZipArchive;

const SCOPE: &str = "test:design:product-definition#1";

fn feature_id(n: usize) -> String {
    format!("test:design:feature#{n}")
}

/// `geometry` with ids of its own, moved by `x` along X.
fn moved(geometry: &Value, space: &str, x: f64) -> Value {
    fn shift(value: &mut Value, x: f64) {
        match value {
            Value::Object(fields) => {
                for (key, child) in fields {
                    let point = matches!(key.as_str(), "position" | "origin" | "center");
                    if let Some(at) = child.get_mut("x").filter(|_| point) {
                        *at = json!(at.as_f64().unwrap() + x);
                    } else {
                        shift(child, x);
                    }
                }
            }
            Value::Array(rows) => rows.iter_mut().for_each(|row| shift(row, x)),
            _ => {}
        }
    }
    let text = geometry.to_string().replace("synthetic:cube:", space);
    let mut geometry: Value = serde_json::from_str(&text).unwrap();
    shift(&mut geometry, x);
    geometry
}

fn extrude(n: usize) -> Value {
    json!({"kind": "extrude", "value": {
        "profile": {"at": {"kind": "input"}, "picks": {"kind": "named", "value": [
            {"target": {"kind": "sketch", "value": format!("test:design:sketch#{n}")}}]}},
        "direction": {"kind": "profile_normal"}, "origin": {"kind": "profile_plane"},
        "span": {"kind": "between", "start": {"kind": "at_origin"},
            "end": {"kind": "amount", "value": {"kind": "literal", "value": 10.0}}},
        "output": {"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}},
        "native_options": {}, "source_settings": {}}})
}

/// A cube at the origin, a second one whose sketch puts it at x = 50 mm, and a step Dutchman
/// doesn't map. The design stores the second cube at `stored`.
fn design(stored: f64, states: &[usize]) -> Model {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/generated_unit_cube.f3d");
    let mut model =
        dutchman_core::read(Format::FusionArchive, &path, &mut Report::default()).unwrap();
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut wire = dutchman_core::ir_wire::to_value(&cube).unwrap();
    let first = wire["geometry"].clone();
    let second = moved(&first, "synthetic:second:", stored);
    let mut both = first.clone();
    let mut nothing = first.clone();
    for (arena, rows) in both.as_object_mut().unwrap() {
        let more = second[arena].as_array().unwrap().iter().cloned();
        rows.as_array_mut().unwrap().extend(more);
        nothing[arena] = json!([]);
    }
    wire["geometry"] = both;
    let bodies = json!(["synthetic:cube:body#0", "synthetic:second:body#0"]);
    let definitions = wire["model"]["product_definitions"].as_array_mut().unwrap();
    for definition in definitions.iter_mut() {
        definition["bodies"] = json!([]);
    }
    definitions.push(
        json!({"id": SCOPE, "storage": {"kind": "embedded"}, "bom_properties": {},
        "bodies": bodies, "occurrences": [], "instance_bodies": []}),
    );
    let at =
        |n: usize| json!({"kind": "after", "value": {"kind": "feature", "value": feature_id(n)}});
    let state = |n: usize, records: &Value, base: Value| {
        json!({"id": format!("test:design:evaluation#{n}"), "scope": SCOPE, "status": "current",
            "of": {"kind": "state", "value": at(n)},
            "content": {"base": base, "delta": {"records": records, "removed": [], "names": [],
                "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}})
    };
    let feature = |n: usize, name: &str, operation: Value| json!({"id": feature_id(n), "name": name, "definition": {"operation": operation}});
    let members: Vec<Value> = (1..4)
        .map(|n| json!({"kind": "feature", "value": feature_id(n)}))
        .collect();
    let xyz = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    for (n, x) in [(1, 0.0), (2, 50.0)] {
        let id = format!("test:design:sketch#{n}");
        sketches.push(
            json!({"id": id, "owner": feature_id(n), "name": format!("Sketch {n}"),
            "plane": {"kind": "placed", "inputs": [], "after": [], "resolved_in": {},
                "resolved": {"origin": xyz(0.0, 0.0, 0.0), "x_axis": xyz(1.0, 0.0, 0.0),
                    "y_axis": xyz(0.0, 1.0, 0.0), "z_axis": xyz(0.0, 0.0, 1.0)}},
            "solve": {"status": "current"}, "loops": [], "native_options": {},
            "source_settings": {}}),
        );
        let corners = [[x, 0.0], [x + 10.0, 0.0], [x + 10.0, 10.0], [x, 10.0]];
        for k in 0..4 {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            entities.push(
                json!({"id": format!("test:design:sketch-entity#{n}{k}"), "sketch": id,
                "definition": {"kind": "free", "value": {"kind": "line", "value": {
                    "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}}}},
                "roles": [], "native_options": {}, "source_settings": {}}),
            );
        }
    }
    let design = &mut wire["design"];
    design["scopes"] = json!([{"definition": SCOPE, "roots": ["test:design:timeline#1"],
        "active_arrangements": [], "occurrences": {}, "unproduced": [],
        "current": [{"at": at(3), "bodies": bodies, "poses": [], "status": "current"}]}]);
    design["containers"] = json!([{"kind": "ordered", "value": {"id": "test:design:timeline#1",
        "kind": "timeline", "members": members, "folders": [], "rollback": {"kind": "end"}}}]);
    design["features"] = json!([
        feature(1, "First", extrude(1)),
        feature(2, "Second", extrude(2)),
        feature(
            3,
            "Unmapped",
            json!({"kind": "native", "value": {"kind": "f3d:Align",
            "native_options": {}, "source_settings": {}}})
        ),
    ]);
    design["sketches"] = json!(sketches);
    design["sketch_entities"] = json!(entities);
    design["evaluations"] = [
        (1, state(1, &first, json!({"kind": "empty"}))),
        (
            2,
            state(2, &nothing, json!({"kind": "current", "value": at(3)})),
        ),
    ]
    .into_iter()
    .filter(|(n, _)| states.contains(n))
    .map(|(_, state)| state)
    .collect();
    let source = model.ir.source.clone();
    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    model.ir.source = source;
    model
}

/// Answers as SolidCraft does for [`design`]: the extrudes build cubes where their sketches are,
/// and a design without a live extrude holds the source's own bodies.
#[derive(Debug)]
struct Cubes {
    stored: f64,
}

impl SolidCraftEvaluator for Cubes {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        let mut archive = ZipArchive::new(Cursor::new(design)).unwrap();
        let document: Value =
            serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
        let live = document["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|feature| feature["type"] == "extrude" && feature["suppressed"] != true)
            .count();
        let places = match live {
            0 => vec![0.0, self.stored],
            1 => vec![0.0],
            _ => vec![0.0, 50.0],
        };
        let bodies: Vec<Value> = places
            .iter()
            .map(|x| {
                json!({"name": format!("Cube at {x}"), "volume_mm3": 1000.0, "area_mm2": 600.0,
                    "faces": 6, "face_types": {"plane": 6}, "closed": true,
                    "center_of_mass": [x + 5.0, 5.0, 5.0],
                    "bbox": {"min": [x, 0.0, 0.0], "max": [x + 10.0, 10.0, 10.0]}})
            })
            .collect();
        Ok(json!({"bodies": bodies, "timeline": [], "total": {"faces": 6 * places.len()}}))
    }

    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("scripted host without commands".to_owned())
    }
}

/// The names of the kept features that build a body, and why the second one stopped, if it did.
fn converted(stored: f64, writer: &SolidCraftWriter) -> (Vec<String>, Option<String>) {
    let mut report = Report::default();
    writer
        .write(&design(stored, &[1, 2]), &mut Vec::new(), &mut report)
        .unwrap();
    let outcome = report.outcome().unwrap();
    let named = |name: &str| {
        let mut features = outcome.features.iter();
        features
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
    };
    let kept = ["First", "Second", "Unmapped"]
        .into_iter()
        .filter(|name| named(name).status == FeatureStatus::Mapped)
        .map(str::to_owned)
        .collect();
    let second = named("Second");
    let why = (second.status == FeatureStatus::Blocked).then(|| second.reason.clone().unwrap());
    (kept, why)
}

fn assert_displaced_step_stops(writer: impl Fn(f64) -> SolidCraftWriter) {
    // The source has the second cube where its sketch puts it: both steps stay.
    let (kept, why) = converted(50.0, &writer(50.0));
    assert_eq!((kept, why), (vec!["First".into(), "Second".into()], None));
    // The source has it 50 mm further on: the history stops before that step.
    let (kept, why) = converted(100.0, &writer(100.0));
    let why = why.unwrap();
    assert_eq!(kept, ["First"], "{why}");
    assert!(
        why.contains("Second: body differs from the source after this feature")
            && why.contains("box is 50.0 mm off"),
        "{why}"
    );
}

#[test]
fn only_a_step_that_was_compared_loses_its_unchecked_mark() {
    let _integration_test = crate::parallel_test();
    for (states, marked) in [
        (&[1, 2][..], &[][..]),
        (&[1], &["Second"]),
        (&[2], &["First"]),
        (&[], &["First", "Second"]),
    ] {
        let mut report = Report::default();
        SolidCraftWriter::new()
            .evaluator(Arc::new(Cubes { stored: 50.0 }))
            .write(&design(50.0, states), &mut Vec::new(), &mut report)
            .unwrap();
        let unchecked: Vec<&str> = report
            .outcome()
            .unwrap()
            .features
            .iter()
            .filter(|feature| feature.body_unchecked)
            .filter_map(|feature| feature.name.as_deref())
            .collect();
        assert_eq!(unchecked, marked, "states after {states:?}");
    }
}

#[test]
fn a_step_whose_body_is_displaced_stops_the_history() {
    let _integration_test = crate::parallel_test();
    assert_displaced_step_stops(|stored| {
        SolidCraftWriter::new().evaluator(Arc::new(Cubes { stored }))
    });
}

#[test]
fn solidcraft_finds_a_step_whose_body_is_displaced() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = std::env::var_os("SOLIDCRAFT_CLI") else {
        eprintln!("skipped: set SOLIDCRAFT_CLI to replay the design in SolidCraft");
        return;
    };
    assert_displaced_step_stops(|_| {
        SolidCraftWriter::new().verification(Verification::With(cli.clone().into()))
    });
}

/// The outlines, in mm, of 10 mm thick plates: one with two posts, and a tool plate whose first
/// side lies on y = 20 and covers the left post only.
const POSTS: &[[f64; 2]] = &[
    [0.0, 0.0],
    [35.0, 0.0],
    [35.0, 30.0],
    [25.0, 30.0],
    [25.0, 10.0],
    [10.0, 10.0],
    [10.0, 30.0],
    [0.0, 30.0],
];
const TOOL: &[[f64; 2]] = &[[-5.0, 20.0], [15.0, 20.0], [15.0, 30.0], [-5.0, 30.0]];
/// What Fusion leaves of the posts with "Extend Splitting Tool" off: the right post is whole.
const LEFT_TOP: &[[f64; 2]] = &[[0.0, 20.0], [10.0, 20.0], [10.0, 30.0], [0.0, 30.0]];
const ONE_CUT: &[[f64; 2]] = &[
    [0.0, 0.0],
    [35.0, 0.0],
    [35.0, 30.0],
    [25.0, 30.0],
    [25.0, 10.0],
    [10.0, 10.0],
    [10.0, 20.0],
    [0.0, 20.0],
];
/// What the whole plane y = 20 leaves beside [`LEFT_TOP`]: both posts are cut.
const RIGHT_TOP: &[[f64; 2]] = &[[25.0, 20.0], [35.0, 20.0], [35.0, 30.0], [25.0, 30.0]];
const BOTH_CUT: &[[f64; 2]] = &[
    [0.0, 0.0],
    [35.0, 0.0],
    [35.0, 20.0],
    [25.0, 20.0],
    [25.0, 10.0],
    [10.0, 10.0],
    [10.0, 20.0],
    [0.0, 20.0],
];

/// The records of the body `body`: `outline`, counterclockwise, from z = 0 to 10. The other ids
/// are in `space`, and the face on side `i` of the outline has the key `i`.
fn plate(space: &str, body: &str, name: &str, outline: &[[f64; 2]]) -> Value {
    let sides = outline.len();
    let id = |kind: &str, key: &str| format!("synthetic:{space}:{kind}#{key}");
    let numbered = |kind: &str, n: usize| id(kind, &n.to_string());
    let xyz = |[x, y, z]: [f64; 3]| json!({"x": x, "y": y, "z": z});
    let corner = |n: usize| {
        let [x, y] = outline[n % sides];
        [x, y, if n < sides { 0.0 } else { 10.0 }]
    };
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut out = dutchman_core::ir_wire::to_value(&cube).unwrap()["geometry"].clone();
    for rows in out.as_object_mut().unwrap().values_mut() {
        *rows = json!([]);
    }
    let mut add = |arena: &str, row: Value| out[arena].as_array_mut().unwrap().push(row);
    add("bodies", json!({"id": body, "kind": "solid", "name": name}));
    add(
        "regions",
        json!({"id": id("region", "0"), "body": body, "shells": [id("shell", "0")]}),
    );
    add(
        "shells",
        json!({"id": id("shell", "0"), "region": id("region", "0"), "members": []}),
    );
    for n in 0..2 * sides {
        let point = numbered("point", n);
        add("points", json!({"id": point, "position": xyz(corner(n))}));
        add(
            "vertices",
            json!({"id": numbered("vertex", n), "point": point}),
        );
    }
    // The edges around the bottom, around the top, and up each corner.
    let around = |n: usize| (n + 1) % sides;
    for n in 0..3 * sides {
        let at = n % sides;
        let (from, to) = match n / sides {
            0 => (at, around(at)),
            1 => (sides + at, sides + around(at)),
            _ => (at, sides + at),
        };
        let (a, b) = (corner(from), corner(to));
        let along = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let length = along.iter().map(|v| v * v).sum::<f64>().sqrt();
        let curve = numbered("curve", n);
        add(
            "curves",
            json!({"id": curve, "geometry": {"kind": "solved", "value": {"kind": "line",
                "origin": xyz(a), "direction": xyz(along.map(|v| v / length))}}}),
        );
        add(
            "edges",
            json!({"id": numbered("edge", n),
                "carrier": {"curve": curve, "param_range": [0.0, length]},
                "ends": {"start": numbered("vertex", from), "end": numbered("vertex", to)}}),
        );
    }
    // Each face: a point on it, its outward normal, a direction in it, and its boundary
    // counterclockwise about the normal, as edges and whether each runs forward.
    let mut faces = Vec::new();
    for n in 0..sides {
        let ([x, y, _], [to_x, to_y, _]) = (corner(n), corner(around(n)));
        let length = (to_x - x).hypot(to_y - y);
        let normal = [(to_y - y) / length, (x - to_x) / length, 0.0];
        let ring = vec![
            (n, true),
            (2 * sides + around(n), true),
            (sides + n, false),
            (2 * sides + n, false),
        ];
        faces.push((corner(n), normal, [0.0, 0.0, 1.0], ring));
    }
    let bottom = (0..sides).rev().map(|n| (n, false)).collect();
    faces.push((corner(0), [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], bottom));
    let top = (0..sides).map(|n| (sides + n, true)).collect();
    faces.push((corner(sides), [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], top));
    let mut uses: Vec<Vec<String>> = vec![Vec::new(); 3 * sides];
    for (face, (_, _, _, ring)) in faces.iter().enumerate() {
        for (n, (edge, _)) in ring.iter().enumerate() {
            uses[*edge].push(id("coedge", &format!("{face}:{n}")));
        }
    }
    for (face, (origin, normal, u_axis, ring)) in faces.iter().enumerate() {
        let (surface, boundary) = (numbered("surface", face), numbered("loop", face));
        add(
            "surfaces",
            json!({"id": surface, "geometry": {"kind": "solved", "value": {"kind": "plane",
                "origin": xyz(*origin), "normal": xyz(*normal), "u_axis": xyz(*u_axis)}}}),
        );
        let mut coedges = Vec::new();
        for (n, (edge, forward)) in ring.iter().enumerate() {
            let own = id("coedge", &format!("{face}:{n}"));
            let other = uses[*edge].iter().find(|other| **other != own).unwrap();
            add(
                "coedges",
                json!({"id": own, "owner_loop": boundary, "edge": numbered("edge", *edge),
                    "radial_next": other, "sense": if *forward { "forward" } else { "reversed" },
                    "pcurves": []}),
            );
            coedges.push(own);
        }
        add(
            "loops",
            json!({"id": boundary, "face": numbered("face", face),
                "boundary": {"kind": "ring", "coedges": coedges, "vertex_uses": []}}),
        );
        add(
            "faces",
            json!({"id": numbered("face", face), "shell": id("shell", "0"), "surface": surface,
                "sense": "forward", "loops": {"kind": "unspecified", "loops": [boundary]}}),
        );
    }
    out
}

/// The records of `parts` together, each arena in the order of its ids.
fn together(parts: &[&Value]) -> Value {
    let mut out = parts[0].clone();
    for (arena, rows) in out.as_object_mut().unwrap() {
        let rows = rows.as_array_mut().unwrap();
        for part in &parts[1..] {
            rows.extend(part[arena].as_array().unwrap().iter().cloned());
        }
        rows.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    }
    out
}

/// A plate with two posts, a tool plate, and a split of the first by the side of the second that
/// covers the left post only, with "Extend Splitting Tool" off. The body that is split keeps its
/// id, as in Fusion. `later` adds a step Dutchman doesn't map, so that the history stops after
/// the split. The design stores the bodies after `states`.
fn posts_split_by_a_short_face(later: bool, states: &[usize]) -> Model {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/generated_unit_cube.f3d");
    let mut model =
        dutchman_core::read(Format::FusionArchive, &path, &mut Report::default()).unwrap();
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut wire = dutchman_core::ir_wire::to_value(&cube).unwrap();
    let (posts, top, tool) = (
        "synthetic:posts:body#0",
        "synthetic:top:body#0",
        "synthetic:tool:body#0",
    );
    let before = plate("posts", posts, "Posts", POSTS);
    let cutter = plate("tool", tool, "Tool", TOOL);
    let after = plate("rest", posts, "Posts", ONE_CUT);
    let cut_off = plate("top", top, "Posts (1)", LEFT_TOP);
    wire["geometry"] = together(&[&after, &cut_off, &cutter]);
    let mut nothing = before.clone();
    for rows in nothing.as_object_mut().unwrap().values_mut() {
        *rows = json!([]);
    }
    let bodies = json!([posts, tool, top]);
    let definitions = wire["model"]["product_definitions"].as_array_mut().unwrap();
    for definition in definitions.iter_mut() {
        definition["bodies"] = json!([]);
    }
    definitions.push(
        json!({"id": SCOPE, "storage": {"kind": "embedded"}, "bom_properties": {},
        "bodies": bodies, "occurrences": [], "instance_bodies": []}),
    );
    let at =
        |n: usize| json!({"kind": "after", "value": {"kind": "feature", "value": feature_id(n)}});
    let last = if later { 4 } else { 3 };
    let xyz = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
    let mut sketches = Vec::new();
    let mut entities = Vec::new();
    for (n, outline) in [(1, POSTS), (2, TOOL)] {
        let id = format!("test:design:sketch#{n}");
        sketches.push(
            json!({"id": id, "owner": feature_id(n), "name": format!("Sketch {n}"),
            "plane": {"kind": "placed", "inputs": [], "after": [], "resolved_in": {},
                "resolved": {"origin": xyz(0.0, 0.0, 0.0), "x_axis": xyz(1.0, 0.0, 0.0),
                    "y_axis": xyz(0.0, 1.0, 0.0), "z_axis": xyz(0.0, 0.0, 1.0)}},
            "solve": {"status": "current"}, "loops": [], "native_options": {},
            "source_settings": {}}),
        );
        for (k, a) in outline.iter().enumerate() {
            let b = outline[(k + 1) % outline.len()];
            entities.push(
                json!({"id": format!("test:design:sketch-entity#{n}{k}"), "sketch": id,
                "definition": {"kind": "free", "value": {"kind": "line", "value": {
                    "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}}}},
                "roles": [], "native_options": {}, "source_settings": {}}),
            );
        }
    }
    let pick = |made_by: usize, kind: &str, id: &str| {
        json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [{
            "target": {"kind": "feature_result", "value": feature_id(made_by)},
            "resolved": [{"kind": kind, "value": id}]}]}})
    };
    let split = json!({"kind": "split", "value": {"mode": {"kind": "by_tools",
        "targets": pick(1, "body", posts),
        "tools": {"kind": "geometry", "tools": pick(2, "face", "synthetic:tool:face#0"),
            "extend": {"kind": "off"}},
        "kept": {"kind": "all", "value": {"form": "bodies"}}},
        "native_options": {}, "source_settings": {}}});
    let unmapped = json!({"kind": "native", "value": {"kind": "f3d:Align",
        "native_options": {}, "source_settings": {}}});
    let steps = [
        ("Posts", extrude(1)),
        ("Tool", extrude(2)),
        ("Split", split),
        ("Unmapped", unmapped),
    ];
    let members: Vec<Value> = (1..=last)
        .map(|n| json!({"kind": "feature", "value": feature_id(n)}))
        .collect();
    let design = &mut wire["design"];
    design["scopes"] = json!([{"definition": SCOPE, "roots": ["test:design:timeline#1"],
        "active_arrangements": [], "occurrences": {}, "unproduced": [],
        "current": [{"at": at(last), "bodies": bodies, "poses": [], "status": "current"}]}]);
    design["containers"] = json!([{"kind": "ordered", "value": {"id": "test:design:timeline#1",
        "kind": "timeline", "members": members, "folders": [], "rollback": {"kind": "end"}}}]);
    design["features"] = steps
        .iter()
        .take(last)
        .enumerate()
        .map(|(n, (name, operation))| {
            json!({"id": feature_id(n + 1), "name": name,
                "definition": {"operation": operation}})
        })
        .collect();
    design["sketches"] = json!(sketches);
    design["sketch_entities"] = json!(entities);
    design["evaluations"] = [
        (1, before.clone(), json!({"kind": "empty"})),
        (2, together(&[&before, &cutter]), json!({"kind": "empty"})),
        // The bodies after the split are the ones the design ends with.
        (3, nothing, json!({"kind": "current", "value": at(last)})),
    ]
    .into_iter()
    .filter(|(n, _, _)| states.contains(n))
    .map(|(n, records, base)| {
        json!({"id": format!("test:design:evaluation#{n}"), "scope": SCOPE, "status": "current",
            "of": {"kind": "state", "value": at(n)},
            "content": {"base": base, "delta": {"records": records, "removed": [], "names": [],
                "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}})
    })
    .collect();
    let source = model.ir.source.clone();
    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    model.ir.source = source;
    model
}

/// What SolidCraft measures of the plate over `outline`.
fn measured(outline: &[[f64; 2]]) -> Value {
    let (mut area, mut around, mut x, mut y) = (0.0, 0.0, 0.0, 0.0);
    let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for (n, a) in outline.iter().enumerate() {
        let b = outline[(n + 1) % outline.len()];
        let cross = a[0] * b[1] - b[0] * a[1];
        area += cross / 2.0;
        x += (a[0] + b[0]) * cross / 6.0;
        y += (a[1] + b[1]) * cross / 6.0;
        around += (b[0] - a[0]).hypot(b[1] - a[1]);
        low = [low[0].min(a[0]), low[1].min(a[1])];
        high = [high[0].max(a[0]), high[1].max(a[1])];
    }
    let faces = outline.len() + 2;
    json!({"name": format!("Plate at {low:?}"), "volume_mm3": area * 10.0,
        "area_mm2": 2.0 * area + around * 10.0, "faces": faces, "face_types": {"plane": faces},
        "closed": true, "center_of_mass": [x / area, y / area, 5.0],
        "bbox": {"min": [low[0], low[1], 0.0], "max": [high[0], high[1], 10.0]}})
}

/// Answers as SolidCraft does for [`posts_split_by_a_short_face`]: a split cuts the whole body
/// along its plane, both posts, and a design without a live extrude holds the source's bodies.
#[derive(Debug)]
struct Plates;

impl SolidCraftEvaluator for Plates {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        let mut archive = ZipArchive::new(Cursor::new(design)).unwrap();
        let document: Value =
            serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
        let live: Vec<&Value> = document["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|feature| feature["suppressed"] != true)
            .collect();
        for split in live.iter().filter(|feature| feature["type"] == "split") {
            let origin = split["plane"]["plane"]["origin"][1].as_f64().unwrap();
            assert!((origin - 20.0).abs() < 1e-9, "{split}");
        }
        let count = |kind: &str| live.iter().filter(|row| row["type"] == kind).count();
        let outlines = match (count("extrude"), count("split")) {
            (0, _) => vec![ONE_CUT, LEFT_TOP, TOOL],
            (1, _) => vec![POSTS],
            (_, 0) => vec![POSTS, TOOL],
            _ => vec![BOTH_CUT, LEFT_TOP, RIGHT_TOP, TOOL],
        };
        let bodies: Vec<Value> = outlines.into_iter().map(measured).collect();
        let faces: u64 = bodies
            .iter()
            .map(|body| body["faces"].as_u64().unwrap())
            .sum();
        Ok(json!({"bodies": bodies, "timeline": [], "total": {"faces": faces}}))
    }

    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("scripted host without commands".to_owned())
    }
}

/// The written design's features and what became of the source's.
fn split_posts(
    later: bool,
    states: &[usize],
    writer: &SolidCraftWriter,
) -> (Vec<Value>, dutchman_core::Outcome) {
    let (mut bytes, mut report) = (Vec::new(), Report::default());
    writer
        .write(
            &posts_split_by_a_short_face(later, states),
            &mut bytes,
            &mut report,
        )
        .unwrap();
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let document: Value =
        serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
    (
        document["features"].as_array().unwrap().clone(),
        report.outcome().unwrap().clone(),
    )
}

fn split_step(outcome: &dutchman_core::Outcome) -> &dutchman_core::FeatureOutcome {
    let mut features = outcome.features.iter();
    features
        .find(|feature| feature.name.as_deref() == Some("Split"))
        .unwrap()
}

/// SolidCraft cuts both posts where Fusion cut one, so the split must not be written, whether it
/// ends the history or a step after it does. The two extrudes before it are right and stay.
fn assert_the_wrong_split_is_dropped(writer: &SolidCraftWriter) {
    for later in [false, true] {
        let (written, outcome) = split_posts(later, &[1, 2, 3], writer);
        let split = split_step(&outcome);
        let why = split.reason.as_deref().unwrap_or_default();
        assert_eq!(split.status, FeatureStatus::Blocked, "{:?}", outcome.check);
        assert!(
            why.contains("Split: body differs from the source after this feature"),
            "later step {later}: {why}"
        );
        let count = |kind: &str| written.iter().filter(|row| row["type"] == kind).count();
        assert_eq!(
            (count("extrude"), count("split")),
            (2, 0),
            "later step {later}: {why}"
        );
    }
}

fn scripted() -> SolidCraftWriter {
    SolidCraftWriter::new()
        .evaluator(Arc::new(Plates))
        .target_version(Some(dutchman_solidcraft::SolidCraftVersion::V0_52_0))
}

#[test]
fn a_split_by_a_face_over_one_of_two_posts_is_not_kept_when_it_cuts_both() {
    let _integration_test = crate::parallel_test();
    assert_the_wrong_split_is_dropped(&scripted());
}

#[test]
fn solidcraft_finds_that_a_split_over_one_of_two_posts_cuts_both() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = std::env::var_os("SOLIDCRAFT_CLI") else {
        eprintln!("skipped: set SOLIDCRAFT_CLI to replay the design in SolidCraft");
        return;
    };
    let verification = Verification::With(cli.into());
    if dutchman_solidcraft::SolidCraftVersion::detected(&verification)
        < dutchman_solidcraft::SolidCraftVersion::V0_40_0
    {
        eprintln!("skipped: splitting by input faces needs SolidCraft 0.40 or newer");
        return;
    }
    assert_the_wrong_split_is_dropped(&SolidCraftWriter::new().verification(verification));
}

/// Without the bodies Fusion stores after the split, nothing shows that a partial history cuts
/// one post too many. The split stays, and the report has to say that it was not confirmed.
#[test]
fn a_split_over_one_of_two_posts_without_a_stored_result_is_marked_unchecked() {
    let _integration_test = crate::parallel_test();
    let (written, outcome) = split_posts(true, &[1, 2], &scripted());
    let split = split_step(&outcome);
    assert_eq!(split.status, FeatureStatus::Mapped, "{:?}", outcome.check);
    assert!(split.body_unchecked, "{:?}", outcome.check);
    assert!(written.iter().any(|row| row["type"] == "split"));
    let said = matches!(&outcome.check, dutchman_core::Check::Partial(why)
        if why.contains("1 rebuilt feature could not be confirmed"));
    assert!(said, "{:?}", outcome.check);
}

/// With the check off nobody finds the wrong cut, so the split may only be in the suppressed
/// copy beside the original shape, and the report has to say that nothing was checked.
#[test]
fn an_unchecked_split_over_one_of_two_posts_stays_suppressed() {
    let _integration_test = crate::parallel_test();
    let writer = SolidCraftWriter::new()
        .verification(Verification::Off)
        .target_version(Some(dutchman_solidcraft::SolidCraftVersion::V0_52_0));
    for later in [false, true] {
        let (written, outcome) = split_posts(later, &[1, 2, 3], &writer);
        assert_eq!(outcome.mode, dutchman_core::Mode::PartialHistory);
        let split = written.iter().find(|row| row["type"] == "split").unwrap();
        assert_eq!(split["suppressed"], true, "later step {later}");
        let said = match &outcome.check {
            dutchman_core::Check::Unverified(_) => !later,
            dutchman_core::Check::Partial(why) => {
                later && why.contains("prefix unverified") && split_step(&outcome).body_unchecked
            }
            _ => false,
        };
        assert!(said, "later step {later}: {:?}", outcome.check);
    }
}

/// The outline of the solid a mesh is converted to, and what a cut of its corner leaves.
const CONVERTED: &[[f64; 2]] = &[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
const CORNER_CUT: &[[f64; 2]] = &[
    [0.0, 0.0],
    [20.0, 0.0],
    [20.0, 10.0],
    [10.0, 10.0],
    [10.0, 20.0],
    [0.0, 20.0],
];

/// The small sides along the bottom of [`uneven_posts`]: the solid has more than 2,000 edges.
const TEETH: usize = 700;

/// A plate with two posts that end at y = 20, on the right, and at y = `left`, with [`TEETH`]
/// small sides. Side `TEETH + 1` is the end of the right post.
fn uneven_posts(left: f64) -> Vec<[f64; 2]> {
    let tooth = |n: usize| {
        let depth = if n.is_multiple_of(2) { 0.0 } else { -0.02 };
        [35.0 * n as f64 / TEETH as f64, depth]
    };
    let mut outline: Vec<[f64; 2]> = (0..TEETH).map(tooth).collect();
    outline.extend([
        [35.0, 0.0],
        [35.0, 20.0],
        [25.0, 20.0],
        [25.0, 10.0],
        [10.0, 10.0],
        [10.0, left],
        [0.0, left],
    ]);
    outline
}

/// What follows the conversion in [`converted_mesh`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    Nothing,
    /// A split of a large converted solid, [`uneven_posts`], by the end of its shorter post with
    /// "Extend Splitting Tool" on: it cuts the end off the longer one.
    Split,
    /// A cut of a corner of the converted solid.
    Cut,
    /// A step Dutchman doesn't map, which changes no body.
    Unmapped,
}

/// A mesh that Fusion inserts, moves and converts to a solid, as cadmpeg states it when the mesh
/// doesn't last: the solid is in the states after the conversion, the mesh in none.
fn converted_mesh(after: After) -> Model {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures/generated_unit_cube.f3d");
    let mut model =
        dutchman_core::read(Format::FusionArchive, &path, &mut Report::default()).unwrap();
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut wire = dutchman_core::ir_wire::to_value(&cube).unwrap();
    let (body, top) = ("synthetic:solid:body#0", "synthetic:top:body#0");
    let solid = match after {
        After::Split => plate("solid", body, "Solid", &uneven_posts(30.0)),
        _ => plate("solid", body, "Solid", CONVERTED),
    };
    let bodies = match after {
        After::Split => json!([body, top]),
        _ => json!([body]),
    };
    let last = match after {
        After::Split => together(&[
            &plate("rest", body, "Solid", &uneven_posts(20.0)),
            &plate("top", top, "Solid (1)", LEFT_TOP),
        ]),
        After::Cut => plate("rest", body, "Solid", CORNER_CUT),
        After::Nothing | After::Unmapped => solid.clone(),
    };
    let mut nothing = solid.clone();
    for rows in nothing.as_object_mut().unwrap().values_mut() {
        *rows = json!([]);
    }
    wire["geometry"] = last.clone();
    let definitions = wire["model"]["product_definitions"].as_array_mut().unwrap();
    for definition in definitions.iter_mut() {
        definition["bodies"] = json!([]);
    }
    definitions.push(
        json!({"id": SCOPE, "storage": {"kind": "embedded"}, "bom_properties": {},
        "bodies": bodies, "occurrences": [], "instance_bodies": []}),
    );
    let native = |kind: &str| json!({"kind": "native", "value": {"kind": kind, "native_options": {}, "source_settings": {}}});
    let picked = |record: u32| {
        json!({"target": {"kind": "native", "value": {}},
            "native": {"codec": "f3d", "value": {"kind": "integers", "value": [record]}}})
    };
    let at_input =
        |pick: Value| json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": [pick]}});
    let by = json!([
        [1.0, 0.0, 0.0, 3.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0]
    ]);
    let mut steps = vec![
        ("Base Mesh Feature1", native("f3d:Base Mesh Feature")),
        (
            "Modify1",
            json!({"kind": "transform_bodies", "value": {"bodies": at_input(picked(9)),
                "mode": {"kind": "move"}, "transformation": {
                    "steps": [{"kind": "fixed", "value": by}], "resolved": by},
                "native_options": {}, "source_settings": {}}}),
        ),
        (
            "Convert Mesh1",
            json!({"kind": "mesh", "value": {"source": at_input(picked(7)),
                "kind": {"kind": "convert", "value": {"method": {"kind": "faceted"}}},
                "native_options": {}, "source_settings": {}}}),
        ),
    ];
    let mut states = vec![(1, nothing.clone()), (2, nothing), (3, solid)];
    let (mut sketches, mut entities) = (Vec::new(), Vec::new());
    match after {
        After::Nothing => {}
        After::Unmapped => steps.push(("Unmapped", native("f3d:Align"))),
        After::Split => {
            let mut target = picked(5);
            target["resolved"] = json!([{"kind": "body", "value": body}]);
            let mut tool = picked(6);
            let face = format!("synthetic:solid:face#{}", TEETH + 1);
            tool["resolved"] = json!([{"kind": "face", "value": face}]);
            tool["witness"] = json!({"curves": [], "surface": {"kind": "plane",
                "origin": {"x": 35.0, "y": 20.0, "z": 0.0},
                "normal": {"x": 0.0, "y": 1.0, "z": 0.0},
                "u_axis": {"x": 0.0, "y": 0.0, "z": 1.0}}});
            let split = json!({"kind": "split", "value": {"mode": {"kind": "by_tools",
                "targets": at_input(target),
                "tools": {"kind": "geometry", "tools": at_input(tool),
                    "extend": {"kind": "extended"}},
                "kept": {"kind": "all", "value": {"form": "bodies"}}},
                "native_options": {}, "source_settings": {}}});
            steps.push(("Split", split));
            states.push((4, last));
        }
        After::Cut => {
            let mut cut = extrude(4);
            let mut target = picked(5);
            target["resolved"] = json!([{"kind": "body", "value": body}]);
            let mut targets = at_input(target);
            targets["kind"] = json!("selected");
            cut["value"]["output"]["boolean"] =
                json!({"kind": "apply", "op": {"kind": "cut"}, "targets": targets});
            steps.push(("Cut", cut));
            states.push((4, last));
            let id = "test:design:sketch#4";
            let xyz = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
            sketches.push(json!({"id": id, "owner": feature_id(4), "name": "Sketch 4",
                "plane": {"kind": "placed", "inputs": [], "after": [], "resolved_in": {},
                    "resolved": {"origin": xyz(0.0, 0.0, 0.0), "x_axis": xyz(1.0, 0.0, 0.0),
                        "y_axis": xyz(0.0, 1.0, 0.0), "z_axis": xyz(0.0, 0.0, 1.0)}},
                "solve": {"status": "current"}, "loops": [], "native_options": {},
                "source_settings": {}}));
            let corners = [[10.0, 10.0], [25.0, 10.0], [25.0, 25.0], [10.0, 25.0]];
            for (k, a) in corners.iter().enumerate() {
                let b: [f64; 2] = corners[(k + 1) % 4];
                entities.push(
                    json!({"id": format!("test:design:sketch-entity#4{k}"), "sketch": id,
                    "definition": {"kind": "free", "value": {"kind": "line", "value": {
                        "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}}}},
                    "roles": [], "native_options": {}, "source_settings": {}}),
                );
            }
        }
    }
    let at =
        |n: usize| json!({"kind": "after", "value": {"kind": "feature", "value": feature_id(n)}});
    let members: Vec<Value> = (1..=steps.len())
        .map(|n| json!({"kind": "feature", "value": feature_id(n)}))
        .collect();
    let design = &mut wire["design"];
    design["scopes"] = json!([{"definition": SCOPE, "roots": ["test:design:timeline#1"],
        "active_arrangements": [], "occurrences": {}, "unproduced": [],
        "current": [{"at": at(steps.len()), "bodies": bodies, "poses": [],
            "status": "current"}]}]);
    design["containers"] = json!([{"kind": "ordered", "value": {"id": "test:design:timeline#1",
        "kind": "timeline", "members": members, "folders": [], "rollback": {"kind": "end"}}}]);
    design["features"] = steps
        .iter()
        .enumerate()
        .map(|(n, (name, operation))| {
            json!({"id": feature_id(n + 1), "name": name,
                "definition": {"operation": operation}})
        })
        .collect();
    design["sketches"] = json!(sketches);
    design["sketch_entities"] = json!(entities);
    design["evaluations"] = states
        .into_iter()
        .map(|(n, records)| {
            json!({"id": format!("test:design:evaluation#{n}"), "scope": SCOPE,
                "status": "current", "of": {"kind": "state", "value": at(n)},
                "content": {"base": {"kind": "empty"}, "delta": {"records": records,
                    "removed": [], "names": [], "owners": {}, "members": {},
                    "instance_bodies": [], "poses": []}}})
        })
        .collect();
    // Only the steps of a Fusion design are read this way.
    let text = wire
        .to_string()
        .replace("test:design:feature#", "f3d:design:feature#");
    let source = model.ir.source.clone();
    *model.ir = dutchman_core::ir_wire::from_str(&text).unwrap();
    model.ir.source = source;
    model
}

/// The features written for [`converted_mesh`], and the report.
fn converted_mesh_written(after: After, writer: &SolidCraftWriter) -> (Vec<Value>, Report) {
    let (mut bytes, mut report) = (Vec::new(), Report::default());
    writer
        .write(&converted_mesh(after), &mut bytes, &mut report)
        .unwrap();
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let document: Value =
        serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
    (document["features"].as_array().unwrap().clone(), report)
}

fn step_named<'o>(
    outcome: &'o dutchman_core::Outcome,
    name: &str,
) -> &'o dutchman_core::FeatureOutcome {
    let mut features = outcome.features.iter();
    features
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap()
}

/// The conversion holds its stored solid and says so; the steps on the mesh are left out.
fn assert_converted_as_stored(report: &Report) {
    let outcome = report.outcome().unwrap();
    for name in ["Base Mesh Feature1", "Modify1"] {
        let step = step_named(outcome, name);
        assert_eq!(step.status, FeatureStatus::LeftOut, "{:?}", step.reason);
        let why = step.reason.as_deref().unwrap();
        assert!(why.contains("changed no solid"), "{why}");
    }
    let step = step_named(outcome, "Convert Mesh1");
    assert_eq!(step.status, FeatureStatus::Mapped, "{:?}", step.reason);
    assert_eq!(step.reason.as_deref(), Some(dutchman_core::CONVERTED_MESH));
    assert!(step.converted_mesh && step.is_converted_mesh());
    let notes: Vec<_> = report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some("history/converted-mesh-stored"))
        .collect();
    assert_eq!(notes.len(), 1, "{notes:?}");
    let note = notes[0];
    assert_eq!(note.severity, dutchman_core::Severity::Degraded);
    assert!(note
        .detail
        .contains("the mesh isn't in the converted design"));
}

#[test]
fn a_later_cut_works_on_the_stored_solid_of_a_converted_mesh() {
    let _integration_test = crate::parallel_test();
    let writer = SolidCraftWriter::new().verification(Verification::Off);
    let (written, report) = converted_mesh_written(After::Cut, &writer);
    assert_converted_as_stored(&report);
    // The solid at the conversion's place, and the steps on it after that.
    let at = written
        .iter()
        .position(|row| row["name"] == "Convert Mesh1");
    let kinds: Vec<&str> = written[at.unwrap()..]
        .iter()
        .map(|row| row["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds[..3], ["import", "sketch", "extrude"], "{kinds:?}");
    let outcome = report.outcome().unwrap();
    assert_eq!(step_named(outcome, "Cut").status, FeatureStatus::Mapped);
    // The sketch and the cut are rebuilt, the conversion is not.
    assert!(
        report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("2 of 3 features rebuilt")),
        "{report:?}"
    );
}

#[test]
fn a_flat_face_of_a_large_converted_solid_splits_it() {
    let _integration_test = crate::parallel_test();
    let writer = SolidCraftWriter::new()
        .verification(Verification::Off)
        .target_version(Some(dutchman_solidcraft::SolidCraftVersion::V0_52_0));
    let (written, report) = converted_mesh_written(After::Split, &writer);
    assert_converted_as_stored(&report);
    let split = step_named(report.outcome().unwrap(), "Split");
    assert_eq!(split.status, FeatureStatus::Mapped, "{:?}", split.reason);
    let at = written
        .iter()
        .position(|row| row["name"] == "Convert Mesh1")
        .unwrap();
    let split = &written[at + 1];
    assert_eq!(split["type"], "split", "{split}");
    // The end of the shorter post lies at y = 20. The rest keeps the body's name, so the plane
    // looks towards it.
    let plane = &split["plane"]["plane"];
    let across = |axis: &str, n: usize| plane[axis][n].as_f64().unwrap();
    assert!((across("origin", 1) - 20.0).abs() < 1e-9, "{split}");
    let normal_y =
        across("x_dir", 2) * across("y_dir", 0) - across("x_dir", 0) * across("y_dir", 2);
    assert!((normal_y + 1.0).abs() < 1e-9, "{split}");
}

#[test]
fn solidcraft_splits_a_large_converted_solid_by_one_of_its_faces() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = std::env::var_os("SOLIDCRAFT_CLI") else {
        eprintln!("skipped: set SOLIDCRAFT_CLI to replay the design in SolidCraft");
        return;
    };
    let verification = Verification::With(cli.into());
    if dutchman_solidcraft::SolidCraftVersion::detected(&verification)
        < dutchman_solidcraft::SolidCraftVersion::V0_40_0
    {
        eprintln!("skipped: splitting by input faces needs SolidCraft 0.40 or newer");
        return;
    }
    let writer = SolidCraftWriter::new().verification(verification);
    let (written, report) = converted_mesh_written(After::Split, &writer);
    assert_converted_as_stored(&report);
    // Both pieces are the source's.
    let outcome = report.outcome().unwrap();
    assert_eq!(outcome.check, dutchman_core::Check::Verified, "{report:?}");
    assert_eq!(outcome.mode, dutchman_core::Mode::History);
    assert!(written.iter().any(|row| row["type"] == "split"));
}

/// The design has a history of which nothing is rebuilt: it is not a design without one.
fn assert_nothing_rebuilt(outcome: &dutchman_core::Outcome) {
    assert_eq!(outcome.mode, dutchman_core::Mode::Import);
    let why = match &outcome.check {
        dutchman_core::Check::Flattened(why) => why.as_str(),
        _ => "",
    };
    assert!(
        why.contains("none of its steps is rebuilt"),
        "{:?}",
        outcome.check
    );
    assert!(!why.contains("no feature history"), "{why}");
}

#[test]
fn a_design_that_ends_with_a_converted_mesh_says_that_nothing_is_rebuilt() {
    let _integration_test = crate::parallel_test();
    let writer = SolidCraftWriter::new().verification(Verification::Off);
    let (written, report) = converted_mesh_written(After::Nothing, &writer);
    assert_converted_as_stored(&report);
    let live = written.iter().filter(|row| row["suppressed"] != true);
    let live: Vec<&Value> = live.map(|row| &row["type"]).collect();
    assert_eq!(live, ["import"]);
    let outcome = report.outcome().unwrap();
    assert_nothing_rebuilt(outcome);
    // The step still leads to the import that was written for it.
    let id = written[0]["id"].as_u64().unwrap();
    assert_eq!(step_named(outcome, "Convert Mesh1").output.ids, [id]);
    let planned = writer.plan(&converted_mesh(After::Nothing), &mut Report::default());
    assert_nothing_rebuilt(&planned);
}

/// Answers with the same plate, whatever it is asked.
#[derive(Debug)]
struct SamePlate;

impl SolidCraftEvaluator for SamePlate {
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        let body = measured(CORNER_CUT);
        let faces = body["faces"].clone();
        Ok(json!({"bodies": [body], "timeline": [], "total": {"faces": faces}}))
    }

    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("scripted host without commands".to_owned())
    }
}

#[test]
fn a_lone_converted_mesh_is_replayed_like_a_lone_base_feature() {
    let _integration_test = crate::parallel_test();
    let writer = SolidCraftWriter::new().evaluator(Arc::new(SamePlate));
    let (_, report) = converted_mesh_written(After::Nothing, &writer);
    // Only the replay of the history compares its bodies with the source's.
    let checks = report.verification_checks();
    assert!(
        checks.iter().any(
            |check| check["comparison"] == "final_history_against_source_geometry"
                && check["geometry"]["bodies"].is_array()
        ),
        "{report:?}"
    );
}

#[test]
fn a_history_that_stops_after_a_converted_mesh_calls_nothing_editable() {
    let _integration_test = crate::parallel_test();
    let writer = SolidCraftWriter::new().verification(Verification::Off);
    let (_, report) = converted_mesh_written(After::Unmapped, &writer);
    assert_converted_as_stored(&report);
    let outcome = report.outcome().unwrap();
    let rest = dutchman_core::RestImported::of(&outcome.features).unwrap();
    assert_eq!((rest.converted, rest.from.as_str()), (0, "Unmapped"));
    assert!(rest.sentence().starts_with("No feature is editable"));
}

#[test]
fn solidcraft_cuts_the_stored_solid_of_a_converted_mesh() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = std::env::var_os("SOLIDCRAFT_CLI") else {
        eprintln!("skipped: set SOLIDCRAFT_CLI to replay the design in SolidCraft");
        return;
    };
    let writer = SolidCraftWriter::new().verification(Verification::With(cli.into()));
    let (written, report) = converted_mesh_written(After::Cut, &writer);
    assert_converted_as_stored(&report);
    let outcome = report.outcome().unwrap();
    // The replayed body is the source's, with the corner gone.
    assert_eq!(outcome.check, dutchman_core::Check::Verified, "{report:?}");
    assert_eq!(outcome.mode, dutchman_core::Mode::History);
    assert!(written.iter().any(|row| row["type"] == "extrude"));
}
