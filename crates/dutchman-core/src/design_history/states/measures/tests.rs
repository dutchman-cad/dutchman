//! Tests of the measures of stored states, on synthetic CADIR with a Fusion source.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::path::Path;

use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

use super::{placed, DesignStates, Limits, MeasuredBody, StoredBox, StoredStep, LIMITS};
use crate::design_history::tests::{
    blind, cut, design_only, extrude, feature, feature_id, native, new_body, square_sketch,
};
use crate::placement::IDENTITY;
use crate::{Format, Model, Report, Severity};

const SCOPE: &str = "test:design:product-definition#1";
const OTHER: &str = "test:design:product-definition#2";
const CUBE: &str = "synthetic:cube:body#0";

fn fixture(name: &str) -> (Model, Report) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let mut report = Report::default();
    let model = crate::read(Format::FusionArchive, &path, &mut report).unwrap();
    (model, report)
}

fn model(ir: CadIr) -> Model {
    // The source record of a Fusion design, as the reader writes it.
    let (mut model, _) = fixture("generated_unit_cube.f3d");
    let source = model.ir.source.clone();
    *model.ir = ir;
    model.ir.source = source;
    model.name = "Synthetic".to_owned();
    model
}

/// `geometry` with ids of its own and every X coordinate moved by `x`.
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

/// Every record of both geometries.
fn both(first: &Value, second: &Value) -> Value {
    let mut all = first.clone();
    for (arena, rows) in all.as_object_mut().unwrap() {
        let more = second[arena].as_array().unwrap().iter().cloned();
        rows.as_array_mut().unwrap().extend(more);
    }
    all
}

fn position(n: u32) -> Value {
    json!({"kind": "after", "value": {"kind": "feature", "value": feature_id(n)}})
}

/// The state after feature `n`: `base` with `records` put in.
fn state(n: u32, records: &Value, base: &Value) -> Value {
    json!({
        "id": format!("test:design:evaluation#{n}"), "scope": SCOPE, "status": "current",
        "of": {"kind": "state", "value": position(n)},
        "content": {"base": base, "delta": {"records": records, "removed": [],
            "names": [], "owners": {}, "members": {}, "instance_bodies": [], "poses": []}}
    })
}

fn after(n: u32) -> Value {
    json!({"kind": "evaluation", "value": format!("test:design:evaluation#{n}")})
}

/// The chain's root: the design as it ends, after the third feature.
fn current() -> Value {
    json!({"kind": "current", "value": position(3)})
}

/// Three features over the cube. `evaluations` gets the cube's geometry and the same arenas
/// with nothing in them.
fn design(evaluations: impl FnOnce(&Value, &Value) -> Vec<Value>) -> CadIr {
    design_of(
        [
            extrude(1, Some(blind(5.0)), new_body()),
            extrude(2, Some(blind(2.0)), cut()),
            extrude(3, Some(blind(2.0)), cut()),
        ],
        evaluations,
    )
}

/// [`design`] with the operations of its features.
fn design_of(
    operations: [Value; 3],
    evaluations: impl FnOnce(&Value, &Value) -> Vec<Value>,
) -> CadIr {
    let [first, second, third] = operations;
    let ir = design_only(
        vec![
            feature(1, "Base", first),
            feature(2, "Hole", second),
            feature(3, "Slot", third),
        ],
        vec![
            square_sketch(1, 1),
            square_sketch(2, 2),
            square_sketch(3, 3),
        ],
        None,
    );
    let cube = serde_json::to_value(&ir.geometry).unwrap();
    let mut nothing = cube.clone();
    for rows in nothing.as_object_mut().unwrap().values_mut() {
        *rows = json!([]);
    }
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    let definitions = wire["model"]["product_definitions"].as_array_mut().unwrap();
    // The definition with the timeline owns the cube, as the root component of a Fusion design
    // does. The example gives it to a definition of its own, and a body no definition lists
    // belongs to the timeline's.
    for definition in definitions.iter_mut() {
        let root = definition["id"] == SCOPE;
        definition["bodies"] = if root { json!([CUBE]) } else { json!([]) };
    }
    definitions.push(
        json!({"id": OTHER, "storage": {"kind": "embedded"}, "bom_properties": {},
        "bodies": [], "occurrences": [], "instance_bodies": []}),
    );
    wire["design"]["scopes"][0]["current"] =
        json!([{"at": position(3), "bodies": [CUBE], "poses": [], "status": "current"}]);
    wire["design"]["evaluations"] = Value::Array(evaluations(&cube, &nothing));
    crate::ir_wire::from_value(wire).unwrap()
}

/// The states of `model` with `losses` reported, as `(code after "f3d/", text after the scope)`.
fn states<'a>(model: &'a Model, losses: &[(&str, &str)]) -> DesignStates<'a> {
    let mut report = Report::default();
    for (code, text) in losses {
        let code = format!("f3d/{code}");
        report.push_coded(
            Severity::Info,
            code.as_str(),
            code.as_str(),
            format!("scope {SCOPE}: {text}"),
        );
    }
    DesignStates::new(model, report.losses(), true)
}

fn ids(step: &StoredStep) -> Vec<&str> {
    step.bodies.iter().map(|body| body.id.as_str()).collect()
}

fn extents(body: &MeasuredBody) -> [f64; 3] {
    let bounds = body.bounds.unwrap();
    assert_eq!(bounds.inner, Some(bounds.outer), "a cube's box is tight");
    let (low, high) = bounds.outer;
    [high[0] - low[0], high[1] - low[1], high[2] - low[2]]
}

/// The cube as it ends in the last two steps, and a second one beside it before that.
fn chain() -> CadIr {
    design(|cube, nothing| {
        vec![
            state(3, nothing, &current()),
            state(2, nothing, &after(3)),
            state(1, &moved(cube, "synthetic:second:", 100.0), &after(2)),
        ]
    })
}

#[test]
fn a_chain_of_changes_is_measured_as_whole_states() {
    let part = model(chain());
    let states = states(&part, &[]);
    let last = states.after(&part, &feature_id(3)).unwrap();
    assert_eq!(ids(&last), [CUBE]);
    let [body] = last.bodies.as_slice() else {
        panic!("{last:?}");
    };
    let [x, y, z] = extents(body);
    assert!(x > 0.0);
    assert_eq!(body.faces, Some((6, 6)));
    let (volume, error) = body.volume.unwrap();
    assert!((volume - x * y * z).abs() <= error + 1e-9 * volume);
    assert!(body.as_it_ends && last.counted);
    assert_eq!(states.after(&part, &feature_id(2)), Some(last));
    let first = states.after(&part, &feature_id(1)).unwrap();
    assert_eq!(ids(&first), [CUBE, "synthetic:second:body#0"]);
    assert!(first.bodies[0].as_it_ends);
    // The second cube is not in the design as it ends.
    assert!(!first.bodies[1].as_it_ends);
}

