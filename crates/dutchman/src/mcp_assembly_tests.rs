use super::*;
use std::cell::Cell;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../dutchman-core/tests/fixtures")
        .join(name)
}

fn call(name: &str, arguments: Value) -> Value {
    let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": name, "arguments": arguments}});
    super::super::handle(&message.to_string()).unwrap()
}

fn arguments(value: Value) -> Arguments {
    value.as_object().cloned().unwrap()
}

fn count_in(folder: &Path) -> usize {
    std::fs::read_dir(folder).unwrap().count()
}

fn write(path: &Path, value: &Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, value.to_string()).unwrap();
}

fn part(id: &str, name: &str, identity: Option<&str>) -> Value {
    json!({"id": id, "name": name, "kind": "part", "definition": null, "identity": identity,
        "state": "handed_over", "folder": format!("parts/{id}"),
        "steps": {"total": 2, "unread": 1}, "history_withheld": null})
}

fn sub_assembly(id: &str, name: &str) -> Value {
    let mut row = part(id, name, None);
    row["kind"] = json!("assembly");
    row
}

fn unread_part(id: &str, name: &str, reason: &str) -> Value {
    json!({"id": id, "name": name, "kind": "part", "definition": null, "identity": null,
        "state": "unread", "folder": null, "reason": reason})
}

fn instance(number: usize, part: &str, visible: bool) -> Value {
    json!({"id": format!("instance-{number}"), "name": format!("{part}:{number}"), "part": part,
        "visible": visible, "state": "placed",
        "placement": {"origin": [0, 0, 0], "x_axis": [1, 0, 0], "y_axis": [0, 1, 0], "z_axis": [0, 0, 1]}})
}

fn joint(number: usize, kind: &str, first: &[&str], second: &[&str]) -> Value {
    json!({"id": format!("joint-{number}"), "source_id": null, "name": null, "type": kind,
        "suppressed": false, "locked": null, "state": "described",
        "first": {"instance": first}, "second": {"instance": second}, "position": null, "limits": {}})
}

fn put_assembly(
    folder: &Path,
    name: &str,
    parts: Vec<Value>,
    instances: Vec<Value>,
    joints: Vec<Value>,
) {
    let document = json!({
        "schema": "dutchman.assembly/1", "name": name, "source": {"format": "x"},
        "units": {"length": "mm", "angle": "rad"}, "parts": parts, "own_part": null,
        "instances": instances, "held": [["instance-1"]], "held_in_source": 1,
        "joints": if joints.is_empty() { "not_described" } else { "in_joint_list" },
        "joints_in_source": joints.len(), "joint_list": joints, "grounded": [["instance-2"]],
    });
    write(&folder.join("assembly.json"), &document);
    write(
        &folder.join("history.json"),
        &json!({"schema": "dutchman.history/1", "source": {"format": "x", "name": name},
            "state": "none", "reason": "no steps", "steps": [], "bodies": [], "notes": []}),
    );
    write(
        &folder.join("manifest.json"),
        &json!({"schema": "dutchman.handover/1", "kind": "assembly",
            "history": "history.json", "assembly": "assembly.json"}),
    );
}

fn put_part(folder: &Path, name: &str) {
    write(
        &folder.join("history.json"),
        &json!({"schema": "dutchman.history/1", "source": {"format": "x", "name": name},
        "state": "partial", "parameters": [], "sketches": [], "bodies": [], "notes": [],
        "steps": [
            {"id": "s1", "name": "Pad", "operation": {"kind": "extrude"}},
            {"id": "s2", "name": "Loft\u{202e}", "operation":
                {"kind": "unread", "reason": "lofts are not read yet"}},
        ]}),
    );
    write(
        &folder.join("manifest.json"),
        &json!({"schema": "dutchman.handover/1", "history": "history.json"}),
    );
}

/// A cart: a frame, two wheel sets (one hidden) of two wheels and three bolts, two bolts of its own,
/// a part we can't read, and a file that was not found.
fn cart() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut hidden_set = instance(3, "part-2", false);
    hidden_set["name"] = json!("Set\u{202e}:2");
    let mut unplaced = instance(5, "part-3", true);
    unplaced["state"] = json!("unread");
    unplaced["placement"] = Value::Null;
    unplaced["reason"] = json!("the file does not state where this part is placed");
    let mut gears = json!({"id": "joint-3", "source_id": null, "name": "Gears", "type": null,
        "suppressed": null, "locked": null, "state": "unread",
        "reason": "joints of its kind aren't described yet"});
    gears["name"] = json!("Gears");
    put_assembly(
        root,
        "cart",
        vec![
            part("part-1", "frame", Some("file frame")),
            sub_assembly("part-2", "wheel set"),
            part("part-3", "bolt", Some("file bolt")),
            unread_part("part-4", "script", "scripts are not supported yet"),
        ],
        vec![
            instance(1, "part-1", true),
            instance(2, "part-2", true),
            hidden_set,
            instance(4, "part-3", true),
            unplaced,
            instance(6, "part-4", true),
            json!({"id": "left-out-1", "name": "cover:1", "file": "cover", "part": null,
                "state": "unread", "reason": "not found", "stage": "input"}),
        ],
        vec![
            joint(
                1,
                "revolute",
                &["instance-1"],
                &["instance-2", "instance-1"],
            ),
            joint(2, "rigid", &["instance-1"], &["instance-4"]),
            gears,
        ],
    );
    let set = root.join("parts/part-2");
    put_assembly(
        &set,
        "wheel set",
        vec![
            part("part-1", "wheel", Some("file wheel")),
            part("part-2", "bolt", Some("file bolt")),
        ],
        vec![
            instance(1, "part-1", true),
            instance(2, "part-1", true),
            instance(3, "part-2", true),
            instance(4, "part-2", true),
            instance(5, "part-2", false),
        ],
        vec![joint(1, "rigid", &["instance-1"], &["instance-3"])],
    );
    put_part(&root.join("parts/part-1"), "frame");
    put_part(&root.join("parts/part-3"), "bolt");
    put_part(&set.join("parts/part-1"), "wheel");
    put_part(&set.join("parts/part-2"), "bolt");
    dir
}

