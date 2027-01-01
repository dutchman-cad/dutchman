//! Lofts, sweeps, and coils.

use serde::Deserialize;

use super::{Effect, Faces, Hand, PathDirection, Pick, PointAt, Profile};
use crate::value::{kinds, nullable, words};
use crate::{Axis, Count, Dimension, Id, Vec3};

kinds! {
    /// The path of a sweep, or a curve that guides a loft.
    ///
    /// ```
    /// use dutchman_module::history::Path;
    /// let text = r#"{"kind": "edges", "edges": [], "path_direction": "not_stated"}"#;
    /// assert!(matches!(serde_json::from_str(text)?, Path::Edges(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Path, "a path", "kind" {
        /// Curves of a sketch.
        Curves(CurvePath) = "curves",
        /// Curves of a 3D sketch.
        Curves3d(CurvePath) = "curves_3d",
        /// Picked edges of the stored shape.
        Edges(EdgePath) = "edges",
    }
}

/// A path of sketch curves.
///
/// ```
/// use dutchman_module::history::{CurvePath, PathDirection};
/// let text = r#"{"sketch": "k1", "curves": ["c1", "c2"], "path_direction": "as_listed"}"#;
/// let path: CurvePath = serde_json::from_str(text)?;
/// assert_eq!(path.path_direction, PathDirection::AsListed);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct CurvePath {
    /// The sketch.
    pub sketch: Id,
    /// The curves, in path order.
    pub curves: Vec<Id>,
    /// Which way the path runs.
    pub path_direction: PathDirection,
    /// The source record for `order`. Missing and null stay distinct.
    #[serde(default)]
    pub order: crate::Field<serde_json::Value>,
    /// The source record for `path_start`. Missing and null stay distinct.
    #[serde(default)]
    pub path_start: crate::Field<serde_json::Value>,
}

/// A path of picked edges.
///
/// ```
/// use dutchman_module::history::EdgePath;
/// let text = r#"{"edges": [], "path_direction": "not_stated"}"#;
/// assert!(serde_json::from_str::<EdgePath>(text)?.edges.is_empty());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct EdgePath {
    /// The edges, in path order, each with how well it is known.
    pub edges: Vec<Pick>,
    /// Which way the path runs.
    pub path_direction: PathDirection,
    /// The source record for `order`. Missing and null stay distinct.
    #[serde(default)]
    pub order: crate::Field<serde_json::Value>,
    /// The source record for `path_start`. Missing and null stay distinct.
    #[serde(default)]
    pub path_start: crate::Field<serde_json::Value>,
}

/// How much of a path a sweep covers.
///
/// ```
/// use dutchman_module::history::PathExtent;
/// let text = r#"{"along_fraction": 0.5, "against_fraction": null}"#;
/// let extent: PathExtent = serde_json::from_str(text)?;
/// assert_eq!(extent.against_fraction, None);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct PathExtent {
    /// The fraction from the section in the way the path runs. `None`: not stated.
    #[serde(deserialize_with = "nullable")]
    pub along_fraction: Option<f64>,
    /// The fraction from the section against the way the path runs. `None`: not stated.
    #[serde(deserialize_with = "nullable")]
    pub against_fraction: Option<f64>,
}

