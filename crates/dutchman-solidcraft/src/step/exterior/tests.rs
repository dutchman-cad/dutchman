//! Hollow solids whose shells are stored in any order. Everything here is synthetic.

use super::*;
use cadmpeg_ir::geometry::analytic::{LineCurve, PlaneSurface, SphereSurface, TorusSurface};
use cadmpeg_ir::geometry::{derive_reference_direction, CurveGeometry, SurfaceGeometry};
use cadmpeg_ir::topology::{EdgeCarrier, FaceLoops, Point};
use cadmpeg_ir::units::FinitePoint3;
use dutchman_core::{Model, Report};
use serde_json::{json, Value};

/// The rows of a cube from `low` to `low + size` on each axis, with ids of their own. The faces
/// of a `cavity` look into it, away from the material.
fn cube(name: &str, low: f64, size: f64, cavity: bool) -> Value {
    fn place(value: &mut Value, low: f64, scale: f64) {
        match value {
            Value::Object(fields) => {
                for (key, child) in fields {
                    if key == "origin" || key == "position" {
                        for axis in ["x", "y", "z"] {
                            child[axis] = json!(child[axis].as_f64().unwrap() * scale + low);
                        }
                    } else if key == "param_range" {
                        for end in child.as_array_mut().unwrap() {
                            *end = json!(end.as_f64().unwrap() * scale);
                        }
                    } else {
                        place(child, low, scale);
                    }
                }
            }
            Value::Array(rows) => rows.iter_mut().for_each(|row| place(row, low, scale)),
            _ => {}
        }
    }
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let text = serde_json::to_string(&ir.geometry).unwrap();
    let text = text.replace("synthetic:cube:", &format!("synthetic:{name}:"));
    let mut rows: Value = serde_json::from_str(&text).unwrap();
    place(&mut rows, low, size / 10.0);
    if cavity {
        let turn = |sense: &mut Value| {
            *sense = json!(if *sense == "forward" {
                "reversed"
            } else {
                "forward"
            });
        };
        for arena in ["faces", "coedges"] {
            for row in rows[arena].as_array_mut().unwrap() {
                turn(&mut row["sense"]);
            }
        }
        for row in rows["loops"].as_array_mut().unwrap() {
            row["boundary"]["coedges"].as_array_mut().unwrap().reverse();
        }
    }
    rows
}

/// One solid whose region holds the shells of `cubes` (name, low corner, size, cavity) in this
/// order.
fn solid(cubes: &[(&str, f64, f64, bool)]) -> CadIr {
    solid_of(
        cubes
            .iter()
            .map(|(name, low, size, cavity)| cube(name, *low, *size, *cavity)),
    )
}

/// One solid whose region holds the shell of each of `parts` in this order.
fn solid_of(parts: impl IntoIterator<Item = Value>) -> CadIr {
    let mut all: Option<Value> = None;
    let mut shells = Vec::new();
    for mut rows in parts {
        shells.push(rows["shells"][0]["id"].clone());
        let Some(all) = &mut all else {
            all = Some(rows);
            continue;
        };
        rows["shells"][0]["region"] = all["regions"][0]["id"].clone();
        for (arena, rows) in rows.as_object().unwrap() {
            if arena != "bodies" && arena != "regions" {
                let rows = rows.as_array().unwrap().iter().cloned();
                all[arena].as_array_mut().unwrap().extend(rows);
            }
        }
    }
    let mut all = all.unwrap();
    all["regions"][0]["shells"] = json!(shells);
    // Each arena is held in id order.
    for rows in all.as_object_mut().unwrap().values_mut() {
        if let Some(rows) = rows.as_array_mut() {
            rows.sort_by_key(|row| row["id"].as_str().unwrap_or_default().to_owned());
        }
    }
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    // The product still names the body of the example.
    let body = all["bodies"][0]["id"].as_str().unwrap().to_owned();
    let text = all.to_string().replace(&body, "synthetic:cube:body#0");
    ir.geometry = serde_json::from_str(&text).unwrap();
    ir
}

const OUTER: (&str, f64, f64, bool) = ("outer", 0.0, 20.0, false);
const SMALL: (&str, f64, f64, bool) = ("small", 2.0, 1.0, true);
const LARGE: (&str, f64, f64, bool) = ("large", 5.0, 10.0, true);

fn order(ir: &CadIr) -> Vec<String> {
    ir.geometry.regions[0]
        .stated_shells()
        .map(|shell| shell.as_str().split(':').nth(1).unwrap().to_owned())
        .collect()
}

