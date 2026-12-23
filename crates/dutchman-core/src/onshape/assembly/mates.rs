//! The mates of an Onshape assembly as joints between its placed parts.
//!
//! Onshape stores each mate solved: its two connector frames in their own parts, and the parts
//! where the mate holds them. So a joint is measured from the saved positions, and nothing
//! moves. The limits CADIR states count from where the connector frames meet, as the joint's
//! own value does: the second connector in the first one's frame.
use std::collections::BTreeMap;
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

use crate::assembly::{as_built, Joint, JointNote, Motion, FACING};
use crate::placement::{compose, inverse, Placement3x4, IDENTITY};

pub(crate) mod handover;

/// How far outside its limits a saved position may lie by rounding: the solver's own noise.
const ANGLE_SLACK: f64 = 1e-6;
const LENGTH_SLACK: f64 = 1e-3;

/// Where an occurrence is placed in the assembly.
#[derive(Clone, Debug)]
pub(crate) struct Site {
    /// The placement indices that lead to it, as [`Joint::a`].
    pub path: Vec<usize>,
    /// Its placement in the assembly's coordinates.
    pub world: Placement3x4,
}

/// Where each placed occurrence is, by its id; `None` for one placed more than once.
pub(crate) type Sites = BTreeMap<String, Option<Site>>;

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

/// The design's records, to read a mate's bound numbers from. Nothing when it has no mates.
pub(crate) fn records(ir: &CadIr) -> Value {
    let mated = ir
        .design
        .features
        .iter()
        .any(|feature| matches!(feature.definition.operation, FeatureOperation::Joint(_)));
    if !mated {
        return Value::Null;
    }
    // Without the design's records only a bound limit is unreadable, and it says so.
    serde_json::to_value(&ir.design).unwrap_or(Value::Null)
}

/// Every mate of `ir` as a joint where its parts are saved, with a note for each that is left
/// out or loses something. `design` holds its [`records`], and `roots` are the root assemblies'
/// definitions.
pub(crate) fn read(ir: &CadIr, design: &Value, roots: &[&str], sites: &Sites) -> Mates {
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
    crate::design_history::with_numbers(design, |number| {
        for (index, feature) in mates.into_iter().enumerate() {
            let mut note = |text: &str| {
                out.notes.push(JointNote {
                    text: format!("joint {}: {text}", index + 1),
                    // No kind: every writer reports the note, as no writer reads these mates again.
                    family: None,
                });
            };
            match joint(feature, roots, sites, number) {
                Ok((joint, notes)) => {
                    notes.iter().for_each(|text| note(text));
                    out.joints.push(joint);
                }
                Err(reason) => {
                    note(&format!(
                        "{reason}; its parts stay at their saved positions"
                    ));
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

/// One mate as a joint, and what it loses.
fn joint(
    feature: &Feature,
    roots: &[&str],
    sites: &Sites,
    number: Numbers<'_>,
) -> Result<(Joint, Vec<String>), String> {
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
    let (a, a_at, frame_a) = side(first, in_root, sites)?;
    let (b, b_at, frame_b) = side(second, in_root, sites)?;
    if a == b {
        return Err("it joins a part to itself".to_owned());
    }
    let mut joint = Joint {
        as_built_group: false,
        a,
        b,
        frame_a,
        frame_b,
        suppressed,
        conflicting: false,
        motion,
        flip,
    };
    let mut notes = Vec::new();
    let unread = feature.unstated.is_some();
    match as_built(&a_at, &b_at, &joint) {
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
    let world = compose(&a_at, &joint.frame_a);
    joint.frame_b = compose(&inverse(&b_at), &compose(&world, &joint.meeting()));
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

type Side = (Vec<usize>, Placement3x4, Placement3x4);

/// The part a connector is on, its placement, and the connector's frame in it.
fn side(connector: &JointConnector, in_root: bool, sites: &Sites) -> Result<Side, String> {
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
    match occurrence(frame)? {
        None if in_root => Ok((Vec::new(), IDENTITY, local)),
        None => Err("it joins a part to its sub-assembly's own origin".to_owned()),
        Some(id) => {
            let site = sites
                .get(id)
                .ok_or("a part it joins is not placed")?
                .as_ref()
                .ok_or("a part it joins is placed more than once")?;
            Ok((site.path.clone(), site.world, local))
        }
    }
}

/// The occurrence a connector is on: the last step of its path, whose identity names one place.
/// `None` for the assembly itself.
fn occurrence(frame: &Construction<kinds::Frame>) -> Result<Option<&str>, String> {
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
        None => return Ok(None),
        Some(PickContext::Occurrence(path)) => path,
        Some(_) => return Err("it joins a part of another design".to_owned()),
    };
    match path.0.last().map(|step| &step.occurrence) {
        None => Ok(None),
        Some(StepRef::Occurrence(id)) => Ok(Some(id.as_str())),
        Some(StepRef::Native(_)) => Err("it joins a part of another design".to_owned()),
    }
}

#[cfg(test)]
mod tests;
