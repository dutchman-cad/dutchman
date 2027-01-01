//! The folder a module gets for an assembly: one handover folder per distinct part, and an
//! `assembly.json` (`dutchman.assembly/1`) that says which part each instance uses and where it
//! is placed. The contract is docs/module-history.md.

use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::path::Path;
use std::rc::Rc;

use dutchman_core::design_history::handover;
use dutchman_core::placement::{rigid, Placement3x4};
use dutchman_core::{Assembly, Format, Model, Report, MAX_DEPTH, MAX_PARTS, MAX_PLACEMENTS};
use serde_json::{json, Map, Value};

use super::{hand_over, prepare, set, write_json, HANDOVER, HISTORY, MANIFEST};

/// The schema name of `assembly.json`.
pub const SCHEMA: &str = "dutchman.assembly/1";

const ASSEMBLY: &str = "assembly.json";
const PARTS: &str = "parts";

/// Why a part has no history here.
const WITHHELD: &str = "the file keeps one history for the whole design, and we do not know which of its steps belong to this part. The whole history is in the history.json of the folder that holds this assembly.";

/// Takes from a history the steps that are not known to be the part's own: its steps, sketches,
/// and parameters. What the part's bodies are stays.
pub(super) fn withhold(history: &mut Value) {
    let Some(fields) = history.as_object_mut() else {
        return;
    };
    if fields.get("state") != Some(&json!("none")) {
        fields.insert("state".to_owned(), json!("none"));
        fields.insert("reason".to_owned(), json!(WITHHELD));
    }
    for key in ["parameters", "sketches", "steps"] {
        fields.insert(key.to_owned(), json!([]));
    }
    // These two are left out when there are none.
    for key in ["sketches_3d", "sheet_rules"] {
        fields.remove(key);
    }
    fields.insert(
        "notes".to_owned(),
        json!([{"severity": "info", "message": WITHHELD}]),
    );
    let bodies = fields.get_mut("bodies").and_then(Value::as_array_mut);
    for body in bodies.into_iter().flatten() {
        if let Some(body) = body.as_object_mut() {
            body.remove("step");
        }
    }
}

/// What one export may use up over all its levels, where it is, and whether it goes on.
pub(super) struct Share<'a> {
    /// Whether the history of the model being handed over is its own.
    pub owned: bool,
    /// Whether a part, at any level, could not be handed over.
    pub part_failed: bool,
    /// The assemblies above the model being handed over.
    depth: usize,
    /// The part folders still allowed, over all levels.
    parts: usize,
    /// The placements still allowed, over all levels.
    placements: usize,
    /// The materials of the file the model is cut out of, by body id: a cut-out part's own model
    /// doesn't hold them. Each cut-out part gets them, so they are shared and not copied.
    materials: Rc<BTreeMap<String, Value>>,
    /// Which part folder each part uses, for the levels met so far.
    owners: Owners<'a>,
    /// Says why the export ends early, when it does. Once it has, it keeps saying so. None for an
    /// export that nobody can take back.
    go_on: Option<&'a dyn Fn() -> Result<(), String>>,
}

impl<'a> Share<'a> {
    /// [`Share::new`] for an export that `go_on` can end before each part.
    pub(super) fn that_can_end(go_on: &'a dyn Fn() -> Result<(), String>) -> Self {
        Self {
            go_on: Some(go_on),
            ..Self::new()
        }
    }

    fn go_on(&self) -> Result<(), String> {
        self.go_on.map_or(Ok(()), |go_on| go_on())
    }

    pub(super) fn new() -> Self {
        Self {
            go_on: None,
            owned: true,
            part_failed: false,
            depth: 0,
            parts: MAX_PARTS,
            placements: MAX_PLACEMENTS,
            materials: Rc::default(),
            owners: Owners::default(),
        }
    }

    /// Gives the bodies of a cut-out part the material its file states for them.
    pub(super) fn add_materials(&self, history: &mut Value) {
        let bodies = history.get_mut("bodies").and_then(Value::as_array_mut);
        for body in bodies.into_iter().flatten() {
            let material = body
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| self.materials.get(id))
                .cloned();
            if let (Some(material), Some(body)) = (material, body.as_object_mut()) {
                body.entry("material").or_insert(material);
            }
        }
    }
}

/// For each level of an assembly, which part's folder each of its parts uses. A level is worked
/// out the first time it is asked for, however many joints and paths go through it.
#[derive(Default)]
pub(super) struct Owners<'a> {
    /// By the address of the level, which stays the same while the assembly is borrowed.
    levels: BTreeMap<*const Assembly, Rc<[usize]>>,
    borrowed: PhantomData<&'a Assembly>,
    /// How often a level was worked out, which a test looks at.
    pub(super) worked_out: usize,
}