/// A loft through its sections, in their order.
///
/// ```
/// use dutchman_module::history::{Loft, LoftSection};
/// let text = r#"{"sections": [{"kind": "point", "at": [0, 0, 0]},
///     {"kind": "profile", "profile": {"kind": "areas", "sketch": "k1", "areas": []}}],
///     "closed": false, "ruled": null, "max_degree": null, "merge_tangent_faces": null,
///     "start_alignment": "not_stated", "guides": [], "solid": true,
///     "effect": {"result": "new_body"}}"#;
/// let loft: Loft = serde_json::from_str(text)?;
/// assert!(matches!(loft.sections[0], LoftSection::Point(_)));
/// assert_eq!(loft.ruled, None);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Loft {
    /// The sections.
    pub sections: Vec<LoftSection>,
    /// Whether it joins its last section to its first. `None`: not stated.
    #[serde(deserialize_with = "nullable")]
    pub closed: Option<bool>,
    /// Whether the surface between neighboring sections is ruled. `None`: not stated.
    #[serde(deserialize_with = "nullable")]
    pub ruled: Option<bool>,
    /// The source's limit for the degree of the surface. `None`: not stated.
    #[serde(deserialize_with = "nullable")]
    pub max_degree: Option<u32>,
    /// Whether faces that meet tangentially become one face. `None`: not stated.
    #[serde(deserialize_with = "nullable")]
    pub merge_tangent_faces: Option<bool>,
    /// How the start points of the sections line up. Always `not_stated` in version 1.
    pub start_alignment: StartAlignment,
    /// The curves the surface follows besides its sections.
    pub guides: Vec<LoftGuide>,
    /// Whether it makes a solid, and not a surface.
    pub solid: bool,
    /// The names of settings the source keeps with the step and Dutchman doesn't read.
    #[serde(default)]
    pub source_options: Vec<String>,
    /// What it does to the bodies.
    pub effect: Effect,
}

words! {
    /// How the start points of a loft's sections line up.
    ///
    /// ```
    /// use dutchman_module::history::StartAlignment;
    /// assert_eq!(StartAlignment::NotStated.as_str(), "not_stated");
    /// ```
    StartAlignment {
        /// The file doesn't say.
        NotStated = "not_stated",
    }
}

kinds! {
    /// A section of a loft.
    ///
    /// ```
    /// use dutchman_module::history::LoftSection;
    /// let text = r#"{"kind": "face", "faces": []}"#;
    /// assert!(matches!(serde_json::from_str(text)?, LoftSection::Face(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    LoftSection, "a section of a loft", "kind" {
        /// A profile.
        Profile(ProfileSection) = "profile",
        /// Picked faces: the section is the face itself.
        Face(Faces) = "face",
        /// A point. Only the first or the last section.
        Point(PointAt<Vec3>) = "point",
    }
}

/// A section that is a profile.
///
/// ```
/// use dutchman_module::history::ProfileSection;
/// let text = r#"{"profile": {"kind": "faces", "faces": []}}"#;
/// assert_eq!(serde_json::from_str::<ProfileSection>(text)?.profile.kind(), "faces");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ProfileSection {
    /// The profile.
    pub profile: Profile,
}

/// A curve a loft follows besides its sections.
///
/// ```
/// use dutchman_module::history::LoftGuide;
/// let text = r#"{"path": {"kind": "edges", "edges": [], "path_direction": "not_stated"}}"#;
/// assert_eq!(serde_json::from_str::<LoftGuide>(text)?.path.kind(), "edges");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct LoftGuide {
    /// The curve.
    pub path: Path,
}

/// A section moved along a path.
///
/// ```
/// use dutchman_module::history::{Sweep, SweepOrientation};
/// let text = r#"{"section": {"kind": "profile", "profile": {"kind": "faces", "faces": []}},
///     "path": {"kind": "curves", "sketch": "k2", "curves": ["c1"],
///              "path_direction": "not_stated"},
///     "path_extent": null, "orientation": {"kind": "frenet"}, "twist": null, "end_scale": null,
///     "transition": null, "solid": true, "effect": {"result": "new_body"}}"#;
/// let sweep: Sweep = serde_json::from_str(text)?;
/// assert_eq!(sweep.orientation, SweepOrientation::Frenet);
/// assert!(sweep.guide.is_none());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Sweep {
    /// What is moved.
    pub section: SweepSection,
    /// Where it is moved along.
    pub path: Path,
    /// How much of the path it covers. `None`: the source states none.
    #[serde(deserialize_with = "nullable")]
    pub path_extent: Option<PathExtent>,
    /// How the section turns on its way.
    pub orientation: SweepOrientation,
    /// The total twist over the whole path, right-handed about the way the path runs. `None`: not
    /// stated.
    #[serde(deserialize_with = "nullable")]
    pub twist: Option<Dimension>,
    /// The factor the section has at the end of the path. It is 1 at the start and changes
    /// linearly. `None`: not stated.
    #[serde(deserialize_with = "nullable")]
    pub end_scale: Option<f64>,
    /// How it passes a sharp corner of the path. `None`: not stated.
    #[serde(deserialize_with = "nullable")]
    pub transition: Option<Transition>,
    /// The guide rail. `None`: the source has none.
    pub guide: Option<SweepGuide>,
    /// Whether it makes a solid, and not a surface.
    pub solid: bool,
    /// The names of settings the source keeps with the step and Dutchman doesn't read.
    #[serde(default)]
    pub source_options: Vec<String>,
    /// What it does to the bodies.
    pub effect: Effect,
}

