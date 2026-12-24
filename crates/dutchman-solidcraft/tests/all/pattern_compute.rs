//! Whole conversions of synthetic Fusion designs with a circular pattern of a through-all cut
//! whose compute option is not stated: what keeps it a pattern, and what does not. A scripted
//! host builds the boxes of the extrude that makes the body, and disagrees with the source
//! where a test says a step is wrong.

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
const HEIGHT: f64 = 10.0;
/// The two sentences a history stops with at such a pattern.
const UNKNOWN: &str = "compute option for this pattern isn't known, and nothing stored proves";
const UNCHECKED: &str = "compute option for this pattern isn't known, and this conversion can't";

/// A rectangle: its lowest corner, then its sides.
type Rect = [f64; 4];

/// A 10 mm square at `x`.
fn square(x: f64) -> Rect {
    [x, 0.0, 10.0, 10.0]
}

fn feature_id(n: usize) -> String {
    format!("f3d:design:feature#{n}")
}

/// The example cube as a box over `rect`, with ids of its own.
fn block(cube: &Value, index: usize, rect: Rect) -> Value {
    fn place(value: &mut Value, rect: Rect) {
        match value {
            Value::Object(fields) => {
                for (key, child) in fields {
                    let point = matches!(key.as_str(), "position" | "origin" | "center");
                    if point && child.get("x").is_some() {
                        for (axis, low, side) in [("x", rect[0], rect[2]), ("y", rect[1], rect[3])]
                        {
                            let at = child[axis].as_f64().unwrap();
                            child[axis] = json!(low + at / 10.0 * side);
                        }
                    } else {
                        place(child, rect);
                    }
                }
            }
            Value::Array(rows) => rows.iter_mut().for_each(|row| place(row, rect)),
            _ => {}
        }
    }
    let text = cube
        .to_string()
        .replace("synthetic:cube:", &format!("synthetic:block{index}:"));
    let mut geometry: Value = serde_json::from_str(&text).unwrap();
    place(&mut geometry, rect);
    geometry
}

/// A block over one rectangle of the first sketch, a square cut through all of it at
/// (4, 4), and a circular pattern of that cut.
struct Design<'a> {
    /// The rectangles of the block's sketch, one closed loop each.
    sketch: &'a [Rect],
    /// The body the source has, as the rectangle it stands on.
    body: Rect,
    /// The steps after which it stores the body; the first, when any.
    stored: &'a [usize],
}

/// A sketch on the XY plane with one closed loop for each rectangle, and its entities.
fn sketch(number: usize, rects: &[Rect]) -> (Value, Vec<Value>) {
    let id = format!("test:design:sketch#{number}");
    let xyz = |x: f64, y: f64, z: f64| json!({"x": x, "y": y, "z": z});
    let mut entities = Vec::new();
    let mut loops = Vec::new();
    for (index, [x, y, width, depth]) in rects.iter().copied().enumerate() {
        let corners = [
            [x, y],
            [x + width, y],
            [x + width, y + depth],
            [x, y + depth],
        ];
        let mut ring = Vec::new();
        for side in 0..4 {
            let entity = format!("test:design:sketch-entity#{number}.{index}.{side}");
            let (a, b) = (corners[side], corners[(side + 1) % 4]);
            ring.push(json!({"entity": entity, "reversed": false}));
            entities.push(json!({"id": entity, "sketch": id,
                "definition": {"kind": "free", "value": {"kind": "line", "value": {
                    "start": {"u": a[0], "v": a[1]}, "end": {"u": b[0], "v": b[1]}}}},
                "roles": [], "native_options": {}, "source_settings": {}}));
        }
        loops.push(json!({"kind": "boundary", "value": ring}));
    }
    let row = json!({"id": id, "owner": feature_id(number), "name": format!("Outline {number}"),
        "plane": {"kind": "placed", "inputs": [], "after": [], "resolved_in": {},
            "resolved": {"origin": xyz(0.0, 0.0, 0.0), "x_axis": xyz(1.0, 0.0, 0.0),
                "y_axis": xyz(0.0, 1.0, 0.0), "z_axis": xyz(0.0, 0.0, 1.0)}},
        "solve": {"status": "current"}, "loops": loops, "native_options": {},
        "source_settings": {}});
    (row, entities)
}