fn ids(path: &str) -> Vec<String> {
    path.split('/').map(str::to_owned).collect()
}

fn asked(from: usize, to: usize) -> Option<Asked> {
    Some(Asked {
        from: Some(from),
        to: Some(to),
    })
}

/// [`structure_of`] with a range of instances, a range of joints, or neither.
fn rows_of(
    root: &Path,
    part: &[String],
    summary: bool,
    instances: Option<Asked>,
    joints: Option<Asked>,
) -> Result<Value, String> {
    let cut = Cut {
        instances,
        joints,
        joints_of: None,
    };
    structure_of(root, part, summary, &cut)
}

/// The joints of one instance, or a range of them.
fn joints_of(root: &Path, id: &str, joints: Option<Asked>) -> Result<Value, String> {
    let cut = Cut {
        instances: None,
        joints,
        joints_of: Some(id.to_owned()),
    };
    structure_of(root, &[], false, &cut)
}

fn names(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect()
}

#[test]
fn a_summary_counts_each_part_over_all_levels() {
    let dir = cart();
    let summary = rows_of(dir.path(), &[], true, None, None).unwrap();
    assert_eq!(summary["schema"], SUMMARY_SCHEMA);
    assert_eq!(summary["ok"], true);
    assert_eq!(summary["part"], Value::Null);
    let counts: Vec<_> = summary["part_list"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["id"].as_str().unwrap(),
                row["name"].as_str().unwrap(),
                row["instances"].as_u64().unwrap(),
                row["hidden"].as_u64().unwrap(),
                row["not_placed"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        counts,
        [
            ("part-1", "frame", 1, 0, 0),
            ("part-2", "wheel set", 2, 1, 0),
            // Two in each of two sets, and one of the sets is hidden.
            ("part-2/part-1", "wheel", 4, 2, 0),
            // Three in each set (one hidden by itself), and two beside them. One row, because both
            // levels name the same source.
            ("part-2/part-2", "bolt", 8, 4, 1),
            ("part-4", "script", 1, 0, 0),
        ]
    );
    assert_eq!(summary["parts"], json!({"total": 5, "unread": 1}));
    assert_eq!(summary["parts_not_listed"], 0);
    assert_eq!(
        summary["instances"],
        json!({"total": 17, "of_sub_assemblies": 2, "hidden": 7, "not_placed": 2, "without_part": 1})
    );
}

#[test]
fn a_part_in_a_sub_assembly_without_a_placement_is_not_placed_either() {
    let dir = tempfile::tempdir().unwrap();
    let mut lost = instance(2, "part-1", true);
    lost["state"] = json!("unread");
    lost["placement"] = Value::Null;
    lost["reason"] = json!("the file does not state where this part is placed");
    put_assembly(
        dir.path(),
        "top",
        vec![sub_assembly("part-1", "set")],
        vec![instance(1, "part-1", true), lost],
        Vec::new(),
    );
    let set = dir.path().join("parts/part-1");
    put_assembly(
        &set,
        "set",
        vec![part("part-1", "wheel", None)],
        vec![instance(1, "part-1", true), instance(2, "part-1", true)],
        Vec::new(),
    );
    put_part(&set.join("parts/part-1"), "wheel");
    let summary = rows_of(dir.path(), &[], true, None, None).unwrap();
    assert_eq!(summary["part_list"][0]["not_placed"], 1);
    assert_eq!(summary["part_list"][1]["instances"], 4);
    assert_eq!(summary["part_list"][1]["not_placed"], 2);
    // Only one instance is `unread` itself.
    assert_eq!(summary["unread"][0]["count"], 1);
}

#[test]
fn a_summary_counts_joints_per_type_and_each_reason() {
    let dir = cart();
    let summary = rows_of(dir.path(), &[], true, None, None).unwrap();
    // The joint of the wheel set is there twice, as the set is.
    assert_eq!(
        summary["joints"],
        json!({"state": "in_joint_list", "total": 5,
            "types": {"other": 1, "revolute": 1, "rigid": 3},
            "unread": 1, "suppressed": 0, "suppression_not_stated": 1})
    );
    assert_eq!(summary["held"], 3);
    assert_eq!(summary["grounded"], 3);
    let mut reasons: Vec<_> = summary["unread"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["of"].as_str().unwrap(),
                row["reason"].as_str().unwrap(),
                row["count"].as_u64().unwrap(),
            )
        })
        .collect();
    reasons.sort_unstable();
    assert_eq!(
        reasons,
        [
            ("instance", "not found", 1),
            (
                "instance",
                "the file does not state where this part is placed",
                1
            ),
            ("joint", "joints of its kind aren't described yet", 1),
            ("part", "scripts are not supported yet", 1),
        ]
    );
    assert_eq!(summary["unread_not_listed"], 0);
}

