//! Bodies that open empty, or that only can't be measured.

use super::*;
use crate::SolidCraftWriter;
use dutchman_core::{Model, Writer};

/// How the stand-in shows a body.
#[derive(Clone, Copy, Debug, Default)]
enum Shape {
    /// With all its faces and a box.
    #[default]
    Shows,
    /// Stated to have no faces.
    Empty,
    /// Not measured; its face list holds every face.
    Unmeasured,
    /// With all its faces and a box that is a line.
    Line,
}

/// Stands in for SolidCraft: how it shows the bodies of solids and of surface models.
#[derive(Debug, Default)]
struct Stub {
    solids: Shape,
    surfaces: Shape,
    /// When set, only items with this many faces are shown as above; the others show.
    only_faces: Option<usize>,
}

fn design_of(bytes: &[u8]) -> (Value, Vec<step::Item>) {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let doc: Value = serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
    let mut items = Vec::new();
    for feature in rows(&doc, "features") {
        let Some(path) = feature["step_blob"].as_str() else {
            continue;
        };
        let mut text = String::new();
        archive
            .by_name(path)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        items.extend(step::items(&text).unwrap());
    }
    (doc, items)
}

impl SolidCraftEvaluator for Stub {
    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        let bodies: Vec<Value> = design_of(design)
            .1
            .iter()
            .map(|item| {
                let shape = if self.only_faces.is_some_and(|faces| faces != item.faces) {
                    Shape::Shows
                } else if item.solid {
                    self.solids
                } else {
                    self.surfaces
                };
                match shape {
                    Shape::Shows => json!({"name": item.name, "faces": item.faces,
                        "closed": false, "volume_mm3": null,
                        "bbox": {"min": [0, 0, 0], "max": [1, 1, 1]}}),
                    Shape::Empty => json!({"name": item.name, "faces": 0,
                        "error": "nonpositive mass or volume"}),
                    Shape::Line => json!({"name": item.name, "faces": item.faces,
                        "bbox": {"min": [0, 0, 0], "max": [1, 0, 0]}}),
                    Shape::Unmeasured => {
                        json!({"name": item.name, "error": "nonpositive mass or volume"})
                    }
                }
            })
            .collect();
        Ok(json!({"bodies": bodies, "timeline": []}))
    }

    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        _: Duration,
        _: &str,
    ) -> Result<Vec<Value>, String> {
        if commands.first().map(|command| &command["command"]) != Some(&json!("model.faces")) {
            return Err("No commands expected".to_owned());
        }
        let name = &commands[0]["params"]["body"];
        let item = design_of(design)
            .1
            .into_iter()
            .find(|item| *name == json!(item.name))
            .ok_or("no such body")?;
        Ok(vec![
            json!({"body": name, "faces": vec![Value::Null; item.faces]}),
        ])
    }
}

/// A design importing the faces of a cube as a solid, or as a surface model.
fn imported_cube(solid: bool) -> Vec<u8> {
    let mut text = step::restate(&crate::testing::cube(), &mut Report::default()).unwrap();
    if !solid {
        let ids = step::items(&text)
            .unwrap()
            .iter()
            .map(|item| item.id)
            .collect();
        text = step::restate_items(&text, &ids, &BTreeSet::new(), false).unwrap();
    }
    let container = Container::new(text.as_bytes()).unwrap();
    let blob = container.step_blob().to_owned();
    container
        .finish(
            &json!({"format": crate::FORMAT, "name": "Cube", "units": "mm", "next_id": 2,
            "params": [], "features": [{"id": 1, "type": "import", "name": "Cube",
            "file": "cube.step", "step": "", "step_blob": blob, "suppressed": false}]}),
        )
        .unwrap()
}

fn unmeasured_design_is_kept_and_named(solid: bool) {
    let design = imported_cube(solid);
    let writer = SolidCraftWriter::new().evaluator(std::sync::Arc::new(Stub {
        solids: Shape::Unmeasured,
        surfaces: Shape::Unmeasured,
        only_faces: None,
    }));
    let mut report = Report::default();
    let written = writer
        .check_opening(design.clone(), &mut report, None)
        .unwrap();
    assert_eq!(written, design);
    assert_eq!(coded(&report, "geometry/body-not-measured").len(), 1);
    assert!(coded(&report, "geometry/empty-body-surfaces").is_empty());
    assert!(coded(&report, "geometry/empty-body-left-out").is_empty());
}

#[test]
fn a_solid_that_cannot_be_measured_stays_as_written_and_is_named() {
    unmeasured_design_is_kept_and_named(true);
}

#[test]
fn a_surface_model_that_gains_nothing_stays_as_written_and_is_named() {
    unmeasured_design_is_kept_and_named(false);
}

fn cube_model() -> Model {
    Model {
        preview: None,
        ir: cadmpeg_ir::examples::unit_cube().unwrap().into(),
        fidelity: None,
        name: "Synthetic cube".to_owned(),
        source_file: None,
        assembly: None,
        source_step: None,
        configuration_geometry: Default::default(),
        linked_copies: Default::default(),
        merge_bodies: false,
        openscad: None,
    }
}

fn convert(model: &Model, stub: Stub) -> (Result<(), dutchman_core::Error>, Vec<u8>, Report) {
    let writer = SolidCraftWriter::new()
        .import_only(true)
        .evaluator(std::sync::Arc::new(stub));
    let mut bytes = Vec::new();
    let mut report = Report::default();
    let written = writer.write(model, &mut bytes, &mut report);
    (written, bytes, report)
}