fn extrude(number: usize, name: &str, end: Value, boolean: Value) -> Value {
    json!({"id": feature_id(number), "name": name,
        "definition": {"operation": {"kind": "extrude", "value": {
            "profile": {"at": {"kind": "input"}, "picks": {"kind": "named", "value": [
                {"target": {"kind": "sketch",
                    "value": format!("test:design:sketch#{number}")}}]}},
            "direction": {"kind": "profile_normal"}, "origin": {"kind": "profile_plane"},
            "span": {"kind": "between", "start": {"kind": "at_origin"}, "end": end},
            "output": {"body": {"kind": "solid"}, "boolean": boolean},
            "native_options": {}, "source_settings": {}}}}})
}

/// A circular pattern of the feature of number 2, its compute option not stated.
fn pattern() -> Value {
    let lit = |value: Value| json!({"kind": "literal", "value": value});
    json!({"id": feature_id(3), "name": "Bolt circle",
        "definition": {"operation": {"kind": "pattern", "value": {
            "seeds": {"kind": "features", "features": {"at": {"kind": "input"},
                "picks": {"kind": "named", "value": [
                    {"target": {"kind": "feature_result", "value": feature_id(2)}}]}}},
            "layout": {"kind": "circular", "value": {
                "axis": {"inputs": [], "after": [], "resolved_in": {},
                    "resolved": {"origin": {"x": 5.0, "y": 5.0, "z": 0.0},
                        "direction": {"x": 0.0, "y": 0.0, "z": 1.0}}},
                "angular": {"increments": [], "spacing": {"kind": "pitch", "value": {
                    "count": lit(json!(4)), "pitch": lit(json!(std::f64::consts::FRAC_PI_2))}}}}},
            "instances": {"kind": "implicit", "value": []},
            "native_options": {}, "source_settings": {}}}}})
}

impl Design<'_> {
    fn model(&self) -> Model {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../dutchman-core/tests/fixtures/generated_unit_cube.f3d");
        let mut model =
            dutchman_core::read(Format::FusionArchive, &path, &mut Report::default()).unwrap();
        let cube = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut wire = dutchman_core::ir_wire::to_value(&cube).unwrap();
        let all = block(&wire["geometry"], 0, self.body);
        let mut nothing = all.clone();
        for rows in nothing.as_object_mut().unwrap().values_mut() {
            *rows = json!([]);
        }
        wire["geometry"] = all.clone();
        let bodies = json!(["synthetic:block0:body#0"]);
        let definitions = wire["model"]["product_definitions"].as_array_mut().unwrap();
        for definition in definitions.iter_mut() {
            definition["bodies"] = json!([]);
        }
        definitions.push(
            json!({"id": SCOPE, "storage": {"kind": "embedded"}, "bom_properties": {},
            "bodies": bodies, "occurrences": [], "instance_bodies": []}),
        );
        let at = |n: usize| json!({"kind": "after", "value": {"kind": "feature", "value": feature_id(n)}});
        let (outline, mut entities) = sketch(1, self.sketch);
        let (pocket, more) = sketch(2, &[[self.body[0] + 4.0, 4.0, 2.0, 2.0]]);
        entities.extend(more);
        let members: Vec<Value> = (1..=3)
            .map(|n| json!({"kind": "feature", "value": feature_id(n)}))
            .collect();
        let design = &mut wire["design"];
        design["scopes"] = json!([{"definition": SCOPE, "roots": ["test:design:timeline#1"],
            "active_arrangements": [], "occurrences": {}, "unproduced": [],
            "current": [{"at": at(3), "bodies": bodies, "poses": [], "status": "current"}]}]);
        design["containers"] = json!([{"kind": "ordered", "value": {"id": "test:design:timeline#1",
            "kind": "timeline", "members": members, "folders": [], "rollback": {"kind": "end"}}}]);
        let blind = json!({"kind": "amount", "value": {"kind": "literal", "value": HEIGHT}});
        design["features"] = json!([
            extrude(1, "Blocks", blind, json!({"kind": "new_body"})),
            extrude(
                2,
                "Pocket",
                json!({"kind": "through_all"}),
                json!({"kind": "apply", "op": {"kind": "cut"}}),
            ),
            pattern(),
        ]);
        design["sketches"] = json!([outline, pocket]);
        design["sketch_entities"] = json!(entities);
        let state = |n: usize, base: Value, records: &Value| {
            json!({"id": format!("test:design:evaluation#{n}"), "scope": SCOPE,
                "status": "current", "of": {"kind": "state", "value": at(n)},
                "content": {"base": base, "delta": {"records": records, "removed": [],
                    "names": [], "owners": {}, "members": {}, "instance_bodies": [],
                    "poses": []}}})
        };
        let after = |n: usize| json!({"kind": "evaluation", "value": format!("test:design:evaluation#{n}")});
        let mut before = json!({"kind": "empty"});
        let mut evaluations = Vec::new();
        for n in self.stored.iter().copied() {
            let records = if evaluations.is_empty() {
                &all
            } else {
                &nothing
            };
            evaluations.push(state(n, before, records));
            before = after(n);
        }
        design["evaluations"] = json!(evaluations);
        let source = model.ir.source.clone();
        *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
        model.ir.source = source;
        model
    }
}

