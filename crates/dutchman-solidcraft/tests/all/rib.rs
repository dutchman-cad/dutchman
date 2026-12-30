//! Ribs written end to end, on a synthetic L-bracket whose history is stated as CADIR rows.
//!
//! The bracket's legs are 40 × 6 mm and 6 × 35 mm, 20 mm wide, about the plane z = 0. The rib's
//! line runs from (30, 6) to (6, 22), so a 4 mm rib adds 24 × 16 / 2 × 4 = 768 mm³ to 8280 mm³.
//! The tests that replay it in SolidCraft run when `SOLIDCRAFT_CLI` names a SolidCraft CLI.
// Tests run their programs directly.
#![allow(clippy::disallowed_methods)]
// Test helpers outside `#[test]` functions are not covered by clippy.toml's test allowances.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use dutchman_core::{FeatureStatus, Model, Report, Writer};
use dutchman_solidcraft::{SolidCraftVersion, SolidCraftWriter, Verification, CLI_ENV};
use serde_json::{json, Value};
use zip::ZipArchive;

use crate::common::{
    blind, cut, datum_plane, extrude, feature, line, lit, new_body, parameter, parameter_id,
    sketch_on, whole_sketch, with_design, xyz,
};
use crate::history::{evaluated, with_param};

const OUTLINE: [[f64; 2]; 6] = [
    [0.0, 0.0],
    [40.0, 0.0],
    [40.0, 6.0],
    [6.0, 6.0],
    [6.0, 35.0],
    [0.0, 35.0],
];
const WIDTH: f64 = 20.0;
const LINE: [[f64; 2]; 2] = [[30.0, 6.0], [6.0, 22.0]];
/// Square to the rib's line, toward the inner corner of the bracket.
const INWARD: [f64; 3] = [-0.554_700_196_225_229_1, -0.832_050_294_337_843_7, 0.0];
const BRACKET_VOLUME: f64 = 8280.0;
const RIB_AREA: f64 = 192.0;

