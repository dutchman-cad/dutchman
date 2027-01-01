//! A part that its assembly bends: rebuilt from its steps with the edge it follows there, and
//! kept only when it has the shape of the display mesh.
//!
//! The checks run when `SOLIDCRAFT_CLI` names a SolidCraft CLI.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use crate::common;

use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh};
use dutchman_core::{
    read_bytes, Assembly, Check, Format, MissingGeometry, Model, Placement, Report, Severity,
    Writer,
};
use dutchman_solidcraft::{SolidCraftWriter, Verification, CLI_ENV};
use serde_json::{json, Value};

const HEIGHT: f64 = 10.0;
const OWN_RADIUS: f64 = 6.0;
const BENT_RADIUS: f64 = 9.0;

/// A STEP file of one round pin on the XY plane.
fn pin_step(radius: f64) -> String {
    let (r, h) = (radius, HEIGHT);
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\n\
         FILE_NAME('pin','',(''),(''),'','','');\n\
         FILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\nENDSEC;\nDATA;\n\
         #1=APPLICATION_CONTEXT('automotive design');\n\
         #2=PRODUCT_CONTEXT('',#1,'mechanical');\n\
         #3=PRODUCT('Pin','Pin','',(#2));\n\
         #4=PRODUCT_DEFINITION_FORMATION('','',#3);\n\
         #5=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');\n\
         #6=PRODUCT_DEFINITION('design','',#4,#5);\n\
         #7=PRODUCT_DEFINITION_SHAPE('','',#6);\n\
         #8=SHAPE_DEFINITION_REPRESENTATION(#7,#9);\n\
         #9=ADVANCED_BREP_SHAPE_REPRESENTATION('',(#10,#20),#90);\n\
         #10=AXIS2_PLACEMENT_3D('',#11,#12,#13);\n\
         #11=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #12=DIRECTION('',(0.,0.,1.));\n#13=DIRECTION('',(1.,0.,0.));\n\
         #14=DIRECTION('',(0.,0.,-1.));\n\
         #15=CARTESIAN_POINT('',(0.,0.,{h:?}));\n\
         #16=AXIS2_PLACEMENT_3D('',#15,#12,#13);\n\
         #17=AXIS2_PLACEMENT_3D('',#11,#14,#13);\n\
         #20=MANIFOLD_SOLID_BREP('Pin',#21);\n#21=CLOSED_SHELL('',(#30,#40,#50));\n\
         #22=CARTESIAN_POINT('',({r:?},0.,0.));\n#23=VERTEX_POINT('',#22);\n\
         #24=CARTESIAN_POINT('',({r:?},0.,{h:?}));\n#25=VERTEX_POINT('',#24);\n\
         #26=CIRCLE('',#10,{r:?});\n#27=CIRCLE('',#16,{r:?});\n\
         #60=EDGE_CURVE('',#23,#23,#26,.T.);\n#61=EDGE_CURVE('',#25,#25,#27,.T.);\n\
         #62=VECTOR('',#12,1.);\n#63=LINE('',#22,#62);\n\
         #64=EDGE_CURVE('',#23,#25,#63,.T.);\n\
         #30=ADVANCED_FACE('',(#31),#32,.T.);\n#32=PLANE('',#17);\n\
         #31=FACE_OUTER_BOUND('',#33,.T.);\n#33=EDGE_LOOP('',(#34));\n\
         #34=ORIENTED_EDGE('',*,*,#60,.F.);\n\
         #40=ADVANCED_FACE('',(#41),#42,.T.);\n#42=PLANE('',#16);\n\
         #41=FACE_OUTER_BOUND('',#43,.T.);\n#43=EDGE_LOOP('',(#44));\n\
         #44=ORIENTED_EDGE('',*,*,#61,.T.);\n\
         #50=ADVANCED_FACE('',(#51),#52,.T.);\n#52=CYLINDRICAL_SURFACE('',#10,{r:?});\n\
         #51=FACE_OUTER_BOUND('',#53,.T.);\n#53=EDGE_LOOP('',(#54,#55,#56,#57));\n\
         #54=ORIENTED_EDGE('',*,*,#60,.T.);\n#55=ORIENTED_EDGE('',*,*,#64,.T.);\n\
         #56=ORIENTED_EDGE('',*,*,#61,.F.);\n#57=ORIENTED_EDGE('',*,*,#64,.F.);\n\
         #90=(GEOMETRIC_REPRESENTATION_CONTEXT(3)\
         GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#94))\
         GLOBAL_UNIT_ASSIGNED_CONTEXT((#91,#92,#93))REPRESENTATION_CONTEXT('',''));\n\
         #91=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n\
         #92=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n\
         #93=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());\n\
         #94=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-06),#91,'','');\n\
         ENDSEC;\nEND-ISO-10303-21;\n"
    )
}

/// The pin with its two steps: a circle, and the extrude of it.
fn pin(radius: f64) -> Model {
    let mut model = read_bytes(
        Format::Step,
        Path::new("Pin.step"),
        pin_step(OWN_RADIUS).as_bytes(),
        &mut Report::default(),
    )
    .unwrap();
    model.name = "Pin".to_owned();
    model.source_step = None;
    let (sketch, _) = common::square_sketch(1, 1, 1.0);
    let circle = json!({"kind": "circle", "value": {
        "center": {"u": 0.0, "v": 0.0}, "radius": radius}});
    common::with_design(
        model,
        vec![
            common::feature(
                1,
                "Rim",
                json!({"kind": "sketch", "value": common::sketch_id(1)}),
            ),
            common::feature(
                2,
                "Pin",
                common::extrude(1, Some(common::blind(HEIGHT)), common::new_body()),
            ),
        ],
        vec![(sketch, vec![common::entity(1, 1, circle)])],
        vec![],
    )
}

/// The display mesh of a pin, one mesh for each of its three faces. Its first corner is `turn`
/// sides away from where the circles of the solid start.
fn mesh(radius: f64, turn: f64) -> Vec<Tessellation> {
    const SIDES: u32 = 64;
    let rim = |z: f64| -> Vec<Value> {
        (0..SIDES)
            .map(|side| {
                let (sin, cos) =
                    ((f64::from(side) + turn) * std::f64::consts::TAU / f64::from(SIDES)).sin_cos();
                common::xyz([radius * cos, radius * sin, z])
            })
            .collect()
    };
    // As SolidWorks stores them: a cap has zero where the wall has the rest of a sine.
    let clean = |z: f64| -> Vec<Value> {
        (0..SIDES)
            .map(|side| {
                let (sin, cos) =
                    ((f64::from(side) + turn) * std::f64::consts::TAU / f64::from(SIDES)).sin_cos();
                let zero = |value: f64| if value.abs() < 1e-12 { 0.0 } else { value };
                common::xyz([zero(radius * cos), zero(radius * sin), z])
            })
            .collect()
    };
    let cap = |z| {
        (
            clean(z),
            (1..SIDES - 1)
                .map(|side| [0, side, side + 1])
                .collect::<Vec<_>>(),
        )
    };
    let wall = (0..SIDES)
        .flat_map(|side| {
            let next = (side + 1) % SIDES;
            [
                [side, next, SIDES + next],
                [side, SIDES + next, SIDES + side],
            ]
        })
        .collect();
    let around = ([rim(0.0), rim(HEIGHT)].concat(), wall);
    [cap(0.0), cap(HEIGHT), around]
        .into_iter()
        .enumerate()
        .map(|(index, (vertices, triangles))| {
            let vertices = serde_json::from_value(json!(vertices)).unwrap();
            let mesh = TessellationMesh::from_checked_list_lanes(vertices, triangles, None);
            let id =
                serde_json::from_value(json!(format!("synthetic:fixture:mesh#{index}"))).unwrap();
            Tessellation::from_parts(id, mesh.unwrap(), Vec::new()).unwrap()
        })
        .collect()
}

/// The pin placed as it is and once bent, with the mesh of a pin of `drawn` for the bent one.
fn bent_beside_its_own(drawn: f64, turn: f64) -> Model {
    let own = pin(OWN_RADIUS);
    let mut flexed: cadmpeg_ir::CadIr = (*pin(BENT_RADIUS).ir).clone();
    flexed.model.tessellations = mesh(drawn, turn);
    let mut bent = own.clone();
    bent.name = "Pin (flexible 1)".to_owned();
    let using = json!({"name": "Pin-2", "file": "Top.sldasm", "occurrence": "2", "shape": "9"});
    bent.configuration_geometry
        .insert(format!("dutchman:flexed:{using}"), Arc::new(flexed));
    let placed = |part, x| Placement {
        unproven: false,
        hidden: false,
        name: Some(format!("Pin-{}", part + 1)),
        part,
        transform: [
            [1.0, 0.0, 0.0, x],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    };
    Model {
        name: "Top".to_owned(),
        assembly: Some(Assembly {
            own_part: None,
            joints: Vec::new(),
            left_out: Vec::new(),
            held: Vec::new(),
            joint_notes: Vec::new(),
            recorded_joints: Vec::new(),
            stored_placements: Vec::new(),
            identities: Vec::new(),
            definitions: Vec::new(),
            parts: vec![own.clone(), bent].into(),
            placements: vec![placed(0, 0.0), placed(1, 40.0)],
        }),
        ..own
    }
}

/// The radius of the circle in each written component, and the report.
fn written(model: &Model, cli: &std::ffi::OsStr) -> (Vec<f64>, Report) {
    let mut report = Report::default();
    // As the reader says it.
    report.push_coded(
        Severity::Degraded,
        "Pin-2",
        "sldprt/assembly.flexible-part-shape-not-transferred",
        "the flexible part `Pin-2` has the shape of its own file",
    );
    report.record_missing_geometry(MissingGeometry {
        name: "Pin-2".to_owned(),
        flexible_part: true,
        ..MissingGeometry::default()
    });
    let mut bytes = Vec::new();
    SolidCraftWriter::new()
        .verification(Verification::With(cli.into()))
        .write(model, &mut bytes, &mut report)
        .unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let doc: Value = serde_json::from_reader(archive.by_name("document.json").unwrap()).unwrap();
    let radii = doc["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|feature| feature["type"] == "sketch")
        .flat_map(|feature| feature["sketch"]["curves"].as_array().unwrap())
        .map(|curve| curve["r"].as_f64().unwrap())
        .collect();
    (radii, report)
}

#[test]
fn a_bent_part_gets_the_solid_its_display_mesh_shows() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = std::env::var_os(CLI_ENV) else {
        eprintln!("skipped: set {CLI_ENV} to rebuild the part");
        return;
    };
    for turn in [0.0, 0.5] {
        let (radii, report) = written(&bent_beside_its_own(BENT_RADIUS, turn), &cli);
        assert_eq!(radii, [OWN_RADIUS, BENT_RADIUS], "{report:?}");
        assert_eq!(report.missing_geometry().count(), 0, "{report:?}");
        assert_eq!(
            report.outcome().unwrap().check,
            Check::Verified,
            "{report:?}"
        );
        // It matched its mesh, so nothing may say that it was not compared. (Its own part has
        // no mesh, and is named for that.)
        let uncompared = "geometry/shape-not-compared";
        assert!(
            report
                .losses()
                .iter()
                .all(|loss| loss.code.as_deref() != Some(uncompared)
                    || !loss.detail.contains("(flexible 1)")),
            "{report:?}"
        );
        // The mesh is not part of what is written, so it cannot get lost there.
        assert!(
            report
                .losses()
                .iter()
                .all(|loss| !loss.detail.contains("tessellat")),
            "{report:?}"
        );
    }
}

#[test]
fn a_bent_part_that_is_not_what_the_mesh_shows_stays_named() {
    let _integration_test = crate::parallel_test();
    let Some(cli) = std::env::var_os(CLI_ENV) else {
        eprintln!("skipped: set {CLI_ENV} to rebuild the part");
        return;
    };
    for drawn in [OWN_RADIUS, BENT_RADIUS - 0.1] {
        let (radii, report) = written(&bent_beside_its_own(drawn, 0.5), &cli);
        assert_eq!(radii, [OWN_RADIUS, OWN_RADIUS], "{report:?}");
        let named: Vec<_> = report.missing_geometry().map(|part| &part.name).collect();
        assert_eq!(named, ["Pin-2"], "{report:?}");
    }
}