#[test]
fn a_body_a_later_step_changes_is_measured_again_and_not_as_it_ends() {
    // The first state holds the cube with every point moved: the same ids, another place.
    let part = model(design(|cube, nothing| {
        vec![
            state(3, nothing, &current()),
            state(1, &moved(cube, "synthetic:cube:", 7.0), &after(3)),
        ]
    }));
    let states = states(&part, &[]);
    let last = states.after(&part, &feature_id(3)).unwrap();
    let first = states.after(&part, &feature_id(1)).unwrap();
    let low = |step: &StoredStep| step.bodies[0].bounds.unwrap().outer.0[0];
    assert!((low(&first) - low(&last) - 7.0).abs() < 1e-9);
    assert!(last.bodies[0].as_it_ends && !first.bodies[0].as_it_ends);
    // No state after the second feature is stored: unknown, not "no bodies".
    assert_eq!(states.after(&part, &feature_id(2)), None);
}

#[test]
fn a_state_the_reader_inferred_is_unknown_and_the_others_stay() {
    let part = model(chain());
    let two = feature_id(2);
    for (code, text) in [
        (
            "history.state-inferred",
            format!("the state after feature {two} is taken to be state 4 of x.smbh: y."),
        ),
        (
            "history.state-inferred",
            format!("the states after features {two} are inferred: y."),
        ),
        (
            "history.state-held",
            format!("features {two} store no history state: the state after each is taken to be the state that each history holds at it, as such an item changes no history."),
        ),
    ] {
        let states = states(&part, &[(code, &text)]);
        assert_eq!(states.after(&part, &two), None, "{text}");
        assert!(states.after(&part, &feature_id(1)).is_some());
        assert!(states.after(&part, &feature_id(3)).is_some());
    }
}

#[test]
fn a_named_native_record_says_nothing_about_a_state() {
    // cadmpeg names the record of inferred states too, and of sound ones not always.
    let named = model(design(|_, nothing| {
        let mut state = state(3, nothing, &current());
        state["native_ref"] = json!("f3d:native:record#1");
        vec![state]
    }));
    assert!(states(&named, &[]).after(&named, &feature_id(3)).is_some());
}

#[test]
fn bodies_held_on_an_assumption_are_left_out_of_every_state() {
    let part = model(chain());
    let second = "synthetic:second:body#0";
    for (code, text) in [
        (
            "history.state-body-inherited",
            format!("the states after its timeline items hold the current bodies {second} as the current geometry does, also before the item that makes them: x."),
        ),
        (
            "history.state-owner-assumed",
            format!("the states after its timeline items give the bodies {second} of x.smbh the owner {SCOPE} of the current bodies of that history; the file states no owner for them."),
        ),
        (
            "assembly.component-body-owner-fallback",
            format!("the states after its timeline items give the consumed bodies {second} of x.smbh the owner {SCOPE} that their entity cluster places them in, because x."),
        ),
    ] {
        let first = states(&part, &[(code, &text)])
            .after(&part, &feature_id(1))
            .unwrap();
        assert_eq!(ids(&first), [CUBE], "{text}");
        // What else the reader filled in isn't known, so the number of bodies proves nothing.
        assert!(!first.counted);
    }
}

#[test]
fn omitted_bodies_make_the_count_no_evidence() {
    let part = model(chain());
    let text = "the states after its timeline items omit the bodies f3d:x:body#8 of the head of x.smbh: the owner of their body-map pairs is not known.";
    let states = states(&part, &[("history.state-body-omitted", text)]);
    let first = states.after(&part, &feature_id(1)).unwrap();
    assert_eq!(first.bodies.len(), 2);
    assert!(!first.counted);
}

#[test]
fn a_loss_that_cannot_be_read_makes_every_state_unknown() {
    let part = model(chain());
    let states = states(
        &part,
        &[("history.state-inferred", "worded in another way.")],
    );
    for n in 1..=3 {
        assert_eq!(states.after(&part, &feature_id(n)), None);
    }
}

/// The steps of [`chain`] that keep a state when the marker is reported open. `flags`: what the
/// native record of each feature says about being rolled back.
fn kept_with_an_open_marker(flags: [Option<bool>; 3]) -> Vec<u32> {
    let mut ir = chain();
    let mut records = Vec::new();
    for (feature, flag) in ir.design.features.iter_mut().zip(flags) {
        let n = (1..=3)
            .find(|n| feature.id.as_str() == feature_id(*n))
            .unwrap();
        let id = cadmpeg_ir::ids::Identity::new(format!("f3d:test:scope#{n}")).unwrap();
        feature.native_ref = Some(id.clone());
        let Value::Object(fields) = (match flag {
            Some(flag) => json!({"tail_flags": {"rolled_back": flag}}),
            None => json!({}),
        }) else {
            panic!("an object")
        };
        records.push(cadmpeg_ir::native::NativeRecord::new(id, fields).unwrap());
    }
    ir.native
        .namespace_mut(cadmpeg_ir::codec_id!("f3d"))
        .arenas_mut()
        .insert(
            cadmpeg_core::text::NonBlankString::new("design_parameter_scopes").unwrap(),
            records,
        );
    let part = model(ir);
    let timeline = part.ir.design.scopes[0].roots[0].as_str().to_owned();
    let mut report = Report::default();
    let code = "f3d/history.rollback-unread";
    report.push_coded(
        Severity::Info,
        code,
        code,
        format!(
            "timeline {timeline}: rollback marker not read; stated built through its last item"
        ),
    );
    let states = DesignStates::new(&part, report.losses(), true);
    (1..=3)
        .filter(|n| states.after(&part, &feature_id(*n)).is_some())
        .collect()
}

#[test]
fn an_open_marker_leaves_the_states_up_to_the_last_step_the_file_says_is_built() {
    let (built, rolled) = (Some(false), Some(true));
    assert_eq!(
        kept_with_an_open_marker([built, built, built]),
        [1, 2, 3],
        "the marker can only stand after them"
    );
    assert_eq!(kept_with_an_open_marker([built, built, None]), [1, 2]);
    // The built step after it proves that the unread one is built.
    assert_eq!(kept_with_an_open_marker([None, built, None]), [1, 2]);
    assert_eq!(kept_with_an_open_marker([built, None, rolled]), [1]);
    assert!(kept_with_an_open_marker([built, rolled, built]).is_empty());
    assert!(kept_with_an_open_marker([None, None, None]).is_empty());
}

const PART_BODY: &str = "synthetic:other:body#0";

