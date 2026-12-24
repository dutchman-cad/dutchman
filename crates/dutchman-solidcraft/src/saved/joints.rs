//! The joints, grounded components, and rigid groups of a saved design.
//!
//! The design says which joints there are and what each one joins. Where a joint's two frames
//! lie depends on the geometry they were picked on, so SolidCraft itself resolves them, with
//! the values and limits, through its `joint.list` command (MIT OR Apache-2.0; no code is
//! taken from it).

#[cfg(not(target_family = "wasm"))]
use std::io::Read;
#[cfg(not(target_family = "wasm"))]
use std::path::Path;
#[cfg(not(target_family = "wasm"))]
use std::process::Stdio;
#[cfg(not(target_family = "wasm"))]
use std::time::Duration;

use dutchman_core::placement::{compose, Placement3x4};
#[cfg(not(target_family = "wasm"))]
use dutchman_core::time::Instant;
use serde_json::Value;

use super::components::Components;
use super::{list, text};
#[cfg(not(target_family = "wasm"))]
use crate::verify;

/// The most joints, rigid group members, or grounded components read.
const MAX_JOINTS: usize = 10_000;
#[cfg(not(target_family = "wasm"))]
const MAX_LISTING: u64 = 64 << 20;

/// What holds the components of a design together. An occurrence path lists occurrence ids
/// from the design down; the empty path is the design's own geometry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedAssembly {
    pub joints: Vec<SavedJoint>,
    /// The grounded occurrences.
    pub grounded: Vec<Vec<u64>>,
    pub rigid_groups: Vec<SavedRigidGroup>,
    /// What the design has that no rebuild carries, each named.
    pub left_out: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SavedJoint {
    pub id: u64,
    pub name: String,
    /// SolidCraft's name of the kind, such as `revolute`.
    pub kind: String,
    /// The occurrence paths of the two sides.
    pub sides: [Vec<u64>; 2],
    pub suppressed: bool,
    /// Whether a value, an offset, or an angle of it follows an expression.
    pub driven: bool,
    /// Where SolidCraft puts the two frames; `None` until it has been asked, or when it
    /// cannot find them.
    pub frames: Option<[SavedFrame; 2]>,
    /// The distance from the first frame to the second along the first frame's axis, in
    /// millimeters.
    pub offset: f64,
    /// The values the joint stands at: degrees for an angle, millimeters for a distance.
    pub values: Vec<f64>,
    /// The limits of each value, in the units of the values.
    pub limits: Vec<Option<(f64, f64)>>,
    /// The same joint in every other place of the component that holds both of its sides.
    pub copies: Vec<SavedCopy>,
}

/// A joint inside another place of its component.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedCopy {
    pub sides: [Vec<u64>; 2],
    /// Takes the design coordinates of the joint's frames to those of this place.
    pub transform: Placement3x4,
}

/// A joint's frame in the design's coordinates: its origin and its axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SavedFrame {
    pub origin: [f64; 3],
    pub z: [f64; 3],
}

/// Occurrences held where they are in the component that holds them.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedRigidGroup {
    pub name: String,
    pub members: Vec<Vec<u64>>,
    /// The occurrence of the component each member sits in.
    pub parents: Vec<Vec<u64>>,
}

impl SavedAssembly {
    /// Whether nothing joins any component.
    pub fn is_empty(&self) -> bool {
        self.joints.is_empty() && self.rigid_groups.is_empty()
    }
}