#[test]
fn a_summary_says_what_the_file_holds_and_no_row_has() {
    let dir = cart();
    let summary = rows_of(dir.path(), &[], true, None, None).unwrap();
    assert_eq!(summary["dropped"], json!([]));
    let path = dir.path().join("history.json");
    let mut history = read_json(&path).unwrap();
    history["notes"] = json!([
        {"severity": "info", "message": "about something else"},
        {"severity": "dropped", "about": "occurrence \"Lid\"", "message": "suppressed; left out"},
    ]);
    write(&path, &history);
    let summary = rows_of(dir.path(), &[], true, None, None).unwrap();
    assert_eq!(
        summary["dropped"],
        json!([{"about": "occurrence \"Lid\"", "message": "suppressed; left out"}])
    );
    assert_eq!(summary["dropped_not_listed"], 0);
    // The export says it only in the history of the assembly file, so a sub-assembly's summary has
    // it too.
    let inner = rows_of(dir.path(), &ids("part-2"), true, None, None).unwrap();
    assert_eq!(inner["dropped"], summary["dropped"]);
}

#[test]
fn a_summary_says_what_each_part_is_made_of() {
    let dir = cart();
    let path = dir.path().join("parts/part-1/history.json");
    let mut history = read_json(&path).unwrap();
    history["bodies"] = json!([
        {"id": "a", "material": {"name": "Oak\u{202e}", "density": 0.7}},
        {"id": "b", "material": {"name": "Oak\u{202e}", "density": 0.7}},
        {"id": "c", "material": {"density": 2.5}},
        {"id": "d"},
    ]);
    history["notes"] = json!([
        {"severity": "degraded", "about": "material", "message": "the material Ash is left out"},
        {"severity": "degraded", "about": "appearance", "message": "about a color"},
    ]);
    write(&path, &history);
    let summary = rows_of(dir.path(), &[], true, None, None).unwrap();
    let frame = &summary["part_list"][0];
    assert_eq!(
        frame["materials"],
        json!([{"name": "Oak", "density": 0.7}, {"name": null, "density": 2.5}])
    );
    assert_eq!(frame["materials_not_listed"], 0);
    assert_eq!(frame["bodies_without_material"], 1);
    // A sub-assembly has parts and no bodies here, and we don't know those of an unread part.
    for at in [1_usize, 4] {
        let row = &summary["part_list"][at];
        assert_eq!(row["materials"], Value::Null, "{row}");
        assert_eq!(row["bodies_without_material"], Value::Null, "{row}");
    }
    let left_out: Vec<_> = summary["unread"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["of"] == "material")
        .collect();
    assert_eq!(left_out.len(), 1);
    assert_eq!(left_out[0]["reason"], "the material Ash is left out");
    assert_eq!(left_out[0]["count"], 1);
}

#[test]
fn a_long_list_of_materials_is_cut_and_counted() {
    let bodies: Vec<Value> = (0..MAX_MATERIALS + 3)
        .map(|index| json!({"id": format!("b{index}"), "material": {"name": format!("m{index}")}}))
        .collect();
    let row = part_row(Part {
        id: "part-1".to_owned(),
        name: Value::Null,
        kind: json!("part"),
        state: json!("handed_over"),
        reason: None,
        times: Times::default(),
        made: Some(Made::of(&json!({"bodies": bodies}))),
    });
    assert_eq!(row["materials"].as_array().unwrap().len(), MAX_MATERIALS);
    assert_eq!(row["materials_not_listed"], 3);
    assert_eq!(row["bodies_without_material"], 0);
}

#[test]
fn a_summary_of_a_sub_assembly_has_ids_that_work_from_the_top() {
    let dir = cart();
    let summary = rows_of(dir.path(), &ids("part-2"), true, None, None).unwrap();
    assert_eq!(summary["name"], "wheel set");
    assert_eq!(summary["part"], "part-2");
    assert_eq!(
        names(&summary["part_list"]),
        ["part-2/part-1", "part-2/part-2"]
    );
    assert_eq!(summary["part_list"][1]["instances"], 3);
    let form = Form::of(&Arguments::new()).unwrap();
    let id = summary["part_list"][0]["id"].as_str().unwrap();
    let history = history_of(dir.path(), &ids(id), &form).unwrap();
    assert_eq!(history["source"]["name"], "wheel");
}