/// A design with the cube at its root and a second one in a component of its own, and the
/// component as a part. The second cube stood elsewhere before the last step. `last` is the last
/// feature's operation, and the part's history has the features `built`.
fn component(last: Value, built: &[u32]) -> (Model, Model) {
    let whole = design_of(
        [
            extrude(1, Some(blind(5.0)), new_body()),
            extrude(2, Some(blind(2.0)), new_body()),
            last,
        ],
        |cube, nothing| {
            let mut second = state(2, &moved(cube, "synthetic:other:", 50.0), &after(3));
            second["content"]["delta"]["owners"] = json!({PART_BODY: OTHER});
            let mut first = state(1, nothing, &after(2));
            let gone = moved(cube, "synthetic:other:", 0.0);
            first["content"]["delta"]["removed"] = removed(&gone);
            first["content"]["delta"]["owners"] = json!({PART_BODY: null});
            vec![
                state(3, &moved(cube, "synthetic:other:", 100.0), &current()),
                second,
                first,
            ]
        },
    );
    let mut wire = crate::ir_wire::to_value(&whole).unwrap();
    let other = moved(&wire["geometry"], "synthetic:other:", 100.0);
    wire["geometry"] = both(&wire["geometry"], &other);
    wire["design"]["scopes"][0]["current"][0]["bodies"] = json!([CUBE, PART_BODY]);
    for definition in wire["model"]["product_definitions"].as_array_mut().unwrap() {
        if definition["id"] == OTHER {
            definition["bodies"] = json!([PART_BODY]);
        }
    }
    let whole = model(crate::ir_wire::from_value(wire).unwrap());
    let mut part = whole.clone();
    part.ir.fragment = true;
    part.ir.geometry = serde_json::from_value(other).unwrap();
    let kept: Vec<String> = built.iter().map(|n| feature_id(*n)).collect();
    part.ir
        .design
        .features
        .retain(|feature| kept.iter().any(|id| id == feature.id.as_str()));
    (whole, part)
}

/// References to every record of `geometry`, for a change that takes them away.
fn removed(geometry: &Value) -> Value {
    let kind = |arena: &str| match arena {
        "bodies" => "body".to_owned(),
        "vertices" => "vertex".to_owned(),
        _ => arena.trim_end_matches('s').to_owned(),
    };
    let rows = geometry
        .as_object()
        .unwrap()
        .iter()
        .flat_map(|(arena, rows)| {
            let kind = kind(arena);
            rows.as_array()
                .unwrap()
                .iter()
                .map(move |row| json!({"kind": kind, "value": row["id"]}))
                .collect::<Vec<_>>()
        });
    rows.collect()
}

#[test]
fn a_component_reads_its_own_bodies_from_the_whole_design() {
    let (whole, mut part) = component(extrude(3, Some(blind(2.0)), cut()), &[2, 3]);
    let states = states(&whole, &[]);
    let step = states.after(&part, &feature_id(2)).unwrap();
    assert_eq!(ids(&step), [PART_BODY]);
    assert!(!step.bodies[0].as_it_ends);
    // Before the feature that made it, the component had no body.
    let first = states.after(&part, &feature_id(1)).unwrap();
    assert!(first.bodies.is_empty());
    // Two components in one body list can't be told apart.
    assert_eq!(states.after(&whole, &feature_id(2)), None);
    // Another file's ids mean nothing here, and a slice can't resolve a state itself.
    part.source_file = Some("other.f3d".to_owned());
    assert_eq!(states.after(&part, &feature_id(2)), None);
    assert_eq!(
        DesignStates::new(&part, &[], true).after(&part, &feature_id(2)),
        None
    );
}

const POSES: (&str, &str) = (
    "history.state-poses-assumed",
    "the states after features x take the current occurrence poses and membership: features y after them move, create, or re-own occurrences, and the decoder reads no earlier pose or membership.",
);

#[test]
fn occurrences_that_move_later_leave_the_bodies_of_a_component_alone() {
    // The part's own history does not have the feature that made its body, so an uncertain
    // owner would leave the body out.
    for kind in [
        "f3d:CutPaste",
        "f3d:CopyPaste",
        "f3d:NewComponent",
        "f3d:Position",
    ] {
        let (whole, part) = component(native(kind), &[3]);
        let step = states(&whole, &[POSES])
            .after(&part, &feature_id(2))
            .unwrap();
        assert_eq!(ids(&step), [PART_BODY], "{kind}");
        assert!(step.counted && step.complete);
        // The box is the body's own, in its own records: the poses don't enter it.
        assert!(step.bodies[0].bounds.unwrap().outer.0[0] > 40.0);
    }
}

#[test]
fn a_body_moved_into_a_component_counts_only_where_the_part_built_it() {
    // cadmpeg gives the body its final owner at every step, and no loss says so by itself.
    for kind in ["f3d:BodyToComponent", "f3d:Paste", "f3d:Something new"] {
        for losses in [&[POSES][..], &[]] {
            let (whole, part) = component(native(kind), &[3]);
            let step = states(&whole, losses).after(&part, &feature_id(2)).unwrap();
            assert!(step.bodies.is_empty(), "{kind}: {step:?}");
            // The body left out here may have been the component's all along.
            assert!(!step.complete, "{kind}");
            // The part whose history made it is still held to it: the 8 carried-sketch designs.
            let (whole, part) = component(native(kind), &[2, 3]);
            let step = states(&whole, losses).after(&part, &feature_id(2)).unwrap();
            assert_eq!(ids(&step), [PART_BODY], "{kind}");
        }
    }
    // The same where the reader could not settle the owners at all.
    let unresolved = "assembly.component-body-owner-unresolved";
    let (whole, part) = component(extrude(3, Some(blind(2.0)), cut()), &[3]);
    let mut report = Report::default();
    let code = format!("f3d/{unresolved}");
    report.push_coded(
        Severity::Info,
        code.as_str(),
        &code,
        "1 solved body binding has no owner.",
    );
    let states = DesignStates::new(&whole, report.losses(), true);
    assert!(states
        .after(&part, &feature_id(3))
        .unwrap()
        .bodies
        .is_empty());
}

/// cadmpeg's loss for states above the one that `feature`, the last item of a history, names.
fn tail(feature: &str) -> String {
    format!("no timeline position joins the states 8 of x.smbh, which it stores after state 7 of feature {feature}. They are the states of scopes that the timeline does not list, or of items whose scope tail is not read; the current state is taken to hold their change.")
}

#[test]
fn a_state_short_of_its_last_changes_is_unknown_and_so_is_what_builds_on_it() {
    // The second step is the last of its history and names a state below that history's last.
    // The state after the third, an item of another history, still holds the second cube, which
    // the changes the loss is about took away.
    let part = model(design(|cube, nothing| {
        vec![
            state(3, &moved(cube, "synthetic:second:", 100.0), &current()),
            state(2, nothing, &after(3)),
            state(1, nothing, &after(2)),
        ]
    }));
    let text = tail(&feature_id(2));
    let short = states(&part, &[("history.state-tail-assumed", &text)]);
    assert_eq!(short.after(&part, &feature_id(2)), None);
    // Only what the design ends with is sure to lack nothing.
    let later = short.after(&part, &feature_id(3)).unwrap();
    assert_eq!(ids(&later), [CUBE]);
    assert!(!later.counted);
    // The states before it are stored as they were.
    let first = short.after(&part, &feature_id(1)).unwrap();
    assert_eq!(first.bodies.len(), 2);
    assert!(first.counted);
}