impl<'a> Owners<'a> {
    /// For each part of `level`, the first part of the same identity, or itself. Parts of one
    /// identity come from one source, so they share a folder.
    fn of(&mut self, level: &'a Assembly) -> Rc<[usize]> {
        let key = std::ptr::from_ref(level);
        if let Some(known) = self.levels.get(&key) {
            return Rc::clone(known);
        }
        self.worked_out = self.worked_out.saturating_add(1);
        let mut first: BTreeMap<&str, usize> = BTreeMap::new();
        let mut owners = Vec::new();
        for index in 0..level.parts.len() {
            let identity = level.identities.get(index).and_then(Option::as_deref);
            owners.push(match identity {
                Some(identity) => *first.entry(identity).or_insert(index),
                None => index,
            });
        }
        let owners: Rc<[usize]> = owners.into();
        self.levels.insert(key, Rc::clone(&owners));
        owners
    }
}

/// Writes the folder for an assembly. Returns the manifest. When the export is ended early, this
/// returns the reason and writes no manifest; the caller removes the folder.
pub(super) fn export<'a>(
    model: &Model,
    assembly: &'a Assembly,
    format_id: &str,
    report: &mut Report,
    out: &Path,
    share: &mut Share<'a>,
) -> Result<Value, String> {
    if share.depth >= MAX_DEPTH {
        return Err(format!("assemblies nest deeper than {MAX_DEPTH} levels"));
    }
    let owned = share.owned;
    // This level's placements are counted before its parts are, so a part cannot starve them.
    let placed = assembly.placements.len().min(share.placements);
    share.placements = share.placements.saturating_sub(placed);
    let materials = handover::materials(&model.ir);
    if !materials.is_empty() {
        Rc::make_mut(&mut share.materials).extend(materials);
    }
    let owners = share.owners.of(assembly);
    let mut parts = Vec::new();
    for (index, part) in assembly.parts.iter().enumerate() {
        if owners.get(index) == Some(&index) {
            share.go_on()?;
            parts.push(hand_part(assembly, index, part, format_id, out, share));
        }
    }
    // A sub-assembly that was ended early is in `parts` as one that could not be handed over. This
    // stops the assembly above it before that is written as an answer.
    share.go_on()?;
    let handed = parts
        .iter()
        .filter(|row| row.get("state") == Some(&json!("handed_over")))
        .count();
    let mut instances: Vec<Value> = assembly
        .placements
        .iter()
        .enumerate()
        .map(|(index, placement)| instance(&owners, index, placement, index < placed))
        .collect();
    let unread_placed = instances
        .iter()
        .filter(|row| row.get("state") == Some(&json!("unread")))
        .count();
    for (index, left) in assembly.left_out.iter().enumerate() {
        instances.push(json!({
            "id": format!("left-out-{}", index + 1),
            "name": left.name,
            "file": left.file,
            "part": null,
            "state": "unread",
            "reason": left.reason,
            "stage": left.stage.id(),
        }));
    }

    // What the design's own file says, as one part's history is read. For a format that keeps one
    // history for the whole design, it holds every step, also those of the parts. A part's folder
    // has only the steps we know to be its own.
    let mut history = handover::history(&model.ir, format_id, &model.name, report);
    if !owned {
        withhold(&mut history);
    }
    let steps = history.get("steps").and_then(Value::as_array);
    let unread = steps
        .into_iter()
        .flatten()
        .filter(|step| step.pointer("/operation/kind").and_then(Value::as_str) == Some("unread"))
        .count();

    let held: Vec<Vec<String>> = assembly
        .held
        .iter()
        .filter_map(|path| held_path(&mut share.owners, assembly, path))
        .collect();
    let own_part = assembly
        .own_part
        .and_then(|index| owners.get(index))
        .map(|owner| part_id(*owner));
    let (joint_list, grounded) = super::joints::describe(assembly, &mut share.owners);
    // A reader of the first documents knows only `not_described` here.
    let joints = if joint_list.is_empty() {
        "not_described"
    } else {
        "in_joint_list"
    };
    let document = json!({
        "schema": SCHEMA,
        "name": model.name,
        "source": {"format": format_id},
        "units": {"length": "mm", "angle": "rad"},
        "parts": parts,
        "own_part": own_part,
        "instances": instances,
        "held": held,
        "held_in_source": assembly.held.len(),
        "joints": joints,
        "joints_in_source": joint_list.len(),
        "joint_list": joint_list,
        "grounded": grounded,
    });
    write_json(&out.join(ASSEMBLY), &document)?;
    write_json(&out.join(HISTORY), &history)?;
    let mut manifest = json!({
        "schema": HANDOVER,
        "dutchman": env!("CARGO_PKG_VERSION"),
        "name": model.name,
        "kind": "assembly",
        "source": {"format": format_id},
        "units": {"length": "mm", "angle": "rad"},
        "history": HISTORY,
        "assembly": ASSEMBLY,
        "steps": {"total": steps.map_or(0, Vec::len), "unread": unread},
        "parts": {"total": parts.len(), "unread": parts.len().saturating_sub(handed)},
        "instances": {"total": instances.len(), "unread": unread_placed + assembly.left_out.len()},
    });
    set(&mut manifest, "shape", Value::Null);
    set(
        &mut manifest,
        "shape_missing",
        json!("an assembly has no shape of its own here. Each part's folder has its own."),
    );
    // Last, so a folder with a manifest is a complete one.
    write_json(&out.join(MANIFEST), &manifest)?;
    Ok(manifest)
}

