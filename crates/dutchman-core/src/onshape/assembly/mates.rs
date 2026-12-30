//! The mates of an Onshape assembly as joints between its placed parts.
//!
//! Onshape stores each mate solved: its two connector frames in their own parts, and the parts
//! where the mate holds them. So a joint is measured from the saved positions, and nothing
//! moves. The limits CADIR states count from where the connector frames meet, as the joint's
//! own value does: the second connector in the first one's frame.
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_ir::design::construction::{kinds, Construction, FrameAxis, InputReference};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{
    Alignment, AxisLimits, Bounds, JointConnector, JointKind, JointMotion,
};
use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};
use cadmpeg_ir::CadIr;
use serde::Serialize;
use serde_json::Value;

use crate::assembly::products::source_occurrence_id;
use crate::assembly::{as_built, Joint, JointNote, Motion, FACING, WHOLE_COPY};
use crate::placement::{compose, inverse, Placement3x4, IDENTITY};

/// How far outside its limits a saved position may lie by rounding: the solver's own noise.
const ANGLE_SLACK: f64 = 1e-6;
const LENGTH_SLACK: f64 = 1e-3;

/// Where an occurrence is placed in the assembly.
#[derive(Clone, Debug, Default)]
pub(crate) struct Site {
    /// The placement indices that lead to it, as [`Joint::a`], through the first of the equal
    /// copies of a sub-assembly that holds it.
    pub path: Vec<usize>,
    /// The placement indices that lead to it through its own copy.
    pub own: Vec<usize>,
    /// Its placement in the assembly's coordinates.
    pub world: Placement3x4,
    /// The occurrences around it, as the file names them, outermost first.
    pub above: Vec<String>,
    /// The copy that holds it, when it is one of several equal copies of a sub-assembly: how many
    /// of the indices in `own` lead to it, and its placement.
    pub copy: Option<(usize, Placement3x4)>,
}

/// Where each placed occurrence is, by its id; `None` for one placed more than once whose
/// places aren't told apart.
pub(crate) type Sites = BTreeMap<String, Option<Site>>;

/// The places of each occurrence, by the id the file gives it: a part of a sub-assembly has one
/// in every copy of the sub-assembly.
type Places<'a> = BTreeMap<String, Vec<Option<&'a Site>>>;

fn places(sites: &Sites) -> Places<'_> {
    let mut places = Places::new();
    for (id, site) in sites {
        places
            .entry(source_occurrence_id(id).into_owned())
            .or_default()
            .push(site.as_ref());
    }
    places
}

const PLACED_TWICE: &str = "a part it joins is placed more than once";
const NOT_THERE: &str = "a part it joins is missing";
const IN_ONE_COPY: &str = "it joins parts inside one copy of a sub-assembly placed more than once";

/// The joints of an assembly, and what the report says about them.
#[derive(Debug, Default)]
pub(crate) struct Mates {
    pub joints: Vec<Joint>,
    pub notes: Vec<JointNote>,
    /// How many mates the assembly states.
    pub total: usize,
    /// How many of them became no joint.
    pub left_out: usize,
}

impl Mates {
    /// Says in the report how many mates became no joint; the joint notes name each one.
    pub(crate) fn report_left_out(&self, report: &mut crate::Report) {
        if self.left_out > 0 {
            report.push_coded(
                crate::Severity::Degraded,
                "Onshape mates",
                "onshape/assembly.mates-not-supported",
                format!(
                    "{} of {} assembly mates are not converted; their parts keep their saved positions",
                    self.left_out, self.total
                ),
            );
        }
    }
}

/// Reads a dimension's number: a literal, or the value of the parameter it binds.
type Numbers<'a> = &'a dyn Fn(&Value) -> Result<f64, String>;