#[test]
fn a_state_that_only_stands_for_the_end_is_unknown_when_the_end_holds_more() {
    // The last step has no change of its own here: its state is the current one, with the
    // changes no step accounts for.
    let part = model(chain());
    let text = tail(&feature_id(1));
    let states = states(&part, &[("history.state-tail-assumed", &text)]);
    assert_eq!(states.after(&part, &feature_id(3)), None);
    assert!(states.after(&part, &feature_id(2)).is_some());
}

/// A Base Feature that brought in `bodies`.
fn stored(bodies: Value) -> Value {
    json!({"kind": "stored", "value": {"bodies": bodies, "tessellations": [],
        "origin": {"kind": "base"}, "native_options": {}, "source_settings": {}}})
}

#[test]
fn a_step_that_can_store_several_states_says_so() {
    let pattern = json!({"kind": "unresolved", "value": {"family": "pattern",
        "native_options": {}, "source_settings": {}}});
    let part = model(design_of(
        [
            stored(json!([CUBE, "synthetic:second:body#0"])),
            pattern,
            stored(json!([CUBE])),
        ],
        |cube, nothing| {
            vec![
                state(3, &moved(cube, "synthetic:second:", 100.0), &current()),
                state(2, nothing, &after(3)),
                state(1, nothing, &after(2)),
            ]
        },
    ));
    let states = states(&part, &[]);
    let several = [1, 2, 3].map(|n| states.after(&part, &feature_id(n)).unwrap().may_be_short);
    assert_eq!(several, [true, true, false]);
}

#[test]
fn a_last_step_that_adds_a_body_leaves_the_others_as_the_design_ends() {
    let second = "synthetic:second:body#0";
    // cadmpeg states no state after the last step. The one before it is the finished design
    // without what that step added.
    let ir = design(|cube, nothing| {
        let mut before = state(2, nothing, &current());
        before["content"]["delta"]["removed"] = removed(&moved(cube, "synthetic:second:", 100.0));
        vec![
            before,
            state(1, &moved(cube, "synthetic:cube:", 7.0), &after(2)),
        ]
    });
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    let added = moved(&wire["geometry"], "synthetic:second:", 100.0);
    wire["geometry"] = both(&wire["geometry"], &added);
    wire["design"]["scopes"][0]["current"][0]["bodies"] = json!([CUBE, second]);
    let part = model(crate::ir_wire::from_value(wire).unwrap());
    let states = states(&part, &[]);
    let before = states.after(&part, &feature_id(2)).unwrap();
    assert_eq!(ids(&before), [CUBE]);
    assert!(before.bodies[0].as_it_ends);
    let first = states.after(&part, &feature_id(1)).unwrap();
    assert!(!first.bodies[0].as_it_ends);
}

#[test]
fn after_a_step_without_a_state_only_bodies_the_design_ends_with_are_compared() {
    // The second step has no state. It may have deleted the second cube, which the state after
    // the third would then still hold.
    let part = model(design(|cube, _| {
        vec![
            state(3, &moved(cube, "synthetic:second:", 100.0), &current()),
            state(1, &moved(cube, "synthetic:third:", 200.0), &after(3)),
        ]
    }));
    let two = feature_id(2);
    let text = format!("the states after features {two} are not stated: they store no history state, and the members and poses after them are not read.");
    let unread = states(&part, &[("history.state-unread", &text)]);
    let last = unread.after(&part, &feature_id(3)).unwrap();
    assert_eq!(ids(&last), [CUBE]);
    assert!(!last.counted && !last.complete);
    // The step before it is stored as it was.
    let first = unread.after(&part, &feature_id(1)).unwrap();
    assert_eq!(first.bodies.len(), 3);
    assert!(first.counted);
    // Without the loss, the missing state is one the reader had no doubt about.
    let clean = states(&part, &[]).after(&part, &feature_id(3)).unwrap();
    assert_eq!(clean.bodies.len(), 2);
}

#[test]
fn steps_before_a_body_nothing_accounts_for_are_unknown() {
    let part = model(chain());
    let two = feature_id(2);
    let text = format!("the state before feature {two} is not stated: state 3 of x.smbh holds a body, and no earlier timeline item has a state of that history.");
    let states = states(&part, &[("history.state-unread", &text)]);
    assert_eq!(states.after(&part, &feature_id(1)), None);
    assert!(states.after(&part, &two).is_some());
}