/// Solids show nothing, and surfaces show as given.
fn empty_solids(surfaces: Shape) -> Stub {
    Stub {
        solids: Shape::Empty,
        surfaces,
        only_faces: None,
    }
}

/// The cube with a second solid of one face, or of none, in the same STEP.
fn two_solids(face: bool) -> String {
    let text = step::restate(&crate::testing::cube(), &mut Report::default()).unwrap();
    let shell = if face {
        let first = text
            .lines()
            .find(|line| line.contains("ADVANCED_FACE("))
            .unwrap();
        let (_, definition) = first.split_once('=').unwrap();
        format!("#900000 ={definition}\n#900001 = CLOSED_SHELL('',(#900000));")
    } else {
        "#900001 = CLOSED_SHELL('',());".to_owned()
    };
    let data = text.rfind("ENDSEC;").unwrap();
    format!(
        "{}{shell}\n#900002 = MANIFOLD_SOLID_BREP('Shim',#900001);\n{}",
        &text[..data],
        &text[data..]
    )
}

fn design_importing(text: &str) -> Vec<u8> {
    let container = Container::new(text.as_bytes()).unwrap();
    let blob = container.step_blob().to_owned();
    container
        .finish(
            &json!({"format": crate::FORMAT, "name": "Parts", "units": "mm", "next_id": 2,
            "params": [], "features": [{"id": 1, "type": "import", "name": "Parts",
            "file": "parts.step", "step": "", "step_blob": blob, "suppressed": false}]}),
        )
        .unwrap()
}

/// The check of a written design, with no SolidCraft.
fn without_solidcraft(design: &[u8]) -> (Result<Vec<u8>, dutchman_core::Error>, Report) {
    let writer = SolidCraftWriter::new().verification(crate::Verification::Off);
    let mut report = Report::default();
    let written = writer.check_opening(design.to_vec(), &mut report, None);
    (written, report)
}

fn coded<'a>(report: &'a Report, code: &str) -> Vec<&'a str> {
    report
        .losses()
        .iter()
        .filter(|loss| loss.code.as_deref() == Some(code))
        .map(|loss| loss.detail.as_str())
        .collect()
}

#[test]
fn a_solid_that_opens_empty_is_written_as_surfaces_and_stays_partial() {
    let (written, bytes, report) = convert(&cube_model(), empty_solids(Shape::Shows));
    written.unwrap();
    let (_, items) = design_of(&bytes);
    assert_eq!(items.len(), 1);
    assert!(!items[0].solid, "the empty solid is still written");
    assert_eq!(items[0].faces, 6);
    let said = coded(&report, "geometry/empty-body-surfaces");
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("6 of its 6 faces") && said[0].contains("not a solid"));
    assert!(said[0].contains("export STEP from the source program and convert that"));
    assert!(report
        .incomplete_message()
        .unwrap()
        .contains("open surface"));
    assert!(!report
        .losses()
        .iter()
        .any(|loss| loss.detail.contains("empty shells")));
}

#[test]
fn a_design_whose_only_body_is_empty_is_refused() {
    let (written, bytes, report) = convert(&cube_model(), empty_solids(Shape::Empty));
    let why = written.unwrap_err();
    assert!(
        matches!(why, dutchman_core::Error::NoGeometry(_)),
        "{why:?}"
    );
    assert!(why
        .to_string()
        .contains("export STEP from the source program and convert that"));
    assert!(bytes.is_empty());
    assert_eq!(coded(&report, "geometry/empty-body-left-out").len(), 1);
}

#[test]
fn one_empty_body_among_good_ones_is_left_out_and_named() {
    let writer = SolidCraftWriter::new().evaluator(std::sync::Arc::new(Stub {
        only_faces: Some(1),
        ..empty_solids(Shape::Empty)
    }));
    let mut report = Report::default();
    let written = writer
        .check_opening(design_importing(&two_solids(true)), &mut report, None)
        .unwrap();
    let (_, items) = design_of(&written);
    assert_eq!(items.len(), 1);
    assert!(items[0].solid);
    assert_eq!(items[0].faces, 6);
    let said = coded(&report, "geometry/empty-body-left-out");
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("\"Shim\"") && said[0].contains("export STEP"));
    assert!(report.incomplete_message().is_some());
}

#[test]
fn a_good_design_stays_exactly_the_same() {
    let design = imported_cube(true);
    let writer = SolidCraftWriter::new().evaluator(std::sync::Arc::new(Stub::default()));
    let mut report = Report::default();
    let written = writer
        .check_opening(design.clone(), &mut report, None)
        .unwrap();
    assert_eq!(written, design);
    assert!(report.losses().is_empty(), "{:?}", report.losses());
    let (written, report) = without_solidcraft(&design);
    assert_eq!(written.unwrap(), design);
    assert!(report.losses().is_empty(), "{:?}", report.losses());
}

#[test]
fn a_body_without_faces_is_left_out_without_solidcraft() {
    let (written, report) = without_solidcraft(&design_importing(&two_solids(false)));
    let (_, items) = design_of(&written.unwrap());
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].faces, 6);
    let said = coded(&report, "geometry/empty-body-left-out");
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("it has no faces"));
    assert!(report.incomplete_message().is_some());
}

