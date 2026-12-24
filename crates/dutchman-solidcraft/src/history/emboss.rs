//! Embosses: a sketch profile raised from or sunk into one face, as SolidCraft's emboss feature.
//!
//! The face is picked by a point inside its boundary in the feature's own input topology, and
//! the body is the one that state says owns the face. SolidCraft lays a profile on a plane
//! along the sketch's normal, and wraps it round a cylinder its sketch plane touches. Whether
//! either gives the source's shape is for the replay to say: an emboss it has not compared is
//! reported as unchecked, like any other step.
//!
//! SolidCraft builds an emboss on a picked face only with its own name for that face, so the
//! face is picked once more on SolidCraft's replay of the history up to the emboss, and the
//! name it captures is written with the step. Without a replay the emboss is refused.

use std::f64::consts::PI;

use serde_json::{json, Value};

use super::sketch::number;
use super::{face_profile, faces, name, Context};

/// How far from a half turn, in radians, a turn still counts as one.
const HALF_TURN: f64 = 1e-9;

pub(super) fn map(feature: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    if !crate::VersionGate::Emboss.supported(ctx.target_version) {
        return Err("an emboss needs SolidCraft 0.68 or newer as the target".to_owned());
    }
    let deboss = match definition.get("mode").and_then(Value::as_str) {
        Some("emboss") => false,
        Some("deboss") => true,
        _ => return Err("whether it raises or sinks its profile is not given".to_owned()),
    };
    let depth = number(definition.get("depth"))
        .filter(|depth| *depth > 0.0)
        .ok_or("its depth is not resolved")?;
    let (sketch_id, mut profiles) = super::profile::profile(definition.get("profile"), ctx)?;
    // An emboss takes the area of its profile, so it keeps holes as an extrude does.
    let reference = definition.get("profile").map(super::profile::planar);
    super::profile::keep_holes(reference, &sketch_id, &mut profiles, ctx);
    let (sketch, origin, normal) = ctx
        .sketches
        .get(&sketch_id)
        .map(|sketch| (sketch.feature, sketch.origin, sketch.normal))
        .ok_or("its sketch is not an earlier mapped sketch")?;

    let selection = definition
        .get("face")
        .filter(|face| face.get("kind").and_then(Value::as_str) == Some("historical"))
        .ok_or("the face it embosses is not a face of its own input topology")?;
    let face = selection
        .get("value")
        .ok_or("the face it embosses is not given")?;
    if face
        .get("faces")
        .and_then(Value::as_array)
        .is_none_or(|faces| faces.len() != 1)
    {
        return Err("an emboss onto several faces is not supported yet".to_owned());
    }
    match faces::historical_surface(ctx, feature, Some(face)) {
        Some("plane") => {}
        Some("cylinder") => face_profile::emboss_wall(feature, face, ctx, origin, normal)?,
        Some("cone" | "sphere" | "torus" | "nurbs") => {
            return Err(
                "an emboss on a face other than a plane or a cylinder is not supported yet"
                    .to_owned(),
            )
        }
        _ => return Err("the surface of the face it embosses is not stated".to_owned()),
    }
    let points = face_profile::interior_points(feature, face, ctx)?;
    let [point] = points.as_slice() else {
        return Err("an emboss onto several faces is not supported yet".to_owned());
    };
    let owners = super::draft::face_bodies(
        feature,
        selection,
        ctx,
        "which body its face is on is not stated by its input topology",
    )?;
    let [body] = owners.as_slice() else {
        return Err("an emboss on several bodies is not supported yet".to_owned());
    };
    if let Some(stated) = definition.get("bodies") {
        let stated = super::modify::body_names(feature, stated, ctx)?;
        if stated.as_slice() != owners.as_slice() {
            return Err("its face is not on the body it embosses".to_owned());
        }
    }

    // The source's horizontal and vertical distances are taken along the sketch's x and y,
    // which the source does not establish: only a comparison with its bodies can tell a
    // shift the wrong way.
    let shift = |key: &str| number(definition.get(key)).filter(|value| *value != 0.0);
    let (offset_x, offset_y) = (shift("offset_x"), shift("offset_y"));
    if (offset_x.is_some() || offset_y.is_some())
        && super::stored_body_centers(feature).is_none()
        && super::captured_centers(feature, ctx).is_none()
    {
        return Err("which way it shifts its profile is not established, and the source states no body after this step to check it against".to_owned());
    }
    // A half turn is the same either way round. Any other turn is not: its direction is not
    // established, and a comparison of bodies need not tell the two apart.
    let turned = match number(definition.get("angle")).filter(|angle| *angle != 0.0) {
        None => false,
        Some(angle) if (angle.abs() - PI).abs() <= HALF_TURN => true,
        Some(_) => return Err(
            "which way it turns its profile is not established; only a half turn is supported yet"
                .to_owned(),
        ),
    };

    let id = ctx.id();
    let mut out = json!({"id": id,
        "name": name(feature).map(str::to_owned).unwrap_or_else(|| format!("Emboss{id}")),
        "type": "emboss", "suppressed": false, "sketch": sketch, "profiles": profiles,
        "depth": format!("{depth} mm"), "deboss": deboss,
        "face": {"body": body, "at": point}, "targets": [body]});
    if let Some(fields) = out.as_object_mut() {
        if let Some(x) = offset_x {
            fields.insert("offset_x".to_owned(), json!(format!("{x} mm")));
        }
        if let Some(y) = offset_y {
            fields.insert("offset_y".to_owned(), json!(format!("{y} mm")));
        }
        if turned {
            fields.insert("angle".to_owned(), json!("180 deg"));
        }
    }
    Ok(out)
}