#[test]
fn a_loss_about_one_history_leaves_the_bodies_of_the_others() {
    // The first step holds the cube of one history and the second cube of another.
    let (own, other) = ("f3d:brep/a.smbh/cube:", "f3d:brep/b.smbh/cube:");
    let mut wire = crate::ir_wire::to_value(&design(|cube, nothing| {
        vec![
            state(3, nothing, &current()),
            state(2, nothing, &after(3)),
            state(1, &moved(cube, "synthetic:second:", 100.0), &after(2)),
        ]
    }))
    .unwrap()
    .to_string();
    wire = wire
        .replace("synthetic:cube:", own)
        .replace("synthetic:second:", other);
    let part = model(crate::ir_wire::from_str(&wire).unwrap());
    let (first, second) = (format!("{own}body#0"), format!("{other}body#0"));
    let at_one = |code: &str, text: &str| {
        let states = states(&part, &[(code, text)]);
        states.after(&part, &feature_id(1)).map(|step| {
            assert!(!step.counted);
            ids(&step)
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
    };
    let unborn = |file: &str| {
        let text = format!("the state before feature {} is not stated: state 3 of x/BREP.{file} holds a body, and no earlier timeline item has a state of that history.", feature_id(2));
        at_one("history.state-unread", &text)
    };
    let short = |file: &str| {
        at_one(
            "history.state-tail-assumed",
            &tail(&feature_id(1)).replace("x.smbh", &format!("x/BREP.{file}")),
        )
    };
    for found in [unborn("a.smbh"), short("a.smbh")] {
        assert_eq!(found, Some(vec![second.clone()]));
    }
    for found in [unborn("b.smbh"), short("b.smbh")] {
        assert_eq!(found, Some(vec![first.clone()]));
    }
    // A history no body is of was not understood: every body may be meant.
    assert_eq!(unborn("c.smbh"), None);
    assert_eq!(short("c.smbh"), None);
}

#[test]
fn stored_geometry_is_awaited_until_one_state_holds_all_of_it() {
    // cadmpeg shows one of the two bodies a Base Feature brought in one state too late.
    let second = "synthetic:second:body#0";
    let steps = |bodies: Value| {
        let part = model(design_of(
            [
                stored(bodies),
                extrude(2, Some(blind(2.0)), cut()),
                extrude(3, Some(blind(2.0)), cut()),
            ],
            |cube, nothing| {
                let more = moved(cube, "synthetic:second:", 100.0);
                let mut first = state(1, nothing, &after(2));
                first["content"]["delta"]["removed"] = removed(&more);
                vec![
                    state(3, &more, &current()),
                    state(2, nothing, &after(3)),
                    first,
                ]
            },
        ));
        let states = states(&part, &[]);
        [1, 2, 3].map(|n| states.after(&part, &feature_id(n)).is_some())
    };
    assert_eq!(steps(json!([CUBE, second])), [false, true, true]);
    assert_eq!(steps(json!([CUBE])), [true; 3]);
    // A body no state ever holds is awaited to the end.
    assert_eq!(steps(json!([CUBE, "synthetic:never:body#0"])), [false; 3]);
}

#[test]
fn stale_ambiguous_and_broken_states_are_unknown() {
    let changed = |change: fn(&mut Vec<Value>)| {
        model(design(|_, nothing| {
            let mut rows = vec![
                state(3, nothing, &current()),
                state(2, nothing, &after(3)),
                state(1, nothing, &after(2)),
            ];
            change(&mut rows);
            rows
        }))
    };
    let known = |part: &Model| {
        let states = states(part, &[]);
        [1, 2, 3].map(|n| states.after(part, &feature_id(n)).is_some())
    };
    assert_eq!(known(&changed(|_| {})), [true; 3]);
    // Every state stated from a stale one is no better than it.
    let stale = changed(|rows| rows[1]["status"] = json!("stale"));
    assert_eq!(known(&stale), [false, false, true]);
    let twice = changed(|rows| {
        let mut again = rows[0].clone();
        again["id"] = json!("test:design:evaluation#9");
        rows.push(again);
    });
    assert_eq!(known(&twice), [true, true, false]);
    let broken = changed(|rows| rows[1]["content"]["base"] = after(8));
    assert_eq!(known(&broken), [false, false, true]);
}

#[test]
fn a_state_is_measured_when_it_is_asked_for() {
    let part = model(chain());
    let asked = |waiting: usize| {
        let mut states = states(&part, &[]);
        states.limits = Limits { waiting, ..LIMITS };
        states
    };
    let measured = |states: &DesignStates<'_>| {
        [1, 2, 3].map(|n| {
            let bodies = &states.measured().steps[&feature_id(n)].bodies;
            bodies
                .iter()
                .all(|held| held.measures.measured.get().is_some())
        })
    };
    let lazy = asked(LIMITS.waiting);
    assert_eq!(measured(&lazy), [false; 3]);
    let last = lazy.after(&part, &feature_id(3)).unwrap();
    assert!(last.bodies.iter().all(|body| body.volume.is_some()));
    // The second step ends with the same cube; the first still has its own.
    assert_eq!(measured(&lazy), [false, true, true]);
    // With no room to wait, all are measured at once, and the answers are the same.
    let eager = asked(0);
    assert_eq!(measured(&eager), [true; 3]);
    for n in 1..=3 {
        let step = eager.after(&part, &feature_id(n));
        assert!(step.is_some());
        assert_eq!(step, lazy.after(&part, &feature_id(n)));
    }
}

#[test]
fn only_fusion_states_are_measured() {
    let mut part = model(chain());
    part.ir.source = None;
    assert_eq!(states(&part, &[]).after(&part, &feature_id(3)), None);
}

#[test]
fn a_design_past_the_limits_leaves_its_earliest_states_unmeasured() {
    let part = model(chain());
    let known = |limits: Limits| {
        let mut states = states(&part, &[]);
        states.limits = limits;
        [1, 2, 3].map(|n| states.after(&part, &feature_id(n)).is_some())
    };
    assert_eq!(known(LIMITS), [true; 3]);
    // The cube's six faces are measured once for the last two states, the second cube's after.
    assert_eq!(
        known(Limits {
            faces: 11,
            ..LIMITS
        }),
        [false, true, true]
    );
    assert_eq!(
        known(Limits {
            faces: 12,
            ..LIMITS
        }),
        [true; 3]
    );
    let cube = crate::ir_retain::identities(&part.ir.geometry).len();
    // The first state holds two cubes: too large by itself, before anything is resolved.
    let single = Limits {
        state_records: cube,
        ..LIMITS
    };
    assert_eq!(known(single), [false, true, true]);
    let all = Limits {
        records: 2 * cube,
        ..LIMITS
    };
    assert_eq!(known(all), [false, true, true]);
}

#[test]
fn adjacent_faces_of_one_surface_count_once() {
    let ir = design(|_, _| Vec::new());
    assert_eq!(super::face_counts(&ir.geometry)[CUBE], (6, 6));
    // Put another face on the first one's plane: where the two meet at an edge they are pieces
    // of one surface, as a Split Face leaves them.
    let shared = ir.geometry.faces[0].surface.clone();
    let edges = |at: usize| -> std::collections::BTreeSet<String> {
        let loops: std::collections::BTreeSet<_> = ir
            .geometry
            .loops
            .iter()
            .filter(|row| row.face == ir.geometry.faces[at].id)
            .map(|row| row.id.clone())
            .collect();
        ir.geometry
            .coedges
            .iter()
            .filter(|row| loops.contains(&row.owner_loop))
            .map(|row| row.edge.as_str().to_owned())
            .collect()
    };
    let meets = |at: usize| edges(0).intersection(&edges(at)).next().is_some();
    let on = |at: usize| {
        let mut records = ir.geometry.clone();
        records.faces[at].surface = shared.clone();
        super::face_counts(&records)[CUBE]
    };
    assert_eq!(on((1..6).find(|at| meets(*at)).unwrap()), (5, 6));
    // The opposite face shares no edge with it, so it stays a face of its own.
    assert_eq!(on((1..6).find(|at| !meets(*at)).unwrap()), (6, 6));
    let mut unread = ir.geometry.clone();
    unread.surfaces.retain(|surface| surface.id != shared);
    assert!(super::face_counts(&unread).is_empty());
}

/// A ring with the radii 9 and 3 mm, cut along the circles on its top and its bottom: two faces
/// of one torus, neither of which shows the direction of the other.
fn split_ring() -> cadmpeg_ir::document::Topology {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, TorusSurface};
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
        VertexId,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{
        Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
        LoopRing, Point, Region, Sense, Shell, Vertex,
    };
    let id = |kind: &str, name: &str| format!("synthetic:ring:{kind}#{name}");
    let (up, across) = (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0));
    let mut ir = CadIr::empty();
    let records = &mut ir.geometry;
    let shell = ShellId::mint(id("shell", "0")).unwrap();
    let region = RegionId::mint(id("region", "0")).unwrap();
    let body = BodyId::mint(id("body", "0")).unwrap();
    let surface = SurfaceId::mint(id("surface", "0")).unwrap();
    let torus = TorusSurface::try_new(Point3::new(0.0, 0.0, 0.0), up, across, 9.0, 3.0).unwrap();
    records.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)),
        source_object: None,
    });
    for (name, z) in [("low", -3.0), ("high", 3.0)] {
        let point = PointId::mint(id("point", name)).unwrap();
        let vertex = VertexId::mint(id("vertex", name)).unwrap();
        let curve = CurveId::mint(id("curve", name)).unwrap();
        let at = cadmpeg_ir::units::FinitePoint3::new(Point3::new(9.0, 0.0, z)).unwrap();
        records.points.push(Point::new(point.clone(), at, None));
        records.vertices.push(Vertex {
            id: vertex.clone(),
            point,
            tolerance: None,
        });
        let circle = CircleCurve::try_new(Point3::new(0.0, 0.0, z), up, across, 9.0).unwrap();
        records.curves.push(Curve {
            id: curve.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
            parameter_range: None,
            source_object: None,
        });
        records.edges.push(Edge {
            id: EdgeId::mint(id("edge", name)).unwrap(),
            carrier: EdgeCarrier::unbounded(Some(curve)),
            ends: Some(EdgeEnds::new(vertex.clone(), vertex)),
            tolerance: None,
        });
    }
    for (side, other, senses) in [
        ("outer", "inner", [Sense::Forward, Sense::Reversed]),
        ("inner", "outer", [Sense::Reversed, Sense::Forward]),
    ] {
        let face = FaceId::mint(id("face", side)).unwrap();
        let mut loops = Vec::new();
        for (name, sense) in ["low", "high"].into_iter().zip(senses) {
            let boundary = LoopId::mint(id("loop", &format!("{side}-{name}"))).unwrap();
            let coedge = CoedgeId::mint(id("coedge", &format!("{side}-{name}"))).unwrap();
            records.coedges.push(Coedge {
                id: coedge.clone(),
                owner_loop: boundary.clone(),
                edge: EdgeId::mint(id("edge", name)).unwrap(),
                radial_next: CoedgeId::mint(id("coedge", &format!("{other}-{name}"))).unwrap(),
                sense,
                pcurves: Vec::new(),
                use_curve: None,
            });
            records.loops.push(Loop {
                id: boundary.clone(),
                face: face.clone(),
                boundary: LoopBoundary::Ring(LoopRing::new(vec![coedge], Vec::new()).unwrap()),
            });
            loops.push(boundary);
        }
        records.faces.push(Face {
            id: face,
            shell: shell.clone(),
            surface: surface.clone(),
            sense: Sense::Forward,
            loops: FaceLoops::unspecified(loops),
            name: None,
            color: None,
            tolerance: None,
        });
    }
    records
        .shells
        .push(Shell::new(shell.clone(), region.clone()));
    records
        .regions
        .push(Region::new(region, body.clone(), vec![shell]));
    records.bodies.push(Body {
        id: body,
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    ir.geometry
}

#[test]
fn a_body_whose_direction_nothing_confirms_keeps_its_area() {
    let ir = design(|_, _| Vec::new());
    let found = super::measure(&ir, split_ring());
    let [ring] = found.as_slice() else {
        panic!("{found:?}");
    };
    assert_eq!(
        (ring.volume, ring.centroid, ring.bounds),
        (None, None, None)
    );
    let area = ring.area.unwrap();
    // 4 pi^2 times both radii, whichever side each of the two faces lies on.
    let whole = 4.0 * std::f64::consts::PI.powi(2) * 9.0 * 3.0;
    assert!((area.value - whole).abs() <= 1e-6 * whole, "{area:?}");
    assert!(area.declared);
    // The ring reaches as far as both radii together.
    let (low, high) = area.bounds.unwrap();
    assert!(low
        .iter()
        .chain(&high)
        .any(|at| (at.abs() - 12.0).abs() < 1e-6));
    // Two faces as stored, on one torus. SolidCraft gives a body with a torus no count to
    // compare, so only the area carries it.
    assert_eq!((area.faces, ring.faces), (Some((1, 2)), None));
    // A body with a volume has its area as well, and nothing in it is in doubt.
    let found = super::measure(&ir, ir.geometry.clone());
    let area = found[0].area.unwrap();
    assert!((area.value - 600.0).abs() <= 1e-6);
    assert!(!area.declared && found[0].volume.is_some());
    assert_eq!((area.faces, found[0].faces), (Some((6, 6)), Some((6, 6))));
}

#[test]
fn a_body_with_a_face_that_has_no_area_has_none() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let ir = design(|_, _| Vec::new());
    let mut records = ir.geometry.clone();
    records.surfaces[0].geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    let found = super::measure(&ir, records);
    let [body] = found.as_slice() else {
        panic!("{found:?}");
    };
    // The area of the other five faces is not the area of the body.
    assert_eq!((body.area, body.volume, body.faces), (None, None, None));
}

