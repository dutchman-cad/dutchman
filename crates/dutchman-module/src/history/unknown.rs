//! Finds the part of a step that has a kind this crate doesn't know.
//!
//! A step can be of a known kind and still have, say, an end of a kind that is newer than this
//! crate. Such a step can't be rebuilt, so [`Operation::unread_reason`] says so.
//!
//! These don't count, because each has a word of its own for what isn't known, and a writer has to
//! deal with that anyway: a picked edge or face, a set of bodies, and what a thread states about
//! itself.

use super::{
    Arm, BlendSet, BlendSize, BodyMotion, ChainStart, CoilSection, CopyReference, Extrude,
    ExtrudeEnd, ExtrudeStart, ExtrudeUntil, FaceMotion, Gap, HemForm, Hole, HoleBottom, HoleEnd,
    HoleHead, Layout, LinearArms, LoftSection, Neutral, Operation, Path, PathArms, PatternPath,
    Profile, Repeats, Revolve, Spacing, SplitTool, Stage, Sweep, SweepOrientation, SweepSection,
    Turn, Wall, WallCorners, WallEnds, WallThickness,
};
use crate::value::Unknown;

/// Something that can be, or can have in it, a kind this crate doesn't know.
trait Parts {
    /// The first such part.
    fn unknown(&self) -> Option<&Unknown>;
}

/// Kinds whose fields have no kinds in them.
macro_rules! plain_kinds {
    ($($name:ident),+ $(,)?) => {
        $(
            impl Parts for $name {
                fn unknown(&self) -> Option<&Unknown> {
                    match self {
                        Self::Unknown(unknown) => Some(unknown),
                        _ => None,
                    }
                }
            }
        )+
    };
}

plain_kinds!(
    BodyMotion,
    ChainStart,
    CoilSection,
    CopyReference,
    ExtrudeStart,
    ExtrudeUntil,
    FaceMotion,
    Gap,
    HemForm,
    HoleBottom,
    HoleEnd,
    HoleHead,
    Neutral,
    Path,
    PatternPath,
    Profile,
    Repeats,
    Spacing,
    SplitTool,
    SweepOrientation,
    Turn,
    WallCorners,
    WallEnds,
    WallThickness,
);

impl<T: Parts> Parts for Option<T> {
    fn unknown(&self) -> Option<&Unknown> {
        self.as_ref().and_then(Parts::unknown)
    }
}

impl<T: Parts> Parts for Vec<T> {
    fn unknown(&self) -> Option<&Unknown> {
        self.iter().find_map(Parts::unknown)
    }
}

/// The first unknown part of several.
fn first<'a>(parts: &[&'a dyn Parts]) -> Option<&'a Unknown> {
    parts.iter().find_map(|&part| part.unknown())
}

impl Parts for ExtrudeEnd {
    fn unknown(&self) -> Option<&Unknown> {
        self.until.unknown()
    }
}

impl Parts for Extrude {
    fn unknown(&self) -> Option<&Unknown> {
        first(&[&self.profile, &self.start, &self.first, &self.second])
    }
}

impl Parts for Revolve {
    fn unknown(&self) -> Option<&Unknown> {
        first(&[&self.profile, &self.first, &self.second])
    }
}

impl Parts for Wall {
    fn unknown(&self) -> Option<&Unknown> {
        first(&[&self.thickness, &self.ends, &self.corners])
    }
}

impl Parts for BlendSet {
    fn unknown(&self) -> Option<&Unknown> {
        match &self.size {
            BlendSize::Unknown(unknown) => Some(unknown),
            BlendSize::Variable(size) => size.start.unknown(),
            _ => None,
        }
    }
}

impl Parts for Hole {
    fn unknown(&self) -> Option<&Unknown> {
        first(&[&self.end, &self.head, &self.bottom])
    }
}

impl Parts for Arm {
    fn unknown(&self) -> Option<&Unknown> {
        self.spacing.unknown()
    }
}

impl Parts for LinearArms {
    fn unknown(&self) -> Option<&Unknown> {
        self.runs.iter().find_map(|run| run.arms.unknown())
    }
}

impl Parts for PathArms {
    fn unknown(&self) -> Option<&Unknown> {
        first(&[&self.path, &self.arms])
    }
}

impl Parts for Stage {
    fn unknown(&self) -> Option<&Unknown> {
        match self {
            Self::LinearArms(stage) => stage.unknown(),
            Self::CircularArms(stage) => stage.arms.unknown(),
            Self::PathArms(stage) => stage.unknown(),
            Self::Mirror(_) => None,
            Self::Unknown(unknown) => Some(unknown),
        }
    }
}