/// Every mate of `ir` as a joint where its parts are saved, with a note for each that is left
/// out or loses something. `roots` are the root assemblies' definitions.
pub(crate) fn read(ir: &CadIr, roots: &[&str], sites: &Sites) -> Mates {
    let mut out = Mates::default();
    let mates: Vec<&Feature> = ir
        .design
        .features
        .iter()
        .filter(|feature| matches!(feature.definition.operation, FeatureOperation::Joint(_)))
        .collect();
    out.total = mates.len();
    if mates.is_empty() {
        return out;
    }
    let places = places(sites);
    // Without the design's records only a bound limit is unreadable, and it says so.
    let design = serde_json::to_value(&ir.design).unwrap_or(Value::Null);
    crate::design_history::with_numbers(&design, |number| {
        for (index, feature) in mates.into_iter().enumerate() {
            let mut note = |text: &str| {
                out.notes.push(JointNote {
                    text: format!("joint {}: {text}", index + 1),
                    // No kind: every writer reports the note, as no writer reads these mates again.
                    family: None,
                });
            };
            let left = |reason: &str| format!("{reason}; its parts stay at their saved positions");
            match joint(feature, roots, &places, number) {
                Ok(copies) => {
                    let several = copies.len() > 1;
                    let mut said = BTreeSet::new();
                    let mut written = false;
                    for copy in copies {
                        let notes = match copy {
                            Ok((joint, notes)) => {
                                out.joints.push(joint);
                                written = true;
                                notes
                            }
                            Err(reason) if several => {
                                vec![left(&format!("in a copy of its sub-assembly, {reason}"))]
                            }
                            Err(reason) => vec![left(&reason)],
                        };
                        // What holds for every copy is said once.
                        for text in notes {
                            if !said.contains(&text) {
                                note(&text);
                                said.insert(text);
                            }
                        }
                    }
                    if !written {
                        out.left_out += 1;
                    }
                }
                Err(reason) => {
                    note(&left(&reason));
                    out.left_out += 1;
                }
            }
        }
    });
    if !out.joints.is_empty() {
        fixed_parts(ir, roots, sites, &mut out);
    }
    out
}

/// Holds each part or sub-assembly the root assembly fixes to the design, so its joints move
/// the other parts. One fixed inside a sub-assembly is fixed only to that sub-assembly, which may
/// itself move.
fn fixed_parts(ir: &CadIr, roots: &[&str], sites: &Sites, out: &mut Mates) {
    let mut unheld = 0_usize;
    for id in ir
        .design
        .scopes
        .iter()
        .flat_map(|scope| &scope.occurrences)
        .filter(|(_, state)| state.grounded == Some(true))
        .map(|(id, _)| id)
    {
        let direct = ir.model.product_definitions.iter().any(|product| {
            roots.contains(&product.id.as_str()) && product.occurrences.contains(id)
        });
        let site = sites.get(id.as_str()).and_then(Option::as_ref);
        match site.filter(|_| direct) {
            Some(site) => out.joints.push(Joint {
                as_built_group: false,
                a: Vec::new(),
                b: site.path.clone(),
                frame_a: site.world,
                frame_b: FACING,
                suppressed: false,
                conflicting: false,
                motion: Motion::Rigid,
                flip: false,
            }),
            None => unheld += 1,
        }
    }
    if unheld > 0 {
        out.notes.push(JointNote {
            text: format!(
                "fixed instances not held in place: {unheld}; each is inside a sub-assembly or \
                 was left out of the assembly"
            ),
            family: None,
        });
    }
}

/// A joint, and what it loses of its mate.
type Read = (Joint, Vec<String>);

/// One mate as a joint, or a sub-assembly's own as one in each copy that differs from the others.
fn joint(
    feature: &Feature,
    roots: &[&str],
    places: &Places<'_>,
    number: Numbers<'_>,
) -> Result<Vec<Result<Read, String>>, String> {
    let FeatureOperation::Joint(source) = &feature.definition.operation else {
        return Err("it is not a joint".to_owned());
    };
    let JointKind::Motion {
        motion,
        axes,
        offset,
        limits,
        drives,
    } = &source.kind
    else {
        return Err("this kind of mate is not converted yet".to_owned());
    };
    let unsupported = |kind: &str| Err(format!("{kind} joints are not converted yet"));
    let motion = match motion {
        JointMotion::Rigid => Motion::Rigid,
        JointMotion::Revolute { axis: FrameAxis::Z } => Motion::Revolute {
            angle: 0.0,
            limits: None,
        },
        JointMotion::Slider { axis: FrameAxis::Z } => Motion::Slider {
            distance: 0.0,
            limits: None,
        },
        JointMotion::Revolute { .. } | JointMotion::Slider { .. } => {
            return Err("its motion axis is not supported yet".to_owned())
        }
        JointMotion::Cylindrical { .. } => return unsupported("cylindrical"),
        JointMotion::Planar { .. } => return unsupported("planar"),
        JointMotion::Ball => return unsupported("ball"),
        JointMotion::PinSlot { .. } => return unsupported("pin-slot"),
        JointMotion::Native(_) => return unsupported("unknown"),
    };
    let displaced = [&offset.x, &offset.y, &offset.z]
        .into_iter()
        .any(Option::is_some)
        || offset.angle.is_some();
    if axes.is_some() || displaced || !drives.is_empty() {
        return Err("its separate axes, offset, or drives are not supported yet".to_owned());
    }
    let flip = match source.alignment {
        Some(Alignment::Aligned) => true,
        Some(Alignment::Opposed) => false,
        _ => return Err("the file does not say which way its connectors face".to_owned()),
    };
    let suppressed = match feature.suppressed {
        None => false,
        Some(Dimension::Literal(suppressed)) => suppressed,
        Some(_) => return Err("its suppression depends on a parameter".to_owned()),
    };
    let in_root = feature
        .component
        .as_ref()
        .is_none_or(|owner| roots.contains(&owner.as_str()));
    let [first, second] = &source.connectors;
    let [first, second] = [connector(first)?, connector(second)?];
    let (sides, missing) = if in_root {
        (vec![root_sides(&first, &second, places)?], false)
    } else {
        own_sides(&first, &second, places)?
    };
    let mut read: Vec<Result<Read, String>> = sides
        .into_iter()
        .map(|sides| {
            let joint = Joint {
                as_built_group: false,
                a: sides.a.0,
                b: sides.b.0,
                frame_a: sides.a.2,
                frame_b: sides.b.2,
                suppressed,
                conflicting: false,
                motion: motion.clone(),
                flip,
            };
            let (joint, mut notes) = as_saved(
                joint,
                (&sides.a.1, &sides.b.1),
                feature.unstated.is_some(),
                limits,
                number,
            )?;
            if sides.whole_copy {
                notes.push(WHOLE_COPY.to_owned());
            }
            Ok((joint, notes))
        })
        .collect();
    if missing {
        read.push(Err(NOT_THERE.to_owned()));
    }
    Ok(read)
}