/// Fails when a new pin words a loss about the states in a way that isn't understood here, or has
/// a new code for one: the states would then quietly stop being used.
#[test]
fn the_losses_of_real_designs_are_understood() {
    let mut codes = std::collections::BTreeSet::new();
    for name in ["extrude_two_sided_signs.f3d", "joint_revolute_limits.f3d"] {
        let (part, report) = fixture(name);
        let states = DesignStates::new(&part, report.losses(), true);
        let unreadable = states.qualifiers.unreadable();
        assert!(unreadable.is_empty(), "{name}: {unreadable:?}");
        codes.extend(
            report
                .losses()
                .iter()
                .filter_map(|loss| loss.code.clone())
                .filter(|code| code.starts_with("f3d/history.state")),
        );
    }
    // Without a loss of the kind the test would say nothing.
    assert!(!codes.is_empty());
}

#[test]
fn the_states_of_a_real_design_hold_what_its_author_describes() {
    // Four squares, each extruded to two sides as a new body, then three more extrudes.
    let (part, report) = fixture("extrude_two_sided_signs.f3d");
    let states = DesignStates::new(&part, report.losses(), true);
    let steps: Vec<StoredStep> = part
        .ir
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Extrude(_)
            )
        })
        .filter_map(|feature| states.after(&part, feature.id.as_str()))
        .collect();
    let mut spans: Vec<Vec<[f64; 2]>> = steps
        .iter()
        .map(|step| {
            let mut spans: Vec<[f64; 2]> = step
                .bodies
                .iter()
                .filter_map(|body| {
                    let (low, high) = body.bounds?.outer;
                    Some([low[2].round(), high[2].round()])
                })
                .collect();
            spans.sort_by(|a, b| a.partial_cmp(b).unwrap());
            spans
        })
        .collect();
    spans.sort_by_key(Vec::len);
    let four = [[-20.0, -5.0], [-20.0, 5.0], [-5.0, 20.0], [5.0, 20.0]];
    assert!(
        spans.iter().any(|spans| *spans == four),
        "{spans:?} {:?}",
        report.losses()
    );
    for body in steps.iter().flat_map(|step| &step.bodies) {
        assert!(body.volume.is_some() && body.centroid.is_some() && body.pieces == 1);
    }
}