#[test]
fn a_readable_copy_of_a_part_takes_the_place_of_an_unread_one() {
    let mut tally = Tally::default();
    let once = Times {
        total: 1,
        ..Times::default()
    };
    let mut over = unread_part("part-1", "bolt", "over the limit");
    over["identity"] = json!("file bolt");
    tally.part(&over, "part-1", once, None);
    tally.part(
        &part("part-2", "bolt", Some("file bolt")),
        "part-2",
        once,
        Some(Made::default()),
    );
    tally.part(&over, "part-3", once, None);
    assert_eq!(tally.parts.len(), 1);
    assert_eq!(tally.parts[0].id, "part-2");
    assert_eq!(tally.parts[0].state, "handed_over");
    assert_eq!(tally.parts[0].times.total, 3);
    assert!(tally.parts[0].made.is_some());
    // Parts whose source isn't stated are never taken for one.
    tally.part(&part("part-4", "bolt", None), "part-4", once, None);
    tally.part(&part("part-5", "bolt", None), "part-5", once, None);
    assert_eq!(tally.parts.len(), 3);
}

#[test]
fn the_whole_structure_is_the_exported_document() {
    let dir = cart();
    let whole = rows_of(dir.path(), &[], false, None, None).unwrap();
    let mut exported = read_json(&dir.path().join("assembly.json")).unwrap();
    // Text from the file is cleaned, and the reply says that it is data.
    assert_eq!(whole["instances"][2]["name"], "Set:2");
    assert!(whole["note"].as_str().unwrap().contains("data"));
    exported["instances"][2]["name"] = json!("Set:2");
    for (key, value) in exported.as_object().unwrap() {
        assert_eq!(&whole[key], value, "{key}");
    }
    let inner = rows_of(dir.path(), &ids("part-2"), false, None, None).unwrap();
    assert_eq!(inner["name"], "wheel set");
    assert_eq!(inner["part"], "part-2");
}

#[test]
fn a_range_of_instances_names_the_joints_that_join_them() {
    let dir = cart();
    let cut = rows_of(dir.path(), &[], false, asked(1, 2), None).unwrap();
    assert_eq!(names(&cut["instances"]), ["instance-1", "instance-2"]);
    assert_eq!(names(&cut["parts"]), ["part-1", "part-2"]);
    assert_eq!(cut["joint_list"], json!([]));
    assert_eq!(cut["held"], json!([["instance-1"]]));
    assert_eq!(
        cut["range"],
        json!({
            "instances": {"from": 1, "to": 2, "of": 7},
            "joints": {"from": null, "to": null, "of": 3},
            "joints_of": null,
            "joints_outside": ["joint-1", "joint-2"],
            "joints_in_all": 3, "joints_unread_in_all": 1,
            "parts_in_all": 4, "held_in_all": 1, "grounded_in_all": 1,
        })
    );
}

#[test]
fn a_range_of_joints_brings_the_instances_they_join() {
    let dir = cart();
    let cut = rows_of(dir.path(), &[], false, None, asked(2, 9)).unwrap();
    assert_eq!(names(&cut["joint_list"]), ["joint-2", "joint-3"]);
    assert_eq!(names(&cut["instances"]), ["instance-1", "instance-4"]);
    assert_eq!(names(&cut["parts"]), ["part-1", "part-3"]);
    assert_eq!(cut["range"]["joints"], json!({"from": 2, "to": 3, "of": 3}));
    assert_eq!(cut["range"]["joints_outside"], json!([]));
    // Both ranges at once.
    let both = rows_of(dir.path(), &[], false, asked(5, 5), asked(2, 2)).unwrap();
    assert_eq!(
        names(&both["instances"]),
        ["instance-1", "instance-4", "instance-5"]
    );
    assert_eq!(names(&both["joint_list"]), ["joint-2"]);

    let past = rows_of(dir.path(), &[], false, asked(8, 9), None).unwrap_err();
    assert!(past.contains("7 instances"), "{past}");
    let wrong = rows_of(dir.path(), &[], false, None, asked(3, 2)).unwrap_err();
    assert!(wrong.contains("must not be below"), "{wrong}");
}

#[test]
fn the_joints_of_one_instance_come_with_what_they_join() {
    let dir = cart();
    let held = joints_of(dir.path(), "instance-1", None).unwrap();
    assert_eq!(names(&held["joint_list"]), ["joint-1", "joint-2"]);
    assert_eq!(
        names(&held["instances"]),
        ["instance-1", "instance-2", "instance-4"]
    );
    assert_eq!(names(&held["parts"]), ["part-1", "part-2", "part-3"]);
    assert_eq!(held["range"]["joints_of"], "instance-1");
    assert_eq!(
        held["range"]["joints"],
        json!({"from": 1, "to": 2, "of": 2})
    );
    assert_eq!(held["range"]["joints_outside"], json!([]));
    assert_eq!(held["range"]["joints_in_all"], 3);
    assert_eq!(held["range"]["joints_unread_in_all"], 1);

    // The range counts these joints, and names the one it cuts.
    let second = joints_of(dir.path(), "instance-1", asked(2, 2)).unwrap();
    assert_eq!(names(&second["joint_list"]), ["joint-2"]);
    assert_eq!(second["range"]["joints_outside"], json!(["joint-1"]));
    // A joint to something inside a sub-assembly joins the instance of that sub-assembly.
    let set = joints_of(dir.path(), "instance-2", None).unwrap();
    assert_eq!(names(&set["joint_list"]), ["joint-1"]);

    // An instance without a joint is in the reply by itself.
    let free = joints_of(dir.path(), "instance-6", None).unwrap();
    assert_eq!(free["joint_list"], json!([]));
    assert_eq!(names(&free["instances"]), ["instance-6"]);
    assert_eq!(
        free["range"]["joints"],
        json!({"from": null, "to": null, "of": 0})
    );
    let error = joints_of(dir.path(), "instance-99", None).unwrap_err();
    assert!(error.contains("no instance instance-99"), "{error}");
}

