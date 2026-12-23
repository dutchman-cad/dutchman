//! Couplings as links between the values of two joints.
//!
//! A gear pair, a belt, a rack, or a screw names two parts and says how one moves when the
//! other does. A motion link says it of the joints those parts move on: one joint's value is
//! the other's times a ratio, plus an offset. So a coupling can be linked where each of its
//! parts moves on one joint about, or along, the coupling's axis, and both move against the
//! same thing.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::relations::{dot, minus, on_one_axis, Coupling};
use super::{world_at, Assembly, Joint, Motion};
use crate::placement::{column, compose, Placement3x4};

/// One joint value that follows another: `follower = ratio * driver + offset`, in radians and
/// millimeters.
#[derive(Clone, Debug, PartialEq)]
pub struct MotionLink {
    /// The driving joint in [`Assembly::joints`], and which of its values drives.
    pub driver: (usize, usize),
    /// The joint that follows, and which of its values does.
    pub follower: (usize, usize),
    pub ratio: f64,
    pub offset: f64,
    /// The coupling in [`Assembly::joints`] that makes the link.
    pub coupling: usize,
}

/// The links the couplings of an assembly make, and why each other coupling makes none.
///
/// A joint follows one other at most, and no joint follows itself through others.
pub fn motion_links(assembly: &Assembly) -> (Vec<MotionLink>, Vec<String>) {
    let mut notes = Vec::new();
    let mut links = Vec::new();
    if !assembly
        .joints
        .iter()
        .any(|joint| matches!(joint.motion, Motion::Coupled(_)))
    {
        return (links, notes);
    }
    let bodies = Bodies::of(assembly);
    // What the couplings so far tie together, by joint, so a loop of them is seen.
    let mut tied = Sets::default();
    let mut ties: BTreeMap<usize, Vec<MotionLink>> = BTreeMap::new();
    for (index, joint) in assembly.joints.iter().enumerate() {
        let Motion::Coupled(coupling) = joint.motion else {
            continue;
        };
        let made = if joint.suppressed {
            Err("it is suppressed in the file, and a motion link can't be, so it is left out")
        } else {
            link(assembly, &bodies, (index, joint), coupling)
        };
        let made = made.and_then(|link| {
            if tied.join(&link.driver.0, &link.follower.0) {
                Ok(link)
            } else {
                Err("the joints its parts move on are linked already, so it is left out")
            }
        });
        match made {
            Ok(link) => {
                let back = MotionLink {
                    driver: link.follower,
                    follower: link.driver,
                    ratio: 1.0 / link.ratio,
                    offset: -link.offset / link.ratio,
                    coupling: link.coupling,
                };
                ties.entry(link.driver.0).or_default().push(link);
                ties.entry(back.driver.0).or_default().push(back);
            }
            Err(reason) => notes.push(format!("{}: {reason}", joint.note_label(index))),
        }
    }
    // The joints tied together form a tree. The first of them drives, so each other follows one.
    let mut seen = BTreeSet::new();
    for &start in ties.keys() {
        if !seen.insert(start) {
            continue;
        }
        let mut waiting = VecDeque::from([start]);
        while let Some(driver) = waiting.pop_front() {
            for link in ties.get(&driver).into_iter().flatten() {
                if seen.insert(link.follower.0) {
                    waiting.push_back(link.follower.0);
                    links.push(link.clone());
                }
            }
        }
    }
    (links, notes)
}

/// What a joint lets one of a coupling's parts do.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Turn,
    Slide,
}

/// A joint one of a coupling's parts moves on.
struct Rides {
    joint: usize,
    /// Which of the joint's values it is, and where that value is now.
    value: usize,
    now: f64,
    /// 1 when the value grows as the part moves the positive way about the coupling's axis,
    /// -1 when it shrinks.
    sense: f64,
    /// What the part moves against.
    against: Vec<usize>,
}