#[test]
fn a_design_of_one_body_without_faces_is_refused_without_solidcraft() {
    let text = "ISO-10303-21;\nDATA;\n#1 = CLOSED_SHELL('',());\n\
#2 = MANIFOLD_SOLID_BREP('Shim',#1);\nENDSEC;\nEND-ISO-10303-21;\n";
    let (written, _) = without_solidcraft(&design_importing(text));
    let why = written.unwrap_err().to_string();
    assert!(
        why.contains("\"Shim\"") && why.contains("export STEP"),
        "{why}"
    );
}

#[test]
fn a_box_that_is_a_point_or_a_line_is_empty_and_a_flat_one_is_not() {
    let listed =
        |max: [u8; 3]| json!({"bodies": [{"faces": 1, "bbox": {"min": [0, 0, 0], "max": max}}]});
    assert!(any_suspect(&listed([0, 0, 0])));
    assert!(any_suspect(&listed([5, 0, 0])));
    assert!(!any_suspect(&listed([5, 5, 0])));
}

#[test]
fn a_solid_whose_box_is_a_line_is_written_as_surfaces() {
    let (written, bytes, report) = convert(
        &cube_model(),
        Stub {
            solids: Shape::Line,
            surfaces: Shape::Shows,
            only_faces: None,
        },
    );
    written.unwrap();
    assert!(!design_of(&bytes).1[0].solid);
    assert_eq!(coded(&report, "geometry/empty-body-surfaces").len(), 1);
}

/// A cylinder's faces as one surface model with one cap's closed edge reversed: SolidCraft
/// can't measure the body, and lists it with no face count and no bounding box.
const REVERSED_CAP: &str = r"ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('cylinder.step','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));
ENDSEC;
DATA;
#1=DIRECTION('',(0.,0.,1.));
#2=DIRECTION('',(1.,0.,0.));
#3=DIRECTION('',(0.,0.,-1.));
#4=CARTESIAN_POINT('',(0.,0.,0.));
#5=CARTESIAN_POINT('',(0.,0.,10.));
#6=CARTESIAN_POINT('',(5.,0.,0.));
#7=CARTESIAN_POINT('',(5.,0.,10.));
#8=VERTEX_POINT('',#6);
#9=VERTEX_POINT('',#7);
#10=AXIS2_PLACEMENT_3D('',#4,#1,#2);
#11=AXIS2_PLACEMENT_3D('',#5,#1,#2);
#12=CIRCLE('',#10,5.);
#13=CIRCLE('',#11,5.);
#14=EDGE_CURVE('',#8,#8,#12,.T.);
#15=EDGE_CURVE('',#9,#9,#13,.T.);
#16=VECTOR('',#1,1.);
#17=LINE('',#6,#16);
#18=EDGE_CURVE('',#8,#9,#17,.T.);
#19=CYLINDRICAL_SURFACE('',#10,5.);
#20=AXIS2_PLACEMENT_3D('',#4,#3,#2);
#21=PLANE('',#20);
#22=PLANE('',#11);
#23=ORIENTED_EDGE('',*,*,#14,.T.);
#24=ORIENTED_EDGE('',*,*,#18,.T.);
#25=ORIENTED_EDGE('',*,*,#15,.F.);
#26=ORIENTED_EDGE('',*,*,#18,.F.);
#27=EDGE_LOOP('',(#23,#24,#25,#26));
#28=FACE_OUTER_BOUND('',#27,.T.);
#29=ADVANCED_FACE('',(#28),#19,.T.);
#30=ORIENTED_EDGE('',*,*,#14,.T.);
#31=EDGE_LOOP('',(#30));
#32=FACE_OUTER_BOUND('',#31,.T.);
#33=ADVANCED_FACE('',(#32),#21,.T.);
#34=ORIENTED_EDGE('',*,*,#15,.T.);
#35=EDGE_LOOP('',(#34));
#36=FACE_OUTER_BOUND('',#35,.T.);
#37=ADVANCED_FACE('',(#36),#22,.T.);
#38=OPEN_SHELL('',(#29,#33,#37));
#39=SHELL_BASED_SURFACE_MODEL('Body',(#38));
#40=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#41=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
#42=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());
#43=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#40,#41,#42))REPRESENTATION_CONTEXT('',''));
#44=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#39),#43);
#45=APPLICATION_CONTEXT('automotive_design');
#46=PRODUCT_CONTEXT('',#45,'mechanical');
#47=PRODUCT('Body','Body','',(#46));
#48=PRODUCT_DEFINITION_FORMATION('','',#47);
#49=PRODUCT_DEFINITION_CONTEXT('part definition',#45,'design');
#50=PRODUCT_DEFINITION('design','',#48,#49);
#51=PRODUCT_DEFINITION_SHAPE('','',#50);
#52=SHAPE_DEFINITION_REPRESENTATION(#51,#44);
ENDSEC;
END-ISO-10303-21;
";

/// The same against SolidCraft itself.
#[test]
fn solidcraft_shows_every_face_of_the_rewritten_body() {
    let Some(cli) = std::env::var_os(crate::CLI_ENV) else {
        return;
    };
    let cli = std::path::PathBuf::from(cli);
    let limit = Duration::from_secs(120);
    let container = Container::new(REVERSED_CAP.as_bytes()).unwrap();
    let blob = container.step_blob().to_owned();
    let design = container
        .finish(
            &json!({"format": crate::FORMAT, "name": "Cylinder", "units": "mm",
            "next_id": 2, "params": [], "features": [{"id": 1, "type": "import",
            "name": "Cylinder", "file": "cylinder.step", "step": "", "step_blob": blob,
            "suppressed": false}]}),
        )
        .unwrap();
    let before = measure(&cli, limit, &design, "before").unwrap();
    // A release that opens it has nothing to rewrite.
    if !any_suspect(&before) {
        return;
    }
    let filled = fill(&cli, limit, &design).unwrap();
    let after = measure(&cli, limit, &filled.bytes.unwrap(), "after").unwrap();
    assert!(!any_suspect(&after), "{after}");
    assert_eq!(after["bodies"][0]["faces"], 3, "{after}");
}

