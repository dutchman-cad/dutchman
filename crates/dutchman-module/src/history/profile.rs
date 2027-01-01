//! Profiles and their boundaries.

use serde::Deserialize;

use super::Pick;
use crate::value::kinds;
use crate::{Id, Vec2};

/// A closed boundary: its pieces in walking order.
///
/// Outer boundaries run counterclockwise and holes clockwise, seen with the sketch's normal
/// pointing at you. In [`Profile::Boundaries`], all of them run counterclockwise.
/// [`walk`](crate::geometry::walk) resolves the pieces against the sketch.
///
/// ```
/// use dutchman_module::history::Boundary;
/// let text = r#"[{"curve": "c1", "from": 0, "to": 6.283185307179586, "reversed": false,
///     "start": [3, 0], "end": [3, 0]}]"#;
/// let circle: Boundary = serde_json::from_str(text)?;
/// assert_eq!(circle.len(), 1);
/// # Ok::<(), serde_json::Error>(())
/// ```
pub type Boundary = Vec<Piece>;

/// One piece of a boundary: a stretch of one sketch curve.
///
/// ```
/// use dutchman_module::history::Piece;
/// let text = r#"{"curve": "c1", "from": 0, "to": 1, "reversed": true, "start": [4, 0],
///     "end": [0, 0]}"#;
/// let piece: Piece = serde_json::from_str(text)?;
/// // Walked backward, so it starts where the curve's `to` is.
/// assert_eq!(piece.parameters(), (1.0, 0.0));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Piece {
    /// The sketch curve it is a stretch of.
    pub curve: Id,
    /// Where on the curve the stretch begins. It is always below `to`.
    pub from: f64,
    /// Where on the curve it ends.
    pub to: f64,
    /// Whether you walk it from `to` to `from`.
    pub reversed: bool,
    /// The point where you begin to walk it.
    pub start: Vec2,
    /// The point where you leave it.
    pub end: Vec2,
}

kinds! {
    /// What an extrude, a revolve, or another step takes as its section.
    ///
    /// [`Profile::rings`] lists the boundaries of the first two kinds.
    ///
    /// ```
    /// use dutchman_module::history::Profile;
    /// let text = r#"{"kind": "curves", "sketch": "k1", "curves": ["c1", "c2"]}"#;
    /// let profile: Profile = serde_json::from_str(text)?;
    /// // Closing single curves is up to you, so there are no boundaries.
    /// assert!(profile.rings().is_none());
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Profile, "a profile", "kind" {
        /// Areas, each an outer boundary without its holes.
        Areas(AreasProfile) = "areas",
        /// The space inside an odd number of the boundaries.
        Boundaries(BoundariesProfile) = "boundaries",
        /// Single curves the source picked. Closing them is up to you.
        Curves(SketchCurves) = "curves",
        /// Curves in a stated plane of a 3D sketch.
        Curves3d(Curves3dProfile) = "curves_3d",
        /// Faces of the body instead of a sketch.
        Faces(Faces) = "faces",
    }
}

/// A profile of areas.
///
/// ```
/// use dutchman_module::history::AreasProfile;
/// let text = r#"{"sketch": "k1", "areas": [{"outer": [], "holes": []}]}"#;
/// let profile: AreasProfile = serde_json::from_str(text)?;
/// assert_eq!(profile.areas.len(), 1);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct AreasProfile {
    /// The sketch.
    pub sketch: Id,
    /// The areas to fill.
    pub areas: Vec<Area>,
}

/// An area: what is inside `outer` and outside every one of `holes`.
///
/// ```
/// use dutchman_module::history::Area;
/// let area: Area = serde_json::from_str(r#"{"outer": [], "holes": []}"#)?;
/// assert!(area.holes.is_empty());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Area {
    /// Its outer boundary, counterclockwise.
    pub outer: Boundary,
    /// Its holes, each clockwise.
    pub holes: Vec<Boundary>,
}

/// A profile of boundaries: the space inside an odd number of them is filled, so a boundary inside
/// another one is a hole.
///
/// ```
/// use dutchman_module::history::BoundariesProfile;
/// let text = r#"{"sketch": "k1", "whole_sketch": true, "boundaries": []}"#;
/// let profile: BoundariesProfile = serde_json::from_str(text)?;
/// assert!(profile.whole_sketch);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct BoundariesProfile {
    /// The sketch.
    pub sketch: Id,
    /// Whether the source names the whole sketch, and not some of its boundaries.
    pub whole_sketch: bool,
    /// The boundaries, all counterclockwise.
    pub boundaries: Vec<Boundary>,
}

/// Some curves of a sketch.
///
/// ```
/// use dutchman_module::history::SketchCurves;
/// let text = r#"{"sketch": "k1", "curves": ["c1"]}"#;
/// let picked: SketchCurves = serde_json::from_str(text)?;
/// assert_eq!(picked.curves, ["c1"]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SketchCurves {
    /// The sketch.
    pub sketch: Id,
    /// The curves.
    pub curves: Vec<Id>,
}

/// Picked faces.
///
/// ```
/// use dutchman_module::history::Faces;
/// let text = r#"{"faces": [{"of": "face", "known": "no", "reason": "not stored"}]}"#;
/// let picked: Faces = serde_json::from_str(text)?;
/// assert_eq!(picked.faces.len(), 1);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Faces {
    /// The faces, each with how well it is known.
    pub faces: Vec<Pick>,
}

/// Curves of a 3D sketch, in the plane the source states.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Curves3dProfile {
    /// The sketch id.
    pub sketch: Id,
    /// The curve ids.
    pub curves: Vec<Id>,
    /// The stated profile plane.
    pub plane: crate::Frame,
}