/// `joint` where its parts, placed at `a_at` and `b_at`, are saved, and what it loses. `unread`
/// is whether part of what the mate states can't be read.
fn as_saved(
    mut joint: Joint,
    (a_at, b_at): (&Placement3x4, &Placement3x4),
    unread: bool,
    limits: &[AxisLimits],
    number: Numbers<'_>,
) -> Result<Read, String> {
    if joint.a == joint.b {
        return Err("it joins a part to itself".to_owned());
    }
    let mut notes = Vec::new();
    match as_built(a_at, b_at, &joint) {
        Some((motion, _, _)) => joint.motion = motion,
        // A fastened mate holds its parts wherever an offset puts them.
        None if joint.motion == Motion::Rigid && unread => notes.push(
            "part of what it states can't be read yet; it holds its parts where they are saved"
                .to_owned(),
        ),
        None => return Err("its parts are not saved where it would hold them".to_owned()),
    }
    if joint.motion != Motion::Rigid {
        if unread {
            // An offset that can't be read could move the zero the limits count from.
            notes.push(
                "it is written, but its limits or offset can't be read yet, so it can move \
                 further than in the original"
                    .to_owned(),
            );
        } else if let Err(reason) = limit(&mut joint.motion, limits, number) {
            notes.push(reason);
        }
    }
    // Taken from where the first frame meets it, so the parts stay exactly where they are.
    let world = compose(a_at, &joint.frame_a);
    joint.frame_b = compose(&inverse(b_at), &compose(&world, &joint.meeting()));
    Ok((joint, notes))
}

/// Gives `motion` the limits its mate states, or says why it is written without them. An angle
/// is taken in the turn its limits hold it in, as a position says nothing about whole turns.
fn limit(motion: &mut Motion, stated: &[AxisLimits], number: Numbers<'_>) -> Result<(), String> {
    let turns = matches!(motion, Motion::Revolute { .. });
    let mut range = None;
    let mut rests = false;
    for limits in stated {
        let (bounds, rest) = match limits {
            AxisLimits::Rotation {
                axis: FrameAxis::Z,
                limits,
                rest,
            } if turns => (limits.as_ref().map(|b| bounds(b, number)), rest.is_some()),
            AxisLimits::Translation {
                axis: FrameAxis::Z,
                limits,
                rest,
            } if !turns => (limits.as_ref().map(|b| bounds(b, number)), rest.is_some()),
            _ => {
                return Err("its limits are left out: they are not on the axis it moves on".into())
            }
        };
        rests |= rest;
        if let Some(bounds) = bounds {
            if range.replace(bounds?).is_some() {
                return Err("its limits are left out: the file states them twice".to_owned());
            }
        }
    }
    let result = match range {
        None => Ok(()),
        Some((Some(min), Some(max))) if min > max => {
            Err("its limits are left out: the smallest is above the largest".to_owned())
        }
        Some((Some(min), Some(max))) => within(motion, min, max),
        Some(_) => Err("its limit on one side only is left out".to_owned()),
    };
    match (result, rests) {
        (Ok(()), true) => Err("its rest position is not carried over".to_owned()),
        (result, _) => result,
    }
}