/// The STEP text of a cube, a one-face solid and a faceless one.
fn solids_with_a_gap() -> String {
    let text = two_solids(true);
    let data = text.rfind("ENDSEC;").unwrap();
    format!(
        "{}#900003 = CLOSED_SHELL('',());\n#900004 = MANIFOLD_SOLID_BREP('Gap',#900003);\n{}",
        &text[..data],
        &text[data..]
    )
}

#[test]
fn a_body_left_out_of_one_import_stays_in_another_of_the_same_text() {
    let container = Container::new(solids_with_a_gap().as_bytes()).unwrap();
    let blob = container.step_blob().to_owned();
    let original = json!({"id": 2, "type": "import", "name": "Original", "component": 1,
        "file": "part.step", "step": "", "step_blob": blob, "suppressed": true});
    let design = container
        .finish(
            &json!({"format": crate::FORMAT, "name": "Box", "units": "mm", "next_id": 3,
            "params": [], "components": [{"id": 1, "name": "Box", "parent": 0}],
            "features": [
                {"id": 1, "type": "import", "name": "Base", "component": 1, "file": "base.step",
                    "step": "", "step_blob": blob, "body_names": ["Cube", "Shim", "Gap"],
                    "suppressed": false},
                original]}),
        )
        .unwrap();
    let (written, _) = without_solidcraft(&design);
    let (doc, items) = design_of(&written.unwrap());
    assert_eq!(doc["features"][0]["body_names"], json!(["Cube", "Shim"]));
    assert_ne!(doc["features"][0]["step_blob"], json!(blob));
    assert_eq!(doc["features"][1], original);
    // Two items of the repaired import, and still all three of the original.
    assert_eq!(items.len(), 5);
}

/// A cube, a one-face solid and a faceless one in one import, and a part that is only faceless.
fn assembly_with_empty_bodies() -> Vec<u8> {
    let three = solids_with_a_gap();
    let empty = "ISO-10303-21;\nDATA;\n#1 = CLOSED_SHELL('',());\n\
#2 = MANIFOLD_SOLID_BREP('Lid',#1);\nENDSEC;\nEND-ISO-10303-21;\n";
    let mut container = Container::empty();
    let first = container.add_step(three.as_bytes()).unwrap();
    let second = container.add_step(empty.as_bytes()).unwrap();
    let import = |id: u64, component: u64, blob: &str, names: Value| {
        json!({"id": id, "type": "import", "name": "Part", "component": component,
            "file": "part.step", "step": "", "step_blob": blob, "body_names": names,
            "suppressed": false})
    };
    container
        .finish(
            &json!({"format": crate::FORMAT, "name": "Box", "units": "mm", "next_id": 20,
            "params": [],
            "components": [{"id": 1, "name": "Base", "parent": 0},
                {"id": 2, "name": "Cover", "parent": 0}],
            "features": [
                import(3, 1, &first, json!(["Cube", "Shim", "Gap"])),
                {"id": 4, "type": "combine", "name": "One", "component": 1, "target": "Gap",
                    "tools": ["Cube", "Shim"]},
                {"id": 5, "type": "combine", "name": "Two", "component": 1, "target": "Cube",
                    "tools": ["Gap"]},
                {"id": 8, "type": "combine", "name": "Three", "component": 1,
                    "operation": "cut", "target": "Gap", "tools": ["Cube"]},
                import(6, 2, &second, json!(["Lid"]))],
            "timeline_groups": [{"id": 7, "name": "Cover", "features": [6], "parent": null}],
            "appearances": {"bodies": {"Gap": "red", "Lid": "blue"},
                "faces": [{"body": "Lid"}, {"body": "Cube"}]},
            "visibility": {"hidden_bodies": ["Lid", "Lid (Cover:2)", "Cube"]}}),
        )
        .unwrap()
}

#[test]
fn a_left_out_body_is_taken_out_of_everything_that_names_it() {
    let (written, report) = without_solidcraft(&assembly_with_empty_bodies());
    let (doc, items) = design_of(&written.unwrap());
    assert_eq!(items.len(), 2);
    let ids: Vec<u64> = rows(&doc, "features")
        .filter_map(|feature| feature["id"].as_u64())
        .collect();
    assert_eq!(ids, [3, 4, 8]);
    // Only a join goes on without one of its bodies.
    assert_eq!(doc["features"][2]["target"], "Gap");
    assert_eq!(doc["features"][0]["body_names"], json!(["Cube", "Shim"]));
    assert_eq!(doc["features"][1]["target"], "Cube");
    assert_eq!(doc["features"][1]["tools"], json!(["Shim"]));
    assert_eq!(doc["timeline_groups"], json!([]));
    assert_eq!(doc["appearances"]["bodies"], json!({"Cube": "red"}));
    assert_eq!(doc["appearances"]["faces"], json!([{"body": "Cube"}]));
    // Another placement's entry names nothing now, and does no harm.
    assert_eq!(
        doc["visibility"]["hidden_bodies"],
        json!(["Lid (Cover:2)", "Cube"])
    );
    assert_eq!(coded(&report, "geometry/empty-body-left-out").len(), 2);
}