/// The rows of the prism on `outline` between z = -10 and z = 10.
fn prism(outline: &[[f64; 2]]) -> Value {
    let count = outline.len();
    let id = |kind: &str, key: String| format!("synthetic:prism:{kind}#{key}");
    let at = |vertex: usize| {
        let [x, y] = outline[vertex % count];
        [
            x,
            y,
            if vertex < count {
                -WIDTH / 2.0
            } else {
                WIDTH / 2.0
            },
        ]
    };
    let next = |k: usize| (k + 1) % count;
    // The edges of the lower outline, of the upper one, and between them.
    let ends = (0..count)
        .map(|k| (k, next(k)))
        .chain((0..count).map(|k| (count + k, count + next(k))))
        .chain((0..count).map(|k| (k, count + k)));
    let mut geometry = json!({
        "bodies": [{"id": id("body", "0".into()), "kind": "solid"}],
        "regions": [{"id": id("region", "0".into()), "body": id("body", "0".into()),
            "shells": [id("shell", "0".into())]}],
        "shells": [{"id": id("shell", "0".into()), "region": id("region", "0".into()), "members": []}],
    });
    let mut push = |arena: &str, row: Value| {
        geometry
            .as_object_mut()
            .unwrap()
            .entry(arena)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap()
            .push(row);
    };
    for vertex in 0..2 * count {
        let key = format!("{vertex:02}");
        push(
            "points",
            json!({"id": id("point", key.clone()), "position": xyz(at(vertex))}),
        );
        push(
            "vertices",
            json!({"id": id("vertex", key.clone()), "point": id("point", key)}),
        );
    }
    for (edge, (from, to)) in ends.enumerate() {
        let key = format!("{edge:02}");
        let (a, b) = (at(from), at(to));
        let run = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let length = run.iter().map(|v| v * v).sum::<f64>().sqrt();
        push(
            "curves",
            json!({"id": id("curve", key.clone()), "geometry": {"kind": "solved", "value": {
                "kind": "line", "origin": xyz(a), "direction": xyz(run.map(|v| v / length))}}}),
        );
        push(
            "edges",
            json!({"id": id("edge", key.clone()),
                "carrier": {"curve": id("curve", key), "param_range": [0.0, length]},
                "ends": {"start": id("vertex", format!("{from:02}")), "end": id("vertex", format!("{to:02}"))}}),
        );
    }
    // Each face: outward normal, first axis, a point, and its ring of (edge, forward).
    let mut faces = vec![
        (
            [0.0, 0.0, -1.0],
            [1.0, 0.0, 0.0],
            at(0),
            (0..count).rev().map(|k| (k, false)).collect::<Vec<_>>(),
        ),
        (
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            at(count),
            (0..count).map(|k| (count + k, true)).collect(),
        ),
    ];
    for k in 0..count {
        let (a, b) = (at(k), at(next(k)));
        let run = [b[0] - a[0], b[1] - a[1]];
        let length = run[0].hypot(run[1]);
        faces.push((
            [run[1] / length, -run[0] / length, 0.0],
            [run[0] / length, run[1] / length, 0.0],
            a,
            vec![
                (k, true),
                (2 * count + next(k), true),
                (count + k, false),
                (2 * count + k, false),
            ],
        ));
    }
    let coedge = |face: usize, place: usize| id("coedge", format!("{face:02}:{place:02}"));
    let uses: Vec<(usize, String)> = faces
        .iter()
        .enumerate()
        .flat_map(|(face, (.., ring))| {
            ring.iter()
                .enumerate()
                .map(move |(place, (edge, _))| (*edge, coedge(face, place)))
        })
        .collect();
    for (face, (normal, u_axis, origin, ring)) in faces.iter().enumerate() {
        let key = format!("{face:02}");
        push(
            "surfaces",
            json!({"id": id("surface", key.clone()), "geometry": {"kind": "solved", "value": {
                "kind": "plane", "origin": xyz(*origin), "normal": xyz(*normal), "u_axis": xyz(*u_axis)}}}),
        );
        push(
            "faces",
            json!({"id": id("face", key.clone()), "shell": id("shell", "0".into()),
                "surface": id("surface", key.clone()), "sense": "forward",
                "loops": {"kind": "unspecified", "loops": [id("loop", key.clone())]}}),
        );
        push(
            "loops",
            json!({"id": id("loop", key.clone()), "face": id("face", key.clone()),
                "boundary": {"kind": "ring", "vertex_uses": [],
                    "coedges": (0..ring.len()).map(|place| coedge(face, place)).collect::<Vec<_>>()}}),
        );
        for (place, (edge, forward)) in ring.iter().enumerate() {
            let own = coedge(face, place);
            let partner = uses
                .iter()
                .find(|(e, other)| e == edge && *other != own)
                .unwrap();
            push(
                "coedges",
                json!({"id": own, "owner_loop": id("loop", key.clone()),
                    "edge": id("edge", format!("{edge:02}")), "radial_next": partner.1,
                    "sense": if *forward { "forward" } else { "reversed" }, "pcurves": []}),
            );
        }
    }
    geometry
}

fn model(outline: &[[f64; 2]]) -> Model {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut wire = dutchman_core::ir_wire::to_value(&cube).unwrap();
    for (arena, rows) in prism(outline).as_object().unwrap() {
        wire["geometry"][arena] = rows.clone();
    }
    let body = wire["geometry"]["bodies"][0]["id"].clone();
    let text = wire
        .to_string()
        .replace("synthetic:cube:body#0", body.as_str().unwrap());
    Model {
        ir: dutchman_core::ir_wire::from_str(&text).unwrap(),
        fidelity: None,
        name: "bracket".to_owned(),
        source_file: None,
        source_step: None,
        configuration_geometry: Default::default(),
        merge_bodies: false,
        openscad: None,
        assembly: None,
    }
}

fn symmetric() -> Value {
    json!({"kind": "symmetric", "value": {"kind": "parameter", "value": parameter_id(1)}})
}