/// Sets the limits of `motion` when its value lies in them.
fn within(motion: &mut Motion, min: f64, max: f64) -> Result<(), String> {
    match motion {
        Motion::Rigid => {}
        Motion::Slider { distance, limits } => {
            if *distance < min - LENGTH_SLACK || *distance > max + LENGTH_SLACK {
                return Err("its limits are left out: its position lies outside them".to_owned());
            }
            *distance = distance.clamp(min, max);
            *limits = Some((min, max));
        }
        Motion::Revolute { angle, limits } => {
            let first = ((min - ANGLE_SLACK - *angle) / TAU).ceil();
            let last = ((max + ANGLE_SLACK - *angle) / TAU).floor();
            if first > last {
                return Err("its limits are left out: its angle lies outside them".to_owned());
            }
            if first < last {
                return Err(
                    "its limits are left out: they span a full turn or more, and the file does \
                     not say which turn it is in"
                        .to_owned(),
                );
            }
            *angle = (*angle + first * TAU).clamp(min, max);
            *limits = Some((min, max));
        }
    }
    Ok(())
}

/// The two bounds of a range, each when stated.
fn bounds<Q: Serialize>(
    bounds: &Bounds<Q>,
    number: Numbers<'_>,
) -> Result<(Option<f64>, Option<f64>), String> {
    let read = |dimension: &Option<Dimension<Q>>| {
        dimension
            .as_ref()
            .map(|dimension| {
                serde_json::to_value(dimension)
                    .map_err(|error| error.to_string())
                    .and_then(|value| number(&value))
                    .ok()
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| "its limits are left out: their value can't be read".to_owned())
            })
            .transpose()
    };
    Ok((read(&bounds.min)?, read(&bounds.max)?))
}

/// The part a connector is on, its placement, and the connector's frame in it.
type Side = (Vec<usize>, Placement3x4, Placement3x4);

/// Both sides of a joint.
struct Sides {
    a: Side,
    b: Side,
    /// Whether a side is the copy of a sub-assembly that holds the part, not the part itself.
    whole_copy: bool,
}

/// A mate's connector: the occurrences that lead to its part, as the file names them, and its
/// frame in that part. No occurrences lead to the origin of the assembly that states the mate.
struct Connector<'a> {
    path: Vec<&'a str>,
    frame: Placement3x4,
}

impl Connector<'_> {
    /// The places its part has. The path counts where there are several: it starts at the design
    /// for a mate of the root assembly, and at the sub-assembly for one of its own.
    fn sites<'s>(&self, in_root: bool, places: &Places<'s>) -> Result<Vec<&'s Site>, String> {
        let (id, above) = self.path.split_last().ok_or(PLACED_TWICE)?;
        let found = places.get(*id).ok_or("a part it joins is not placed")?;
        if let [one] = found.as_slice() {
            return Ok(vec![one.ok_or(PLACED_TWICE)?]);
        }
        let mut sites = Vec::new();
        for site in found {
            let site = site.ok_or(PLACED_TWICE)?;
            let fits = site.above.len() >= above.len()
                && (!in_root || site.above.len() == above.len())
                && site
                    .above
                    .iter()
                    .rev()
                    .zip(above.iter().rev())
                    .all(|(a, b)| a == b);
            if fits {
                sites.push(site);
            }
        }
        if sites.is_empty() {
            return Err(PLACED_TWICE.to_owned());
        }
        Ok(sites)
    }

    /// The occurrences around the assembly that states the mate, for its part at `site`.
    fn holder<'s>(&self, site: &'s Site) -> &'s [String] {
        let depth = (site.above.len() + 1).saturating_sub(self.path.len());
        site.above.get(..depth).unwrap_or_default()
    }
}

