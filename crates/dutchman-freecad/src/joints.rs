//! The joints of a saved SolidCraft design in the FreeCAD Assembly workbench.
//!
//! Every part is already placed where the design has it. Each joint gets one frame in the
//! design's coordinates, which both of its parts hold in their own coordinates, so solving the
//! assembly has nothing to move. A joint that moves a part anyway is left out by the macro.

use std::collections::BTreeSet;

use dutchman_core::placement::{compose, Placement3x4, IDENTITY};
use dutchman_core::{Error, Report, Severity};
use dutchman_solidcraft::saved::{SavedAssembly, SavedFrame, SavedJoint};
use serde_json::{json, Value};

use crate::{assembly, generate};

/// How far two frames of a joint may be from where its kind puts them, in millimeters.
const TOLERANCE: f64 = 1e-3;
/// The most parts tied to one another by joints and rigid groups.
const MAX_ROWS: usize = 20_000;

/// One container of a part, in the order the macro makes them.
pub(crate) struct Placed {
    /// The occurrence ids from the design down; empty for the design itself.
    pub(crate) path: Vec<u64>,
    pub(crate) transform: Placement3x4,
}

fn left_out(report: &mut Report, why: impl Into<String>) {
    report.push(Severity::Degraded, "joints", why.into());
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [a1 * b2 - a2 * b1, a2 * b0 - a0 * b2, a0 * b1 - a1 * b0]
}

fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let [a0, a1, a2] = a;
    let [b0, b1, b2] = b;
    [a0 - b0, a1 - b1, a2 - b2]
}

fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let length = dot(a, a).sqrt();
    (length.is_finite() && length > 1e-9).then(|| a.map(|v| v / length))
}

/// A frame at `origin` with its z along the unit vector `z`; both parts hold the same one, so
/// any x axis square to z serves.
fn frame(origin: [f64; 3], z: [f64; 3]) -> Option<Placement3x4> {
    let [zx, ..] = z;
    let other = if zx.abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let x = unit(cross(cross(z, other), z))?;
    let y = cross(z, x);
    let [x0, x1, x2] = x;
    let [y0, y1, y2] = y;
    let [z0, z1, z2] = z;
    let [o0, o1, o2] = origin;
    Some([[x0, y0, z0, o0], [x1, y1, z1, o1], [x2, y2, z2, o2]])
}

/// The inverse of a rotation and a translation.
fn inverse(m: &Placement3x4) -> Placement3x4 {
    let [[a, b, c, x], [d, e, f, y], [g, h, i, z]] = *m;
    [
        [a, d, g, -(a * x + d * y + g * z)],
        [b, e, h, -(b * x + e * y + h * z)],
        [c, f, i, -(c * x + f * y + i * z)],
    ]
}

/// The FreeCAD joint for a SolidCraft kind.
fn kind_of(kind: &str) -> Option<&'static str> {
    match kind {
        "rigid" => Some("Fixed"),
        "revolute" => Some("Revolute"),
        "slider" => Some("Slider"),
        "cylindrical" => Some("Cylindrical"),
        "ball" => Some("Ball"),
        _ => None,
    }
}

/// The one frame both sides of a joint hold, when SolidCraft's two frames agree with the
/// joint's kind and values.
fn shared_frame(joint: &SavedJoint) -> Result<Placement3x4, &'static str> {
    let [SavedFrame { origin, z }, second] = joint
        .frames
        .ok_or("SolidCraft did not say where its frames are")?;
    let z = unit(z).ok_or("its frame has no axis")?;
    let other = unit(second.z).ok_or("its frame has no axis")?;
    let between = minus(second.origin, origin);
    let along = dot(between, z);
    let beside = dot(between, between) - along * along;
    let value = |index: usize| joint.values.get(index).copied().unwrap_or(0.0);
    let aligned = dot(cross(z, other), cross(z, other)) < 1e-12;
    let on_axis = beside.abs().sqrt() <= TOLERANCE;
    let at = |want: f64| (along - want).abs() <= TOLERANCE;
    let agrees = match joint.kind.as_str() {
        "rigid" | "revolute" => aligned && on_axis && at(joint.offset),
        "slider" => aligned && on_axis && at(joint.offset + value(0)),
        "cylindrical" => aligned && on_axis && at(joint.offset + value(1)),
        _ => (dot(between, between).sqrt() - joint.offset.abs()).abs() <= TOLERANCE,
    };
    if !agrees {
        return Err("its two frames do not meet where the parts stand");
    }
    frame(second.origin, z).ok_or("its frame has no axis")
}