fn step(ir: CadIr) -> String {
    let model = Model {
        ir: ir.into(),
        fidelity: None,
        ..crate::testing::cube()
    };
    super::super::restate(&model, &mut Report::default()).unwrap()
}

#[test]
fn a_cavity_stored_first_is_written_as_the_cavity() {
    let right = solid(&[OUTER, SMALL]);
    let turned = solid(&[SMALL, OUTER]);
    assert!(first(&right).is_none());
    assert_eq!(order(&first(&turned).unwrap()), ["outer", "small"]);
    let text = step(turned);
    assert_eq!(text.matches("BREP_WITH_VOIDS(").count(), 1, "{text}");
    assert_eq!(text, step(right));
}

#[test]
fn the_cavities_keep_their_order_behind_the_exterior() {
    for (stored, wanted) in [
        ([SMALL, LARGE, OUTER], ["outer", "small", "large"]),
        ([LARGE, OUTER, SMALL], ["outer", "large", "small"]),
    ] {
        assert_eq!(order(&first(&solid(&stored)).unwrap()), wanted);
    }
}

/// The shell of a hollow cube of 1 mm from `low` on, pressed to `height` along z, with one face turned over
/// so that its volume can't be told.
fn pressed(low: f64, height: f64) -> Value {
    fn press(value: &mut Value, low: f64, height: f64) {
        match value {
            Value::Object(fields) => {
                for (key, child) in fields {
                    if key == "origin" || key == "position" {
                        let z = child["z"].as_f64().unwrap();
                        child["z"] = json!((z - low) * height + low);
                    } else {
                        press(child, low, height);
                    }
                }
            }
            Value::Array(rows) => rows.iter_mut().for_each(|row| press(row, low, height)),
            _ => {}
        }
    }
    let mut rows = cube("pressed", low, 1.0, true);
    press(&mut rows, low, height);
    let upright: Vec<Value> = rows["curves"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["geometry"]["value"]["direction"]["z"].as_f64() != Some(0.0))
        .map(|row| row["id"].clone())
        .collect();
    assert_eq!(upright.len(), 4);
    for edge in rows["edges"].as_array_mut().unwrap() {
        if upright.contains(&edge["carrier"]["curve"]) {
            for end in edge["carrier"]["param_range"].as_array_mut().unwrap() {
                *end = json!(end.as_f64().unwrap() * height);
            }
        }
    }
    let sense = &mut rows["faces"][0]["sense"];
    *sense = json!(if *sense == "forward" {
        "reversed"
    } else {
        "forward"
    });
    rows
}

#[test]
fn a_gap_too_thin_to_measure_goes_behind_the_exterior() {
    let outer = || cube("outer", 0.0, 20.0, false);
    let unmeasured = |ir: &CadIr| {
        let shells: Vec<_> = ir.geometry.regions[0].stated_shells().cloned().collect();
        let gap = shells
            .iter()
            .find(|shell| shell.as_str().contains(":pressed:"))
            .unwrap();
        !sides(ir, &shells).contains_key(gap)
    };
    let thin = solid_of([pressed(2.0, 5e-5), outer()]);
    assert!(unmeasured(&thin));
    let ordered = first(&thin).unwrap();
    assert_eq!(order(&ordered), ["outer", "pressed"]);
    assert_eq!(answer(&ordered), Inside::Yes);
    let behind = solid_of([outer(), pressed(2.0, 5e-5)]);
    assert!(first(&behind).is_none());
    assert_eq!(answer(&behind), Inside::Yes);
    // Thin in one direction only, it can still lie outside the body.
    let beside = solid_of([outer(), pressed(30.0, 5e-5)]);
    assert!(unmeasured(&beside));
    assert_eq!(answer(&beside), Inside::No);
    // A hollow that isn't thin stays where it was stored, and is reported.
    let thick = solid_of([pressed(2.0, 0.5), outer()]);
    assert!(unmeasured(&thick));
    assert!(first(&thick).is_none());
    assert_eq!(answer(&thick), Inside::No);
}

#[test]
fn a_thin_gap_whose_box_sticks_out_still_goes_behind_an_exterior_of_unknown_size() {
    // The gap's box ends at 20.5, the known points of the other shell at 20.
    let stored = [pressed(19.5, 5e-5), cube("outer", 0.0, 20.0, false)];
    let ordered = first(&unknown_surface(solid_of(stored), "outer")).unwrap();
    assert_eq!(order(&ordered), ["outer", "pressed"]);
    assert_eq!(answer(&ordered), Inside::Unknown);
    let thick = [pressed(19.5, 0.1), cube("outer", 0.0, 20.0, false)];
    assert!(first(&unknown_surface(solid_of(thick), "outer")).is_none());
}