impl Parts for Layout {
    fn unknown(&self) -> Option<&Unknown> {
        match self {
            Self::Linear(layout) => layout.runs.iter().find_map(|run| run.spacing.unknown()),
            Self::Circular(layout) => layout.spacing.unknown(),
            Self::Path(layout) => first(&[&layout.path, &layout.spacing]),
            Self::LinearArms(layout) => layout.unknown(),
            Self::CircularArms(layout) => layout.arms.unknown(),
            Self::PathArms(layout) => layout.unknown(),
            Self::Stages(layout) => layout.stages.unknown(),
            Self::Points(layout) => layout.reference.unknown(),
            Self::Table(_) => None,
            Self::Unknown(unknown) => Some(unknown),
        }
    }
}

impl Parts for LoftSection {
    fn unknown(&self) -> Option<&Unknown> {
        match self {
            Self::Profile(section) => section.profile.unknown(),
            Self::Face(_) | Self::Point(_) => None,
            Self::Unknown(unknown) => Some(unknown),
        }
    }
}

impl Parts for SweepSection {
    fn unknown(&self) -> Option<&Unknown> {
        match self {
            Self::Profile(section) => section.profile.unknown(),
            Self::Circle(_) => None,
            Self::Unknown(unknown) => Some(unknown),
        }
    }
}

impl Parts for Sweep {
    fn unknown(&self) -> Option<&Unknown> {
        first(&[&self.section, &self.path, &self.orientation])
            .or_else(|| self.guide.as_ref().and_then(|guide| guide.path.unknown()))
    }
}

impl Operation {
    /// The first part of this step that has a kind this crate doesn't know. It doesn't look at the
    /// step's own kind, and not into the steps of [`Operation::SweepsTogether`].
    ///
    /// Every kind is listed, so a new one can't be forgotten here.
    pub(super) fn unknown_part(&self) -> Option<&Unknown> {
        match self {
            Self::Extrude(step) => step.unknown(),
            Self::Revolve(step) => step.unknown(),
            Self::ThinExtrude(step) => first(&[&step.extrude, &step.wall]),
            Self::ThinRevolve(step) => first(&[&step.revolve, &step.wall]),
            Self::Fillet(step) | Self::Chamfer(step) | Self::VariableFillet(step) => {
                step.sets.unknown()
            }
            Self::Draft(step) => step.neutral.unknown(),
            Self::Hole(step) => step.unknown(),
            Self::Pattern(step) => first(&[&step.repeats, &step.layout]),
            Self::Mirror(step) => step.repeats.unknown(),
            Self::SheetBase(step) => step.profile.unknown(),
            Self::SheetAttachedPlate(step) => step.profile.unknown(),
            Self::SheetContourFlange(step) => first(&[&step.profile, &step.first, &step.second]),
            Self::SheetHem(step) => step.form.unknown(),
            Self::SplitBody(step) => step.tool.unknown(),
            Self::MoveBodies(step) => step.motion.unknown(),
            Self::MoveFaces(step) => step.motions.unknown(),
            Self::DeleteFaces(step) => step.gap.unknown(),
            Self::SplitFaces(step) => step.tool.unknown(),
            Self::Loft(step) => {
                let guides = || step.guides.iter().find_map(|guide| guide.path.unknown());
                step.sections.unknown().or_else(guides)
            }
            Self::Sweep(step) => step.unknown(),
            Self::Coil(step) => step.section.unknown(),
            Self::HelicalSweep(step) => step.profile.unknown(),
            Self::Sketch(_)
            | Self::Sketch3d(_)
            | Self::Thread(_)
            | Self::Shell(_)
            | Self::SheetEdgeFlange(_)
            | Self::SheetBend(_)
            | Self::SheetCorner(_)
            | Self::Plane(_)
            | Self::Axis(_)
            | Self::Point(_)
            | Self::Box(_)
            | Self::Cylinder(_)
            | Self::Cone(_)
            | Self::Sphere(_)
            | Self::Torus(_)
            | Self::Combine(_)
            | Self::DeleteBodies(_)
            | Self::OffsetFaces(_)
            | Self::ReplaceFaces(_)
            | Self::SweepsTogether(_)
            | Self::StoredShape
            | Self::NoShape(_)
            | Self::Unread(_)
            | Self::Unknown(_) => None,
        }
    }
}