#[test]
fn the_records_after_a_step_come_only_from_a_state_that_is_evidence() {
    let read = |ir: CadIr, losses: &[(&str, &str)]| {
        let part = model(ir);
        states(&part, losses)
            .result_records(&part, &feature_id(2), |_| true)
            .map(|records| records.faces.len())
    };
    let stored = |second: fn(&mut Value), more: fn(&Value) -> Vec<Value>| {
        design(move |cube, nothing| {
            let mut evaluation = state(2, cube, &json!({"kind": "empty"}));
            second(&mut evaluation);
            let mut all = vec![state(3, nothing, &current()), evaluation];
            all.extend(more(nothing));
            all
        })
    };
    let none = |_: &Value| Vec::new();
    assert_eq!(read(stored(|_| {}, none), &[]), Some(6));
    // A caller's bound is applied to the records themselves.
    let part = model(stored(|_| {}, none));
    assert!(states(&part, &[])
        .result_records(&part, &feature_id(2), |records| records.faces.len() < 6)
        .is_none());
    // The reader inferred which state stands after the feature.
    let inferred = format!(
        "the state after feature {} is taken to be state 4",
        feature_id(2)
    );
    let losses = [("history.state-inferred", inferred.as_str())];
    assert_eq!(read(stored(|_| {}, none), &losses), None);
    // The state is current itself, and stated from a stale one.
    let on_stale = stored(
        |evaluation| evaluation["content"]["base"] = after(1),
        |nothing| {
            let mut base = state(1, nothing, &json!({"kind": "empty"}));
            base["status"] = json!("stale");
            vec![base]
        },
    );
    assert_eq!(read(on_stale, &[]), None);
    // Two states claim the position after the feature.
    let twice = stored(
        |_| {},
        |nothing| {
            let mut other = state(2, nothing, &json!({"kind": "empty"}));
            other["id"] = json!("test:design:evaluation#other");
            vec![other]
        },
    );
    assert_eq!(read(twice, &[]), None);
}

#[test]
fn the_shapes_around_a_step_are_measured_for_the_proof_of_a_cut() {
    let ir = chain();
    let index = crate::design_history::states::StateIndex::new(&ir);
    let step = feature_id(2);
    let mut touched = index.touched_bodies(&step).unwrap();
    assert!(touched.before.is_empty() && touched.after.is_empty());
    index.measure_touched(&step, &mut touched);
    assert_eq!(touched.before.len(), 2);
    assert_eq!(touched.after.len(), 1);
    let cube = touched.after[CUBE];
    assert!(cube.bounds.is_some() && cube.volume.is_some());
}

#[test]
fn a_pass_over_many_faces_measures_the_same_on_one_thread_and_on_several() {
    let mut wire = crate::ir_wire::to_value(&design(|_, _| Vec::new())).unwrap();
    let one = wire["geometry"].clone();
    // Letters, which keep the records in the order of their ids.
    let many = ('a'..='l').zip(1u32..).fold(one.clone(), |all, (name, n)| {
        let next = moved(
            &one,
            &format!("synthetic:cube{name}:"),
            f64::from(n) * 100.0,
        );
        both(&all, &next)
    });
    wire["geometry"] = many;
    let ir: CadIr = crate::ir_wire::from_value(wire).unwrap();
    assert!(ir.geometry.faces.len() >= super::LARGE_PASS);
    let single = cadmpeg_core::parallelism::serially(|| super::measure(&ir, ir.geometry.clone()));
    let several = super::measure(&ir, ir.geometry.clone());
    assert_eq!(single.len(), 13);
    assert!(single.iter().all(|body| body.volume.is_some()));
    assert_eq!(single, several);
}

/// Two cubes, one of whose surfaces may be made from a curve of the other's.
fn two_cubes(made_from_the_other: bool) -> CadIr {
    let mut wire = crate::ir_wire::to_value(&design(|_, _| Vec::new())).unwrap();
    let one = wire["geometry"].clone();
    let mut all = both(&one, &moved(&one, "synthetic:second:", 100.0));
    if made_from_the_other {
        let surface = one["surfaces"][0]["id"].as_str().unwrap();
        let mine = one["curves"][0]["id"].as_str().unwrap();
        let theirs = mine.replace("synthetic:cube:", "synthetic:second:");
        all["surfaces"][0]["geometry"] = json!({"kind": "solved", "value": {"kind": "unknown"}});
        all["procedural_surfaces"] = json!([{"id": format!("{surface}:construction"),
            "surface": surface, "definition": {"kind": "extrusion", "directrix": theirs,
                "direction": {"x": 0.0, "y": 0.0, "z": 1.0}}}]);
    }
    wire["geometry"] = all;
    crate::ir_wire::from_value(wire).unwrap()
}

/// The records taken out for `bodies` alone.
fn alone_of(
    records: &cadmpeg_ir::document::Topology,
    bodies: &std::collections::BTreeSet<&str>,
) -> cadmpeg_ir::document::Topology {
    super::alone(records, &super::holders(records), &[bodies]).remove(0)
}

/// Bodies taken out together get what each gets by itself, a record they are both made from
/// included.
#[test]
fn bodies_copied_in_one_pass_are_the_ones_copied_alone() {
    let second = CUBE.replace("synthetic:cube:", "synthetic:second:");
    for made_from_the_other in [false, true] {
        let ir = two_cubes(made_from_the_other);
        let records = &ir.geometry;
        let groups = [[CUBE].into(), [second.as_str()].into()];
        let both = super::alone(records, &super::holders(records), &[&groups[0], &groups[1]]);
        assert_eq!(both.len(), 2);
        for (dealt, bodies) in both.iter().zip(&groups) {
            assert_eq!(dealt.bodies.len(), 1);
            assert_eq!(*dealt, alone_of(records, bodies));
        }
        let theirs = |at: usize| {
            let ids = crate::ir_retain::identities(&both[at]).into_iter();
            ids.filter(|id| !id.starts_with(["synthetic:cube:", "synthetic:second:"][at]))
                .count()
        };
        assert_eq!(
            [theirs(0), theirs(1)],
            [usize::from(made_from_the_other), 0]
        );
        // One group of both holds everything.
        let all = [CUBE, second.as_str()].into();
        assert_eq!(alone_of(records, &all), *records);
    }
}

#[test]
fn a_body_copied_alone_measures_as_among_the_others() {
    let ir = two_cubes(false);
    let all = &ir.geometry;
    let alone = alone_of(all, &[CUBE].into());
    assert_eq!(alone.faces.len() * 2, all.faces.len());
    let ids = |records| {
        let ids = crate::ir_retain::identities(records).into_iter();
        ids.map(str::to_owned).collect::<Vec<_>>()
    };
    assert!(ids(&alone)
        .iter()
        .all(|id| id.starts_with("synthetic:cube:")));
    assert_eq!(ids(&alone).len() * 2, ids(all).len());
    let among = super::measure(&ir, all.clone());
    let single = super::measure(&ir, alone);
    assert_eq!((single.len(), among.len()), (1, 2));
    assert!(single[0].volume.is_some() && single[0].bounds.is_some());
    assert!(among.contains(&single[0]));
}

#[test]
fn a_body_copied_alone_keeps_what_its_surfaces_are_made_from() {
    let ir = two_cubes(true);
    let alone = alone_of(&ir.geometry, &[CUBE].into());
    assert_eq!(alone.bodies.len(), 1);
    assert_eq!(alone.procedural_surfaces.len(), 1);
    let theirs = |id: &&str| id.starts_with("synthetic:second:");
    let kept: Vec<&str> = crate::ir_retain::identities(&alone)
        .into_iter()
        .filter(theirs)
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let curves = alone.curves.iter().map(|curve| curve.id.as_str());
    assert_eq!(curves.filter(theirs).count(), 1);
}