/// Whether `feature` is an emboss on a picked face that SolidCraft has not named yet.
pub(super) fn unnamed(feature: &Value) -> bool {
    feature.get("type").and_then(Value::as_str) == Some("emboss")
        && feature.get("face").is_some()
        && feature.get("face_names").is_none()
}

/// The commands that pick the face of the emboss `feature` again, so SolidCraft names it, and
/// read the name back.
pub(crate) fn naming_script(feature: &Value) -> Option<[Value; 2]> {
    let id = feature.get("id")?.as_u64()?;
    let face = feature.get("face")?;
    Some([
        json!({"command": "timeline.edit", "params": {"feature": id, "set": {"face": face}}}),
        json!({"command": "timeline.inspect", "params": {"feature": id}}),
    ])
}

/// The face name in the results of [`naming_script`].
pub(crate) fn picked_name(results: &[Value]) -> Result<String, String> {
    results
        .get(1)
        .and_then(|row| row.pointer("/pick_names/face_names"))
        .and_then(Value::as_array)
        .and_then(|names| match names.as_slice() {
            [name] => name.as_str().filter(|name| !name.is_empty()),
            _ => None,
        })
        .map(str::to_owned)
        .ok_or_else(|| "SolidCraft gives no name for the face at its pick point".to_owned())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use std::collections::BTreeMap;

    use super::*;

    /// A boundary edge of the face: its ends, a point between them, and its tangent there.
    fn edge(n: usize, start: [f64; 3], end: [f64; 3], mid: [f64; 3], tangent: [f64; 3]) -> Value {
        let xyz = |[x, y, z]: [f64; 3]| json!({"x": x, "y": y, "z": z});
        json!({"edge": format!("edge{n}"), "start": xyz(start), "end": xyz(end),
            "interior": xyz(mid), "tangent": xyz(tangent), "faces": ["face"]})
    }

    /// The top of a 40 x 30 plate, 5 thick.
    fn flat_plate() -> Vec<Value> {
        let corners = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]];
        corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .enumerate()
            .map(|(n, (a, b))| {
                edge(
                    n,
                    [a[0], a[1], 5.0],
                    [b[0], b[1], 5.0],
                    [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, 5.0],
                    [b[0] - a[0], b[1] - a[1], 0.0],
                )
            })
            .collect()
    }

    /// The wall of a cylinder of radius 10 and height 30 about z.
    fn full_cylinder() -> Vec<Value> {
        [0.0, 30.0]
            .iter()
            .enumerate()
            .map(|(n, z)| {
                edge(
                    n,
                    [10.0, 0.0, *z],
                    [10.0, 0.0, *z],
                    [-10.0, 0.0, *z],
                    [0.0, 1.0, 0.0],
                )
            })
            .collect()
    }

    fn model(surface: &str, edges: Vec<Value>) -> Value {
        json!({
            "sketches": [{"id": "mark"}],
            "sketch_entities": [{"id": "ring", "sketch": "mark", "construction": false,
                "geometry": {"kind": "circle", "center": {"u": 8.0, "v": 9.0}, "radius": 2.0}}],
            "feature_input_topologies": [{"id": "state", "input_of": "emboss",
                "faces": ["face"], "bodies": ["body"],
                "face_owners": [{"face": "face", "body": "body"}],
                "face_geometry": [{"face": "face", "surface": {"kind": surface}}],
                "edge_geometry": edges}],
        })
    }

    fn definition(mode: &str) -> Value {
        json!({"mode": mode, "depth": 1.0,
            "profile": {"kind": "sketch", "value": "mark"},
            "face": {"kind": "historical", "value": {"state": "state", "faces": ["face"]}}})
    }

    /// Maps `definition` with its sketch in the frame `(origin, x, y, normal)`.
    fn run(model: &Value, definition: &Value, frame: [[f64; 3]; 4]) -> Result<Value, String> {
        let [origin, x_dir, y_dir, normal] = frame;
        let mut ctx = Context::testing(model);
        ctx.target_version = crate::SolidCraftVersion::V0_68_0;
        ctx.named_bodies = vec![("body".to_owned(), "Body 1".to_owned())];
        ctx.sketches.insert(
            "mark".to_owned(),
            super::super::sketch::Mapped {
                feature: 3,
                normal,
                origin,
                x_dir,
                y_dir,
                point_displacement: 0.0,
                points: Vec::new(),
                shapes: BTreeMap::new(),
            },
        );
        map(
            &json!({"id": "emboss", "name": "Mark"}),
            definition,
            &mut ctx,
        )
    }

    const ON_TOP: [[f64; 3]; 4] = [
        [0.0, 0.0, 5.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
    ];
    const TANGENT: [[f64; 3]; 4] = [
        [0.0, -10.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, -1.0, 0.0],
    ];

    #[test]
    fn a_flat_plate_takes_an_emboss_and_a_deboss() {
        let model = model("plane", flat_plate());
        for (mode, deboss) in [("emboss", false), ("deboss", true)] {
            let row = run(&model, &definition(mode), ON_TOP).unwrap();
            assert_eq!(row["type"], "emboss");
            assert_eq!(row["deboss"], deboss);
            assert_eq!(row["depth"], "1 mm");
            assert_eq!(row["sketch"], 3);
            assert_eq!(row["targets"], json!(["Body 1"]));
            assert_eq!(row["face"]["body"], "Body 1");
            let at = &row["face"]["at"];
            assert!((at[2].as_f64().unwrap() - 5.0).abs() < 1e-9, "{at}");
            let (x, y) = (at[0].as_f64().unwrap(), at[1].as_f64().unwrap());
            assert!(x > 0.0 && x < 40.0 && y > 0.0 && y < 30.0, "{at}");
        }
    }

    #[test]
    fn a_full_cylinder_takes_an_emboss_and_a_deboss() {
        let model = model("cylinder", full_cylinder());
        for (mode, deboss) in [("emboss", false), ("deboss", true)] {
            let row = run(&model, &definition(mode), TANGENT).unwrap();
            assert_eq!(row["deboss"], deboss);
            let at = &row["face"]["at"];
            let (x, y) = (at[0].as_f64().unwrap(), at[1].as_f64().unwrap());
            assert!((x.hypot(y) - 10.0).abs() < 1e-9, "{at}");
            assert_eq!(at[2], 15.0);
        }
    }

    /// Maps an emboss or deboss of the whole sketch of circles (center, radius), which states
    /// the first `stated` of them as its loops, on the plate. The step, and whether it needs a
    /// proof that it fills no hole.
    fn on_circles(mode: &str, circles: &[([f64; 2], f64)], stated: usize) -> (Value, bool) {
        let entities: Vec<Value> = circles
            .iter()
            .enumerate()
            .map(|(n, ([u, v], radius))| {
                json!({"id": format!("c{n}"), "sketch": "mark", "construction": false,
                    "endpoint_refs": [], "geometry":
                        {"kind": "circle", "center": {"u": u, "v": v}, "radius": radius}})
            })
            .collect();
        let [origin, x, y, _] = ON_TOP;
        let (_, mapped) =
            super::super::sketch::synthesized(3, "Mark", (origin, x, y), &entities).unwrap();
        let mut model = model("plane", flat_plate());
        let loops: Vec<Value> = (0..stated)
            .map(|n| json!([{"entity": format!("c{n}"), "reversed": false}]))
            .collect();
        model["sketches"] = json!([{"id": "mark", "profiles": loops,
            "placement": {"kind": "resolved", "frame": {
                "origin": {"x": 0.0, "y": 0.0, "z": 5.0},
                "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
                "u_axis": {"x": 1.0, "y": 0.0, "z": 0.0}}}}]);
        model["sketch_entities"] = json!(entities);
        let mut ctx = Context::testing(&model);
        ctx.target_version = crate::SolidCraftVersion::V0_68_0;
        ctx.named_bodies = vec![("body".to_owned(), "Body 1".to_owned())];
        ctx.sketches.insert("mark".to_owned(), mapped);
        let row = map(&json!({"id": "emboss"}), &definition(mode), &mut ctx).unwrap();
        (row, ctx.holes_unknown)
    }

    /// The number of holes of each region that `row` takes.
    fn holes_taken(row: &Value) -> Vec<usize> {
        assert_eq!(row["profiles"]["type"], "whole_boundaries", "{row}");
        row["profiles"]["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|region| region["holes"].as_array().unwrap().len())
            .collect()
    }

    #[test]
    fn an_emboss_never_fills_a_hole_its_sketch_does_not_state() {
        let ring = [([20.0, 15.0], 6.0), ([20.0, 15.0], 2.0)];
        // Touching the outer circle from inside.
        let touching = [([20.0, 15.0], 6.0), ([24.0, 15.0], 2.0)];
        for mode in ["emboss", "deboss"] {
            let (row, unproven) = on_circles(mode, &ring, 0);
            assert_eq!(holes_taken(&row), [1]);
            assert!(!unproven, "{mode}");
            let (_, unproven) = on_circles(mode, &touching, 0);
            assert!(unproven, "{mode}");
        }
    }

    #[test]
    fn an_emboss_takes_the_loops_its_sketch_states() {
        let ring = [([20.0, 15.0], 6.0), ([20.0, 15.0], 2.0)];
        let (row, unproven) = on_circles("emboss", &ring, 2);
        assert_eq!(holes_taken(&row), [1]);
        assert!(!unproven);
    }

    #[test]
    fn an_emboss_with_unclear_holes_stays_only_where_the_stored_body_proves_it() {
        assert!(super::super::takes_sketch_area(Some("emboss")));
        let mut history = embossed().result.unwrap();
        history.holes_unknown.insert(4);
        let (_, why) = history.first_unproven_holes(&Default::default()).unwrap();
        assert!(why.contains("which of its loops are holes"), "{why}");
        // The source stores the body after row 0, and the replay agrees with it.
        assert!(history.first_unproven_holes(&[0].into()).is_none());
    }

    #[test]
    fn a_shifted_profile_needs_a_body_to_check_it_against() {
        let model = model("plane", flat_plate());
        let mut shifted = definition("emboss");
        shifted["offset_x"] = json!(3.0);
        shifted["offset_y"] = json!(-2.0);
        let why = run(&model, &shifted, ON_TOP).unwrap_err();
        assert!(why.starts_with("which way it shifts"), "{why}");

        let mut ctx = Context::testing(&model);
        ctx.target_version = crate::SolidCraftVersion::V0_68_0;
        ctx.named_bodies = vec![("body".to_owned(), "Body 1".to_owned())];
        ctx.sketches.insert(
            "mark".to_owned(),
            super::super::sketch::Mapped {
                feature: 3,
                normal: [0.0, 0.0, 1.0],
                origin: [0.0, 0.0, 5.0],
                x_dir: [1.0, 0.0, 0.0],
                y_dir: [0.0, 1.0, 0.0],
                point_displacement: 0.0,
                points: Vec::new(),
                shapes: BTreeMap::new(),
            },
        );
        let feature = json!({"id": "emboss",
            "source_properties": {"body_centers": "body:20,15,2.5"}});
        let row = map(&feature, &shifted, &mut ctx).unwrap();
        assert_eq!(row["offset_x"], "3 mm");
        assert_eq!(row["offset_y"], "-2 mm");
    }

    #[test]
    fn a_half_turn_is_written_and_another_turn_is_refused() {
        let model = model("plane", flat_plate());
        let mut turned = definition("emboss");
        turned["angle"] = json!(PI);
        assert_eq!(run(&model, &turned, ON_TOP).unwrap()["angle"], "180 deg");
        turned["angle"] = json!(PI / 6.0);
        let why = run(&model, &turned, ON_TOP).unwrap_err();
        assert!(why.starts_with("which way it turns"), "{why}");
    }

    #[test]
    fn a_sketch_off_the_cylinder_is_refused() {
        let model = model("cylinder", full_cylinder());
        let mut off = TANGENT;
        off[0] = [0.0, -12.0, 0.0];
        let why = run(&model, &definition("emboss"), off).unwrap_err();
        assert!(why.contains("does not touch the cylinder"), "{why}");
    }

    #[test]
    fn a_wall_with_a_window_is_refused() {
        let mut edges = full_cylinder();
        edges.push(edge(
            2,
            [10.0, 0.0, 10.0],
            [10.0, 0.0, 20.0],
            [10.0, 0.0, 15.0],
            [0.0, 0.0, 1.0],
        ));
        edges.push(edge(
            3,
            [0.0, 10.0, 10.0],
            [0.0, 10.0, 20.0],
            [0.0, 10.0, 15.0],
            [0.0, 0.0, 1.0],
        ));
        let why = run(&model("cylinder", edges), &definition("emboss"), TANGENT).unwrap_err();
        assert!(why.contains("a hole or a notch"), "{why}");
    }

    #[test]
    fn another_surface_is_refused() {
        let why = run(&model("torus", flat_plate()), &definition("emboss"), ON_TOP).unwrap_err();
        assert!(why.contains("other than a plane or a cylinder"), "{why}");
    }

    #[test]
    fn a_face_of_no_stated_body_is_refused() {
        let mut model = model("plane", flat_plate());
        model["feature_input_topologies"][0]["face_owners"] = json!([]);
        let why = run(&model, &definition("emboss"), ON_TOP).unwrap_err();
        assert_eq!(
            why,
            "which body its face is on is not stated by its input topology"
        );
    }

    #[test]
    fn several_faces_are_refused() {
        let mut two = definition("emboss");
        two["face"]["value"]["faces"] = json!(["face", "other"]);
        let why = run(&model("plane", flat_plate()), &two, ON_TOP).unwrap_err();
        assert_eq!(why, "an emboss onto several faces is not supported yet");
    }

    #[test]
    fn the_face_is_named_by_picking_it_again() {
        let feature = json!({"id": 4, "type": "emboss",
            "face": {"body": "Body 1", "at": [2.0, 2.0, 5.0]}});
        assert!(unnamed(&feature));
        let [edit, inspect] = naming_script(&feature).unwrap();
        assert_eq!(edit["params"]["set"]["face"], feature["face"]);
        assert_eq!(inspect["params"]["feature"], 4);
        let results = [json!({}), json!({"pick_names": {"face_names": ["F2:top"]}})];
        assert_eq!(picked_name(&results).unwrap(), "F2:top");
        assert!(picked_name(&[json!({}), json!({})]).is_err());
    }

    /// A history of one emboss, as mapping leaves it: not named yet.
    fn embossed() -> crate::history::Mapping {
        let mut history = crate::history::History {
            features: vec![json!({"id": 4, "name": "Mark", "type": "emboss",
                "face": {"body": "Body 1", "at": [2.0, 2.0, 5.0]}})],
            ..crate::history::History::default()
        };
        history.sources.insert(4, 0);
        crate::history::Mapping {
            notes: dutchman_core::Report::default(),
            result: Ok(history),
            features: vec![dutchman_core::FeatureOutcome {
                source_id: None,
                selected_face_ids: Vec::new(),
                fillet_order_evidence: None,
                blend_diagnostics: Vec::new(),
                output: Default::default(),
                name: Some("Mark".to_owned()),
                kind: "emboss".to_owned(),
                status: dutchman_core::FeatureStatus::Mapped,
                reason: None,
                ordinal: None,
                variant: None,
                profile_unverified: false,
                body_unchecked: false,
                reapplied: false,
                final_body: false,
                inferred: None,
                stated: None,
            }],
            references: crate::history::History::default(),
            keep_sketches: false,
            withdrawn: Vec::new(),
        }
    }

    fn prove(
        mapping: &mut crate::history::Mapping,
        name_face: impl FnMut(&crate::history::History, u64) -> Result<String, String>,
    ) {
        super::super::prove_blends(
            mapping,
            |_, _, _| Err("none".to_owned()),
            |_, _| crate::history::infer::Fit::Unknown,
            |_, _, _, _| Ok(crate::history::infer::Fit::Unknown),
            |_, _, _| Ok(crate::history::infer::Fit::Unknown),
            name_face,
        );
    }

    #[test]
    fn a_replayed_emboss_takes_the_name_of_its_face() {
        let mut mapping = embossed();
        prove(&mut mapping, |_, _| Ok("F2:top".to_owned()));
        let history = mapping.result.unwrap();
        assert_eq!(history.features[0]["face_names"], json!(["F2:top"]));
    }

    #[test]
    fn an_emboss_no_replay_names_is_refused() {
        let mut mapping = embossed();
        prove(&mut mapping, |_, _| Err("no SolidCraft".to_owned()));
        let kept = mapping
            .result
            .map(|history| history.features)
            .unwrap_or_default();
        assert!(kept.iter().all(|feature| feature["type"] != "emboss"));
    }

    #[test]
    fn an_older_target_is_refused() {
        let model = model("plane", flat_plate());
        let mut ctx = Context::testing(&model);
        ctx.target_version = "0.67.0".parse().unwrap();
        let why = map(&json!({"id": "emboss"}), &definition("emboss"), &mut ctx).unwrap_err();
        assert!(why.contains("0.68 or newer"), "{why}");
    }
}