fn one_side(side: &str) -> Value {
    json!({"kind": "one_side", "value": {
        "value": {"kind": "parameter", "value": parameter_id(1)}, "side": {"kind": side}}})
}

fn along(direction: [f64; 3]) -> Value {
    json!({"kind": "along", "value": {"inputs": [], "after": [], "resolved_in": {},
        "resolved": xyz(direction)}})
}

/// The bracket and a rib with `thickness` along `points`, sketched on the plane z = 0 that faces
/// `normal`; `change` edits the rib's operands.
fn bracket_on(
    normal: f64,
    points: &[[f64; 2]],
    thickness: Value,
    change: impl FnOnce(&mut Value),
) -> Model {
    history(normal, points, thickness, change, &OUTLINE, Vec::new())
}

/// [`bracket_on`] with a first solid on `outline` and the features `later` after the rib. The
/// final solid is the bracket.
fn history(
    normal: f64,
    points: &[[f64; 2]],
    thickness: Value,
    change: impl FnOnce(&mut Value),
    outline: &[[f64; 2]],
    later: Vec<Value>,
) -> Model {
    let mut rib = json!({"kind": "rib", "value": {
        "profile": whole_sketch(2), "thickness": thickness, "growth": along(INWARD),
        "extent": {"kind": "next"},
        "boolean": {"kind": "apply", "op": {"kind": "join"},
            "targets": {"kind": "selected", "at": {"kind": "input"}, "picks": {"kind": "unread"}}},
        "native_options": {}, "source_settings": {}}});
    change(&mut rib["value"]);
    let outline = (0..outline.len())
        .map(|k| {
            let next = outline[(k + 1) % outline.len()];
            line(1, u32::try_from(k).unwrap(), outline[k], next)
        })
        .collect();
    let lines = points
        .windows(2)
        .enumerate()
        .map(|(k, ends)| {
            let flat = |[x, y]: [f64; 2]| [x, y * normal];
            line(2, u32::try_from(k).unwrap(), flat(ends[0]), flat(ends[1]))
        })
        .collect();
    let x = [1.0, 0.0, 0.0];
    let active = |mut row: Value| {
        row["suppressed"] = lit(json!(false));
        row
    };
    let mut features = vec![
        datum_plane(1, "Side", [0.0, 0.0, -WIDTH / 2.0], [0.0, 0.0, 1.0], x),
        active(feature(
            2,
            "Bracket",
            extrude(1, Some(blind(WIDTH)), new_body()),
        )),
        datum_plane(3, "Middle", [0.0; 3], [0.0, 0.0, normal], x),
        active(feature(4, "Rib1", rib)),
    ];
    features.extend(later.into_iter().map(active));
    with_design(
        model(&OUTLINE),
        features,
        vec![
            (
                sketch_on(
                    1,
                    1,
                    "Outline",
                    [0.0, 0.0, -WIDTH / 2.0],
                    [0.0, 0.0, 1.0],
                    x,
                ),
                outline,
            ),
            (
                sketch_on(2, 3, "Rib line", [0.0; 3], [0.0, 0.0, normal], x),
                lines,
            ),
        ],
        vec![parameter(1, "Wall", "4 mm", "length", Some(4.0), Some(4))],
    )
}

fn bracket(thickness: Value, change: impl FnOnce(&mut Value)) -> Model {
    bracket_on(1.0, &LINE, thickness, change)
}

fn written(model: &Model, version: &str) -> (Value, Vec<u8>, Report) {
    let mut report = Report::default();
    let mut bytes = Vec::new();
    SolidCraftWriter::new()
        .verification(Verification::Off)
        .target_version(Some(version.parse().unwrap()))
        .write(model, &mut bytes, &mut report)
        .unwrap();
    let document = document(&bytes);
    (document, bytes, report)
}

fn document(design: &[u8]) -> Value {
    let mut archive = ZipArchive::new(Cursor::new(design)).unwrap();
    let mut text = String::new();
    archive
        .by_name("document.json")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

fn find<'a>(document: &'a Value, kind: &str) -> Option<&'a Value> {
    document["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["type"] == kind)
}