#[test]
fn a_part_history_says_how_many_notes_the_assembly_file_has() {
    let dir = cart();
    let path = dir.path().join("history.json");
    let mut history = read_json(&path).unwrap();
    history["notes"] = json!([
        {"severity": "degraded", "about": "wheel: part", "message": "a face was left out"},
        {"severity": "info", "message": "about something else"},
    ]);
    write(&path, &history);
    let form = Form::of(&Arguments::new()).unwrap();
    let wheel = history_of(dir.path(), &ids("part-2/part-1"), &form).unwrap();
    assert_eq!(wheel["notes"], json!([]));
    assert_eq!(wheel["notes_of_file"], 2);
    let whole = history_of(dir.path(), &[], &form).unwrap();
    assert_eq!(whole["notes_of_file"], Value::Null);
    assert_eq!(whole["notes"].as_array().unwrap().len(), 2);
}

#[test]
fn a_part_history_has_the_forms_of_design_history() {
    let dir = cart();
    let read = |value: Value| {
        let form = Form::of(&arguments(value)).unwrap();
        history_of(dir.path(), &ids("part-2/part-1"), &form).unwrap()
    };
    let whole = read(json!({}));
    assert_eq!(whole["schema"], "dutchman.history/1");
    assert_eq!(whole["source"]["name"], "wheel");
    assert_eq!(whole["part"], "part-2/part-1");
    assert_eq!(whole["steps"][1]["name"], "Loft");
    let one = read(json!({"from": 2, "to": 2}));
    assert_eq!(names(&one["steps"]), ["s2"]);
    assert_eq!(one["range"]["of"], 2);
    let summary = read(json!({"summary": true}));
    assert_eq!(summary["schema"], "dutchman.history-summary/1");
    assert_eq!(summary["unread"][0]["reason"], "lofts are not read yet");
    assert_eq!(summary["part"], "part-2/part-1");

    // Without a part, and for a sub-assembly, it is the history of that assembly file.
    let form = Form::of(&Arguments::new()).unwrap();
    let top = history_of(dir.path(), &[], &form).unwrap();
    assert_eq!(top["source"]["name"], "cart");
    assert_eq!(top["part"], Value::Null);
    let set = history_of(dir.path(), &ids("part-2"), &form).unwrap();
    assert_eq!(set["source"]["name"], "wheel set");
}

#[test]
fn a_part_that_is_not_there_is_refused_with_what_to_do() {
    let dir = cart();
    let form = Form::of(&Arguments::new()).unwrap();
    for (part, says) in [
        ("part-9", "no part part-9"),
        ("part-2/part-9", "no part part-2/part-9"),
        ("part-1/part-1", "part-1 is one part"),
        ("part-4", "scripts are not supported yet"),
        // An id is never a path.
        ("..", "no part .."),
        ("parts/part-1", "no part parts"),
    ] {
        let error = history_of(dir.path(), &ids(part), &form).unwrap_err();
        assert!(error.contains(says), "{part}: {error}");
        assert!(
            rows_of(dir.path(), &ids(part), true, None, None).is_err(),
            "{part}"
        );
    }
    let error = rows_of(dir.path(), &ids("part-1"), false, None, None).unwrap_err();
    assert!(error.contains("assembly_part_history"), "{error}");
}

#[test]
fn a_reply_over_the_size_is_refused_and_the_other_forms_fit() {
    let dir = tempfile::tempdir().unwrap();
    let mut long = instance(1, "part-1", true);
    long["name"] = json!("x".repeat(MAX_MESSAGE));
    put_assembly(
        dir.path(),
        "big",
        vec![part("part-1", "a", None)],
        vec![long, instance(2, "part-1", true)],
        Vec::new(),
    );
    put_part(&dir.path().join("parts/part-1"), "a");
    let error = rows_of(dir.path(), &[], false, None, None).unwrap_err();
    for way_out in ["summary", "instances_from", "joints_from"] {
        assert!(error.contains(way_out), "{error}");
    }
    assert!(rows_of(dir.path(), &[], true, None, None).is_ok());
    assert!(rows_of(dir.path(), &[], false, asked(2, 2), None).is_ok());
}

#[test]
fn a_summary_always_fits_and_counts_what_it_leaves_out() {
    let dir = tempfile::tempdir().unwrap();
    // Parts and reasons with the longest text, all of them different.
    let long = |index: usize| format!("{index:06}{}", "\u{1f529}".repeat(400));
    let parts: Vec<Value> = (1..=1000)
        .map(|index| unread_part(&format!("part-{index}"), &long(index), &long(index)))
        .collect();
    let instances = (1..=1000)
        .map(|index| instance(index, &format!("part-{index}"), true))
        .collect();
    put_assembly(dir.path(), "many", parts, instances, Vec::new());
    let summary = rows_of(dir.path(), &[], true, None, None).unwrap();
    assert!(summary.to_string().len() <= MAX_MESSAGE);
    assert_eq!(summary["parts"], json!({"total": 1000, "unread": 1000}));
    for (listed, left) in [
        ("part_list", "parts_not_listed"),
        ("unread", "unread_not_listed"),
    ] {
        let listed = summary[listed].as_array().unwrap().len();
        assert!(listed > 0);
        assert_eq!(listed as u64 + summary[left].as_u64().unwrap(), 1000);
    }
}