kinds! {
    /// The section of a sweep.
    ///
    /// ```
    /// use dutchman_module::history::SweepSection;
    /// let text = r#"{"kind": "circle", "diameter": {"value": 4, "unit": "mm"},
    ///     "center": "not_stated"}"#;
    /// assert!(matches!(serde_json::from_str(text)?, SweepSection::Circle(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    SweepSection, "the section of a sweep", "kind" {
        /// A profile.
        Profile(ProfileSection) = "profile",
        /// A circle the source gives by its size, with no sketch.
        Circle(CircleSection) = "circle",
    }
}

/// A circle given by its size.
///
/// ```
/// use dutchman_module::history::{CircleSection, SectionCenter};
/// let text = r#"{"diameter": {"value": 4, "unit": "mm"}, "center": "not_stated"}"#;
/// let section: CircleSection = serde_json::from_str(text)?;
/// assert_eq!(section.center, Some(SectionCenter::NotStated));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CircleSection {
    /// Its diameter.
    pub diameter: Dimension,
    /// Where its center lies. The section of a sweep says `not_stated`: nobody knows where it lies
    /// or how its plane stands to the path. The section of a coil doesn't have the field, because
    /// the coil says where its section lies.
    pub center: Option<SectionCenter>,
}

words! {
    /// Where the center of a round section lies.
    ///
    /// ```
    /// use dutchman_module::history::SectionCenter;
    /// assert_eq!(SectionCenter::NotStated.as_str(), "not_stated");
    /// ```
    SectionCenter {
        /// The file doesn't say.
        NotStated = "not_stated",
    }
}

kinds! {
    /// How the section of a sweep turns on its way.
    ///
    /// ```
    /// use dutchman_module::history::SweepOrientation;
    /// let text = r#"{"kind": "follow_path"}"#;
    /// assert_eq!(serde_json::from_str::<SweepOrientation>(text)?, SweepOrientation::FollowPath);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    SweepOrientation, "the orientation of a sweep", "kind" {
        /// By a law the source documents as twist-minimizing.
        MinimumTwist = "minimum_twist",
        /// It follows the Frenet frame of the path.
        Frenet = "frenet",
        /// It keeps its angle to the path's tangent.
        FollowPath = "follow_path",
        /// It keeps its orientation.
        Fixed = "fixed",
        /// The source doesn't say.
        NotStated = "not_stated",
    }
}

words! {
    /// How a sweep passes a sharp corner of its path.
    ///
    /// ```
    /// use dutchman_module::history::Transition;
    /// assert_eq!(Transition::Mitre.as_str(), "mitre");
    /// ```
    Transition {
        /// The section crosses the corner without turning, and nothing joins the pieces.
        Carried = "carried",
        /// The pieces along the two sides extend until they meet.
        Mitre = "mitre",
        /// The section turns about the corner, and a rounded piece joins them.
        Round = "round",
    }
}