#[test]
fn shells_that_do_not_enclose_each_other_keep_their_order() {
    // Beside each other, and one exactly on the other.
    let beside = ("beside", 40.0, 20.0, false);
    let same = ("same", 0.0, 20.0, true);
    for stored in [[OUTER, beside], [beside, OUTER], [same, OUTER]] {
        assert!(first(&solid(&stored)).is_none(), "{stored:?}");
    }
}

/// `ir` with one face of the shell `name` on a surface of no known kind.
fn unknown_surface(mut ir: CadIr, name: &str) -> CadIr {
    let geometry = &mut ir.geometry;
    let face = geometry
        .faces
        .iter()
        .find(|face| face.shell.as_str().split(':').nth(1) == Some(name))
        .unwrap();
    let row = geometry
        .surfaces
        .iter_mut()
        .find(|row| row.id == face.surface)
        .unwrap();
    row.geometry = SurfaceGeometry::Solved(Surface::Unknown { record: None });
    ir
}

/// `ir` with one face of the shell `name` whose boundary is not stated in full.
fn unknown_boundary(mut ir: CadIr, name: &str) -> CadIr {
    let face = ir
        .geometry
        .faces
        .iter_mut()
        .find(|face| face.shell.as_str().split(':').nth(1) == Some(name))
        .unwrap();
    face.loops = FaceLoops::PartialUnspecified { loops: Vec::new() };
    ir
}

#[test]
fn a_cavity_whose_size_is_not_known_keeps_the_order() {
    let stored = [SMALL, OUTER];
    assert!(first(&unknown_surface(solid(&stored), "small")).is_none());
    assert!(first(&unknown_boundary(solid(&stored), "small")).is_none());
}

#[test]
fn an_exterior_whose_size_is_not_known_encloses_by_the_points_it_has() {
    for stored in [vec![SMALL, OUTER], vec![SMALL, OUTER, LARGE]] {
        for ir in [
            unknown_surface(solid(&stored), "outer"),
            unknown_boundary(solid(&stored), "outer"),
        ] {
            assert_eq!(order(&first(&ir).unwrap()).first().unwrap(), "outer");
        }
    }
    assert!(first(&unknown_surface(solid(&[OUTER, SMALL]), "outer")).is_none());
}

#[test]
fn a_shell_of_unknown_size_beside_another_is_not_its_exterior() {
    let beside = ("beside", 40.0, 5.0, false);
    for name in ["outer", "beside"] {
        let ir = unknown_surface(solid(&[beside, OUTER]), name);
        assert!(first(&ir).is_none(), "{name}");
    }
    // A cavity that the known points of the other shell don't reach around.
    let apart = ("apart", 40.0, 5.0, true);
    let ir = unknown_surface(solid(&[apart, OUTER]), "outer");
    assert_eq!(side_of(&ir, "apart"), Some(Side::Cavity));
    assert!(first(&ir).is_none());
}

#[test]
fn only_solids_have_an_exterior() {
    let mut ir = solid(&[SMALL, OUTER]);
    ir.geometry.bodies[0].kind = BodyKind::Sheet;
    assert!(first(&ir).is_none());
}

/// `ir` with one face without edges in each shell, on the surface `surface` gives its name.
fn without_edges(mut ir: CadIr, surface: impl Fn(&str) -> Surface) -> CadIr {
    let geometry = &mut ir.geometry;
    let mut seen = HashSet::new();
    geometry
        .faces
        .retain(|face| seen.insert(face.shell.clone()));
    for face in &mut geometry.faces {
        face.loops = FaceLoops::unspecified(Vec::new());
        let name = face.shell.as_str().split(':').nth(1).unwrap();
        for row in &mut geometry.surfaces {
            if row.id == face.surface {
                row.geometry = SurfaceGeometry::Solved(surface(name));
            }
        }
    }
    geometry.loops.clear();
    geometry.coedges.clear();
    ir
}