#[test]
fn arguments_are_checked_before_a_file_is_read() {
    for (name, arguments, says) in [
        ("assembly_structure", json!({}), "input is required"),
        (
            "assembly_structure",
            json!({"input": "/x/a.iam", "from": 1}),
            "unknown argument from",
        ),
        (
            "assembly_structure",
            json!({"input": "/x/a.iam", "summary": true, "joints_to": 2}),
            "summary cannot be combined",
        ),
        (
            "assembly_structure",
            json!({"input": "/x/a.iam", "instances_from": 0}),
            "instances_from must be a whole number of at least 1",
        ),
        (
            "assembly_structure",
            json!({"input": "/x/a.iam", "summary": true, "joints_of": "instance-1"}),
            "summary cannot be combined",
        ),
        (
            "assembly_structure",
            json!({"input": "/x/a.iam", "joints_of": ""}),
            "joints_of must be the id of an instance",
        ),
        (
            "assembly_part_history",
            json!({"input": "/x/a.iam", "part": "part-1/"}),
            "part must be the id of a part",
        ),
        (
            "assembly_part_history",
            json!({"input": "/x/a.iam", "part": 1}),
            "part must be the id of a part",
        ),
        (
            "assembly_part_history",
            json!({"input": "/x/a.iam", "summary": true, "from": 2}),
            "summary cannot be combined",
        ),
    ] {
        let result = &call(name, arguments)["result"];
        assert_eq!(result["isError"], true, "{name}");
        let message = result["structuredContent"]["error"]["message"]
            .as_str()
            .unwrap();
        assert!(message.contains(says), "{name}: {message}");
    }
}

#[test]
fn both_tools_are_read_only_and_follow_the_root() {
    for tool in tools() {
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["annotations"]["destructiveHint"], false);
        assert_eq!(tool["annotations"]["openWorldHint"], false);
    }
    let dir = tempfile::tempdir().unwrap();
    let outside = arguments(json!({"input": "/elsewhere/a.iam", "part": "part-1"}));
    assert!(super::super::check_paths(&outside, dir.path()).is_err());
    let inside = arguments(json!({"input": dir.path().join("a.iam"), "part": "part-1"}));
    assert!(super::super::check_paths(&inside, dir.path()).is_ok());
}

#[test]
fn an_assembly_file_is_read_and_nothing_stays_behind() {
    let base = tempfile::tempdir().unwrap();
    let go = AtomicBool::new(false);
    let input = fixture("placed_cubes.sldasm");
    let summary = structure(
        &Store::in_folder(base.path()),
        &arguments(json!({"input": input, "summary": true})),
        &go,
    )
    .unwrap();
    assert_eq!(summary["schema"], SUMMARY_SCHEMA);
    assert_eq!(summary["part_list"][0]["id"], "part-1");
    assert_eq!(summary["part_list"][0]["instances"], 2);
    assert_eq!(count_in(base.path()), 0);

    let history = part_history(
        &Store::in_folder(base.path()),
        &arguments(json!({"input": input, "part": "part-1"})),
        &go,
    )
    .unwrap();
    assert_eq!(history["schema"], "dutchman.history/1");
    assert_eq!(history["part"], "part-1");
    assert_eq!(count_in(base.path()), 0);
}

#[test]
fn a_nested_assembly_file_counts_the_parts_inside() {
    let base = tempfile::tempdir().unwrap();
    let summary = structure(
        &Store::in_folder(base.path()),
        &arguments(json!({"input": fixture("nested_cubes.sldasm"), "summary": true})),
        &AtomicBool::new(false),
    )
    .unwrap();
    // The assembly of two cubes, placed twice.
    let list = &summary["part_list"];
    assert_eq!(list[0]["kind"], "assembly", "{summary}");
    assert_eq!(list[0]["instances"], 2, "{summary}");
    assert_eq!(list[1]["id"], "part-1/part-1", "{summary}");
    assert_eq!(list[1]["instances"], 4, "{summary}");
}