/// Why the limits of `joint` are not set: FreeCAD applies them only while a part is dragged, so
/// the direction it counts them in could not be shown, and a limit counted the wrong way would
/// go unnoticed. They are named with where the joint stands, to set by hand.
fn limits_left_out(joint: &SavedJoint, report: &mut Report) {
    for (index, limits) in joint.limits.iter().enumerate() {
        let Some((minimum, maximum)) = limits else {
            continue;
        };
        let distance = joint.kind == "slider" || (joint.kind == "cylindrical" && index == 1);
        let unit = if distance { "mm" } else { "degrees" };
        let now = joint.values.get(index).copied().unwrap_or(0.0);
        left_out(
            report,
            format!(
                "the limits of joint {:?} are not carried over: {minimum} to {maximum} {unit}, now at {now}",
                joint.name
            ),
        );
    }
}

/// One carried joint in one place of its component.
struct Carried<'a> {
    joint: &'a SavedJoint,
    kind: &'static str,
    sides: &'a [Vec<u64>; 2],
    shared: Placement3x4,
}

struct Rows<'a> {
    placed: &'a [Placed],
    /// Placements, and after them the empty part that stands for the design itself.
    transforms: Vec<Placement3x4>,
    /// The side that each carried joint moves against the component it sits in.
    moving: Vec<&'a [u64]>,
    /// Which parts are tied rigidly: equal labels move as one.
    ties: Vec<usize>,
    held: BTreeSet<usize>,
    rows: Vec<Value>,
    pairs: Vec<(usize, usize)>,
}

impl<'a> Rows<'a> {
    /// The parts that move as one with the occurrence at `path`: what stands under it, less
    /// what a joint moves inside it. The design itself (the empty path) holds only its own
    /// geometry.
    fn under(&self, path: &[u64]) -> Vec<usize> {
        let inner: Vec<&[u64]> = self
            .moving
            .iter()
            .copied()
            .filter(|side| side.len() > path.len() && side.starts_with(path))
            .collect();
        let mut found: Vec<(bool, usize)> = self
            .placed
            .iter()
            .enumerate()
            .filter(|(_, part)| {
                if path.is_empty() {
                    part.path.is_empty()
                } else {
                    part.path.starts_with(path)
                        && !inner.iter().any(|side| part.path.starts_with(side))
                }
            })
            .map(|(index, part)| (part.path != path, index))
            .collect();
        found.sort_unstable();
        found.into_iter().map(|(_, index)| index).collect()
    }

    /// The part that stands for the design itself when it has no geometry of its own.
    fn origin(&mut self) -> usize {
        let index = self.placed.len();
        if self.transforms.len() == index {
            self.transforms.push(IDENTITY);
            self.ties.push(index);
            self.hold(index);
        }
        index
    }

    fn label(&self, part: usize) -> Option<usize> {
        self.ties.get(part).copied()
    }

    fn tie(&mut self, a: usize, b: usize) {
        if let (Some(keep), Some(drop)) = (self.label(a), self.label(b)) {
            for label in &mut self.ties {
                if *label == drop {
                    *label = keep;
                }
            }
        }
    }

    fn hold(&mut self, part: usize) {
        if let Some(first) = self.held.first().copied() {
            self.tie(first, part);
        }
        self.held.insert(part);
    }

    fn row(&mut self, name: &str, kind: &str, (a, b): (usize, usize), shared: &Placement3x4) {
        let (Some(first), Some(second)) = (self.transforms.get(a), self.transforms.get(b)) else {
            return;
        };
        self.rows.push(json!({
            "name": name, "kind": kind, "a": a, "b": b,
            "frame_a": compose(&inverse(first), shared),
            "frame_b": compose(&inverse(second), shared),
        }));
        self.pairs.push((a, b));
    }