#[test]
fn whole_spheres_and_rings_are_measured_without_edges() {
    let (center, axis, across) = (
        Point3::new(1.0, 2.0, 3.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let ball = |name: &str| {
        let radius = if name == "outer" { 9.0 } else { 4.0 };
        Surface::Sphere(SphereSurface::try_new(center, axis, across, radius).unwrap())
    };
    let ring = |name: &str| {
        let tube = if name == "outer" { 3.0 } else { 1.0 };
        Surface::Torus(TorusSurface::try_new(center, axis, across, 9.0, tube).unwrap())
    };
    let ring_in_ball = |name: &str| {
        if name == "outer" {
            ball(name)
        } else {
            Surface::Torus(TorusSurface::try_new(center, axis, across, 4.0, 1.0).unwrap())
        }
    };
    let surfaces: [&dyn Fn(&str) -> Surface; 3] = [&ball, &ring, &ring_in_ball];
    for surface in surfaces {
        let turned = without_edges(solid(&[SMALL, OUTER]), surface);
        let ordered = first(&turned).unwrap();
        assert_eq!(order(&ordered), ["outer", "small"]);
        assert_eq!(answer(&ordered), Inside::Yes);
        assert!(first(&without_edges(solid(&[OUTER, SMALL]), surface)).is_none());
    }
}

/// `ir` with one vertical edge of `OUTER` pushed in to x = y = 4, so that the part has a bend
/// like an angle bracket. Its box stays the same.
fn bent(mut ir: CadIr) -> CadIr {
    let geometry = &mut ir.geometry;
    for (corner, z) in [(2, 0.0), (6, 20.0)] {
        let id = format!("synthetic:outer:point#{corner}");
        let point = geometry
            .points
            .iter_mut()
            .find(|point| point.id.as_str() == id)
            .unwrap();
        let at = FinitePoint3::new(Point3::new(4.0, 4.0, z)).unwrap();
        *point = Point::new(point.id.clone(), at, None);
    }
    for (edge, from, to) in [
        (1, [20.0, 0.0, 0.0], [4.0, 4.0, 0.0]),
        (2, [4.0, 4.0, 0.0], [0.0, 20.0, 0.0]),
        (5, [20.0, 0.0, 20.0], [4.0, 4.0, 20.0]),
        (6, [4.0, 4.0, 20.0], [0.0, 20.0, 20.0]),
        (10, [4.0, 4.0, 0.0], [4.0, 4.0, 20.0]),
    ] {
        let along: [f64; 3] = std::array::from_fn(|axis| to[axis] - from[axis]);
        let length = along.iter().map(|part| part * part).sum::<f64>().sqrt();
        let [x, y, z] = along.map(|part| part / length);
        let line = LineCurve::try_new(
            Point3::new(from[0], from[1], from[2]),
            Vector3::new(x, y, z),
        )
        .unwrap();
        let id = format!("synthetic:outer:curve#{edge}");
        let curve = geometry
            .curves
            .iter_mut()
            .find(|curve| curve.id.as_str() == id)
            .unwrap();
        curve.geometry = CurveGeometry::Solved(Curve::Line(line));
        let id = format!("synthetic:outer:edge#{edge}");
        let row = geometry
            .edges
            .iter_mut()
            .find(|row| row.id.as_str() == id)
            .unwrap();
        row.carrier = EdgeCarrier::new(Some(curve.id.clone()), Some([0.0, length])).unwrap();
    }
    for (face, origin, normal) in [
        ("right", [20.0, 0.0], [4.0, 16.0]),
        ("back", [0.0, 20.0], [16.0, 4.0]),
    ] {
        let length = 272.0_f64.sqrt();
        let normal = Vector3::new(normal[0] / length, normal[1] / length, 0.0);
        let plane = PlaneSurface::try_new(
            Point3::new(origin[0], origin[1], 0.0),
            normal,
            derive_reference_direction(normal),
        )
        .unwrap();
        let id = format!("synthetic:outer:surface#{face}");
        let row = geometry
            .surfaces
            .iter_mut()
            .find(|row| row.id.as_str() == id)
            .unwrap();
        row.geometry = SurfaceGeometry::Solved(Surface::Plane(plane));
    }
    ir
}

fn side_of(ir: &CadIr, name: &str) -> Option<Side> {
    let shells: Vec<ShellId> = ir
        .geometry
        .shells
        .iter()
        .map(|shell| shell.id.clone())
        .collect();
    sides(ir, &shells)
        .into_iter()
        .find(|(shell, _)| shell.as_str().split(':').nth(1) == Some(name))
        .map(|(_, side)| side)
}

#[test]
fn a_second_piece_in_the_bend_of_a_part_is_not_its_cavity() {
    // In the box of the bent part, but outside the part itself.
    let piece = ("piece", 8.0, 4.0, false);
    let ir = bent(solid(&[piece, OUTER]));
    assert_eq!(side_of(&ir, "outer"), Some(Side::Material));
    assert_eq!(side_of(&ir, "piece"), Some(Side::Material));
    assert!(first(&ir).is_none());

    let hollow = ("hollow", 1.0, 1.0, true);
    let ir = bent(solid(&[hollow, OUTER]));
    assert_eq!(side_of(&ir, "hollow"), Some(Side::Cavity));
    assert_eq!(order(&first(&ir).unwrap()), ["outer", "hollow"]);
    // One piece among cavities is enough to leave the order alone.
    assert!(first(&bent(solid(&[hollow, piece, OUTER]))).is_none());
}

#[test]
fn a_cavity_that_touches_the_wall_is_still_a_cavity() {
    let touching = ("touching", 0.0, 2.0, true);
    let ir = solid(&[touching, OUTER]);
    assert_eq!(order(&first(&ir).unwrap()), ["outer", "touching"]);
}

fn answer(ir: &CadIr) -> Inside {
    *inside(ir).values().next().unwrap()
}

fn named_model(ir: CadIr) -> Model {
    let mut model = Model {
        ir: ir.into(),
        fidelity: None,
        name: "Block".to_owned(),
        source_step: None,
        ..crate::testing::cube()
    };
    model.ir.geometry.bodies[0].name = Some("Housing".to_owned());
    model
}

fn verified(report: &mut Report) {
    report.set_outcome(dutchman_core::Outcome {
        mode: dutchman_core::Mode::Import,
        check: dutchman_core::Check::Verified,
        features: vec![],
    });
}

#[test]
fn stored_cavities_inside_the_exterior_pass_unchanged() {
    let writer = crate::SolidCraftWriter::new();
    for ir in [
        solid(&[OUTER, SMALL]),
        solid(&[OUTER, SMALL, LARGE]),
        solid(&[OUTER, ("touching", 0.0, 2.0, true)]),
    ] {
        assert_eq!(answer(&ir), Inside::Yes);
        let model = named_model(ir);
        let text = super::super::restate(&model, &mut Report::default()).unwrap();
        let mut report = Report::default();
        super::super::check_stored_solids(&model, true, &mut report);
        assert!(report.losses().is_empty());
        assert_eq!(text, super::super::restate(&model, &mut report).unwrap());
        assert_eq!(
            writer
                .import_design(&model, &text, None, &mut Report::default())
                .unwrap(),
            writer
                .import_design(&model, &text, None, &mut report)
                .unwrap(),
        );
        assert!(!report.losses().iter().any(|loss| loss
            .code
            .as_deref()
            .is_some_and(|code| code.starts_with("body.cavity-"))));
    }
}

#[test]
fn a_misplaced_hollow_or_second_piece_makes_the_retained_body_partial() {
    let outside = ("outside", 30.0, 2.0, true);
    let piece = ("piece", 8.0, 4.0, false);
    for ir in [
        solid(&[OUTER, SMALL, outside]),
        bent(solid(&[OUTER, piece])),
    ] {
        assert_eq!(answer(&ir), Inside::No);
        let model = named_model(ir);
        let mut report = Report::default();
        let text = super::super::restate(&model, &mut report).unwrap();
        // Planning alone must never report a body that might subsequently be rebuilt.
        assert!(!report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("body.cavity-not-inside")));
        crate::SolidCraftWriter::new()
            .import_design(&model, &text, None, &mut report)
            .unwrap();
        verified(&mut report);
        let loss = report
            .losses()
            .iter()
            .find(|loss| loss.code.as_deref() == Some("body.cavity-not-inside"))
            .unwrap();
        assert_eq!(loss.severity, dutchman_core::Severity::Degraded);
        assert_eq!(loss.subject, "body Housing in part Block");
        assert!(loss.detail.contains("volume and mass can be wrong"));
        let message = report.missing_geometry_message().unwrap();
        assert!(message.contains("Housing"));
        assert!(message.contains("compare it with the original"));
        assert!(matches!(
            &report.outcome().unwrap().check,
            dutchman_core::Check::Partial(_)
        ));
    }
}

#[test]
fn a_swapped_hollow_is_wrong_until_exterior_ordering_settles_it() {
    let ir = solid(&[SMALL, OUTER]);
    assert_eq!(answer(&ir), Inside::No);
    let ordered = first(&ir).unwrap();
    assert_eq!(answer(&ordered), Inside::Yes);
    let mut report = Report::default();
    super::super::check_stored_solids(&named_model(ir), true, &mut report);
    assert!(report.losses().is_empty());
}

#[test]
fn a_passed_through_step_with_swapped_shells_names_the_body_and_is_partial() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput};
    use cadmpeg_registry::{build_encoder, Format};
    let mut model = named_model(solid(&[SMALL, OUTER]));
    // Make the STEP in exactly its stored order, bypassing Dutchman's exterior repair.
    let plan = build_encoder(Format::Step)
        .plan(EncodeInput::new(&model.ir, None).with_target(TargetRequest::Explicit("ap214")))
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    model.source_step = Some(text.clone());
    let mut report = Report::default();
    crate::SolidCraftWriter::new()
        .import_design(&model, &text, None, &mut report)
        .unwrap();
    verified(&mut report);
    assert!(report
        .missing_geometry_message()
        .unwrap()
        .contains("Housing"));
    assert!(matches!(
        &report.outcome().unwrap().check,
        dutchman_core::Check::Partial(_)
    ));
}