/// The ids of a held path, from this assembly down, when each one names one instance. An index
/// the assembly has no placement for, a step into something that is not a sub-assembly, or one
/// into a part that shares its folder with a part of another layout, is not named.
pub(super) fn held_path<'a>(
    owners: &mut Owners<'a>,
    assembly: &'a Assembly,
    path: &[usize],
) -> Option<Vec<String>> {
    let mut level = assembly;
    let mut ids = Vec::new();
    for (step, index) in path.iter().enumerate() {
        let placement = level.placements.get(*index)?;
        ids.push(instance_id(*index));
        if step + 1 < path.len() {
            let inner = level.parts.get(placement.part)?.assembly.as_ref()?;
            // What is below goes in the folder of the first part of this identity.
            let owner = *owners.of(level).get(placement.part)?;
            let shared = level.parts.get(owner)?.assembly.as_ref()?;
            if shared.placements.len() != inner.placements.len() {
                return None;
            }
            level = inner;
        }
    }
    (!ids.is_empty()).then_some(ids)
}

fn part_id(index: usize) -> String {
    format!("part-{}", index + 1)
}

fn instance_id(index: usize) -> String {
    format!("instance-{}", index + 1)
}

/// The format a part was read as: the one its file name says, when one format has that
/// extension, else the unclassified one. A part without a file takes its assembly's.
fn part_format<'a>(file: Option<&str>, fallback: &'a str) -> &'a str {
    let Some(extension) = file.and_then(|file| Path::new(file).extension()?.to_str()) else {
        return fallback;
    };
    let mut found = Format::ALL.into_iter().filter(|format| {
        format
            .extensions()
            .iter()
            .any(|suffix| extension.eq_ignore_ascii_case(suffix))
    });
    match (found.next(), found.next()) {
        (Some(only), None) => only.id(),
        _ => Format::UnclassifiedPart.id(),
    }
}

/// Writes one part's folder, and returns its row of `assembly.json`. A part that can't be
/// handed over stays in the list with the reason.
fn hand_part<'a>(
    assembly: &Assembly,
    index: usize,
    part: &'a Model,
    format_id: &str,
    out: &Path,
    share: &mut Share<'a>,
) -> Value {
    let id = part_id(index);
    let dir = out.join(PARTS).join(&id);
    let format = part_format(part.source_file.as_deref(), format_id);
    // A part read from a file of its own has its own history. One cut out of the assembly's file
    // shares the whole design's.
    let owned = !part.ir.fragment;
    let done = if part.assembly.is_none() && part.openscad.is_some() {
        Err(super::NO_OPENSCAD.to_owned())
    } else if share.parts == 0 {
        Err(format!(
            "the export is limited to {MAX_PARTS} part folders, and this one is over it"
        ))
    } else {
        share.parts = share.parts.saturating_sub(1);
        let kept = (share.owned, share.depth);
        (share.owned, share.depth) = (owned, share.depth.saturating_add(1));
        // A part from a file of its own has its own materials, and its ids mean something else.
        let above = if owned {
            std::mem::take(&mut share.materials)
        } else {
            Rc::clone(&share.materials)
        };
        let done = prepare(&dir)
            .and_then(|()| hand_over(part, format, &mut Report::default(), &dir, share));
        (share.owned, share.depth) = kept;
        share.materials = above;
        done
    };
    let mut row = Map::new();
    row.insert("id".into(), json!(id));
    row.insert("name".into(), json!(part.name));
    row.insert(
        "kind".into(),
        json!(if part.assembly.is_some() {
            "assembly"
        } else {
            "part"
        }),
    );
    row.insert(
        "definition".into(),
        json!(assembly.definitions.get(index).cloned().flatten()),
    );
    row.insert(
        "identity".into(),
        json!(assembly.identities.get(index).cloned().flatten()),
    );
    match done {
        Ok(manifest) => {
            row.insert("state".into(), json!("handed_over"));
            row.insert("folder".into(), json!(format!("{PARTS}/{id}")));
            row.insert(
                "steps".into(),
                manifest.get("steps").cloned().unwrap_or(Value::Null),
            );
            row.insert(
                "history_withheld".into(),
                if owned { Value::Null } else { json!(WITHHELD) },
            );
        }
        Err(reason) => {
            share.part_failed = true;
            // Nothing half written stays behind.
            std::fs::remove_dir_all(&dir).ok();
            row.insert("state".into(), json!("unread"));
            row.insert("folder".into(), Value::Null);
            row.insert("reason".into(), json!(reason));
        }
    }
    Value::Object(row)
}