/// The rib of a converted model and the sketch it takes.
fn rib(model: &Model) -> (Value, Value) {
    let (document, _, report) = written(model, "0.70.0");
    let outcome = report.outcome().unwrap();
    let row = outcome
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("Rib1"))
        .unwrap();
    assert_eq!(row.status, FeatureStatus::Mapped, "{:?}", row.reason);
    let rib = find(&document, "rib").unwrap().clone();
    let sketch = document["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == rib["sketch"])
        .unwrap()
        .clone();
    (rib, sketch)
}

/// Why a converted model has no rib.
fn refusal(model: &Model, version: &str) -> String {
    let (document, _, report) = written(model, version);
    assert!(find(&document, "rib").is_none());
    let outcome = report.outcome().unwrap();
    let row = outcome
        .features
        .iter()
        .find(|f| f.name.as_deref() == Some("Rib1"))
        .unwrap();
    assert_ne!(row.status, FeatureStatus::Mapped);
    row.reason.clone().unwrap()
}

#[test]
fn a_rib_on_both_sides_keeps_its_sketch_and_its_thickness_parameter() {
    let _integration_test = crate::parallel_test();
    let model = bracket(symmetric(), |_| {});
    let (rib, sketch) = rib(&model);
    assert_eq!(rib["name"], "Rib1");
    assert_eq!(rib["thickness"], "Wall");
    assert_eq!(rib["curves"].as_array().unwrap().len(), 1);
    assert_ne!(sketch["plane"]["type"], "offset");
    let (_, _, report) = written(&model, "0.70.0");
    assert!(report.losses().iter().any(|loss| loss.subject == "Rib1"
        && loss
            .detail
            .contains("its target body is not stated in the file")));
}

#[test]
fn a_rib_on_one_side_stands_off_its_sketch_by_half_of_its_thickness_parameter() {
    let _integration_test = crate::parallel_test();
    for (side, sign) in [("outside", ""), ("inside", "-")] {
        let (rib, sketch) = rib(&bracket(one_side(side), |_| {}));
        assert_eq!(rib["thickness"], "Wall");
        assert_eq!(sketch["plane"]["type"], "offset");
        assert_eq!(sketch["plane"]["distance"], format!("{sign}(Wall) / 2"));
    }
}

#[test]
fn a_rib_on_one_side_without_a_thickness_parameter_is_refused() {
    let _integration_test = crate::parallel_test();
    let thickness = json!({"kind": "one_side", "value": {
        "value": lit(json!(4.0)), "side": {"kind": "outside"}}});
    let reason = refusal(&bracket(thickness, |_| {}), "0.70.0");
    assert!(
        reason.contains("only with a thickness parameter"),
        "{reason}"
    );
}

#[test]
fn a_rib_whose_material_side_is_not_read_is_refused() {
    let _integration_test = crate::parallel_test();
    let model = bracket(symmetric(), |rib| {
        rib["growth"] = json!({"kind": "in_plane"})
    });
    let reason = refusal(&model, "0.70.0");
    assert!(
        reason.contains("which side of its curves the rib fills was not read"),
        "{reason}"
    );
}

#[test]
fn a_rib_that_solidcraft_would_grow_to_the_other_side_is_refused() {
    let _integration_test = crate::parallel_test();
    let away = along(INWARD.map(|value| -value));
    let reason = refusal(&bracket(symmetric(), |rib| rib["growth"] = away), "0.70.0");
    assert!(reason.contains("material on both sides"), "{reason}");
}

/// The first solid has a wall and a roof on the other side of the rib's line. A later cut takes
/// them away, so the final solid no longer shows what SolidCraft meets when it builds the rib.
#[test]
fn a_rib_before_a_step_that_can_remove_material_is_refused_without_a_stored_state() {
    let _integration_test = crate::parallel_test();
    let closed = [
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 60.0],
        [0.0, 60.0],
        [0.0, 54.0],
        [34.0, 54.0],
        [34.0, 6.0],
        [6.0, 6.0],
        [6.0, 35.0],
        [0.0, 35.0],
    ];
    let cut = feature(5, "Cut", extrude(1, Some(blind(WIDTH)), cut()));
    let model = history(1.0, &LINE, symmetric(), |_| {}, &closed, vec![cut]);
    let reason = refusal(&model, "0.70.0");
    assert!(
        reason.contains("a later step may have removed material"),
        "{reason}"
    );
}