#[test]
fn unknown_shell_geometry_gets_a_named_note_without_changing_the_check() {
    let ir = unknown_surface(solid(&[OUTER, SMALL]), "small");
    assert_eq!(answer(&ir), Inside::Unknown);
    let mut report = Report::default();
    super::super::check_stored_solids(&named_model(ir), true, &mut report);
    verified(&mut report);
    assert_eq!(report.losses().len(), 1);
    let loss = &report.losses()[0];
    assert_eq!(loss.code.as_deref(), Some("body.cavity-inside-unknown"));
    assert_eq!(loss.subject, "body Housing in part Block");
    assert_eq!(loss.severity, dutchman_core::Severity::Info);
    assert_eq!(
        report.outcome().unwrap().check,
        dutchman_core::Check::Verified
    );
}

#[test]
fn separate_solids_are_not_hollows_and_omitted_bodies_get_no_note() {
    use cadmpeg_ir::ids::RegionId;
    use cadmpeg_ir::topology::Region;
    let mut ir = solid(&[OUTER, ("piece", 8.0, 4.0, false)]);
    let original = ir.geometry.regions[0].clone();
    let shells: Vec<_> = original.stated_shells().cloned().collect();
    ir.geometry.regions[0].set_shells(vec![shells[0].clone()]);
    let mut body = ir.geometry.bodies[0].clone();
    body.id = serde_json::from_value(json!("synthetic:piece:body#0")).unwrap();
    let region: RegionId = serde_json::from_value(json!("synthetic:piece:region#0")).unwrap();
    ir.geometry.regions.push(Region::new(
        region.clone(),
        body.id.clone(),
        vec![shells[1].clone()],
    ));
    ir.geometry.bodies.push(body);
    ir.geometry
        .shells
        .iter_mut()
        .find(|shell| shell.id == shells[1])
        .unwrap()
        .region = region;
    ir.geometry.regions.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.bodies.sort_by(|a, b| a.id.cmp(&b.id));
    assert!(inside(&ir).is_empty());
    let mut report = Report::default();
    super::super::check_stored_solids(&named_model(ir), true, &mut report);
    assert!(report.losses().is_empty());

    let mut model = named_model(solid(&[OUTER, SMALL, ("outside", 30.0, 2.0, true)]));
    model.ir.geometry.bodies.clear();
    super::super::check_stored_solids(&model, true, &mut report);
    assert!(report.losses().is_empty());
}

