//! The mates of an Onshape assembly as it states them, for a module's `assembly.json`.
//!
//! A connector frame is handed over as stored, in its own part. Nothing here changes what the
//! converter writes.
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{AxisLimits, JointKind, JointMotion};
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::{bounds, side, Numbers, Sites};
use crate::assembly::recorded::unread;
use crate::assembly::{JointRange, RecordedJoint, StatedJoint};
use crate::placement::IDENTITY;

/// How far the two ends of a range may be from mirroring each other, in mm or radians.
const SYMMETRIC: f64 = 1e-9;

/// Every mate cadmpeg reads as a joint, then every part or sub-assembly the design fixes.
/// `design` holds its [`records`](super::records), and `roots` are the root assemblies' definitions.
pub(crate) fn stated(
    ir: &CadIr,
    design: &Value,
    roots: &[&str],
    sites: &Sites,
) -> Vec<RecordedJoint> {
    let mut out: Vec<RecordedJoint> = crate::design_history::with_numbers(design, |number| {
        ir.design
            .features
            .iter()
            .filter_map(|feature| mate(feature, roots, sites, number))
            .collect()
    });
    out.extend(fixed(ir, roots, sites));
    out
}

fn mate(
    feature: &Feature,
    roots: &[&str],
    sites: &Sites,
    number: Numbers<'_>,
) -> Option<RecordedJoint> {
    let FeatureOperation::Joint(source) = &feature.definition.operation else {
        return None;
    };
    let kind = match &source.kind {
        JointKind::Motion { motion, .. } => match motion {
            JointMotion::Rigid => Some("fixed"),
            JointMotion::Revolute { .. } => Some("revolute"),
            JointMotion::Slider { .. } => Some("slider"),
            JointMotion::Cylindrical { .. } => Some("cylindrical"),
            JointMotion::Planar { .. } => Some("planar"),
            JointMotion::Ball => Some("ball"),
            JointMotion::PinSlot { .. } => Some("pin_slot"),
            JointMotion::Native(_) => None,
        },
        _ => None,
    };
    Some(RecordedJoint {
        id: Some(feature.id.as_str().to_owned()),
        name: feature.name.clone(),
        kind: kind.map(str::to_owned),
        suppressed: match feature.suppressed {
            Some(Dimension::Literal(suppressed)) => Some(suppressed),
            _ => None,
        },
        stated: sides(feature, roots, sites, number),
    })
}

fn sides(
    feature: &Feature,
    roots: &[&str],
    sites: &Sites,
    number: Numbers<'_>,
) -> Result<StatedJoint, String> {
    const KIND: &str = "joints of its kind aren't described yet";
    let FeatureOperation::Joint(source) = &feature.definition.operation else {
        return Err(KIND.to_owned());
    };
    let JointKind::Motion {
        motion,
        axes,
        offset,
        limits,
        drives,
    } = &source.kind
    else {
        return Err(KIND.to_owned());
    };
    if feature.unstated.is_some() {
        return Err(
            "part of what it states, such as limits or an offset, can't be read yet".to_owned(),
        );
    }
    let displaced = [&offset.x, &offset.y, &offset.z]
        .into_iter()
        .any(Option::is_some)
        || offset.angle.is_some();
    if axes.is_some() || displaced || !drives.is_empty() {
        return Err("its separate axes, offset, or drives aren't described yet".to_owned());
    }
    // The axis it turns about, the axis it slides along, and the slot of a pin.
    let (turns, slides, slot) = match motion {
        JointMotion::Rigid | JointMotion::Ball => (None, None, None),
        JointMotion::Revolute { axis: FrameAxis::Z }
        | JointMotion::Planar { axis: FrameAxis::Z } => (Some(FrameAxis::Z), None, None),
        JointMotion::Slider { axis: FrameAxis::Z } => (None, Some(FrameAxis::Z), None),
        JointMotion::Cylindrical { axis: FrameAxis::Z } => {
            (Some(FrameAxis::Z), Some(FrameAxis::Z), None)
        }
        JointMotion::PinSlot {
            axis: FrameAxis::Z,
            slide: FrameAxis::X,
        } => (Some(FrameAxis::Z), Some(FrameAxis::X), Some(0)),
        JointMotion::Native(_) => return Err(KIND.to_owned()),
        _ => return Err("its motion axis isn't described yet".to_owned()),
    };
    let mut turn = None;
    let mut slide = None;
    let mut rest = false;
    for stated in limits {
        let (slot_for, range, rests) = match stated {
            AxisLimits::Rotation { axis, limits, rest } if turns.as_ref() == Some(axis) => (
                &mut turn,
                limits.as_ref().map(|b| bounds(b, number)),
                rest.is_some(),
            ),
            AxisLimits::Translation { axis, limits, rest } if slides.as_ref() == Some(axis) => (
                &mut slide,
                limits.as_ref().map(|b| bounds(b, number)),
                rest.is_some(),
            ),
            _ => return Err("it states limits for a motion we don't describe".to_owned()),
        };
        rest |= rests;
        if let Some(range) = range {
            if slot_for.replace(symmetric(range?)?).is_some() {
                return Err("the file states its limits twice".to_owned());
            }
        }
    }
    let in_root = feature
        .component
        .as_ref()
        .is_none_or(|owner| roots.contains(&owner.as_str()));
    let [first, second] = &source.connectors;
    let (a, _, frame_a) = side(first, in_root, sites)?;
    let (b, _, frame_b) = side(second, in_root, sites)?;
    if a == b {
        return Err("it joins a component to itself".to_owned());
    }
    Ok(StatedJoint {
        a,
        b,
        frame_a,
        frame_b,
        offset: [0.0; 3],
        offset_angle: 0.0,
        turn,
        slide,
        slot,
        rest,
    })
}