#[test]
fn an_import_with_other_geometry_is_kept_and_its_empty_solid_named() {
    for other in [
        "#3 = TESSELLATED_SOLID('',(#9),$);",
        "#3 = FACE_BASED_SURFACE_MODEL('',(#9));",
        "#3 = GEOMETRIC_CURVE_SET('',(#9));",
    ] {
        let text = format!(
            "ISO-10303-21;\nDATA;\n#1 = CLOSED_SHELL('',());\n\
#2 = MANIFOLD_SOLID_BREP('Shim',#1);\n{other}\nENDSEC;\nEND-ISO-10303-21;\n"
        );
        let (written, report) = without_solidcraft(&design_importing(&text));
        let (doc, items) = design_of(&written.unwrap());
        assert!(items.is_empty());
        assert_eq!(rows(&doc, "features").count(), 1, "{other}");
        assert_eq!(coded(&report, "geometry/empty-body-left-out").len(), 1);
    }
}

#[test]
fn sketches_alone_do_not_make_up_for_an_empty_solid() {
    let text = "ISO-10303-21;\nDATA;\n#1 = CLOSED_SHELL('',());\n\
#2 = MANIFOLD_SOLID_BREP('Shim',#1);\nENDSEC;\nEND-ISO-10303-21;\n";
    let container = Container::new(text.as_bytes()).unwrap();
    let blob = container.step_blob().to_owned();
    let design = container
        .finish(
            &json!({"format": crate::FORMAT, "name": "Parts", "units": "mm", "next_id": 3,
            "params": [], "features": [{"id": 1, "type": "import", "name": "Parts",
            "file": "parts.step", "step": "", "step_blob": blob, "suppressed": false},
            {"id": 2, "type": "sketch", "name": "Profile"}]}),
        )
        .unwrap();
    assert!(without_solidcraft(&design).0.is_err());
}

fn held(names: &[&str], whole: bool, warned: bool) -> Held {
    Held {
        names: names.iter().map(|name| (*name).to_owned()).collect(),
        whole,
        warned,
    }
}

#[test]
fn only_the_imports_that_may_hold_a_suspect_are_searched() {
    let imports = [
        held(&["Good"], true, false),
        held(&["Odd"], true, false),
        held(&[], false, true),
    ];
    let unmeasured = [("Odd (2)".to_owned(), false)];
    assert_eq!(candidates(&imports, &unmeasured), [1, 2]);
    // A proven empty body that no import names may be in any of them.
    let lost = [("Elsewhere".to_owned(), true)];
    assert_eq!(candidates(&imports, &lost), [2, 0, 1]);
}

#[test]
fn a_warned_import_that_names_no_suspect_is_searched_only_while_one_is_unexplained() {
    let odd = |names: &[&str]| -> Vec<(String, bool)> {
        names
            .iter()
            .map(|name| ((*name).to_owned(), false))
            .collect()
    };
    let imports = [
        held(&["Odd"], true, true),
        held(&["Good"], true, true),
        held(&["Body1"], true, true),
        held(&["Body1", "Lid"], true, true),
    ];
    assert_eq!(candidates(&imports, &odd(&["Odd"])), [0]);
    // Two parts have a body of that name, so both are searched, whichever is the empty one.
    assert_eq!(candidates(&imports, &odd(&["Body1"])), [2, 3]);
    assert_eq!(candidates(&imports, &odd(&["Body1", "Body1 (2)"])), [2, 3]);
    // One more of that name than imports that hold it: another import may hold it.
    assert_eq!(
        candidates(&imports, &odd(&["Body1", "Body1 (2)", "Body1 (3)"])),
        [2, 3, 0, 1]
    );
    // A name that no import holds, as that of another placement.
    assert_eq!(
        candidates(&imports, &odd(&["Odd", "Good (A/B)"])),
        [0, 1, 2, 3]
    );
    // An import that doesn't name all its bodies may hold any.
    let unnamed = [held(&["Odd"], true, true), held(&["Good"], false, true)];
    assert_eq!(candidates(&unnamed, &odd(&["Odd"])), [0, 1]);
}

#[test]
fn a_body_that_opens_empty_alone_is_a_suspect_of_the_design() {
    // What a probe looks for is what the design's own bodies are asked for.
    for (faces, extent, unmeasured) in [None, Some(0), Some(6)]
        .into_iter()
        .flat_map(|faces| [None, Some(false), Some(true)].map(|extent| (faces, extent)))
        .flat_map(|(faces, extent)| [false, true].map(|unmeasured| (faces, extent, unmeasured)))
    {
        let seen = Seen {
            faces,
            extent,
            unmeasured,
        };
        if seen.suspect() || seen.proven_empty() {
            assert!(seen.unplaced(), "{seen:?}");
        }
    }
}

/// Shows each solid as [`Stub`] does, warns of every import, and records what it opens alone.
#[derive(Debug)]
struct Warns {
    stub: Stub,
    alone: std::sync::Mutex<Vec<String>>,
}