/// The guide rail of a sweep.
///
/// ```
/// use dutchman_module::history::SweepGuide;
/// let text = r#"{"path": {"kind": "edges", "edges": [], "path_direction": "as_listed"},
///     "path_extent": null}"#;
/// assert_eq!(serde_json::from_str::<SweepGuide>(text)?.path_extent, None);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SweepGuide {
    /// The rail.
    pub path: Path,
    /// How much of it the sweep uses. `None`: the source states none.
    #[serde(deserialize_with = "nullable")]
    pub path_extent: Option<PathExtent>,
}

/// A section given by size, wound round a helix.
///
/// [`Coil::helix_point`] gives a point on the helix, with the formula.
///
/// ```
/// use dutchman_module::history::{Coil, CoilSection};
/// let text = r#"{"axis": {"through": [0, 0, 0], "direction": [0, 0, 1]},
///     "start_direction": [1, 0, 0], "diameter": {"value": 20, "unit": "mm"},
///     "pitch": {"value": 5, "unit": "mm"}, "height": {"value": 10, "unit": "mm"},
///     "turns": {"value": 2}, "stated": ["pitch", "turns"], "hand": "right",
///     "section": {"kind": "circle", "diameter": {"value": 2, "unit": "mm"}},
///     "section_plane": "not_stated", "section_placement": "center",
///     "effect": {"result": "new_body"}}"#;
/// let coil: Coil = serde_json::from_str(text)?;
/// assert_eq!(coil.helix_point(0.0), Some([10.0, 0.0, 0.0]));
/// assert!(matches!(coil.section, CoilSection::Circle(_)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Coil {
    /// The axis. The coil advances along its direction, and the helix starts in the plane through
    /// its point.
    pub axis: Axis,
    /// The direction from the axis toward the start of the helix, of length 1.
    pub start_direction: Vec3,
    /// The diameter of the helix at its start.
    pub diameter: Dimension,
    /// How far it advances with each turn.
    pub pitch: Dimension,
    /// How far it advances in all.
    pub height: Dimension,
    /// The number of turns.
    pub turns: Count,
    /// The two of `pitch`, `height`, and `turns` that the source states. The third follows from
    /// `height` = `pitch` × `turns`.
    pub stated: Vec<CoilSize>,
    /// Which way it turns.
    pub hand: Hand,
    /// What is wound.
    pub section: CoilSection,
    /// How the section lies.
    pub section_plane: SectionPlane,
    /// Where the section lies relative to the helix.
    pub section_placement: SectionPlacement,
    /// Whether it makes a solid, and not a surface. `None`: not stated.
    pub solid: Option<bool>,
    /// The names of settings the source keeps with the step and Dutchman doesn't read.
    #[serde(default)]
    pub source_options: Vec<String>,
    /// What it does to the bodies.
    pub effect: Effect,
}

words! {
    /// A size of a coil.
    ///
    /// ```
    /// use dutchman_module::history::CoilSize;
    /// assert_eq!(CoilSize::Turns.as_str(), "turns");
    /// ```
    CoilSize {
        /// The advance with each turn.
        Pitch = "pitch",
        /// The whole advance.
        Height = "height",
        /// The number of turns.
        Turns = "turns",
    }
}

kinds! {
    /// The section of a coil.
    ///
    /// ```
    /// use dutchman_module::history::CoilSection;
    /// let text = r#"{"kind": "hollow_circle", "diameter": {"value": 4, "unit": "mm"},
    ///     "inner_diameter": {"value": 3, "unit": "mm"}}"#;
    /// assert!(matches!(serde_json::from_str(text)?, CoilSection::HollowCircle(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    CoilSection, "the section of a coil", "kind" {
        /// A circle.
        Circle(CircleSection) = "circle",
        /// A tube.
        HollowCircle(HollowCircle) = "hollow_circle",
        /// A triangle.
        Triangle(TriangleSection) = "triangle",
    }
}