#[test]
fn a_body_copied_alone_keeps_the_curves_one_of_its_curves_is_joined_from() {
    let mut wire = crate::ir_wire::to_value(&two_cubes(false)).unwrap();
    let curves = wire["geometry"]["curves"].as_array_mut().unwrap();
    let at = |curves: &[Value], space: &str| {
        let of = |row: &Value| row["id"].as_str().unwrap().starts_with(space);
        curves.iter().position(of).unwrap()
    };
    let (mine, theirs) = (
        at(curves, "synthetic:cube:"),
        at(curves, "synthetic:second:"),
    );
    let child = curves[theirs]["id"].clone();
    curves[mine]["geometry"] = json!({"kind": "solved", "value": {"kind": "composite",
        "segments": [{"curve": child, "same_sense": true, "transition": "continuous"}]}});
    let ir: CadIr = crate::ir_wire::from_value(wire).unwrap();
    let alone = alone_of(&ir.geometry, &[CUBE].into());
    let kept: Vec<&str> = crate::ir_retain::identities(&alone)
        .into_iter()
        .filter(|id| id.starts_with("synthetic:second:"))
        .collect();
    assert_eq!(kept, [child.as_str().unwrap()]);
}

#[test]
fn a_part_that_builds_a_moved_body_is_compared_with_that_body_before_the_move() {
    use crate::design_history::moved_body::{hold_nothing, Moved};
    const SECOND: &str = "synthetic:second:body#0";
    let paste = json!({"kind": "stored", "value": {"bodies": [CUBE], "tessellations": [],
        "origin": {"kind": "linked"}, "native_options": {}, "source_settings": {}}});
    let ir = design_of(
        [
            extrude(1, Some(blind(5.0)), new_body()),
            extrude(2, Some(blind(2.0)), cut()),
            paste,
        ],
        |cube, nothing| {
            vec![
                state(3, nothing, &current()),
                state(2, nothing, &after(3)),
                state(1, &moved(cube, "synthetic:second:", 100.0), &after(2)),
            ]
        },
    );
    // The cube is in the other component. The body that is gone belongs to the timeline's.
    let mut wire = crate::ir_wire::to_value(&ir).unwrap();
    for row in wire["model"]["product_definitions"].as_array_mut().unwrap() {
        row["bodies"] = if row["id"] == OTHER {
            json!([CUBE])
        } else {
            json!([])
        };
    }
    let whole = model(crate::ir_wire::from_value(wire).unwrap());
    let states = states(&whole, &[]);
    let mut part = whole.clone();
    part.ir.fragment = true;
    let first = states.after(&part, &feature_id(1)).unwrap();
    assert_eq!(ids(&first), [CUBE]);
    let step = part
        .ir
        .design
        .features
        .iter_mut()
        .find(|step| step.id.as_str() == feature_id(3))
        .unwrap();
    let set = |id: &str| std::collections::BTreeSet::from([id.to_owned()]);
    let mut taken = Moved {
        from: set(SECOND),
        to: set(CUBE),
        all: set(SECOND),
        by: IDENTITY,
    };
    hold_nothing(step, &taken).unwrap();
    let first = states.after(&part, &feature_id(1)).unwrap();
    assert_eq!(ids(&first), [CUBE, SECOND]);
    // Where the move states another place, the body is compared there, and the others stay.
    taken.by[0][3] = -100.0;
    let step = part.ir.design.features.last_mut().unwrap();
    assert_eq!(step.id.as_str(), feature_id(3));
    hold_nothing(step, &taken).unwrap();
    let carried = states.after(&part, &feature_id(1)).unwrap();
    assert_eq!(carried.bodies[0], first.bodies[0]);
    let low = |body: &MeasuredBody| body.bounds.unwrap().outer.0;
    let ([x, y, z], [to_x, to_y, to_z]) = (low(&first.bodies[1]), low(&carried.bodies[1]));
    assert!((x - 100.0 - to_x).abs() < 1e-9 && y == to_y && z == to_z);
    assert_eq!(first.bodies[1].volume, carried.bodies[1].volume);
}

#[test]
fn a_box_is_tight_after_a_quarter_turn_and_only_contains_the_body_after_another() {
    let corners = ([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]);
    let body = MeasuredBody {
        id: CUBE.to_owned(),
        bounds: Some(StoredBox {
            outer: corners,
            inner: Some(corners),
        }),
        faces: Some((6, 6)),
        volume: Some((6.0, 0.0)),
        centroid: Some(([0.5, 1.0, 1.5], 0.0)),
        area: None,
        pieces: 1,
        as_it_ends: true,
    };
    let turned = |cos: f64, sin: f64| {
        placed(
            &body,
            &[
                [cos, -sin, 0.0, 10.0],
                [sin, cos, 0.0, 0.0],
                [0.0, 0.0, 1.0, -40.0],
            ],
        )
    };
    let quarter = turned(0.0, 1.0);
    let expected = ([8.0, 0.0, -40.0], [10.0, 1.0, -37.0]);
    let bounds = quarter.bounds.unwrap();
    assert_eq!((bounds.outer, bounds.inner), (expected, Some(expected)));
    assert_eq!(quarter.centroid, Some(([9.0, 0.5, -38.5], 0.0)));
    assert_eq!((quarter.faces, quarter.volume), (body.faces, body.volume));
    assert!(!quarter.as_it_ends);
    let other = turned(0.6, 0.8).bounds.unwrap();
    assert_eq!(other.inner, None);
    let (low, high) = other.outer;
    assert!((low[0] - 8.4).abs() < 1e-9 && (high[0] - 10.6).abs() < 1e-9);
    assert!(low[1].abs() < 1e-9 && (high[1] - 2.0).abs() < 1e-9);
}

#[test]
fn a_component_is_not_asked_for_a_body_whose_steps_went_to_another_part() {
    const SECOND: &str = "synthetic:second:body#0";
    let whole = model(chain());
    let states = states(&whole, &[]);
    let mut part = whole.clone();
    part.ir.fragment = true;
    let first = states.after(&part, &feature_id(1)).unwrap();
    assert_eq!(ids(&first), [CUBE, SECOND]);
    let given = |part: &str| {
        let mut found = crate::assembly::consumed::StepBodies::default();
        found.given.insert(SECOND.to_owned(), part.to_owned());
        found
    };
    whole.ir.keep_step_bodies(given(OTHER));
    let first = states.after(&part, &feature_id(1)).unwrap();
    assert_eq!(ids(&first), [CUBE]);
    // The part that took them holds the body.
    whole.ir.keep_step_bodies(given(SCOPE));
    let first = states.after(&part, &feature_id(1)).unwrap();
    assert_eq!(ids(&first), [CUBE, SECOND]);
}