fn link(
    assembly: &Assembly,
    bodies: &Bodies,
    (index, joint): (usize, &Joint),
    coupling: Coupling,
) -> Result<MotionLink, &'static str> {
    const NO_JOINT: &str = "each of its parts needs one hinge or slider on the joint's own axis for a motion link, so it is left out; its parts move on their own";
    let axis = |path: &[usize], frame: &Placement3x4| {
        world_at(assembly, path).map(|world| compose(&world, frame))
    };
    let missing = "a part it joins is not placed, so it is left out";
    let first = (&joint.a, axis(&joint.a, &joint.frame_a).ok_or(missing)?);
    let second = (&joint.b, axis(&joint.b, &joint.frame_b).ok_or(missing)?);
    let rides =
        |(path, axis): &(&Vec<usize>, Placement3x4), way| ride(assembly, bodies, path, axis, way);
    // The first of the pair drives: the turning part of a rack or a screw.
    let (driver, follower, ratio) = match coupling {
        Coupling::Gears { radii: [a, b] } | Coupling::Belt { radii: [a, b] } => {
            let (Some(driver), Some(follower)) =
                (rides(&first, Way::Turn), rides(&second, Way::Turn))
            else {
                return Err(NO_JOINT);
            };
            let ratio = if matches!(coupling, Coupling::Gears { .. }) {
                -a / b
            } else {
                a / b
            };
            (driver, follower, ratio)
        }
        Coupling::Rack { .. } | Coupling::Screw { .. } => {
            let ways = [(&first, &second), (&second, &first)].map(|(turning, sliding)| {
                rides(turning, Way::Turn)
                    .zip(rides(sliding, Way::Slide))
                    .map(|(turn, slide)| {
                        // A screw's two axes are one line, which may be drawn from either end.
                        let along = dot(column(&turning.1, 2), column(&sliding.1, 2)).signum();
                        (turn, slide, along)
                    })
            });
            let (turn, slide, along) = match ways {
                [Some(way), None] | [None, Some(way)] => way,
                _ => return Err(NO_JOINT),
            };
            let ratio = match coupling {
                Coupling::Rack { radius } => radius,
                Coupling::Screw { pitch } => -along * pitch / std::f64::consts::TAU,
                Coupling::Gears { .. } | Coupling::Belt { .. } => return Err(NO_JOINT),
            };
            (turn, slide, ratio)
        }
    };
    if driver.against != follower.against {
        return Err("its parts move against different parts, which a motion link can't follow, so it is left out");
    }
    let ratio = ratio * driver.sense * follower.sense;
    if !ratio.is_finite() || ratio.abs() < 1e-12 {
        return Err("its radius or pitch is too small for a motion link, so it is left out");
    }
    Ok(MotionLink {
        driver: (driver.joint, driver.value),
        follower: (follower.joint, follower.value),
        ratio,
        offset: follower.now - ratio * driver.now,
        coupling: index,
    })
}

/// The one joint a part turns or slides on, on this axis; `None` where there is none or
/// several.
fn ride(
    assembly: &Assembly,
    bodies: &Bodies,
    path: &[usize],
    axis: &Placement3x4,
    way: Way,
) -> Option<Rides> {
    let part = bodies.body(path);
    let mut found = None;
    for (index, joint) in assembly.joints.iter().enumerate() {
        if joint.suppressed {
            continue;
        }
        let (value, now) = match (&joint.motion, way) {
            (Motion::Revolute { angle, .. } | Motion::Cylindrical { angle, .. }, Way::Turn) => {
                (0, *angle)
            }
            (Motion::Slider { distance, .. }, Way::Slide) => (0, *distance),
            _ => continue,
        };
        let (a, b) = (bodies.body(&joint.a), bodies.body(&joint.b));
        // The value is the second side's movement against the first.
        let (side, against) = match (a == part, b == part) {
            (false, true) => (1.0, a),
            (true, false) => (-1.0, b),
            _ => continue,
        };
        let own = compose(&world_at(assembly, &joint.a)?, &joint.frame_a);
        let (z, own_z) = (column(axis, 2), column(&own, 2));
        if !on_one_axis(own_z, z, minus(column(axis, 3), column(&own, 3))) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(Rides {
            joint: index,
            value,
            now,
            sense: side * dot(own_z, z).signum(),
            against,
        });
    }
    found
}

/// The parts that move as one: those fixed joints hold together.
struct Bodies {
    sets: Sets<Vec<usize>>,
}

impl Bodies {
    fn of(assembly: &Assembly) -> Self {
        let mut sets = Sets::default();
        for joint in &assembly.joints {
            if !joint.suppressed && joint.motion == Motion::Rigid {
                sets.join(&joint.a, &joint.b);
            }
        }
        Bodies { sets }
    }

    /// The path that stands for the body a part is in.
    fn body(&self, path: &[usize]) -> Vec<usize> {
        self.sets.root(&path.to_vec())
    }
}

/// Things joined into sets.
struct Sets<T>(BTreeMap<T, T>);

impl<T> Default for Sets<T> {
    fn default() -> Self {
        Sets(BTreeMap::new())
    }
}

impl<T: Clone + Ord> Sets<T> {
    /// What stands for the set this is in: itself, when nothing is joined to it.
    fn root(&self, of: &T) -> T {
        let mut at = of;
        while let Some(up) = self.0.get(at) {
            at = up;
        }
        at.clone()
    }

    /// Joins two sets; false when they are one already.
    fn join(&mut self, a: &T, b: &T) -> bool {
        let (a, b) = (self.root(a), self.root(b));
        if a == b {
            return false;
        }
        // The smaller stands for both, so no chain leads back to where it started.
        let (stands, joins) = if a < b { (a, b) } else { (b, a) };
        self.0.insert(joins, stands);
        true
    }
}

#[cfg(test)]
mod tests;