#[test]
fn rebuilt_bodies_get_no_hollow_note_but_retained_originals_do() {
    let model = named_model(solid(&[SMALL, OUTER, ("outside", 30.0, 2.0, true)]));
    let text = super::super::restate(&model, &mut Report::default()).unwrap();
    let history = crate::history::History::default();
    let writer = crate::SolidCraftWriter::new();
    for live in [crate::document::Live::Whole, crate::document::Live::History] {
        let mut report = Report::default();
        writer
            .history_design_report(&model, &history, &text, live, false, &mut report)
            .unwrap();
        assert!(report.losses().is_empty());
    }
    for live in [
        crate::document::Live::Partial,
        crate::document::Live::PartialHidden,
        crate::document::Live::Unverified,
    ] {
        let mut report = Report::default();
        writer
            .history_design_report(&model, &history, &text, live, false, &mut report)
            .unwrap();
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("body.cavity-not-inside")));
    }
}

#[test]
fn face_bounds_must_prove_containment_and_known_points_must_prove_escape() {
    let outer_id: ShellId = serde_json::from_value(json!("synthetic:outer:shell#0")).unwrap();
    let inner_id: ShellId = serde_json::from_value(json!("synthetic:inner:shell#0")).unwrap();
    let shells = [&outer_id, &inner_id];
    let sides = HashMap::from([
        (outer_id.clone(), Side::Material),
        (inner_id.clone(), Side::Cavity),
    ]);
    let outer = Span::about(Point3::new(0.0, 0.0, 0.0), [10.0; 3]);
    let small = Span::about(Point3::new(0.0, 0.0, 0.0), [2.0; 3]);
    let bulge = Span::about(Point3::new(0.0, 0.0, 0.0), [20.0; 3]);
    let mut extents = HashMap::from([
        (
            &outer_id,
            Extent {
                reached: Some(outer),
                within: Some(outer),
                unbounded: false,
            },
        ),
        (
            &inner_id,
            Extent {
                reached: Some(small),
                within: Some(bulge),
                unbounded: false,
            },
        ),
    ]);
    // The upper bound (for example, spline poles) can stick out without the face doing so.
    assert_eq!(contained(&shells, &extents, &sides), Inside::Unknown);
    extents.get_mut(&inner_id).unwrap().reached = Some(bulge);
    assert_eq!(contained(&shells, &extents, &sides), Inside::No);
    extents.get_mut(&inner_id).unwrap().within = Some(small);
    extents.get_mut(&inner_id).unwrap().reached = Some(small);
    extents.get_mut(&inner_id).unwrap().unbounded = true;
    assert_eq!(contained(&shells, &extents, &sides), Inside::Unknown);
}