/// One placed part: which folder it uses, and where it is.
fn instance(
    owners: &[usize],
    index: usize,
    placement: &dutchman_core::Placement,
    within: bool,
) -> Value {
    let owner = owners.get(placement.part).copied();
    let mut row = Map::new();
    row.insert("id".into(), json!(instance_id(index)));
    row.insert("name".into(), json!(placement.name));
    row.insert("part".into(), json!(owner.map(part_id)));
    row.insert("visible".into(), json!(!placement.hidden));
    let placed = match owner {
        None => Err("the file places a part that it does not list".to_owned()),
        Some(_) if !within => Err(format!(
            "the export is limited to {MAX_PLACEMENTS} placements, and this one is over it"
        )),
        Some(_) if placement.unproven => {
            Err("the file does not state where this part is placed".to_owned())
        }
        Some(_) => place(&placement.transform),
    };
    match placed {
        Ok((frame, mirrored)) => {
            row.insert("state".into(), json!("placed"));
            row.insert("placement".into(), frame);
            if mirrored {
                row.insert("mirrored".into(), json!(true));
            }
        }
        Err(reason) => {
            row.insert("state".into(), json!("unread"));
            row.insert("placement".into(), Value::Null);
            row.insert("reason".into(), json!(reason));
        }
    }
    Value::Object(row)
}