    /// Fixes every one of `parts` to the first, unless rigid joints already tie them.
    fn weld(&mut self, name: &str, parts: &[usize]) {
        let Some((&first, rest)) = parts.split_first() else {
            return;
        };
        for &part in rest {
            if self.label(first) != self.label(part) && self.rows.len() < MAX_ROWS {
                self.row(name, "Fixed", (first, part), &IDENTITY);
                self.tie(first, part);
            }
        }
    }

    /// Grounds one part of every chain of joints that nothing holds, as SolidCraft holds one.
    fn hold_loose_chains(&mut self, report: &mut Report) {
        let mut chain: Vec<usize> = (0..self.transforms.len()).collect();
        for &(a, b) in &self.pairs {
            if let (Some(&keep), Some(&drop)) = (chain.get(a), chain.get(b)) {
                for label in &mut chain {
                    if *label == drop {
                        *label = keep;
                    }
                }
            }
        }
        let mut held: BTreeSet<usize> = self
            .held
            .iter()
            .filter_map(|&part| chain.get(part).copied())
            .collect();
        for &(a, _) in &self.pairs {
            if chain.get(a).is_some_and(|&label| held.insert(label)) {
                self.held.insert(a);
                report.push(
                    Severity::Info,
                    "joints",
                    "one part of a chain of joints that nothing grounds is grounded in FreeCAD",
                );
            }
        }
    }
}

/// Writes the assembly of `design` after its parts, which the macro has collected in
/// `saved_parts` in the order of `placed`.
pub(crate) fn finish(
    design: &str,
    assembly: &SavedAssembly,
    placed: &[Placed],
    script: &mut String,
    report: &mut Report,
) -> Result<(), Error> {
    for why in &assembly.left_out {
        left_out(report, why.as_str());
    }
    let mut carried = Vec::new();
    let mut moving = Vec::new();
    for joint in &assembly.joints {
        let name = &joint.name;
        let Some(kind) = kind_of(&joint.kind) else {
            left_out(
                report,
                format!(
                    "joint {name:?} is left out: {} joints are not supported yet",
                    joint.kind.replace('_', "-")
                ),
            );
            continue;
        };
        if joint.suppressed {
            left_out(
                report,
                format!("joint {name:?} is left out: it is suppressed"),
            );
            continue;
        }
        let shared = match shared_frame(joint) {
            Ok(shared) => shared,
            Err(why) => {
                left_out(report, format!("joint {name:?} is left out: {why}"));
                continue;
            }
        };
        limits_left_out(joint, report);
        if joint.driven {
            left_out(
                report,
                format!("joint {name:?} follows an expression in SolidCraft; FreeCAD keeps where it stands now"),
            );
        }
        // SolidCraft moves the second side, or the first when the second is grounded.
        let [first, second] = &joint.sides;
        let turned = assembly.grounded.contains(second) && !assembly.grounded.contains(first);
        let here = std::iter::once((&joint.sides, shared));
        let there = joint
            .copies
            .iter()
            .map(|copy| (&copy.sides, compose(&copy.transform, &shared)));
        for (sides, shared) in here.chain(there) {
            let [first, second] = sides;
            moving.push(if turned { first } else { second }.as_slice());
            carried.push(Carried {
                joint,
                kind,
                sides,
                shared,
            });
        }
    }
    let mut rows = Rows {
        placed,
        transforms: placed.iter().map(|part| part.transform).collect(),
        moving,
        ties: (0..placed.len()).collect(),
        held: BTreeSet::new(),
        rows: Vec::new(),
        pairs: Vec::new(),
    };
    // What the design grounds, and its own geometry, which never moves.
    for part in rows.under(&[]) {
        rows.hold(part);
    }
    for path in &assembly.grounded {
        for part in rows.under(path) {
            rows.hold(part);
        }
    }
    for one in &carried {
        let name = &one.joint.name;
        let mut ends = Vec::new();
        for side in one.sides {
            let end = match rows.under(side).first() {
                Some(&first) => Some(first),
                None if side.is_empty() => Some(rows.origin()),
                None => None,
            };
            ends.extend(end);
        }
        let [a, b] = ends.as_slice() else {
            left_out(
                report,
                format!("joint {name:?} is left out: it joins a component without a shape here"),
            );
            continue;
        };
        let (a, b) = (*a, *b);
        if rows.label(a) == rows.label(b) {
            left_out(
                report,
                format!("joint {name:?} is left out: both of its sides are already held together"),
            );
            continue;
        }
        rows.row(name, one.kind, (a, b), &one.shared);
        if one.kind == "Fixed" {
            rows.tie(a, b);
        }
    }
    // The parts inside a component move as one, but for what a joint moves in it.
    let inside: BTreeSet<&[u64]> = placed
        .iter()
        .flat_map(|part| (1..=part.path.len()).filter_map(move |depth| part.path.get(..depth)))
        .collect();
    for path in inside {
        let parts = rows.under(path);
        rows.weld("Parts of one component", &parts);
    }
    for group in &assembly.rigid_groups {
        let mut parts = Vec::new();
        for parent in &group.parents {
            parts.extend(
                rows.under(parent)
                    .into_iter()
                    .filter(|&index| placed.get(index).is_some_and(|part| &part.path == parent)),
            );
        }
        for member in &group.members {
            parts.extend(rows.under(member));
        }
        rows.weld(&group.name, &parts);
    }
    if rows.rows.is_empty() {
        return Ok(());
    }
    rows.hold_loose_chains(report);
    if rows.transforms.len() > placed.len() {
        script.push_str("saved_parts.append(container(\"Design origin\", ");
        script.push_str(&generate::data(&json!(IDENTITY))?);
        script.push_str("))\n");
    }
    script.push_str(assembly::PRELUDE);
    script.push_str(PRELUDE);
    script.push_str("finish_saved_assembly(saved_parts, ");
    script.push_str(&generate::quoted(design)?);
    script.push_str(", ");
    script.push_str(&generate::data(
        &json!({"joints": rows.rows, "held": rows.held}),
    )?);
    script.push_str(")\n");
    report.push(
        Severity::Info,
        "joints",
        "FreeCAD Assembly joints are unverified until the macro runs; one that would move a part is left out",
    );
    Ok(())
}