/// Builds the boxes of the first live extrude of a written design. A design without one holds
/// the source's own body.
#[derive(Debug)]
struct Boxes {
    original: Vec<Rect>,
    /// A replay that runs the feature of this name comes out wrong.
    wrong: Option<&'static str>,
    /// Says nothing of a design that runs a pattern, as on a timeout.
    silent: bool,
    /// The source's own body opens as an empty shell, so the finished shape is not compared.
    open: bool,
}

impl Boxes {
    /// The rectangles of the sketch, and the ones the extrude takes of them.
    fn taken(document: &Value) -> Option<Vec<Rect>> {
        let features = document["features"].as_array().unwrap();
        let extrude = features
            .iter()
            .find(|feature| feature["type"] == "extrude" && feature["suppressed"] != true)?;
        let sketch = features
            .iter()
            .find(|feature| feature["id"] == extrude["sketch"])
            .unwrap();
        let points = sketch["sketch"]["points"].as_array().unwrap();
        // Lines that share a point are one rectangle: the points it uses and its lines' ids.
        let mut rings: Vec<(Vec<u64>, Vec<String>)> = Vec::new();
        for line in sketch["sketch"]["curves"].as_array().unwrap() {
            let ends = [line["a"].as_u64().unwrap(), line["b"].as_u64().unwrap()];
            let id = line["id"].to_string();
            let mut joined = (ends.to_vec(), vec![id]);
            let (touching, apart) = rings
                .into_iter()
                .partition::<Vec<_>, _>(|(used, _)| ends.iter().any(|end| used.contains(end)));
            rings = apart;
            for (used, ids) in touching {
                joined.0.extend(used);
                joined.1.extend(ids);
            }
            rings.push(joined);
        }
        let profiles = &extrude["profiles"];
        let text = profiles.to_string();
        let taken = rings
            .iter()
            .filter(|(_, ids)| {
                profiles["type"] == "all" || ids.iter().any(|id| text.contains(id.as_str()))
            })
            .map(|(used, _)| {
                let along = |axis: usize| -> (f64, f64) {
                    let places = used.iter().map(|index| {
                        let point = &points[usize::try_from(*index).unwrap()];
                        point["pos"][axis].as_f64().unwrap()
                    });
                    places.fold((f64::MAX, f64::MIN), |(low, high), at| {
                        (low.min(at), high.max(at))
                    })
                };
                let ((left, right), (front, back)) = (along(0), along(1));
                [left, front, right - left, back - front]
            })
            .collect();
        Some(taken)
    }