impl SolidCraftEvaluator for Warns {
    fn evaluate(&self, design: &[u8], limit: Duration, label: &str) -> Result<Value, String> {
        let (doc, items) = design_of(design);
        if label == "empty-body" {
            let faces: Vec<_> = items.iter().map(|item| item.faces.to_string()).collect();
            self.alone.lock().unwrap().push(faces.join(","));
        }
        let mut result = self.stub.evaluate(design, limit, label)?;
        if let Some(names) = rows(&doc, "features")
            .map(|feature| feature.get("body_names").and_then(Value::as_array))
            .collect::<Option<Vec<_>>>()
        {
            for (body, name) in result["bodies"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .zip(names.into_iter().flatten())
            {
                body["name"] = name.clone();
            }
        }
        result["timeline"] = rows(&doc, "features")
            .map(|feature| json!({"id": feature["id"], "warning": "an edge is off its face"}))
            .collect();
        Ok(result)
    }

    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        limit: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.stub.run(design, commands, limit, label)
    }
}

/// The imports opened alone, by their faces, when the solid with two faces opens empty beside
/// a good one of one face, each in its own import under these names; and the losses said.
fn opened_alone(empty: &str, good: &str) -> (Vec<String>, Vec<String>) {
    let solid = |faces: &str| {
        format!(
            "ISO-10303-21;\nDATA;\n#1 = CLOSED_SHELL('',({faces}));\n\
             #2 = MANIFOLD_SOLID_BREP('Solid',#1);\n#3 = ADVANCED_FACE('',(),#5,.T.);\n\
             #4 = ADVANCED_FACE('',(),#5,.T.);\nENDSEC;\nEND-ISO-10303-21;\n"
        )
    };
    let mut container = Container::empty();
    let one = container.add_step(solid("#3,#4").as_bytes()).unwrap();
    let two = container.add_step(solid("#3").as_bytes()).unwrap();
    let import = |id: u64, name: &str, blob: &str| {
        json!({"id": id, "type": "import", "name": format!("Import{id}"), "file": "part.step",
            "step": "", "step_blob": blob, "suppressed": false, "body_names": [name]})
    };
    let design = container
        .finish(
            &json!({"format": crate::FORMAT, "name": "Parts", "units": "mm", "next_id": 3,
            "params": [], "features": [import(1, empty, &one), import(2, good, &two)]}),
        )
        .unwrap();
    let host = Warns {
        stub: Stub {
            solids: Shape::Empty,
            surfaces: Shape::Empty,
            only_faces: Some(2),
        },
        alone: std::sync::Mutex::default(),
    };
    let filled = fill(&host, Duration::from_secs(60), &design).unwrap();
    let mut report = Report::default();
    filled.report(&mut report);
    let mut alone = host.alone.lock().unwrap().clone();
    alone.dedup();
    let codes = report.losses().iter().filter_map(|loss| loss.code.clone());
    (alone, codes.collect())
}

#[test]
fn a_warning_alone_does_not_have_an_import_searched() {
    let (alone, codes) = opened_alone("Odd", "Good");
    assert_eq!(alone, ["2"]);
    assert!(codes.contains(&LEFT_OUT.to_owned()), "{codes:?}");
    // The same body is found where the other import has one of that name.
    let (alone, same) = opened_alone("Body1", "Body1");
    assert_eq!(alone, ["2", "1"]);
    assert_eq!(same, codes);
}

#[test]
fn a_search_that_stops_early_is_said() {
    let stub = empty_solids(Shape::Shows);
    let filled = fill(&stub, Duration::ZERO, &imported_cube(true)).unwrap();
    let mut report = Report::default();
    filled.report(&mut report);
    assert_eq!(
        coded(&report, "geometry/empty-body-search-stopped").len(),
        1
    );
}

#[test]
fn a_body_is_recorded_though_another_part_already_is() {
    let filled = drop_bare(&design_importing(&two_solids(false))).unwrap();
    let mut report = Report::default();
    report.record_missing_geometry(MissingGeometry {
        name: "Another part".to_owned(),
        faces: 4,
        faces_missing: 1,
        ..MissingGeometry::default()
    });
    filled.record_missing(&mut report);
    filled.record_missing(&mut report);
    assert_eq!(report.missing_geometry().count(), 2);
}

#[test]
fn a_good_body_keeps_its_look_when_an_unnamed_one_is_left_out() {
    // Neither solid is named, so both go by the import's name.
    let text = "ISO-10303-21;\nDATA;\n#1 = CLOSED_SHELL('',());\n\
#2 = MANIFOLD_SOLID_BREP('',#1);\n#3 = ADVANCED_FACE('',(),#9,.T.);\n\
#4 = CLOSED_SHELL('',(#3));\n#5 = MANIFOLD_SOLID_BREP('',#4);\n\
ENDSEC;\nEND-ISO-10303-21;\n";
    let container = Container::new(text.as_bytes()).unwrap();
    let blob = container.step_blob().to_owned();
    let design = container
        .finish(
            &json!({"format": crate::FORMAT, "name": "box", "units": "mm", "next_id": 2,
            "params": [], "features": [{"id": 1, "type": "import", "name": "box",
            "file": "box.step", "step": "", "step_blob": blob, "suppressed": false}],
            "appearances": {"bodies": {"box": "red"}, "faces": [{"body": "box"}]},
            "visibility": {"hidden_bodies": ["box"]}}),
        )
        .unwrap();
    let (written, report) = without_solidcraft(&design);
    let (doc, items) = design_of(&written.unwrap());
    assert_eq!(items.len(), 1);
    assert_eq!(doc["appearances"]["bodies"], json!({"box": "red"}));
    assert_eq!(doc["appearances"]["faces"], json!([{"body": "box"}]));
    assert_eq!(doc["visibility"]["hidden_bodies"], json!(["box"]));
    assert_eq!(coded(&report, "geometry/empty-body-left-out").len(), 1);
}