#[test]
fn a_rib_with_a_draft_angle_is_refused() {
    let _integration_test = crate::parallel_test();
    let model = bracket(symmetric(), |rib| rib["draft"] = lit(json!(0.05)));
    let reason = refusal(&model, "0.70.0");
    assert!(reason.contains("draft angle"), "{reason}");
}

#[test]
fn an_older_solidcraft_keeps_the_geometry_of_a_rib() {
    let _integration_test = crate::parallel_test();
    let reason = refusal(&bracket(symmetric(), |_| {}), "0.57.0");
    assert!(reason.contains("SolidCraft 0.58"), "{reason}");
}

#[test]
fn a_rib_along_two_lines_takes_both() {
    let _integration_test = crate::parallel_test();
    let points = [[30.0, 6.0], [20.0, 16.0], [6.0, 22.0]];
    let (rib, _) = rib(&bracket_on(1.0, &points, symmetric(), |_| {}));
    assert_eq!(rib["curves"].as_array().unwrap().len(), 2);
}

/// The SolidCraft CLI and its own version; `SolidCraftVersion::detected` is capped at the default.
fn solidcraft() -> Option<(PathBuf, String)> {
    let Some(cli) = std::env::var_os(CLI_ENV).map(PathBuf::from) else {
        eprintln!("skipped: set {CLI_ENV} to replay ribs in SolidCraft");
        return None;
    };
    let printed = std::process::Command::new(&cli)
        .arg("--version")
        .output()
        .unwrap()
        .stdout;
    let version = String::from_utf8(printed).unwrap();
    let version = version.split_whitespace().last().unwrap().to_owned();
    if version.parse::<SolidCraftVersion>().unwrap() < "0.58.0".parse().unwrap() {
        eprintln!("skipped: ribs need SolidCraft 0.58");
        return None;
    }
    Some((cli, version))
}

/// The volume of the one body of a design, and the height of its center of mass.
fn measured(cli: &Path, design: &[u8]) -> (f64, f64) {
    let result = evaluated(cli, design);
    let bodies = result["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    (
        bodies[0]["volume_mm3"].as_f64().unwrap(),
        bodies[0]["center_of_mass"][2].as_f64().unwrap(),
    )
}

#[test]
fn solidcraft_builds_each_rib_and_follows_its_thickness() {
    let _integration_test = crate::parallel_test();
    let Some((cli, version)) = solidcraft() else {
        return;
    };
    // The side of z = 0 that the wall lies on, for each stated side and each sketch normal.
    for (thickness, normal, side) in [
        (symmetric(), 1.0, 0.0),
        (symmetric(), -1.0, 0.0),
        (one_side("outside"), 1.0, 1.0),
        (one_side("inside"), 1.0, -1.0),
        (one_side("outside"), -1.0, -1.0),
        (one_side("inside"), -1.0, 1.0),
    ] {
        let label = format!("{thickness} on a sketch facing {normal}");
        let model = bracket_on(normal, &LINE, thickness, |_| {});
        let (_, design, _) = written(&model, &version);
        for wall in [4.0, 8.0] {
            let (volume, center) =
                measured(&cli, &with_param(&design, "Wall", &format!("{wall} mm")));
            let rib = RIB_AREA * wall;
            let expected = rib * side * wall / 2.0 / (BRACKET_VOLUME + rib);
            assert!(
                (volume - BRACKET_VOLUME - rib).abs() < 1e-3,
                "{label}, {wall} mm: {volume}"
            );
            assert!(
                (center - expected).abs() < 1e-3,
                "{label}, {wall} mm: {center}"
            );
        }
    }
}