/// Sets the joints up and keeps those that leave every part where it stands. Uses
/// `joint_placement` of the converted-assembly prelude.
const PRELUDE: &str = r#"
# Joints of a saved SolidCraft design.
def saved_joint_probes(part):
    box = None
    try:
        shape = Part.getShape(part)
        if not shape.isNull() and shape.BoundBox.isValid():
            box = shape.BoundBox
    except Exception:
        box = None
    if box is None:
        return [App.Vector(), App.Vector(100, 0, 0), App.Vector(0, 100, 0), App.Vector(0, 0, 100)]
    back = part.Placement.inverse()
    return [back.multVec(App.Vector(x, y, z)) for x in (box.XMin, box.XMax)
            for y in (box.YMin, box.YMax) for z in (box.ZMin, box.ZMax)]

def finish_saved_assembly(parts, label, data):
    if not data['joints']:
        return
    stored = [App.Placement(part.Placement) for part in parts]
    probes = [saved_joint_probes(part) for part in parts]
    created = []

    def restore():
        for part, placement in zip(parts, stored):
            part.Placement = placement

    def remove(objects):
        for obj in reversed(objects):
            doc.removeObject(obj.Name)

    def holds(assembly):
        doc.recompute()
        status = assembly.solve()
        moved = 0.0
        for part, placement, points in zip(parts, stored, probes):
            for point in points:
                moved = max(moved, (part.Placement.multVec(point) - placement.multVec(point)).Length)
        restore()
        doc.recompute()
        return status == 0 and moved <= 1e-3

    try:
        import JointObject
        assembly = doc.addObject('Assembly::AssemblyObject', 'Assembly')
        created.append(assembly)
        assembly.Label = label
        attach(assembly)
        group = assembly.newObject('Assembly::JointGroup', 'JointGroup')
        created.append(group)
        for part in parts:
            assembly.addObject(part)
        for index in data['held']:
            ground = group.newObject('App::FeaturePython', 'GroundedJoint')
            created.append(ground)
            JointObject.GroundedJoint(ground, parts[index])

        def add(row):
            joint = group.newObject('App::FeaturePython', 'Joint')
            JointObject.Joint(joint, JointObject.JointTypes.index(row['kind']))
            joint.Label = row['name']
            joint.Reference1 = (parts[row['a']], [''])
            joint.Reference2 = (parts[row['b']], [''])
            joint.Detach1 = True
            joint.Detach2 = True
            joint.Placement1 = joint_placement(row['frame_a'])
            joint.Placement2 = joint_placement(row['frame_b'])
            return joint

        joints = [add(row) for row in data['joints']]
        if not holds(assembly):
            # Find the joints that do it: add them again one by one.
            remove(joints)
            for row in data['joints']:
                joint = add(row)
                if not holds(assembly):
                    remove([joint])
                    App.Console.PrintWarning('Joint ' + row['name'] + ' is left out: solving it would move a component\n')
        restore()
        doc.recompute()
    except Exception as error:
        remove(created[2:])
        restore()
        for part in parts:
            attach(part)
        remove(created[:2])
        doc.recompute()
        App.Console.PrintWarning('Assembly joints failed; stored placements restored: ' + str(error) + '\n')