    fn body(&self, name: &str, [x, y, width, depth]: Rect, wrong: bool) -> Value {
        let (height, faces) = if wrong {
            (HEIGHT / 2.0, 8)
        } else {
            (HEIGHT, 6)
        };
        json!({"name": name, "volume_mm3": width * depth * height,
            "area_mm2": 2.0 * (width * depth + width * height + depth * height),
            "faces": faces, "face_types": {"plane": faces}, "closed": true,
            "center_of_mass": [x + width / 2.0, y + depth / 2.0, height / 2.0],
            "bbox": {"min": [x, y, 0.0], "max": [x + width, y + depth, height]}})
    }

    fn bodies(&self, name: &str, rects: &[Rect], wrong: bool) -> Vec<Value> {
        rects
            .iter()
            .enumerate()
            .map(|(index, rect)| self.body(&format!("{name} {index}"), *rect, wrong))
            .collect()
    }

    fn runs_the_wrong_step(&self, document: &Value) -> bool {
        document["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|feature| {
                feature["suppressed"] != true
                    && self.wrong.is_some_and(|name| feature["name"] == name)
            })
    }

    fn document(design: &[u8]) -> Value {
        let mut archive = ZipArchive::new(Cursor::new(design)).unwrap();
        serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap()
    }
}

impl SolidCraftEvaluator for Boxes {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        let document = Self::document(design);
        let patterned = document["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|feature| feature["type"] == "pattern" && feature["suppressed"] != true);
        if self.silent && patterned {
            return Err("nothing measured".to_owned());
        }
        let bodies = match Self::taken(&document) {
            Some(rects) => self.bodies("Body", &rects, self.runs_the_wrong_step(&document)),
            None => {
                let mut bodies = self.bodies("Body", &self.original, false);
                if self.open {
                    for body in &mut bodies {
                        body["volume_mm3"] = json!(0.0);
                    }
                }
                bodies
            }
        };
        Ok(json!({"bodies": bodies, "timeline": []}))
    }

    /// The commands that compare each body of a replay with the source's own.
    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        _: Duration,
        _: &str,
    ) -> Result<Vec<Value>, String> {
        let built = Self::taken(&Self::document(design)).ok_or("no live extrude")?;
        let mut bodies = self.bodies("Body", &built, false);
        let mut results = Vec::new();
        for command in commands {
            let params = &command["params"];
            results.push(match command["command"].as_str().unwrap() {
                "timeline.suppress" => {
                    bodies.extend(self.bodies("Source", &self.original, false));
                    json!({})
                }
                "document.inspect" => json!({"bodies": bodies, "timeline": []}),
                "inspect.compare" => {
                    let side = |key: &str| {
                        bodies
                            .iter()
                            .find(|body| body["name"] == params[key])
                            .cloned()
                            .unwrap()
                    };
                    json!({"a": side("a"), "b": side("b"), "deviation": {"max_mm": 0.0}})
                }
                other => return Err(format!("scripted host without {other}")),
            });
        }
        Ok(results)
    }
}

/// What became of the pattern.
#[derive(Debug)]
struct Converted {
    /// Whether the written design holds a pattern.
    written: bool,
    status: FeatureStatus,
    reason: String,
    /// Whether the pattern was given up for its stored result, or for a stop.
    judged: bool,
    /// What the stop at the pattern notes.
    note: String,
    /// How many profiles the block takes, where it is kept.
    block: Option<usize>,
}

/// What goes wrong in the host's answers.
#[derive(Clone, Copy, Default)]
struct Faults {
    wrong: Option<&'static str>,
    silent: bool,
    open: bool,
}

fn convert(design: &Design<'_>, faults: Faults, off: bool) -> Converted {
    convert_model(design, &design.model(), faults, off)
}