/// A range that reads the same whichever side it counts from. The decoder's reading of which
/// side Onshape counts from is not proven, so no other range is handed over.
fn symmetric(range: (Option<f64>, Option<f64>)) -> Result<JointRange, String> {
    match range {
        (Some(min), Some(max)) if min <= max && (min + max).abs() <= SYMMETRIC => Ok(range),
        _ => Err("we can't say yet which way Onshape counts its limits".to_owned()),
    }
}

/// Each part or sub-assembly the design fixes, as a joint to the ground.
fn fixed(ir: &CadIr, roots: &[&str], sites: &Sites) -> Vec<RecordedJoint> {
    ir.design
        .scopes
        .iter()
        .flat_map(|scope| &scope.occurrences)
        .filter(|(_, state)| state.grounded == Some(true))
        .map(|(id, _)| {
            let direct = ir.model.product_definitions.iter().any(|product| {
                roots.contains(&product.id.as_str()) && product.occurrences.contains(id)
            });
            let stated = match sites.get(id.as_str()) {
                _ if !direct => Err("it is fixed inside a sub-assembly, which may itself move"),
                Some(Some(site)) => Ok(StatedJoint {
                    a: Vec::new(),
                    b: site.path.clone(),
                    frame_a: site.world,
                    frame_b: IDENTITY,
                    offset: [0.0; 3],
                    offset_angle: 0.0,
                    turn: None,
                    slide: None,
                    slot: None,
                    rest: false,
                }),
                Some(None) => Err("what it fixes is placed more than once"),
                None => Err(
                    "what it fixes is a sub-assembly or an instance that isn't placed, which we \
                     can't hand over yet",
                ),
            };
            RecordedJoint {
                id: Some(id.as_str().to_owned()),
                name: None,
                kind: Some("grounded".to_owned()),
                suppressed: Some(false),
                stated: stated.map_err(str::to_owned),
            }
        })
        .collect()
}

/// The mates and other assembly features cadmpeg makes no joint of, from its notes: each as its
/// code and message.
pub(crate) fn unmapped<'a>(
    notes: impl IntoIterator<Item = (String, &'a str)>,
) -> Vec<RecordedJoint> {
    let mut out = Vec::new();
    let mut cut_off = false;
    for (code, message) in notes {
        let (detail, subject) = match message.rsplit_once("; subject: ") {
            Some((detail, subject)) => (detail, Some(subject)),
            None => (message, None),
        };
        // A mate dropped with an instance that could not be read.
        if let Some((id, _)) = message
            .strip_prefix("record ")
            .and_then(|rest| rest.split_once(" needs "))
            .filter(|(id, _)| id.contains(":joint#"))
        {
            out.push(unread(
                Some(id),
                None,
                "one of the instances it joins couldn't be read",
            ));
            continue;
        }
        let reason = match code.strip_prefix("onshape/assembly.") {
            Some("feature-unsupported") => match detail
                .strip_prefix("assembly feature type ")
                .and_then(|rest| rest.split_whitespace().next())
            {
                Some("mateGroup") => "Onshape mate groups aren't described yet",
                Some("mateRelation") => "Onshape mate relations aren't described yet",
                Some("mateConnector") => {
                    "Onshape mate connectors on their own aren't described yet"
                }
                _ => "assembly features of its kind aren't described yet",
            },
            // The first of the two is handed over.
            Some("mate-unsupported") if detail.contains("retained the first joint") => continue,
            Some("mate-unsupported") if detail.starts_with("mate type ") => {
                "Onshape mates of its type, such as tangent or parallel, aren't described yet"
            }
            Some("mate-unsupported") if detail.contains("path is unresolved") => {
                "the instances it joins couldn't be found"
            }
            Some("mate-unsupported") => "the file's record of this mate couldn't be read",
            Some("mate-frame-unresolved") if detail.starts_with("planar mate requires") => {
                "the file doesn't say which way its connectors face"
            }
            Some("mate-work-limited" | "mate-diagnostics-aggregated") => {
                cut_off = true;
                continue;
            }
            _ => continue,
        };
        out.push(unread(subject, None, reason));
    }
    if cut_off {
        out.push(unread(
            None,
            None,
            "the assembly has more mates than we list, so some may be missing",
        ));
    }
    out
}