"#;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn hinge(kind: &str) -> SavedJoint {
        let at = |z: [f64; 3]| SavedFrame {
            origin: [10.0, 0.0, 5.0],
            z,
        };
        SavedJoint {
            id: 1,
            name: "Hinge".to_owned(),
            kind: kind.to_owned(),
            sides: [vec![2], vec![3]],
            suppressed: false,
            driven: false,
            frames: Some([at([0.0, 0.0, 1.0]), at([0.0, 0.0, -1.0])]),
            offset: 0.0,
            values: vec![30.0],
            limits: vec![Some((-90.0, 90.0))],
            copies: Vec::new(),
        }
    }

    fn placed() -> Vec<Placed> {
        let mut moved = IDENTITY;
        moved[0][3] = 10.0;
        vec![
            Placed {
                path: vec![2],
                transform: IDENTITY,
            },
            Placed {
                path: vec![3],
                transform: moved,
            },
        ]
    }

    fn written(joint: SavedJoint) -> (String, Report) {
        let assembly = SavedAssembly {
            joints: vec![joint],
            grounded: vec![vec![2]],
            ..SavedAssembly::default()
        };
        let mut script = String::new();
        let mut report = Report::default();
        finish("Pair", &assembly, &placed(), &mut script, &mut report).unwrap();
        (script, report)
    }

    #[test]
    fn a_joint_is_one_frame_and_its_limits_are_named() {
        let (script, report) = written(hinge("revolute"));
        assert!(script.contains("finish_saved_assembly(saved_parts, "));
        // The macro has a helper that reads a limit; none is set.
        assert!(!script.contains("AngleMin ="));
        assert!(!script.contains("AngleMax ="));
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("-90 to 90 degrees, now at 30")));
        let shared = shared_frame(&hinge("revolute")).unwrap();
        let local = compose(&inverse(&placed()[1].transform), &shared);
        assert!(local[0][3].abs() < 1e-12);
        assert!((local[2][3] - 5.0).abs() < 1e-12);
    }

    #[test]
    fn a_kind_without_a_freecad_joint_writes_nothing() {
        let (script, _) = written(hinge("pin_slot"));
        assert!(script.is_empty());
    }

    #[test]
    fn frames_that_do_not_meet_are_refused() {
        let mut joint = hinge("revolute");
        joint.offset = 4.0;
        assert!(shared_frame(&joint).is_err());
    }

    #[test]
    fn a_joint_without_frames_is_named_and_left_out() {
        let mut joint = hinge("revolute");
        joint.frames = None;
        let (script, report) = written(joint);
        assert!(script.is_empty());
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("\"Hinge\" is left out")));
    }
}