fn convert_model(design: &Design<'_>, model: &Model, faults: Faults, off: bool) -> Converted {
    let host = Arc::new(Boxes {
        original: vec![design.body],
        wrong: faults.wrong,
        silent: faults.silent,
        open: faults.open,
    });
    let mut writer = SolidCraftWriter::new();
    if off {
        writer = writer.verification(Verification::Off);
    }
    let mut report = Report::default();
    let mut bytes = Vec::new();
    writer
        .evaluator(host)
        .write(model, &mut bytes, &mut report)
        .unwrap();
    let mut document = Boxes::document(&bytes);
    let written = document["features"]
        .as_array()
        .unwrap()
        .iter()
        .any(|feature| feature["type"] == "pattern");
    // A partial history is written suppressed when the original stays the visible model.
    for feature in document["features"].as_array_mut().unwrap() {
        feature["suppressed"] = json!(false);
    }
    let outcome = |name: &str| {
        report
            .outcome()
            .unwrap()
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
            .clone()
    };
    let (block, pattern) = (outcome("Blocks"), outcome("Bolt circle"));
    let judged = report.losses().iter().any(|loss| {
        matches!(
            loss.code.as_deref(),
            Some(
                "history/pattern-compute-unknown-imported"
                    | "history/pattern-compute-unknown-stopped"
            )
        )
    });
    let note = report
        .losses()
        .iter()
        .find(|loss| loss.code.as_deref() == Some("history/pattern-compute-unknown-stopped"))
        .map(|loss| loss.detail.clone())
        .unwrap_or_default();
    Converted {
        note,
        written,
        status: pattern.status,
        reason: pattern.reason.unwrap_or_default(),
        judged,
        block: (block.status == FeatureStatus::Mapped)
            .then(|| Boxes::taken(&document).map_or(0, |rects| rects.len())),
    }
}

const ONE: [Rect; 1] = [[0.0, 0.0, 10.0, 10.0]];

#[test]
fn a_pattern_the_comparison_bears_out_stays_a_pattern() {
    let _integration_test = crate::parallel_test();
    let design = Design {
        sketch: &ONE,
        body: square(0.0),
        stored: &[1, 2, 3],
    };
    let converted = convert(&design, Faults::default(), false);
    assert!(converted.written, "{converted:?}");
    assert_eq!(converted.status, FeatureStatus::Mapped, "{converted:?}");
    assert!(!converted.judged, "{converted:?}");
}

#[test]
fn a_pattern_the_comparison_refutes_is_not_left_a_pattern() {
    let _integration_test = crate::parallel_test();
    let design = Design {
        sketch: &ONE,
        body: square(0.0),
        stored: &[1, 2, 3],
    };
    let converted = convert(
        &design,
        Faults {
            wrong: Some("Bolt circle"),
            ..Faults::default()
        },
        false,
    );
    assert!(!converted.written && converted.judged, "{converted:?}");
}

#[test]
fn a_wrong_step_before_the_pattern_is_not_covered_by_its_stored_result() {
    let _integration_test = crate::parallel_test();
    let design = Design {
        sketch: &ONE,
        body: square(0.0),
        stored: &[1, 2, 3],
    };
    let converted = convert(
        &design,
        Faults {
            wrong: Some("Pocket"),
            ..Faults::default()
        },
        false,
    );
    assert!(!converted.written && !converted.judged, "{converted:?}");
    assert_ne!(converted.status, FeatureStatus::Mapped, "{converted:?}");
    assert!(!converted.reason.contains(UNKNOWN), "{converted:?}");
}

#[test]
fn several_profiles_are_measured_before_the_pattern_is_judged() {
    let _integration_test = crate::parallel_test();
    let design = Design {
        sketch: &[square(0.0), [30.0, 0.0, 20.0, 10.0]],
        body: square(0.0),
        stored: &[1, 2, 3],
    };
    let converted = convert(&design, Faults::default(), false);
    assert_eq!(converted.block, Some(1), "{converted:?}");
    assert!(converted.written && !converted.judged, "{converted:?}");
}