/// SolidCraft, but opening an import alone takes too long.
#[derive(Debug)]
struct SlowProbes(Stub);

impl SolidCraftEvaluator for SlowProbes {
    fn evaluate(&self, design: &[u8], limit: Duration, label: &str) -> Result<Value, String> {
        if label == "empty-body" {
            return Err("SolidCraft timed out".to_owned());
        }
        self.0.evaluate(design, limit, label)
    }

    fn run(
        &self,
        design: &[u8],
        commands: &[Value],
        limit: Duration,
        label: &str,
    ) -> Result<Vec<Value>, String> {
        self.0.run(design, commands, limit, label)
    }
}

#[test]
fn a_probe_that_times_out_counts_as_a_search_stopped_early() {
    let slow = SlowProbes(empty_solids(Shape::Shows));
    let filled = fill(&slow, Duration::from_secs(60), &imported_cube(true)).unwrap();
    let mut report = Report::default();
    filled.report(&mut report);
    assert_eq!(
        coded(&report, "geometry/empty-body-search-stopped").len(),
        1
    );
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.detail.contains("SolidCraft ran out of time after ")));
}

/// Refuses some solids, and with one of them its whole import, as SolidCraft does.
#[derive(Debug)]
struct Refuses {
    solids: &'static [&'static str],
    /// It stored the bodies earlier and shows them without their error, except on a first opening.
    stored: bool,
    first_openings: std::sync::atomic::AtomicUsize,
}

impl Refuses {
    fn new(solids: &'static [&'static str], stored: bool) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            solids,
            stored,
            first_openings: Default::default(),
        })
    }

    fn open(&self, design: &[u8], checks: bool) -> Value {
        let mut archive = zip::ZipArchive::new(Cursor::new(design)).unwrap();
        let doc: Value =
            serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
        let (mut bodies, mut timeline) = (Vec::new(), Vec::new());
        for (_, id, path) in imports(&doc) {
            let items = step::items(&step_text(&mut archive, &path).unwrap()).unwrap();
            let refused = items
                .iter()
                .find(|item| checks && self.solids.contains(&item.name.as_str()));
            timeline.push(json!({"id": id, "type": "BaseFeature", "name": "Parts",
                "error": refused.map(|item| format!("body `{}`: refused:\nTest 0", item.name))}));
            if refused.is_none() {
                bodies.extend(items.iter().map(|item| {
                    json!({"name": item.name, "faces": item.faces, "volume_mm3": 1.0,
                        "area_mm2": 6.0, "bbox": {"min": [0, 0, 0], "max": [1, 1, 1]}})
                }));
            }
        }
        json!({"bodies": bodies, "timeline": timeline})
    }
}

impl SolidCraftEvaluator for Refuses {
    fn saw_refusal(&self) -> bool {
        self.stored
    }

    fn evaluate(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        Ok(self.open(design, !self.stored))
    }

    fn first_opening(&self, design: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        self.first_openings
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(self.open(design, true))
    }

    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("no commands expected".to_owned())
    }
}

/// The cube, a shim, and a peg.
fn three_solids() -> String {
    let text = two_solids(true);
    let data = text.rfind("ENDSEC;").unwrap();
    let peg =
        "#900003 = CLOSED_SHELL('',(#900000));\n#900004 = MANIFOLD_SOLID_BREP('Peg',#900003);";
    format!("{}{peg}\n{}", &text[..data], &text[data..])
}