#[test]
fn final_bodies_retained_by_base_imports_are_checked() {
    let model = named_model(bent(solid(&[OUTER, ("piece", 8.0, 4.0, false)])));
    let text = super::super::restate(&model, &mut Report::default()).unwrap();
    let body = model.ir.geometry.bodies[0].id.as_str();
    let history = crate::history::History {
        next_id: 2,
        features: vec![json!({
            "id": 1, "type": "import", "name": "Base", "suppressed": false,
            "_bodies": [body], "_step": text, "body_names": ["Housing"],
        })],
        ..Default::default()
    };
    let mut report = Report::default();
    crate::SolidCraftWriter::new()
        .history_design_report(
            &model,
            &history,
            &text,
            crate::document::Live::Whole,
            false,
            &mut report,
        )
        .unwrap();
    verified(&mut report);
    assert!(report
        .missing_geometry_message()
        .unwrap()
        .contains("Housing"));
    assert!(matches!(
        report.outcome().unwrap().check,
        dutchman_core::Check::Partial(_)
    ));
}

/// A lens in the middle of `OUTER`, 6 mm across and 2 mm thick, of two caps that share one
/// circle. The circle alone doesn't tell the small cap from the rest of its sphere.
fn lens(cavity: bool) -> Value {
    let center = |z: f64| json!({"x": 10.0, "y": 10.0, "z": z});
    let axis = json!({"x": 0.0, "y": 0.0, "z": 1.0});
    let across = json!({"x": 1.0, "y": 0.0, "z": 0.0});
    let id = |row: &str| format!("synthetic:lens:{row}");
    let mut rows = cube("lens", 0.0, 1.0, false);
    let mut set = |arena: &str, value: Value| rows[arena] = value;
    set(
        "points",
        json!([{"id": id("point#0"), "position": {"x": 13.0, "y": 10.0, "z": 10.0}}]),
    );
    set(
        "vertices",
        json!([{"id": id("vertex#0"), "point": id("point#0")}]),
    );
    set(
        "curves",
        json!([{"id": id("curve#0"), "geometry": {"kind": "solved", "value": {
            "kind": "circle", "center": center(10.0), "axis": axis, "ref_direction": across,
            "radius": 3.0,
        }}}]),
    );
    set(
        "edges",
        json!([{
            "id": id("edge#0"),
            "carrier": {"curve": id("curve#0"), "param_range": [0.0, std::f64::consts::TAU]},
            "ends": {"start": id("vertex#0"), "end": id("vertex#0")},
        }]),
    );
    let caps = [("top", "bottom", 6.0, true), ("bottom", "top", 14.0, false)];
    let each = |row: &dyn Fn(&str, &str, f64, bool) -> Value| {
        Value::Array(
            caps.iter()
                .map(|(name, other, z, up)| row(name, other, *z, *up))
                .collect(),
        )
    };
    let sense = |forward: bool| if forward { "forward" } else { "reversed" };
    set(
        "surfaces",
        each(&|name, _, z, _| {
            json!({"id": id(&format!("surface#{name}")), "geometry": {"kind": "solved", "value": {
                "kind": "sphere", "center": center(z), "axis": axis, "ref_direction": across,
                "radius": 5.0,
            }}})
        }),
    );
    set(
        "faces",
        each(&|name, _, _, _| {
            json!({
                "id": id(&format!("face#{name}")), "shell": id("shell#0"),
                "surface": id(&format!("surface#{name}")), "sense": sense(!cavity),
                "loops": {"kind": "unspecified", "loops": [id(&format!("loop#{name}"))]},
            })
        }),
    );
    set(
        "loops",
        each(&|name, _, _, _| {
            json!({
                "id": id(&format!("loop#{name}")), "face": id(&format!("face#{name}")),
                "boundary": {
                    "kind": "ring", "coedges": [id(&format!("coedge#{name}"))], "vertex_uses": [],
                },
            })
        }),
    );
    set(
        "coedges",
        each(&|name, other, _, up| {
            json!({
                "id": id(&format!("coedge#{name}")), "owner_loop": id(&format!("loop#{name}")),
                "edge": id("edge#0"), "radial_next": id(&format!("coedge#{other}")),
                "sense": sense(up != cavity), "pcurves": [],
            })
        }),
    );
    rows
}