/// The sides of a mate of the root assembly. It names one place for each part. Equal copies of a
/// sub-assembly are written as one component, so a part in one of them can't be held by itself:
/// the joint holds the copy, which the part is fixed in.
fn root_sides(
    first: &Connector<'_>,
    second: &Connector<'_>,
    places: &Places<'_>,
) -> Result<Sides, String> {
    let one = |connector: &Connector<'_>| -> Result<Option<Site>, String> {
        if connector.path.is_empty() {
            return Ok(None);
        }
        match connector.sites(true, places)?.as_slice() {
            [site] => Ok(Some((*site).clone())),
            _ => Err(PLACED_TWICE.to_owned()),
        }
    };
    let (a, b) = (one(first)?, one(second)?);
    if let (Some(a), Some(b)) = (&a, &b) {
        let holds = |part: &Site, other: &Site| {
            part.copy
                .is_some_and(|(depth, _)| part.own.get(..depth) == other.own.get(..depth))
        };
        if holds(a, b) || holds(b, a) {
            return Err(IN_ONE_COPY.to_owned());
        }
    }
    let whole_copy = [&a, &b]
        .into_iter()
        .flatten()
        .any(|site| site.copy.is_some());
    let side = |site: Option<Site>, frame: Placement3x4| match site {
        None => (Vec::new(), IDENTITY, frame),
        Some(site) => match site.copy {
            None => (site.path, site.world, frame),
            Some((depth, copy)) => {
                let path = site.own.into_iter().take(depth).collect();
                let part = compose(&inverse(&copy), &site.world);
                (path, copy, compose(&part, &frame))
            }
        },
    };
    Ok(Sides {
        a: side(a, first.frame),
        b: side(b, second.frame),
        whole_copy,
    })
}

/// The sides of a sub-assembly's own mate, in each copy of the sub-assembly. Equal copies are
/// written as one component, so they have one joint. Also whether a copy holds only one of the
/// two parts, and so can't have the joint.
fn own_sides(
    first: &Connector<'_>,
    second: &Connector<'_>,
    places: &Places<'_>,
) -> Result<(Vec<Sides>, bool), String> {
    if first.path.is_empty() || second.path.is_empty() {
        return Err("it joins a part to its sub-assembly's own origin".to_owned());
    }
    let (a, b) = (first.sites(false, places)?, second.sites(false, places)?);
    let pairs: Vec<(&Site, &Site)> = match (a.as_slice(), b.as_slice()) {
        ([a], [b]) => vec![(*a, *b)],
        _ => {
            let held: BTreeMap<&[String], &Site> =
                b.iter().map(|site| (second.holder(site), *site)).collect();
            a.iter()
                .filter_map(|site| Some((*site, *held.get(first.holder(site))?)))
                .collect()
        }
    };
    if pairs.is_empty() {
        return Err(PLACED_TWICE.to_owned());
    }
    let missing = pairs.len() < a.len().max(b.len());
    let mut written = BTreeSet::new();
    let sides = pairs
        .into_iter()
        .filter(|(a, b)| written.insert((a.path.clone(), b.path.clone())))
        .map(|(a, b)| Sides {
            a: (a.path.clone(), a.world, first.frame),
            b: (b.path.clone(), b.world, second.frame),
            whole_copy: false,
        })
        .collect();
    Ok((sides, missing))
}

/// The part a connector is on, and its frame in it.
fn connector(connector: &JointConnector) -> Result<Connector<'_>, String> {
    let JointConnector::Frame(frame) = connector else {
        return Err("its connector is not a frame".to_owned());
    };
    let value = frame
        .resolved
        .as_ref()
        .ok_or("its connector's position is not stated")?;
    let origin = value.origin.get();
    let [x, y, z] = [&value.x_axis, &value.y_axis, &value.z_axis].map(|axis| axis.as_raw());
    let local = [
        [x.x, y.x, z.x, origin.x],
        [x.y, y.y, z.y, origin.y],
        [x.z, y.z, z.z, origin.z],
    ];
    Ok(Connector {
        path: occurrences(frame)?,
        frame: local,
    })
}

/// The occurrences that lead to the part a connector is on, outermost first; none for the assembly
/// itself.
fn occurrences(frame: &Construction<kinds::Frame>) -> Result<Vec<&str>, String> {
    let unread = "the part its connector is on can't be read";
    let [input] = frame.inputs.as_slice() else {
        return Err(unread.to_owned());
    };
    let Some(InputReference::Picks(selection)) = &input.reference else {
        return Err(unread.to_owned());
    };
    let Picks::Named(picks) = &selection.picks else {
        return Err(unread.to_owned());
    };
    let [pick] = picks.as_slice() else {
        return Err(unread.to_owned());
    };
    let path = match &pick.context {
        None => return Ok(Vec::new()),
        Some(PickContext::Occurrence(path)) => path,
        Some(_) => return Err("it joins a part of another design".to_owned()),
    };
    if let Some(StepRef::Native(_)) = path.0.last().map(|step| &step.occurrence) {
        return Err("it joins a part of another design".to_owned());
    }
    Ok(path
        .0
        .iter()
        .map(|step| match &step.occurrence {
            StepRef::Occurrence(id) => id.as_str(),
            // No occurrence has this name, so the step can't tell two places apart.
            StepRef::Native(_) => "",
        })
        .collect())
}

#[cfg(test)]
mod tests;
