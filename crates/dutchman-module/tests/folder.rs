//! Reading folders: what is inside is read, and nothing else.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod common;

use std::fs;

use common::Folder;
use dutchman_module::folder::Limits;
use dutchman_module::Handover;
use serde_json::json;

fn refused(folder: &Folder) -> String {
    Handover::open(&folder.0).unwrap_err().to_string()
}

#[test]
fn every_example_folder_opens() {
    for path in common::example_files("manifest.json") {
        let folder = path.parent().unwrap();
        let design = Handover::open(folder).unwrap_or_else(|err| panic!("{path:?}: {err}"));
        // The examples come without their shape.
        assert_eq!(design.shape(), None);
        assert_eq!(
            design.manifest().steps.total,
            design.history().steps.len() as u64
        );
    }
}

#[test]
fn the_example_assembly_has_every_instance() {
    let design = Handover::open(common::examples().join("assembly-two-parts")).unwrap();
    let instances = design.placed_instances().unwrap();
    assert_eq!(instances.len(), 4);
    assert_eq!(instances[1].placement.unwrap().origin, [30.0, 0.0, 0.0]);
    assert_eq!(instances[2].visible, Some(false));
    // Its place is known, but not its part.
    assert!(instances[2].placement.is_some() && instances[2].folder.is_none());
    assert_eq!(instances[3].placement, None);
    assert!(instances[3]
        .unplaced
        .as_ref()
        .unwrap()
        .contains("cover.ipt"));
    assert_eq!(design.part("part-1").unwrap().manifest().name, "block");
    let why = design.part("part-2").unwrap_err().to_string();
    assert!(why.contains("OpenSCAD"), "{why}");
}