#[test]
fn the_folder_is_private_and_is_removed_after_an_error_or_a_cancel() {
    let base = tempfile::tempdir().unwrap();
    let go = AtomicBool::new(false);
    let input = fixture("placed_cubes.sldasm");
    let store = Store::in_folder(base.path());
    let error = with_export(&store, &input, &go, |folder| -> Result<(), String> {
        assert!(folder.join("manifest.json").is_file());
        assert_eq!(count_in(base.path()), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(folder.parent().unwrap())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        Err("stopped\u{1b} here".to_owned())
    })
    .unwrap_err();
    assert_eq!(error, "stopped here");
    store.forget();
    assert_eq!(count_in(base.path()), 0);

    // A part, and a file that isn't there.
    let error = with_export(&store, &fixture("synthetic_cube.ipt"), &go, |_| Ok(())).unwrap_err();
    assert!(error.contains("design_history"), "{error}");
    assert!(with_export(&store, &base.path().join("no.iam"), &go, |_| Ok(())).is_err());
    assert_eq!(count_in(base.path()), 0);

    let stop = AtomicBool::new(false);
    stop.store(true, Ordering::Relaxed);
    let error = with_export(&store, &input, &stop, |_| Ok(())).unwrap_err();
    assert_eq!(error, READ_CANCELED);
    assert_eq!(count_in(base.path()), 0);
}

#[test]
fn a_cancel_at_any_point_ends_the_export_and_leaves_nothing() {
    let base = tempfile::tempdir().unwrap();
    let input = fixture("nested_cubes.sldasm");
    // The cube inside the sub-assembly, which is the last part to be written.
    let cube = Path::new("handover/parts/part-1/parts/part-1/manifest.json");
    let halfway = Cell::new(false);
    let store = Store::in_folder(base.path());
    let mut allowed = 0;
    // Each round is canceled one question later, until the export gets to its end.
    loop {
        let asked = Cell::new(0);
        let go_on = || {
            asked.set(asked.get() + 1);
            if asked.get() <= allowed {
                return Ok(());
            }
            for folder in std::fs::read_dir(base.path()).unwrap() {
                if folder.unwrap().path().join(cube).is_file() {
                    halfway.set(true);
                }
            }
            Err(READ_CANCELED.to_owned())
        };
        let read = Cell::new(false);
        let done = store.with(&input, &go_on, |_| {
            read.set(true);
            Ok(())
        });
        if done.is_ok() {
            assert!(read.get());
            break;
        }
        assert_eq!(count_in(base.path()), 0, "{allowed}");
        assert_eq!(done.unwrap_err(), READ_CANCELED, "{allowed}");
        assert!(!read.get(), "{allowed}");
        allowed += 1;
        assert!(allowed < 100, "the export never ends");
    }
    // At least before the file is read, before the folder is written, before each of the two parts,
    // and at the end.
    assert!(allowed >= 5, "{allowed}");
    assert!(halfway.get());

    // The next request reads the file and gets a whole answer.
    let summary = structure(
        &store,
        &arguments(json!({"input": input, "summary": true})),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(summary["part_list"][1]["instances"], 4, "{summary}");
    drop(store);
    assert_eq!(count_in(base.path()), 0);
}

/// A folder with `top.sldasm`, the files it needs, and a store to ask about them.
struct Project {
    files: tempfile::TempDir,
    base: tempfile::TempDir,
}

impl Project {
    fn new() -> Self {
        let project = Self {
            files: tempfile::tempdir().unwrap(),
            base: tempfile::tempdir().unwrap(),
        };
        // A project file here keeps the search for parts inside this folder.
        std::fs::write(project.files.path().join("top.ipj"), b"").unwrap();
        project
    }

    /// Two cubes from one part file.
    fn of_cubes() -> Self {
        let project = Self::new();
        project.put("placed_cubes.sldasm", "top.sldasm");
        project.put("solidworks_cube.sldprt", "solidworks_cube.sldprt");
        project
    }

    fn put(&self, from: &str, to: &str) {
        let to = self.files.path().join(to);
        std::fs::copy(fixture(from), &to).unwrap();
        age(&to);
    }

    fn summary(&self, store: &Store, file: &str) -> Result<Value, String> {
        structure(
            store,
            &arguments(json!({"input": self.files.path().join(file), "summary": true})),
            &AtomicBool::new(false),
        )
    }

    /// The private folders that are there. Each export gets a new name.
    fn folders(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.base.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect()
    }
}

/// Says that `path` was last changed an hour ago: a file that is still being written is not trusted.
fn age(path: &Path) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
}

#[test]
fn the_next_questions_use_the_kept_folder_and_get_the_same_replies() {
    let project = Project::of_cubes();
    let store = Store::in_folder(project.base.path());
    let first = project.summary(&store, "top.sldasm").unwrap();
    let kept = project.folders();
    assert_eq!(kept.len(), 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&kept[0]).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
    assert_eq!(project.summary(&store, "top.sldasm").unwrap(), first);
    assert_eq!(project.folders(), kept);

    // Another tool, a range, and a part that isn't there: each as a new server answers.
    let input = project.files.path().join("top.sldasm");
    let go = AtomicBool::new(false);
    let fresh = || Store::in_folder(project.base.path());
    let range = arguments(json!({"input": input, "instances_from": 2, "instances_to": 2}));
    assert_eq!(
        structure(&store, &range, &go).unwrap(),
        structure(&fresh(), &range, &go).unwrap()
    );
    for part in ["part-1", "part-99"] {
        let history = arguments(json!({"input": input, "part": part}));
        assert_eq!(
            part_history(&store, &history, &go),
            part_history(&fresh(), &history, &go),
            "{part}"
        );
    }
    assert_eq!(project.folders(), kept);

    // A request that was canceled before its turn gets no answer. The folder is still right.
    let stop = AtomicBool::new(true);
    let said = structure(&store, &range, &stop).unwrap_err();
    assert_eq!(said, READ_CANCELED);
    assert_eq!(project.folders(), kept);
    drop(store);
    assert!(project.folders().is_empty());
}

#[test]
fn a_file_that_changed_or_appeared_is_in_the_next_answer() {
    let project = Project::new();
    let store = Store::in_folder(project.base.path());
    project.put("placed_cubes.sldasm", "top.sldasm");
    // Its one part file is missing, so nothing can be placed.
    assert!(project.summary(&store, "top.sldasm").is_err());
    assert!(project.folders().is_empty());
    project.put("solidworks_cube.sldprt", "solidworks_cube.sldprt");
    let found = project.summary(&store, "top.sldasm").unwrap();
    assert_eq!(found["part_list"][0]["instances"], 2, "{found}");
    assert_eq!(found["instances"]["of_sub_assemblies"], 0, "{found}");
    let kept = project.folders();
    assert_eq!(kept.len(), 1);

    // The part file is another one now: the kept folder is replaced.
    let part = project.files.path().join("solidworks_cube.sldprt");
    let mut bytes = std::fs::read(&part).unwrap();
    bytes.push(0);
    std::fs::write(&part, bytes).unwrap();
    age(&part);
    let _ = project.summary(&store, "top.sldasm");
    assert!(!project.folders().contains(&kept[0]));

    // A part file that is gone is not answered from what was kept.
    project.put("solidworks_cube.sldprt", "solidworks_cube.sldprt");
    assert!(project.summary(&store, "top.sldasm").is_ok());
    std::fs::remove_file(&part).unwrap();
    assert!(project.summary(&store, "top.sldasm").is_err());
    assert!(project.folders().is_empty());

    // Another assembly under the same name.
    project.put("solidworks_cube.sldprt", "solidworks_cube.sldprt");
    project.put("placed_cubes.sldasm", "placed_cubes.sldasm");
    project.put("nested_cubes.sldasm", "top.sldasm");
    let nested = project.summary(&store, "top.sldasm").unwrap();
    assert_eq!(nested["instances"]["of_sub_assemblies"], 2, "{nested}");
}

#[test]
fn another_assembly_takes_the_place_of_the_kept_one() {
    let project = Project::of_cubes();
    project.put("placed_cubes.sldasm", "other.sldasm");
    let store = Store::in_folder(project.base.path());
    let first = project.summary(&store, "top.sldasm").unwrap();
    let kept = project.folders();
    let other = project.summary(&store, "other.sldasm").unwrap();
    let after = project.folders();
    assert_eq!(after.len(), 1);
    assert_ne!(after, kept);
    // Asked again, the first one is read again, with the same reply.
    assert_eq!(project.summary(&store, "top.sldasm").unwrap(), first);
    assert_eq!(project.summary(&store, "other.sldasm").unwrap(), other);
    assert_eq!(project.folders().len(), 1);

    // A cancel in the middle of another export leaves neither folder.
    let asked = Cell::new(0);
    let go_on = || {
        asked.set(asked.get() + 1);
        if asked.get() > 3 {
            Err(READ_CANCELED.to_owned())
        } else {
            Ok(())
        }
    };
    let input = project.files.path().join("top.sldasm");
    let said = store.with(&input, &go_on, |_| Ok(())).unwrap_err();
    assert_eq!(said, READ_CANCELED);
    assert_eq!(asked.get(), 4);
    assert!(project.folders().is_empty());
    assert_eq!(project.summary(&store, "top.sldasm").unwrap(), first);
}

#[test]
fn a_folder_over_the_cap_or_without_questions_is_not_kept() {
    let project = Project::of_cubes();
    let hour = Duration::from_secs(3600);
    let small = Store::with_limits(project.base.path(), 10, hour);
    assert!(project.summary(&small, "top.sldasm").is_ok());
    assert!(project.folders().is_empty());
    assert_eq!(small.expire(), None);

    let patient = Store::with_limits(project.base.path(), u64::MAX, hour);
    assert_eq!(patient.expire(), None);
    assert!(project.summary(&patient, "top.sldasm").is_ok());
    assert!(patient.expire().unwrap() <= hour);
    assert_eq!(project.folders().len(), 1);
    patient.forget();
    assert!(project.folders().is_empty());

    let hasty = Store::with_limits(project.base.path(), u64::MAX, Duration::ZERO);
    assert!(project.summary(&hasty, "top.sldasm").is_ok());
    assert_eq!(project.folders().len(), 1);
    assert_eq!(hasty.expire(), None);
    assert!(project.folders().is_empty());
}

#[test]
fn a_kept_folder_that_something_else_cleaned_up_is_written_again() {
    let project = Project::of_cubes();
    let store = Store::in_folder(project.base.path());
    let first = project.summary(&store, "top.sldasm").unwrap();
    let kept = project.folders();
    std::fs::remove_file(kept[0].join("handover/assembly.json")).unwrap();
    assert_eq!(project.summary(&store, "top.sldasm").unwrap(), first);
    assert_ne!(project.folders(), kept);
}

#[test]
fn design_history_refuses_an_assembly_and_names_these_tools() {
    let result = &call(
        "design_history",
        json!({"input": fixture("placed_cubes.sldasm")}),
    )["result"];
    assert_eq!(result["isError"], true);
    let message = result["structuredContent"]["error"]["message"]
        .as_str()
        .unwrap();
    for tool in ["assembly_structure", "assembly_part_history"] {
        assert!(message.contains(tool), "{message}");
    }
}