/// A placement as the frame of the part in its assembly: the part's origin and axes, seen from
/// the assembly. Whether the axes are left-handed is the second answer. A scaled or sheared
/// placement is refused, never repaired.
fn place(transform: &Placement3x4) -> Result<(Value, bool), String> {
    let (_, mirrored) = rigid(transform).map_err(|kind| {
        format!("the placement is not a rigid one ({kind}), so it is not handed over")
    })?;
    let [[xx, yx, zx, ox], [xy, yy, zy, oy], [xz, yz, zz, oz]] = *transform;
    Ok((
        json!({
            "origin": [ox, oy, oz],
            "x_axis": [xx, xy, xz],
            "y_axis": [yx, yy, yz],
            "z_axis": [zx, zy, zz],
        }),
        mirrored,
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use dutchman_core::{LeftOut, Placement, Stage};
    use std::path::PathBuf;

    fn cube() -> Model {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../dutchman-core/tests/fixtures/synthetic_cube.ipt");
        dutchman_core::read(Format::InventorPart, &path, &mut Report::default()).unwrap()
    }

    fn at(part: usize, x: f64, name: &str) -> Placement {
        Placement {
            unproven: false,
            name: Some(name.to_owned()),
            part,
            transform: [
                [1.0, 0.0, 0.0, x],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
            hidden: false,
        }
    }

    /// Two placements of one cube, a third that is hidden, one that is scaled, one that has no
    /// stated position, and a file that could not be read.
    fn assembly() -> Model {
        let mut hidden = at(0, 60.0, "Cap");
        hidden.hidden = true;
        let mut scaled = at(0, 90.0, "Big");
        scaled.transform[0][0] = 2.0;
        let mut unplaced = at(0, 0.0, "Lost");
        unplaced.unproven = true;
        Model {
            name: "top".to_owned(),
            assembly: Some(Assembly {
                own_part: None,
                parts: vec![cube(), cube()].into(),
                definitions: vec![Some("def-a".to_owned()), None],
                identities: vec![
                    Some("file cube.ipt".to_owned()),
                    Some("file cube.ipt".to_owned()),
                ],
                placements: vec![
                    at(0, 0.0, "Cube:1"),
                    at(1, 30.0, "Cube:2"),
                    hidden,
                    scaled,
                    unplaced,
                ],
                joints: Vec::new(),
                left_out: vec![LeftOut {
                    name: Some("Gone:1".to_owned()),
                    file: Some("gone.ipt".to_owned()),
                    reason: "not found".to_owned(),
                    stage: Stage::Input,
                }],
                held: vec![vec![0]],
                joint_notes: Vec::new(),
                recorded_joints: Vec::new(),
                stored_placements: Vec::new(),
            }),
            ..cube()
        }
    }

    fn exported(model: &Model) -> (tempfile::TempDir, Value) {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        prepare(&out).unwrap();
        let assembly = model.assembly.as_ref().unwrap();
        let manifest = export(
            model,
            assembly,
            "inventor_part",
            &mut Report::default(),
            &out,
            &mut Share::new(),
        )
        .unwrap();
        (dir, manifest)
    }

    fn read(path: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn parts_of_one_identity_share_a_folder() {
        let (dir, manifest) = exported(&assembly());
        let out = dir.path().join("out");
        let document = read(&out.join("assembly.json"));
        assert_eq!(document["schema"], SCHEMA);
        assert_eq!(document["parts"].as_array().unwrap().len(), 1);
        assert_eq!(document["parts"][0]["id"], "part-1");
        assert_eq!(document["parts"][0]["state"], "handed_over");
        assert_eq!(document["parts"][0]["definition"], "def-a");
        assert_eq!(
            read(&out.join("parts/part-1/manifest.json"))["schema"],
            HANDOVER
        );
        assert!(!out.join("parts/part-2").exists());
        assert_eq!(manifest["kind"], "assembly");
        assert_eq!(manifest["shape"], Value::Null);
        // Both of the first two instances use that one folder.
        assert_eq!(document["instances"][0]["part"], "part-1");
        assert_eq!(document["instances"][1]["part"], "part-1");
    }

    #[test]
    fn an_instance_has_its_exact_placement_and_visibility() {
        let (dir, _) = exported(&assembly());
        let document = read(&dir.path().join("out/assembly.json"));
        let second = &document["instances"][1];
        assert_eq!(second["name"], "Cube:2");
        assert_eq!(second["state"], "placed");
        assert_eq!(second["visible"], true);
        assert_eq!(second["placement"]["origin"], json!([30.0, 0.0, 0.0]));
        assert_eq!(second["placement"]["z_axis"], json!([0.0, 0.0, 1.0]));
        assert_eq!(document["instances"][2]["visible"], false);
        assert_eq!(document["instances"][2]["state"], "placed");
        assert_eq!(document["held"], json!([["instance-1"]]));
    }

    #[test]
    fn what_cannot_be_placed_stays_in_the_list_with_a_reason() {
        let (dir, manifest) = exported(&assembly());
        let document = read(&dir.path().join("out/assembly.json"));
        let instances = document["instances"].as_array().unwrap();
        assert_eq!(instances.len(), 6);
        for (at, word) in [
            (3, "rigid"),
            (4, "where this part is placed"),
            (5, "not found"),
        ] {
            assert_eq!(instances[at]["state"], "unread", "{at}");
            assert!(
                instances[at]["reason"].as_str().unwrap().contains(word),
                "{at}"
            );
        }
        assert_eq!(instances[3]["placement"], Value::Null);
        assert_eq!(instances[5]["part"], Value::Null);
        assert_eq!(instances[5]["file"], "gone.ipt");
        assert_eq!(manifest["instances"], json!({"total": 6, "unread": 3}));
    }

    #[test]
    fn the_joints_are_in_a_list_of_their_own() {
        let mut model = assembly();
        let (dir, _) = exported(&model);
        let document = read(&dir.path().join("out/assembly.json"));
        assert_eq!(document["joints"], "not_described");
        assert_eq!(document["joints_in_source"], 0);
        assert_eq!(document["joint_list"], json!([]));
        assert_eq!(document["grounded"], json!([]));
        model.assembly.as_mut().unwrap().recorded_joints = vec![dutchman_core::RecordedJoint {
            id: None,
            name: Some("Mate 1".to_owned()),
            kind: None,
            suppressed: None,
            stated: Err("we can't read it yet".to_owned()),
        }];
        let (dir, _) = exported(&model);
        let document = read(&dir.path().join("out/assembly.json"));
        // Still text, so a reader that knows only the text is not misled.
        assert_eq!(document["joints"], "in_joint_list");
        assert_eq!(document["joints_in_source"], 1);
        assert_eq!(document["joint_list"][0]["state"], "unread");
        assert_eq!(document["joint_list"][0]["reason"], "we can't read it yet");
    }

    #[test]
    fn a_cut_out_part_has_the_material_its_file_states() {
        let mut model = assembly();
        let body = cube().ir.geometry.bodies[0].id.as_str().to_owned();
        model.ir.model.physical_materials = serde_json::from_value(json!([
            {"id": "synthetic:test:physical-material#steel", "name": "Steel", "density": 7.85e-6}
        ]))
        .unwrap();
        model.ir.model.mass_properties = serde_json::from_value(json!([
            {"id": "synthetic:test:mass#1", "target": {"entity": {"kind": "body", "body": body}},
             "material": "synthetic:test:physical-material#steel"}
        ]))
        .unwrap();
        let material = |model: &Model| {
            let (dir, _) = exported(model);
            let history = read(&dir.path().join("out/parts/part-1/history.json"));
            history["bodies"][0]["material"].clone()
        };
        // A part from a file of its own can use the same id for another body.
        assert_eq!(material(&model), Value::Null);
        for part in &mut model.assembly.as_mut().unwrap().parts {
            part.ir.fragment = true;
        }
        assert_eq!(material(&model)["name"], "Steel");
    }

    #[test]
    fn a_part_that_cannot_be_handed_over_is_listed_with_its_reason() {
        let mut model = assembly();
        if let Some(assembly) = &mut model.assembly {
            // A part that is an OpenSCAD script has no history to hand over yet.
            assembly.identities = Vec::new();
            let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../dutchman-core/tests/fixtures/openscad/cube_with_hole.scad");
            let script =
                dutchman_core::read(Format::OpenScad, &script, &mut Report::default()).unwrap();
            if let Some(part) = assembly.parts.get_mut(1) {
                *part = script;
            }
        }
        let (dir, manifest) = exported(&model);
        let out = dir.path().join("out");
        let document = read(&out.join("assembly.json"));
        assert_eq!(document["parts"][0]["state"], "handed_over");
        assert_eq!(document["parts"][1]["state"], "unread");
        assert!(document["parts"][1]["reason"]
            .as_str()
            .unwrap()
            .contains("OpenSCAD"));
        assert_eq!(document["parts"][1]["folder"], Value::Null);
        assert!(!out.join("parts/part-2").exists());
        // The instance that uses it is still there.
        assert_eq!(document["instances"][1]["part"], "part-2");
        assert_eq!(manifest["parts"], json!({"total": 2, "unread": 1}));
    }

    #[cfg(feature = "freecad")]
    #[test]
    fn an_assembly_goes_only_to_a_module_that_takes_assemblies() {
        let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../dutchman-core/tests/fixtures/core_design_product.FCStd");
        let dir = tempfile::tempdir().unwrap();
        let said = super::super::export_for(&file, &dir.path().join("no"), false).unwrap_err();
        assert!(said.contains("takes assemblies"), "{said}");
        let out = dir.path().join("yes");
        let manifest = super::super::export_for(&file, &out, true).unwrap();
        assert_eq!(manifest["kind"], "assembly");
        assert_eq!(read(&out.join("assembly.json"))["schema"], SCHEMA);
    }

    #[test]
    fn a_part_takes_the_format_its_file_name_says() {
        assert_eq!(part_format(Some("a.ipt"), "x"), Format::InventorPart.id());
        assert_eq!(part_format(None, "x"), "x");
        assert_eq!(
            part_format(Some("a.nosuchthing"), "x"),
            Format::UnclassifiedPart.id()
        );
    }

    #[test]
    fn a_history_that_is_not_known_to_be_the_parts_is_withheld() {
        let mut history = json!({
            "schema": "dutchman.history/1",
            "state": "partial",
            "parameters": [{"id": "p"}],
            "sketches": [{"id": "s"}],
            "sketches_3d": [{"id": "t"}],
            "sheet_rules": [{"id": "r"}],
            "steps": [{"id": "a"}, {"id": "b"}],
            "notes": [{"severity": "info", "message": "about step a"}],
            "bodies": [{"id": "body", "kind": "solid", "step": "a"}],
        });
        withhold(&mut history);
        assert_eq!(history["state"], "none");
        assert!(history["reason"]
            .as_str()
            .unwrap()
            .contains("which of its steps"));
        for key in ["parameters", "sketches", "steps"] {
            assert_eq!(history[key], json!([]), "{key}");
        }
        for key in ["sketches_3d", "sheet_rules"] {
            assert!(history.get(key).is_none(), "{key}");
        }
        assert_eq!(history["bodies"], json!([{"id": "body", "kind": "solid"}]));
        assert_eq!(history["notes"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_part_cut_out_of_the_assembly_file_has_no_history_of_its_own() {
        let mut model = assembly();
        if let Some(assembly) = &mut model.assembly {
            assembly.identities = vec![Some("a".to_owned()), Some("b".to_owned())];
            if let Some(part) = assembly.parts.get_mut(1) {
                part.ir.fragment = true;
            }
        }
        let (dir, _) = exported(&model);
        let out = dir.path().join("out");
        let document = read(&out.join("assembly.json"));
        assert_eq!(document["parts"][0]["history_withheld"], Value::Null);
        assert!(document["parts"][1]["history_withheld"].is_string());
        let own = read(&out.join("parts/part-1/history.json"));
        let cut = read(&out.join("parts/part-2/history.json"));
        assert_eq!(cut["state"], "none");
        assert_eq!(cut["steps"], json!([]));
        assert_eq!(cut["sketches"], json!([]));
        assert_ne!(own["state"], Value::Null);
        assert_eq!(
            read(&out.join("parts/part-2/manifest.json"))["steps"],
            json!({"total": 0, "unread": 0})
        );
    }

    #[test]
    fn assemblies_nest_only_so_deep() {
        let model = assembly();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        prepare(&out).unwrap();
        let assembly = model.assembly.as_ref().unwrap();
        let mut share = Share::new();
        share.depth = MAX_DEPTH;
        let said = export(
            &model,
            assembly,
            "inventor_part",
            &mut Report::default(),
            &out,
            &mut share,
        )
        .unwrap_err();
        assert!(said.contains("nest deeper"), "{said}");
    }

    /// An assembly of two instances of a sub-assembly that holds two cubes.
    fn nested() -> Model {
        let mut inner = assembly();
        if let Some(assembly) = &mut inner.assembly {
            assembly.parts.remove(1);
            assembly.definitions.truncate(1);
            assembly.identities = Vec::new();
            assembly.placements = vec![at(0, 0.0, "A"), at(0, 10.0, "B")];
            assembly.left_out = Vec::new();
            assembly.held = Vec::new();
        }
        let mut outer = assembly();
        if let Some(assembly) = &mut outer.assembly {
            assembly.parts = vec![inner].into();
            assembly.definitions = Vec::new();
            assembly.identities = Vec::new();
            assembly.placements = vec![at(0, 0.0, "Inner:1"), at(0, 50.0, "Inner:2")];
            assembly.left_out = Vec::new();
            // Only the first of these names one instance in the folder it leads to.
            assembly.held = vec![vec![0, 1], vec![0, 5], vec![7], vec![1, 0, 0], Vec::new()];
        }
        outer
    }

    fn exported_with<'a>(model: &'a Model, share: &mut Share<'a>) -> (tempfile::TempDir, Value) {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        prepare(&out).unwrap();
        let assembly = model.assembly.as_ref().unwrap();
        let manifest = export(
            model,
            assembly,
            "inventor_part",
            &mut Report::default(),
            &out,
            share,
        )
        .unwrap();
        (dir, manifest)
    }

    #[test]
    fn an_export_that_is_ended_stops_before_the_next_part() {
        let mut model = assembly();
        if let Some(assembly) = &mut model.assembly {
            assembly.identities = Vec::new();
        }
        let asked = std::cell::Cell::new(0);
        // The first part is written, and the second is not started.
        let go_on = || {
            asked.set(asked.get() + 1);
            if asked.get() > 1 {
                Err("taken back".to_owned())
            } else {
                Ok(())
            }
        };
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        prepare(&out).unwrap();
        let said = export(
            &model,
            model.assembly.as_ref().unwrap(),
            "inventor_part",
            &mut Report::default(),
            &out,
            &mut Share::that_can_end(&go_on),
        )
        .unwrap_err();
        assert_eq!(said, "taken back");
        assert_eq!(asked.get(), 2);
        assert!(out.join("parts/part-1/manifest.json").is_file());
        assert!(!out.join("parts/part-2").exists());
        // Without a manifest, the folder is not a complete one.
        assert!(!out.join(MANIFEST).exists());
    }

    #[test]
    fn an_export_ended_in_a_sub_assembly_is_not_an_unread_part() {
        let model = nested();
        let asked = std::cell::Cell::new(0);
        // Asked before the sub-assembly, then before the cube in it.
        let go_on = || {
            asked.set(asked.get() + 1);
            if asked.get() > 1 {
                Err("taken back".to_owned())
            } else {
                Ok(())
            }
        };
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        prepare(&out).unwrap();
        let said = export(
            &model,
            model.assembly.as_ref().unwrap(),
            "inventor_part",
            &mut Report::default(),
            &out,
            &mut Share::that_can_end(&go_on),
        )
        .unwrap_err();
        assert_eq!(said, "taken back");
        assert!(!out.join("assembly.json").exists());
        assert!(!out.join(MANIFEST).exists());
    }

    #[test]
    fn a_held_path_is_written_only_when_each_id_names_one_instance() {
        let (dir, _) = exported_with(&nested(), &mut Share::new());
        let document = read(&dir.path().join("out/assembly.json"));
        assert_eq!(document["held"], json!([["instance-1", "instance-2"]]));
        assert_eq!(document["held_in_source"], 5);
    }

    /// The owners of a level as the export worked them out before it kept them.
    fn plain_owners(level: &Assembly) -> Vec<usize> {
        let same = |a: usize, b: usize| {
            let identity = |index: usize| level.identities.get(index).cloned().flatten();
            a == b || (identity(a).is_some() && identity(a) == identity(b))
        };
        (0..level.parts.len())
            .map(|index| (0..=index).find(|first| same(*first, index)).unwrap())
            .collect()
    }

    /// A path as the export named it before it kept the owners of a level.
    fn plain_path(assembly: &Assembly, path: &[usize]) -> Option<Vec<String>> {
        let mut level = assembly;
        let mut ids = Vec::new();
        for (step, index) in path.iter().enumerate() {
            let placement = level.placements.get(*index)?;
            ids.push(format!("instance-{}", index + 1));
            if step + 1 < path.len() {
                let inner = level.parts.get(placement.part)?.assembly.as_ref()?;
                let owner = plain_owners(level)[placement.part];
                let shared = level.parts.get(owner)?.assembly.as_ref()?;
                if shared.placements.len() != inner.placements.len() {
                    return None;
                }
                level = inner;
            }
        }
        (!ids.is_empty()).then_some(ids)
    }

    /// Three levels. The top one places two sub-assemblies of one identity and layout, a third of
    /// that identity with another layout, one without an identity, and a cube.
    fn shared_levels() -> Model {
        let deepest = nested();
        let mut short = nested();
        if let Some(assembly) = &mut short.assembly {
            assembly.placements.truncate(1);
        }
        let mut outer = assembly();
        if let Some(assembly) = &mut outer.assembly {
            let same = Some("file inner.iam".to_owned());
            assembly.parts = vec![deepest.clone(), deepest.clone(), short, deepest, cube()].into();
            assembly.definitions = Vec::new();
            assembly.identities = vec![same.clone(), same.clone(), same, None];
            assembly.placements = (0..5)
                .map(|part| at(part, 100.0, &format!("Part:{part}")))
                .collect();
            assembly.left_out = Vec::new();
            assembly.held = Vec::new();
            // Every path of up to three steps, also ones that lead nowhere.
            for a in 0..6 {
                assembly.held.push(vec![a]);
                for b in 0..3 {
                    assembly.held.push(vec![a, b]);
                    for c in 0..3 {
                        assembly.held.push(vec![a, b, c]);
                    }
                }
            }
        }
        outer
    }

    #[test]
    fn names_and_paths_are_the_same_when_the_owners_of_a_level_are_kept() {
        let model = shared_levels();
        let assembly = model.assembly.as_ref().unwrap();
        let mut owners = Owners::default();
        let mut named = 0;
        for path in &assembly.held {
            let expected = plain_path(assembly, path);
            named += usize::from(expected.is_some());
            assert_eq!(held_path(&mut owners, assembly, path), expected, "{path:?}");
        }
        assert!(named > 5 && named < assembly.held.len(), "{named}");

        let (dir, _) = exported(&model);
        let out = dir.path().join("out");
        let document = read(&out.join("assembly.json"));
        let expected: Vec<Vec<String>> = assembly
            .held
            .iter()
            .filter_map(|path| plain_path(assembly, path))
            .collect();
        assert_eq!(document["held"], json!(expected));
        let column = |rows: &str, key: &str| -> Vec<Value> {
            let rows = document[rows].as_array().unwrap();
            rows.iter().map(|row| row[key].clone()).collect()
        };
        assert_eq!(column("parts", "id"), ["part-1", "part-4", "part-5"]);
        assert_eq!(
            column("instances", "part"),
            ["part-1", "part-1", "part-1", "part-4", "part-5"]
        );
        // The third shares a folder of another layout, so nothing in it is named.
        let held = document["held"].as_array().unwrap();
        assert!(held.contains(&json!(["instance-2", "instance-1", "instance-2"])));
        assert!(held.contains(&json!(["instance-3"])));
        assert!(!held.contains(&json!(["instance-3", "instance-1"])));
    }

    #[test]
    fn an_export_works_out_the_owners_of_each_level_once() {
        let model = nested();
        let mut share = Share::new();
        let (_dir, _) = exported_with(&model, &mut share);
        // The top level and its one sub-assembly, though paths go through both.
        assert_eq!(share.owners.worked_out, 2);
    }

    #[test]
    fn the_materials_of_a_sub_assembly_stay_in_it() {
        let mut share = Share::new();
        let steel = |name: &str| BTreeMap::from([(name.to_owned(), json!({"name": "Steel"}))]);
        Rc::make_mut(&mut share.materials).extend(steel("above"));
        let above = Rc::clone(&share.materials);
        Rc::make_mut(&mut share.materials).extend(steel("inside"));
        assert_eq!(share.materials.len(), 2);
        assert_eq!(above.len(), 1);
    }

    #[test]
    fn the_caps_hold_over_all_levels() {
        // One part folder for the outer assembly's sub-assembly, so its cube is over the cap.
        let model = nested();
        let mut share = Share::new();
        share.parts = 1;
        let (dir, manifest) = exported_with(&model, &mut share);
        let out = dir.path().join("out");
        let outer = read(&out.join("assembly.json"));
        assert_eq!(outer["parts"][0]["state"], "handed_over");
        let inner = read(&out.join("parts/part-1/assembly.json"));
        assert_eq!(inner["parts"][0]["state"], "unread");
        assert_eq!(inner["parts"][0]["folder"], Value::Null);
        assert!(inner["parts"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("limited"));
        assert!(!out.join("parts/part-1/parts/part-1").exists());
        assert_eq!(manifest["parts"], json!({"total": 1, "unread": 0}));

        // Three placements in all: the outer two, then one of the inner.
        let mut share = Share::new();
        share.placements = 3;
        let (dir, _) = exported_with(&model, &mut share);
        let out = dir.path().join("out");
        let outer = read(&out.join("assembly.json"));
        assert_eq!(outer["instances"][1]["state"], "placed");
        let inner = read(&out.join("parts/part-1/assembly.json"));
        assert_eq!(inner["instances"][0]["state"], "placed");
        assert_eq!(inner["instances"][1]["state"], "unread");
        assert!(inner["instances"][1]["reason"]
            .as_str()
            .unwrap()
            .contains("limited"));
        assert_eq!(inner["instances"][1]["part"], "part-1");
    }
}