#[test]
fn a_name_that_leads_out_is_refused() {
    let names = [
        "",
        ".",
        "..",
        "../history.json",
        "a/../../history.json",
        "/etc/hostname",
        "a\\b",
        "C:history.json",
        "\\\\host\\share",
        "history.json\u{0}",
    ];
    for name in names {
        let folder = Folder::with(&common::history(json!([])));
        let mut manifest = common::manifest();
        manifest["history"] = json!(name);
        folder.put("manifest.json", &manifest);
        assert!(refused(&folder).contains("not a name inside"), "{name:?}");
        manifest["history"] = json!("history.json");
        manifest["shape"] = json!(name);
        folder.put("manifest.json", &manifest);
        assert!(refused(&folder).contains("not a name inside"), "{name:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_that_leads_out_is_refused() {
    let outside = Folder::with(&common::history(json!([])));
    let folder = Folder::new();
    folder.put("manifest.json", &common::manifest());
    std::os::unix::fs::symlink(
        outside.0.join("history.json"),
        folder.0.join("history.json"),
    )
    .unwrap();
    assert!(refused(&folder).contains("leads out"));
}

#[test]
fn missing_and_odd_files_get_a_message() {
    let empty = Folder::new();
    assert!(refused(&empty).starts_with("manifest.json: "));
    empty.put("manifest.json", &common::manifest());
    assert!(refused(&empty).starts_with("history.json: "));
    fs::create_dir(empty.0.join("history.json")).unwrap();
    assert!(refused(&empty).contains("not a regular file"));

    let newer = Folder::with(&common::history(json!([])));
    let mut manifest = common::manifest();
    manifest["kind"] = json!("drawing");
    newer.put("manifest.json", &manifest);
    let message = refused(&newer);
    assert!(
        message.contains("drawing") && message.contains("Update"),
        "{message}"
    );
    manifest["kind"] = json!("assembly");
    newer.put("manifest.json", &manifest);
    assert!(refused(&newer).contains("no assembly document"));
}

#[test]
fn a_file_over_its_limit_is_refused() {
    let folder = Folder::with(&common::history(json!([])));
    let size = fs::metadata(folder.0.join("history.json")).unwrap().len();
    let limits = |history_bytes| Limits {
        history_bytes,
        ..Limits::default()
    };
    assert!(Handover::open_with(&folder.0, limits(size)).is_ok());
    let error = Handover::open_with(&folder.0, limits(size - 1)).unwrap_err();
    assert!(error.to_string().contains("larger than"), "{error}");
}

/// A frame that holds an arm twice, the second one turned a quarter around z. The arm holds a
/// pin, 5 mm along its x axis.
fn two_levels() -> Folder {
    let folder = Folder::new();
    let mut turned = common::at("instance-2", "part-1", [10.0, 0.0, 0.0]);
    turned["placement"]["x_axis"] = json!([0, 1, 0]);
    turned["placement"]["y_axis"] = json!([-1, 0, 0]);
    turned["visible"] = json!(false);
    let first = common::at("instance-1", "part-1", [0.0, 0.0, 0.0]);
    let top = common::assembly(
        json!([common::part("part-1", "assembly")]),
        json!([first, turned]),
    );
    common::put_assembly(&folder, ".", &top);
    let arm = common::assembly(
        json!([common::part("part-1", "part")]),
        json!([common::at("instance-1", "part-1", [5.0, 0.0, 0.0])]),
    );
    common::put_assembly(&folder, "parts/part-1", &arm);
    let pin = "parts/part-1/parts/part-1";
    folder.put(&format!("{pin}/manifest.json"), &common::manifest());
    folder.put(&format!("{pin}/history.json"), &common::history(json!([])));
    folder
}

#[test]
fn placements_are_put_together_over_all_levels() {
    let folder = two_levels();
    let design = Handover::open(&folder.0).unwrap();
    let instances = design.placed_instances().unwrap();
    let paths: Vec<String> = instances.iter().map(|one| one.path.join("/")).collect();
    assert_eq!(
        paths,
        [
            "instance-1",
            "instance-1/instance-1",
            "instance-2",
            "instance-2/instance-1"
        ]
    );
    let pin = &instances[3];
    // 5 mm along the arm's x axis, which points along y in the frame.
    assert_eq!(pin.placement.unwrap().origin, [10.0, 5.0, 0.0]);
    assert_eq!(pin.visible, Some(false)); // Hidden with the arm.
    assert_eq!(
        design.total_placement(&pin.path).unwrap(),
        pin.placement.unwrap()
    );
    // Both pins are one part with one folder.
    assert_eq!(instances[1].folder, pin.folder);
    assert!(Handover::open(pin.folder.as_ref().unwrap()).is_ok());

    let wrong = ["instance-2".to_owned(), "instance-9".to_owned()];
    assert!(design.total_placement(&wrong).is_err());
    let through_a_part = [&pin.path[..], &["instance-1".to_owned()]].concat();
    assert!(design.total_placement(&through_a_part).is_err());
}

#[test]
fn what_is_inside_an_unplaced_assembly_has_no_place() {
    let folder = two_levels();
    let mut lost = common::at("instance-1", "part-1", [0.0, 0.0, 0.0]);
    lost["placement"] = json!(null);
    lost["state"] = json!("unread");
    lost["reason"] = json!("the placement is scaled");
    let top = common::assembly(json!([common::part("part-1", "assembly")]), json!([lost]));
    common::put_assembly(&folder, ".", &top);
    let design = Handover::open(&folder.0).unwrap();
    let instances = design.placed_instances().unwrap();
    assert_eq!(instances.len(), 2);
    for instance in &instances {
        assert_eq!(instance.placement, None);
        assert!(instance.unplaced.as_ref().unwrap().contains("scaled"));
    }
}

#[test]
fn depth_and_count_have_limits() {
    let folder = two_levels();
    let open = |limits| Handover::open_with(&folder.0, limits).unwrap();
    let few = open(Limits {
        instances: 3,
        ..Limits::default()
    });
    assert!(few
        .placed_instances()
        .unwrap_err()
        .to_string()
        .contains("more than 3"));
    let flat = open(Limits {
        depth: 0,
        ..Limits::default()
    });
    assert!(flat
        .placed_instances()
        .unwrap_err()
        .to_string()
        .contains("levels"));
    assert!(flat
        .part("part-1")
        .unwrap_err()
        .to_string()
        .contains("levels"));
    let one = open(Limits {
        depth: 1,
        ..Limits::default()
    });
    let arm = one.part("part-1").unwrap();
    assert!(arm
        .part("part-1")
        .unwrap_err()
        .to_string()
        .contains("levels"));
}