/// The section of a tube.
///
/// ```
/// use dutchman_module::history::HollowCircle;
/// let text = r#"{"diameter": {"value": 4, "unit": "mm"},
///     "inner_diameter": {"value": 3, "unit": "mm"}}"#;
/// let tube: HollowCircle = serde_json::from_str(text)?;
/// assert_eq!((tube.diameter.value - tube.inner_diameter.value) / 2.0, 0.5);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct HollowCircle {
    /// Its outer diameter.
    pub diameter: Dimension,
    /// Its inner diameter.
    pub inner_diameter: Dimension,
}

/// A triangle in the plane of the axis and the start of the helix, with one side parallel to the
/// axis.
///
/// ```
/// use dutchman_module::history::{Apex, TriangleSection};
/// let text = r#"{"altitude": {"value": 2, "unit": "mm"}, "apex": "inward"}"#;
/// assert_eq!(serde_json::from_str::<TriangleSection>(text)?.apex, Apex::Inward);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TriangleSection {
    /// The distance from that side to the opposite vertex.
    pub altitude: Dimension,
    /// Where that vertex points.
    pub apex: Apex,
}

words! {
    /// Where the vertex of a triangular section points.
    ///
    /// ```
    /// use dutchman_module::history::Apex;
    /// assert_eq!(Apex::Outward.as_str(), "outward");
    /// ```
    Apex {
        /// Away from the axis.
        Outward = "outward",
        /// Toward the axis.
        Inward = "inward",
    }
}

words! {
    /// How the section of a coil lies.
    ///
    /// ```
    /// use dutchman_module::history::SectionPlane;
    /// assert_eq!(SectionPlane::ThroughAxis.as_str(), "through_axis");
    /// ```
    SectionPlane {
        /// In the plane of the axis and the start of the helix.
        ThroughAxis = "through_axis",
        /// The file doesn't say.
        NotStated = "not_stated",
    }
}

words! {
    /// Where the section of a coil lies relative to the helix.
    ///
    /// ```
    /// use dutchman_module::history::SectionPlacement;
    /// assert_eq!(SectionPlacement::Center.as_str(), "center");
    /// ```
    SectionPlacement {
        /// Toward the axis.
        Inside = "inside",
        /// On the helix. For a triangle, the middle of its altitude is on it.
        Center = "center",
        /// Away from the axis.
        Outside = "outside",
    }
}

/// A sketch profile swept along a helix.
///
/// The helix starts where the profile lies, so its radius is the distance of the profile from the
/// axis.
///
/// ```
/// use dutchman_module::history::HelicalSweep;
/// let text = r#"{"profile": {"kind": "boundaries", "sketch": "k1", "whole_sketch": true,
///     "boundaries": []}, "axis": {"through": [0, 0, 0], "direction": [0, 0, 1]},
///     "pitch": {"value": 5, "unit": "mm"}, "height": {"value": 10, "unit": "mm"},
///     "turns": {"value": 2}, "stated": ["pitch", "height"], "hand": "left",
///     "effect": {"result": "cut", "bodies": {"stated": "no"}}}"#;
/// let sweep: HelicalSweep = serde_json::from_str(text)?;
/// assert_eq!(sweep.turns.value, 2.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct HelicalSweep {
    /// What is swept.
    pub profile: Profile,
    /// The axis. The helix advances along its direction.
    pub axis: Axis,
    /// How far it advances with each turn.
    pub pitch: Dimension,
    /// How far it advances in all.
    pub height: Dimension,
    /// The number of turns.
    pub turns: Count,
    /// The two of `pitch`, `height`, and `turns` that the source states.
    pub stated: Vec<CoilSize>,
    /// Which way it turns.
    pub hand: Hand,
    /// Whether it makes a solid, and not a surface. `None`: not stated.
    pub solid: Option<bool>,
    /// The names of settings the source keeps with the step and Dutchman doesn't read.
    #[serde(default)]
    pub source_options: Vec<String>,
    /// What it does to the bodies.
    pub effect: Effect,
}