#[test]
fn with_verification_off_the_stop_says_that_nothing_was_compared() {
    let _integration_test = crate::parallel_test();
    let design = Design {
        sketch: &ONE,
        body: square(0.0),
        stored: &[],
    };
    let converted = convert(&design, Faults::default(), true);
    assert!(!converted.written, "{converted:?}");
    assert!(converted.reason.contains(UNCHECKED), "{converted:?}");
}

/// The finished check times out, and the state after the pattern with it. The pattern's stored
/// result stands in only where every step before it is confirmed.
#[test]
fn a_timed_out_check_imports_nothing_past_an_unconfirmed_step() {
    let _integration_test = crate::parallel_test();
    let timeout = Faults {
        silent: true,
        ..Faults::default()
    };
    let design = |stored| Design {
        sketch: &ONE,
        body: square(0.0),
        stored,
    };
    let confirmed = convert(&design(&[1, 2, 3]), timeout, false);
    assert!(confirmed.judged, "{confirmed:?}");
    assert!(!confirmed.note.contains("not confirmed"), "{confirmed:?}");
    // Nothing is stored after the pocket.
    let unconfirmed = convert(&design(&[1, 3]), timeout, false);
    assert!(!unconfirmed.written, "{unconfirmed:?}");
    assert_eq!(
        unconfirmed.status,
        FeatureStatus::Blocked,
        "{unconfirmed:?}"
    );
    assert!(unconfirmed.reason.contains(UNKNOWN), "{unconfirmed:?}");
    assert!(
        unconfirmed.note.contains("not confirmed"),
        "{unconfirmed:?}"
    );
}

/// The finished shape can't be compared, and no stored state places that at a step.
#[test]
fn a_difference_nothing_places_imports_nothing() {
    let _integration_test = crate::parallel_test();
    let design = Design {
        sketch: &ONE,
        body: square(0.0),
        stored: &[1],
    };
    let open = Faults {
        open: true,
        ..Faults::default()
    };
    let converted = convert(&design, open, false);
    assert!(!converted.written, "{converted:?}");
    assert!(converted.note.contains("not confirmed"), "{converted:?}");
}

/// A pattern that rebuilds each instance (Adjust), in a design that stores no state to import.
#[test]
fn an_adjusted_pattern_without_a_stored_result_stays_only_where_the_finished_shape_matches() {
    let _integration_test = crate::parallel_test();
    let design = Design {
        sketch: &ONE,
        body: square(0.0),
        stored: &[],
    };
    let mut model = design.model();
    let mut wire = dutchman_core::ir_wire::to_value(&*model.ir).unwrap();
    wire["design"]["features"][2]["definition"]["operation"]["value"]["seeds"]["method"] =
        json!({"kind": "adjust", "value": {}});
    let source = model.ir.source.clone();
    *model.ir = dutchman_core::ir_wire::from_value(wire).unwrap();
    model.ir.source = source;

    let borne_out = convert_model(&design, &model, Faults::default(), false);
    assert!(borne_out.written, "{borne_out:?}");
    assert_eq!(borne_out.status, FeatureStatus::Mapped, "{borne_out:?}");

    let wrong = Faults {
        wrong: Some("Bolt circle"),
        ..Faults::default()
    };
    for (faults, off) in [(wrong, false), (Faults::default(), true)] {
        let stopped = convert_model(&design, &model, faults, off);
        assert!(!stopped.written, "{stopped:?}");
        assert_eq!(stopped.status, FeatureStatus::Blocked, "{stopped:?}");
        assert!(
            stopped.reason.contains("Adjust re-evaluates each instance"),
            "{stopped:?}"
        );
        // The steps before the pattern stay as if it had never been written.
        assert_eq!(stopped.block, Some(1), "{stopped:?}");
    }
}