#[test]
fn a_cavity_with_faces_that_could_be_another_piece_of_their_surface_is_a_cavity() {
    let outer = || cube("outer", 0.0, 20.0, false);
    let ir = solid_of([lens(true), outer()]);
    assert_eq!(side_of(&ir, "lens"), Some(Side::Cavity));
    assert_eq!(order(&first(&ir).unwrap()), ["outer", "lens"]);

    let ir = solid_of([lens(false), outer()]);
    assert_eq!(side_of(&ir, "lens"), Some(Side::Material));
    assert!(first(&ir).is_none());
}

#[test]
fn faces_that_are_all_turned_over_make_no_cavity() {
    let turned = |faces: &[usize]| {
        let mut piece = lens(false);
        for face in faces {
            piece["faces"][*face]["sense"] = json!("reversed");
        }
        solid_of([piece, cube("outer", 0.0, 20.0, false)])
    };
    // Both close again around the rest of each sphere. The smaller shell is a piece of material.
    let ir = turned(&[0, 1]);
    assert_eq!(side_of(&ir, "lens"), None);
    assert!(first(&ir).is_none());
    // One closes around the rest of its own sphere alone. A cavity of that shape is stored with
    // exactly these faces, and the other pieces make a cavity, too: nothing says otherwise.
    for face in [0, 1] {
        let ir = turned(&[face]);
        assert_eq!(side_of(&ir, "lens"), Some(Side::Cavity), "{face}");
        assert_eq!(order(&first(&ir).unwrap()), ["outer", "lens"]);
    }
}

#[test]
fn a_speck_does_not_hold_up_the_order() {
    let speck = ("speck", 15.5, 0.05, false);
    let ir = solid(&[SMALL, speck, OUTER]);
    assert_eq!(side_of(&ir, "speck"), Some(Side::Speck));
    assert_eq!(order(&first(&ir).unwrap()), ["outer", "small", "speck"]);
    // A piece that is large enough to matter does.
    let piece = ("piece", 15.5, 0.2, false);
    assert!(first(&solid(&[SMALL, piece, OUTER])).is_none());
}

#[test]
fn other_pieces_too_small_to_matter_leave_a_small_hollow_a_hollow() {
    use super::sides::told;

    let hollow = (Side::Cavity, 0.004);
    // The other pieces make hardly anything: whichever is meant, no material lies here.
    assert_eq!(told(hollow, (Side::Speck, 0.0006)), Some(Side::Cavity));
    assert_eq!(told(hollow, (Side::Cavity, 0.002)), Some(Side::Cavity));
    // A piece of material of about the same size leaves it open.
    assert_eq!(told(hollow, (Side::Material, 0.002)), None);
    assert_eq!(told(hollow, (Side::Material, 0.02)), None);
    assert_eq!(told(hollow, (Side::Material, 0.04)), Some(Side::Cavity));
}

#[test]
fn a_speck_gets_no_hollow_note() {
    for speck in [
        ("speck", 0.0, 0.01, true),
        ("speck", 0.0, 0.01, false),
        ("speck", 30.0, 0.01, false),
    ] {
        assert_eq!(answer(&solid(&[OUTER, SMALL, speck])), Inside::Yes);
    }
}