#[test]
fn a_refused_solid_is_left_out_and_the_others_of_its_import_stay() {
    // Also when SolidCraft shows the refused one again, because it stored it earlier.
    for stored in [false, true] {
        let host = Refuses::new(&["Shim"], stored);
        let writer = SolidCraftWriter::new().evaluator(host.clone());
        let mut report = Report::default();
        let written = writer
            .check_opening(design_importing(&three_solids()), &mut report, None)
            .unwrap();
        let names: Vec<String> = design_of(&written)
            .1
            .into_iter()
            .map(|item| item.name)
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.contains(&"Peg".to_owned()) && !names.contains(&"Shim".to_owned()));
        let said = coded(&report, "geometry/refused-body-left-out");
        assert!(
            said.len() == 1
                && said[0].contains("\"Shim\"")
                && said[0].contains("body `Shim`: refused")
                && !said[0].contains("Test 0"),
            "{said:?}"
        );
        assert!(report.incomplete_message().is_some());
        // One opening finds them, however many bodies there are.
        let openings = &host.first_openings;
        assert_eq!(openings.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
}

#[test]
fn a_part_lacks_only_the_solid_that_was_refused() {
    let model = crate::testing::cubes(3);
    let mut wire = dutchman_core::ir_wire::to_value(&model.ir).unwrap();
    let names = ["Cube", "Shim", "Peg"];
    for (body, name) in wire["geometry"]["bodies"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(names)
    {
        body["name"] = json!(name);
    }
    let ir = dutchman_core::ir_wire::from_str(&wire.to_string()).unwrap();
    let model = Model {
        ir: ir.into(),
        ..model
    };
    let host = Refuses::new(&["Shim"], false);
    let writer = SolidCraftWriter::new().evaluator(host);
    let (mut written, mut report) = (Vec::new(), Report::default());
    writer.write(&model, &mut written, &mut report).unwrap();
    assert_eq!(design_of(&written).1.len(), 2);
    let missing: Vec<_> = report.missing_geometry().collect();
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert_eq!((missing[0].bodies, missing[0].bodies_missing), (3, 1));
    assert_eq!((missing[0].faces, missing[0].faces_missing), (18, 6));
    assert_eq!(missing[0].missing_bodies[0].name, "Shim");
}

#[test]
fn several_refused_solids_are_found_in_one_opening() {
    let host = Refuses::new(&["Shim", "Peg"], true);
    let writer = SolidCraftWriter::new().evaluator(host.clone());
    let mut report = Report::default();
    let written = writer
        .check_opening(design_importing(&three_solids()), &mut report, None)
        .unwrap();
    assert_eq!(design_of(&written).1.len(), 1);
    assert_eq!(coded(&report, "geometry/refused-body-left-out").len(), 2);
    let openings = &host.first_openings;
    assert_eq!(openings.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[test]
fn an_import_without_a_good_solid_stays_for_the_report_to_name() {
    let design = design_importing(&three_solids());
    let all = design_of(&design).1;
    let cube: &'static str = Box::leak(all[0].name.clone().into_boxed_str());
    let solids: &'static [&'static str] = Box::leak(Box::new([cube, "Shim", "Peg"]));
    let writer = SolidCraftWriter::new().evaluator(Refuses::new(solids, true));
    let mut report = Report::default();
    let written = writer
        .check_opening(design.clone(), &mut report, None)
        .unwrap();
    assert_eq!(written, design);
    assert!(coded(&report, "geometry/refused-body-left-out").is_empty());
}

#[test]
fn a_design_without_a_refused_solid_costs_no_further_opening() {
    let design = design_importing(&three_solids());
    let host = Refuses::new(&[], false);
    let writer = SolidCraftWriter::new().evaluator(host.clone());
    let mut report = Report::default();
    let written = writer
        .check_opening(design.clone(), &mut report, None)
        .unwrap();
    assert_eq!(written, design);
    let openings = &host.first_openings;
    assert_eq!(openings.load(std::sync::atomic::Ordering::Relaxed), 0);
}

#[test]
fn equal_imports_with_a_refused_solid_are_both_repaired() {
    let text = three_solids();
    let mut container = Container::empty();
    let blob = container.add_step(text.as_bytes()).unwrap();
    let import = |id: u64| {
        json!({"id": id, "type": "import", "name": format!("Parts {id}"), "file": "parts.step",
            "step": "", "step_blob": blob, "suppressed": false})
    };
    let design = container
        .finish(
            &json!({"format": crate::FORMAT, "name": "Parts", "units": "mm", "next_id": 3,
            "params": [], "features": [import(1), import(2)]}),
        )
        .unwrap();
    let rest = drop_refused(
        Refuses::new(&["Shim"], true).as_ref(),
        Duration::from_secs(60),
        &design,
    )
    .unwrap();
    assert!(rest.leaves_out());
    let items = design_of(&rest.bytes.unwrap()).1;
    assert_eq!(items.len(), 4);
    assert!(items.iter().all(|item| item.name != "Shim"));
}

#[test]
fn a_part_of_an_assembly_without_its_refused_solid_is_not_whole() {
    // Its parts are measured afterwards, so nothing is recorded as missing here.
    let writer = SolidCraftWriter::new().evaluator(Refuses::new(&["Shim"], true));
    let mut report = Report::default();
    writer
        .check_opening_recording(design_importing(&three_solids()), &mut report, None, false)
        .unwrap();
    assert!(report.missing_geometry().next().is_none());
    let said = report.incomplete_message().unwrap();
    assert!(said.contains("SolidCraft refused it"), "{said}");
}

/// Stops in the middle of an opening.
#[derive(Debug)]
struct Stops;

impl SolidCraftEvaluator for Stops {
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        Ok(json!({"bodies": [], "timeline": [
            {"id": 1, "error": "body `A`: refused"},
            {"id": 2, "error": "out of memory"}]}))
    }

    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("no commands expected".to_owned())
    }
}

#[test]
fn a_search_that_stops_leaves_nothing_out_and_says_so() {
    let design = design_importing(&three_solids());
    let rest = drop_refused(&Stops, Duration::from_secs(60), &design).unwrap();
    assert!(rest.bytes.is_none() && !rest.leaves_out());
    let mut report = Report::default();
    rest.report(&mut report);
    let said = coded(&report, "geometry/refused-body-search-stopped");
    assert_eq!(said.len(), 1);
}

#[test]
fn a_body_named_like_a_stop_is_still_a_refusal() {
    for name in ["Memory card", "Timeout switch", "a ` crashed ` b"] {
        assert!(!stopped(&format!("body `{name}`: not a valid solid")));
    }
    for why in [
        "out of memory",
        "ran out of time after 60 s",
        "body `A`: timed out",
        "worker `a` crashed in `b`",
    ] {
        assert!(stopped(why), "{why}");
    }
}

/// Answers for one import only.
#[derive(Debug)]
struct Forgets;

impl SolidCraftEvaluator for Forgets {
    fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
        Ok(json!({"bodies": [], "timeline": [{"id": 1, "error": "body `A`: refused"}]}))
    }

    fn run(&self, _: &[u8], _: &[Value], _: Duration, _: &str) -> Result<Vec<Value>, String> {
        Err("no commands expected".to_owned())
    }
}

#[test]
fn an_answer_that_lacks_a_body_leaves_nothing_out() {
    let design = design_importing(&three_solids());
    let rest = drop_refused(&Forgets, Duration::from_secs(60), &design).unwrap();
    assert!(rest.bytes.is_none() && !rest.leaves_out() && rest.unsearched == 1);
}