fn number(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

fn name_of(value: &Value) -> String {
    text(value, "name").unwrap_or("unnamed").to_owned()
}

fn side(joint: &Value, key: &str, placed: &Components<'_>) -> Option<Vec<u64>> {
    let origin = joint.get(key)?;
    let inside: Vec<u64> = list(origin, "inside")
        .iter()
        .filter_map(Value::as_u64)
        .collect();
    placed.occurrence_path(number(origin, "occurrence")?, &inside)
}

fn inverse(m: &Placement3x4) -> Placement3x4 {
    let [[a, b, c, x], [d, e, f, y], [g, h, i, z]] = *m;
    [
        [a, d, g, -(a * x + d * y + g * z)],
        [b, e, h, -(b * x + e * y + h * z)],
        [c, f, i, -(c * x + f * y + i * z)],
    ]
}

/// The other places of the component that the occurrence path `owner` ends in: each one's path,
/// and the move there from `owner`. A joint and a rigid group hold in all of them.
fn places(owner: &[u64], placed: &Components<'_>) -> Vec<(Vec<u64>, Placement3x4)> {
    let Some(all) = owner
        .last()
        .and_then(|&id| placed.component_placed(id))
        .and_then(|component| placed.placements(component).ok())
    else {
        return Vec::new();
    };
    let Some(here) = all.iter().find(|place| place.path == owner) else {
        return Vec::new();
    };
    let back = inverse(&here.transform);
    all.iter()
        .filter(|place| place.path != owner)
        .map(|place| (place.path.clone(), compose(&place.transform, &back)))
        .collect()
}

/// `path` as it runs from another place of its first `depth` occurrences.
fn moved_to(place: &[u64], path: &[u64], depth: usize) -> Vec<u64> {
    place
        .iter()
        .chain(path.iter().skip(depth))
        .copied()
        .collect()
}

/// The joint's copies, and whether a side of it reaches from outside into a component that
/// is placed more than once, whose other places do not follow.
fn copies(sides: &[Vec<u64>; 2], placed: &Components<'_>) -> (Vec<SavedCopy>, bool) {
    let [a, b] = sides;
    let mut shared = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    if shared == a.len() && shared == b.len() {
        shared = shared.saturating_sub(1);
    }
    let owner: Vec<u64> = a.iter().take(shared).copied().collect();
    let copies = places(&owner, placed)
        .into_iter()
        .map(|(place, transform)| SavedCopy {
            sides: [moved_to(&place, a, shared), moved_to(&place, b, shared)],
            transform,
        })
        .collect();
    let reaches = sides.iter().any(|side| {
        (shared.saturating_add(1)..side.len()).any(|depth| {
            let inside: Vec<u64> = side.iter().take(depth).copied().collect();
            !places(&inside, placed).is_empty()
        })
    });
    (copies, reaches)
}

fn rigid_group(name: String, members: Vec<Vec<u64>>) -> SavedRigidGroup {
    let mut parents: Vec<Vec<u64>> = Vec::new();
    for member in &members {
        let mut parent = member.clone();
        parent.pop();
        if !parent.is_empty() && !parents.contains(&parent) {
            parents.push(parent);
        }
    }
    SavedRigidGroup {
        name,
        members,
        parents,
    }
}

/// Reads what the design itself says. The frames come from [`joint_frames`].
pub(super) fn read(document: &Value, placed: &Components<'_>) -> SavedAssembly {
    let mut out = SavedAssembly::default();
    for occurrence in list(document, "occurrences").iter().take(MAX_JOINTS) {
        if occurrence.get("grounded").and_then(Value::as_bool) == Some(true) {
            let path = number(occurrence, "id").and_then(|id| placed.occurrence_path(id, &[]));
            out.grounded.extend(path);
        }
    }
    let Some(assembly) = document.get("assembly") else {
        return out;
    };
    let joints = list(assembly, "joints");
    if joints.len() > MAX_JOINTS {
        out.left_out
            .push("more than 10000 joints are not supported yet".to_owned());
        return out;
    }
    for joint in joints {
        let name = name_of(joint);
        let (Some(id), Some(first), Some(second)) = (
            number(joint, "id"),
            side(joint, "a", placed),
            side(joint, "b", placed),
        ) else {
            out.left_out.push(format!(
                "joint {name:?}: what it joins could not be found in the design"
            ));
            continue;
        };
        let driven = joint.get("exprs").is_some_and(|exprs| {
            ["offset", "offset_x", "offset_y", "angle"]
                .iter()
                .any(|key| exprs.get(*key).is_some_and(|value| !value.is_null()))
                || list(exprs, "values").iter().any(|value| !value.is_null())
        });
        let sides = [first, second];
        let (copies, reaches) = copies(&sides, placed);
        if reaches {
            out.left_out.push(format!(
                "joint {name:?} reaches into a component placed more than once; only its first place is joined"
            ));
        }
        out.joints.push(SavedJoint {
            id,
            name,
            kind: text(joint, "kind").unwrap_or("unknown").to_owned(),
            sides,
            suppressed: joint.get("suppressed").and_then(Value::as_bool) == Some(true),
            driven,
            frames: None,
            offset: joint.get("offset").and_then(Value::as_f64).unwrap_or(0.0),
            values: Vec::new(),
            limits: Vec::new(),
            copies,
        });
    }
    for group in list(assembly, "rigid_groups").iter().take(MAX_JOINTS) {
        let members: Vec<Vec<u64>> = list(group, "members")
            .iter()
            .filter_map(Value::as_u64)
            .take(MAX_JOINTS)
            .filter_map(|id| placed.occurrence_path(id, &[]))
            .collect();
        // The group's component: what the first of its members sits in.
        let mut owner = members.iter().min_by_key(|path| path.len()).cloned();
        if let Some(owner) = &mut owner {
            owner.pop();
        }
        let owner = owner.unwrap_or_default();
        let name = name_of(group);
        for (place, _) in places(&owner, placed) {
            let there = members
                .iter()
                .map(|path| moved_to(&place, path, owner.len()))
                .collect();
            out.rigid_groups.push(rigid_group(name.clone(), there));
        }
        out.rigid_groups.push(rigid_group(name, members));
    }
    let joint_name = |id: Option<u64>| {
        out.joints
            .iter()
            .find(|joint| Some(joint.id) == id)
            .map_or("unnamed", |joint| joint.name.as_str())
            .to_owned()
    };
    let mut left_out: Vec<String> = list(assembly, "links")
        .iter()
        .take(MAX_JOINTS)
        .map(|link| {
            format!(
                "the motion link from joint {:?} to joint {:?} is not carried over",
                joint_name(number(link, "a")),
                joint_name(number(link, "b"))
            )
        })
        .collect();
    for (key, what) in [("contact_sets", "contact set"), ("studies", "motion study")] {
        left_out.extend(
            list(assembly, key)
                .iter()
                .take(MAX_JOINTS)
                .map(|item| format!("the {what} {:?} is not carried over", name_of(item))),
        );
    }
    if assembly.get("contact_all").and_then(Value::as_bool) == Some(true) {
        left_out.push("contact between all components is not carried over".to_owned());
    }
    out.left_out.extend(left_out);
    out
}

#[cfg(not(target_family = "wasm"))]
fn triple(value: Option<&Value>) -> Option<[f64; 3]> {
    let value = value?;
    let at = |index: usize| value.get(index)?.as_f64().filter(|v| v.is_finite());
    Some([at(0)?, at(1)?, at(2)?])
}

/// Fills in the frames, values, and limits from what `joint.list` answered.
#[cfg(not(target_family = "wasm"))]
fn listed(assembly: &mut SavedAssembly, listing: &Value) {
    for row in list(listing, "joints") {
        let Some(joint) = number(row, "id")
            .and_then(|id| assembly.joints.iter_mut().find(|joint| joint.id == id))
        else {
            continue;
        };
        let frame = |key: &str| {
            let frame = row.get(key)?;
            Some(SavedFrame {
                origin: triple(frame.get("origin"))?,
                z: triple(frame.get("z"))?,
            })
        };
        joint.frames = frame("frame_a")
            .zip(frame("frame_b"))
            .map(|(first, second)| [first, second]);
        joint.values = list(row, "values")
            .iter()
            .map(|value| value.get("value").and_then(Value::as_f64).unwrap_or(0.0))
            .collect();
        joint.limits = list(row, "values")
            .iter()
            .map(|value| {
                let limits = value.get("limits")?;
                Some((limits.get(0)?.as_f64()?, limits.get(1)?.as_f64()?))
            })
            .collect();
    }
}

/// Asks the SolidCraft CLI at `cli` where the joints of `design` stand.
#[cfg(not(target_family = "wasm"))]
pub fn joint_frames(
    cli: &Path,
    design: &[u8],
    timeout: Duration,
    assembly: &mut SavedAssembly,
) -> Result<(), String> {
    if design.len() > super::container::MAX_FILE {
        return Err("designs over 256 MiB are not supported yet".to_owned());
    }
    let dir = verify::scratch_folder(cli).map_err(|err| format!("no scratch folder: {err}"))?;
    let input = dir
        .path()
        .join(format!("design.{}", verify::evaluator_extension(design)));
    let output = dir.path().join("joints.json");
    std::fs::write(&input, design).map_err(|err| format!("cannot stage the design: {err}"))?;
    let answer = std::fs::File::create(&output)
        .map_err(|err| format!("cannot make room for the joints: {err}"))?;
    let mut child = verify::spawn(cli, "list the joints", |command| {
        command
            .arg("exec")
            .arg("--in")
            .arg(&input)
            .arg("joint.list")
            .stdin(Stdio::null())
            .stdout(
                answer
                    .try_clone()
                    .map_or_else(|_| Stdio::null(), Stdio::from),
            )
            .stderr(Stdio::null());
    })
    .map_err(|err| verify::launch_failure(cli, err))?;
    let status = verify::wait(&mut child, cli, Instant::now().checked_add(timeout))?;
    if !status.success() {
        return Err(format!("solidcraft-cli exited with {status}"));
    }
    let mut answer = String::new();
    std::fs::File::open(&output)
        .map_err(|err| format!("solidcraft-cli listed no joints: {err}"))?
        .take(MAX_LISTING + 1)
        .read_to_string(&mut answer)
        .map_err(|err| format!("the joints could not be read: {err}"))?;
    if answer.len() as u64 > MAX_LISTING {
        return Err("a list of joints over 64 MiB is not supported yet".to_owned());
    }
    let listing: Value = serde_json::from_str(&answer)
        .map_err(|err| format!("the joints could not be read: {err}"))?;
    listed(assembly, &listing);
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use serde_json::json;

    use super::*;

    fn design() -> Value {
        json!({
            "components": [{"id": 2, "parent": 0}, {"id": 4, "parent": 2}],
            "occurrences": [
                {"id": 3, "component": 2, "grounded": true},
                {"id": 5, "component": 4, "parent": 2}],
            "assembly": {
                "joints": [{"id": 9, "name": "Hinge", "kind": "revolute",
                    "a": {"occurrence": 0}, "b": {"occurrence": 5},
                    "exprs": {"limits": [["0 deg", null]]}}],
                "rigid_groups": [{"id": 10, "name": "Held", "component": 2, "members": [5]}],
                "links": [{"a": 9, "b": 9}],
                "contact_sets": [{"name": "Stop"}]}})
    }

    #[test]
    fn joints_name_their_sides_by_occurrence_path() {
        let document = design();
        let placed = Components::of(&document, Default::default());
        let mut assembly = read(&document, &placed);
        let joint = &assembly.joints[0];
        assert_eq!(joint.sides, [vec![], vec![3, 5]]);
        assert!(!joint.driven);
        assert_eq!(assembly.grounded, [vec![3]]);
        assert_eq!(assembly.rigid_groups[0].parents, [vec![3]]);
        assert_eq!(assembly.left_out.len(), 2);
        listed(
            &mut assembly,
            &json!({"joints": [{"id": 9,
                "frame_a": {"origin": [0, 0, 1], "z": [0, 0, 1]},
                "frame_b": {"origin": [0, 0, 1], "z": [0, 0, -1]},
                "values": [{"value": 10, "limits": [-90, 90]}]}]}),
        );
        let joint = &assembly.joints[0];
        assert_eq!(joint.values, [10.0]);
        assert_eq!(joint.limits, [Some((-90.0, 90.0))]);
        assert_eq!(joint.frames.unwrap()[1].z, [0.0, 0.0, -1.0]);
    }

    #[test]
    fn a_joint_inside_a_component_holds_in_every_place_of_it() {
        let document = json!({
            "components": [{"id": 2, "parent": 0}, {"id": 4, "parent": 2}],
            "occurrences": [
                {"id": 3, "component": 2},
                {"id": 5, "component": 4, "parent": 2},
                {"id": 7, "component": 4, "parent": 2},
                {"id": 8, "component": 2, "transform":
                    [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [100, 0, 0, 1]]}]});
        let placed = Components::of(&document, Default::default());
        let (found, reaches) = copies(&[vec![3, 5], vec![3, 7]], &placed);
        assert!(!reaches);
        assert_eq!(found[0].sides, [vec![8, 5], vec![8, 7]]);
        assert_eq!(found[0].transform[0][3], 100.0);
        let (found, reaches) = copies(&[vec![], vec![3, 7]], &placed);
        assert!(found.is_empty() && reaches);
    }
}
