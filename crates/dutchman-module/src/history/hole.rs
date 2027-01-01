//! Holes and threads.

use serde::Deserialize;

use super::{Distance, Effect, Pick};
use crate::value::{kinds, nullable, words};
use crate::{Dimension, Vec3};

/// A hole, or several alike.
///
/// ```
/// use dutchman_module::history::{Hole, HoleEnd};
/// let text = r#"{"places": [{"at": [5, 5, 10], "direction": [0, 0, -1]}],
///     "diameter": {"value": 6, "unit": "mm"}, "end": {"kind": "through_all"},
///     "effect": {"result": "cut", "bodies": {"stated": "no"}}}"#;
/// let hole: Hole = serde_json::from_str(text)?;
/// assert_eq!(hole.end, HoleEnd::ThroughAll);
/// assert!(!hole.has_thread());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Hole {
    /// Where each hole starts and the way it is drilled.
    pub places: Vec<HolePlace>,
    /// The faces it starts on, when the source names them. The depth counts from there.
    pub start_faces: Option<Vec<Pick>>,
    /// The diameter of the bore. `None`: not stated.
    pub diameter: Option<Dimension>,
    /// How deep it goes.
    pub end: HoleEnd,
    /// Its counterbore or countersink. `None`: it has a plain head.
    pub head: Option<HoleHead>,
    /// The shape of its bottom. `None`: not stated.
    pub bottom: Option<HoleBottom>,
    /// Always `not_described` when there is a thread. It is there for readers from before
    /// `thread_spec`. [`Hole::has_thread`] looks at both.
    pub thread: Option<String>,
    /// The thread. The hole's own sizes don't change with it.
    pub thread_spec: Option<ThreadSpec>,
    /// Which bodies it cuts.
    pub effect: Effect,
    /// The source record for `start_plane`. Missing and null stay distinct.
    #[serde(default)]
    pub start_plane: crate::Field<serde_json::Value>,
}

impl Hole {
    /// Whether the hole has a thread, described or not.
    ///
    /// ```
    /// # use dutchman_module::history::Hole;
    /// let text = r#"{"places": [], "end": {"kind": "next"}, "thread": "not_described",
    ///     "effect": {"result": "cut", "bodies": {"stated": "all"}}}"#;
    /// assert!(serde_json::from_str::<Hole>(text)?.has_thread());
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn has_thread(&self) -> bool {
        self.thread.is_some() || self.thread_spec.is_some()
    }
}

/// Where a hole starts.
///
/// ```
/// use dutchman_module::history::HolePlace;
/// let text = r#"{"at": [5, 5, 10], "direction": [0, 0, -1]}"#;
/// let place: HolePlace = serde_json::from_str(text)?;
/// assert_eq!(place.direction, [0.0, 0.0, -1.0]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct HolePlace {
    /// The point.
    pub at: Vec3,
    /// The way it is drilled, of length 1.
    pub direction: Vec3,
}

kinds! {
    /// How deep a hole goes.
    ///
    /// ```
    /// use dutchman_module::history::HoleEnd;
    /// let text = r#"{"kind": "distance", "distance": {"value": 8, "unit": "mm"}}"#;
    /// assert!(matches!(serde_json::from_str(text)?, HoleEnd::Distance(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    HoleEnd, "the end of a hole", "kind" {
        /// This far. [`ConeBottom::depth_includes_cone`] says whether that counts to the tip.
        Distance(Distance) = "distance",
        /// Through everything.
        ThroughAll = "through_all",
        /// Up to the next face.
        Next = "next",
    }
}

kinds! {
    /// The widened top of a hole.
    ///
    /// ```
    /// use dutchman_module::history::HoleHead;
    /// let text = r#"{"kind": "counterbore", "diameter": {"value": 11, "unit": "mm"},
    ///     "depth": {"value": 6, "unit": "mm"}}"#;
    /// assert!(matches!(serde_json::from_str(text)?, HoleHead::Counterbore(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    HoleHead, "the head of a hole", "kind" {
        /// A wider cylinder.
        Counterbore(Counterbore) = "counterbore",
        /// A cone.
        Countersink(Countersink) = "countersink",
    }
}

/// A counterbore.
///
/// ```
/// use dutchman_module::history::Counterbore;
/// let text = r#"{"diameter": {"value": 11, "unit": "mm"}, "depth": {"value": 6, "unit": "mm"}}"#;
/// let head: Counterbore = serde_json::from_str(text)?;
/// assert_eq!(head.depth.value, 6.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Counterbore {
    /// Its diameter.
    pub diameter: Dimension,
    /// Its depth.
    pub depth: Dimension,
}

/// A countersink.
///
/// ```
/// use dutchman_module::history::Countersink;
/// let text = r#"{"diameter": {"value": 11, "unit": "mm"},
///     "angle": {"value": 1.57, "unit": "rad"}}"#;
/// let head: Countersink = serde_json::from_str(text)?;
/// assert_eq!(head.diameter.value, 11.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Countersink {
    /// Its diameter where the hole starts.
    pub diameter: Dimension,
    /// Its angle.
    pub angle: Dimension,
}

kinds! {
    /// The shape of a hole's bottom.
    ///
    /// ```
    /// use dutchman_module::history::HoleBottom;
    /// let bottom: HoleBottom = serde_json::from_str(r#"{"kind": "flat"}"#)?;
    /// assert_eq!(bottom, HoleBottom::Flat);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    HoleBottom, "the bottom of a hole", "kind" {
        /// Flat.
        Flat = "flat",
        /// The cone a drill leaves.
        Cone(ConeBottom) = "cone",
    }
}

/// The cone a drill leaves at the bottom of a hole.
///
/// ```
/// use dutchman_module::history::ConeBottom;
/// let bottom: ConeBottom = serde_json::from_str(r#"{"depth_includes_cone": false}"#)?;
/// assert_eq!(bottom.angle, None); // The file doesn't state it.
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ConeBottom {
    /// Its angle. `None`: not stated.
    pub angle: Option<Dimension>,
    /// Whether the hole's depth goes to the tip of the cone. `None`: not stated.
    pub depth_includes_cone: Option<bool>,
}

/// A thread on a face that no hole step makes.
///
/// ```
/// use dutchman_module::history::{Hand, Thread};
/// let text = r#"{"faces": [], "thread_spec": {"standard": null, "fastener": null,
///     "designation": "M10x1.5", "class": null, "major_diameter": null, "minor_diameter": null,
///     "pitch_diameter": null, "pitch": null, "hand": "right", "modeled": false,
///     "internal": false, "length": {"kind": "full"}, "starts_at": {"kind": "not_stated"}}}"#;
/// let thread: Thread = serde_json::from_str(text)?;
/// assert_eq!(thread.thread_spec.hand, Some(Hand::Right));
/// assert_eq!(thread.thread_spec.pitch, None); // Not looked up in a table.
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Thread {
    /// The shaft or the bore.
    pub faces: Vec<Pick>,
    /// The thread.
    pub thread_spec: ThreadSpec,
    /// The names of settings the source keeps with the step and Dutchman doesn't read.
    #[serde(default)]
    pub source_options: Vec<String>,
}

/// What the source states about a thread.
///
/// A field that is `None` is not stated, unless [`ThreadSpec::not_read`] names it: then the source
/// states something that Dutchman can't read.
///
/// ```
/// use dutchman_module::history::ThreadSpec;
/// let text = r#"{"standard": null, "fastener": null, "designation": "M10x1.5", "class": null,
///     "major_diameter": null, "minor_diameter": null, "pitch_diameter": null, "pitch": null,
///     "hand": null, "modeled": null, "internal": null, "length": {"kind": "not_stated"},
///     "starts_at": {"kind": "not_stated"}, "not_read": ["hand"]}"#;
/// let spec: ThreadSpec = serde_json::from_str(text)?;
/// assert_eq!(spec.hand, None);
/// assert_eq!(spec.not_read, ["hand"]); // It is stated, but Dutchman can't read it.
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ThreadSpec {
    /// The standard.
    #[serde(deserialize_with = "nullable")]
    pub standard: Option<String>,
    /// The kind of fastener the size is for.
    #[serde(deserialize_with = "nullable")]
    pub fastener: Option<String>,
    /// The size as the source writes it, such as `M10x1.5`.
    #[serde(deserialize_with = "nullable")]
    pub designation: Option<String>,
    /// The tolerance class or fit (`class` in the document).
    #[serde(rename = "class", deserialize_with = "nullable")]
    pub tolerance_class: Option<String>,
    /// The major diameter of the thread, not of the face it is on.
    #[serde(deserialize_with = "nullable")]
    pub major_diameter: Option<Dimension>,
    /// The minor diameter.
    #[serde(deserialize_with = "nullable")]
    pub minor_diameter: Option<Dimension>,
    /// The pitch diameter.
    #[serde(deserialize_with = "nullable")]
    pub pitch_diameter: Option<Dimension>,
    /// The pitch.
    #[serde(deserialize_with = "nullable")]
    pub pitch: Option<Dimension>,
    /// Which way it turns.
    #[serde(deserialize_with = "nullable")]
    pub hand: Option<Hand>,
    /// `Some(true)` when the body has the real grooves, and `Some(false)` when the thread is only
    /// a note on a smooth face.
    #[serde(deserialize_with = "nullable")]
    pub modeled: Option<bool>,
    /// `Some(true)` in a hole, `Some(false)` on a shaft.
    #[serde(deserialize_with = "nullable")]
    pub internal: Option<bool>,
    /// How far it goes.
    pub length: ThreadLength,
    /// Where a distance counts from.
    pub starts_at: ThreadStart,
    /// The names of the fields the source states and Dutchman can't read.
    #[serde(default)]
    pub not_read: Vec<String>,
}

words! {
    /// Which way a thread or a coil turns.
    ///
    /// ```
    /// use dutchman_module::history::Hand;
    /// assert_eq!(Hand::Left.as_str(), "left");
    /// ```
    Hand {
        /// Right-handed.
        Right = "right",
        /// Left-handed.
        Left = "left",
    }
}

kinds! {
    /// How far a thread goes.
    ///
    /// ```
    /// use dutchman_module::history::ThreadLength;
    /// let length: ThreadLength = serde_json::from_str(r#"{"kind": "standard_rule"}"#)?;
    /// assert_eq!(length, ThreadLength::StandardRule);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    ThreadLength, "the length of a thread", "kind" {
        /// The whole face, or the whole depth of the hole.
        Full = "full",
        /// The source takes it from the standard and doesn't state the number.
        StandardRule = "standard_rule",
        /// The source states it and Dutchman can't read it.
        NotDescribed = "not_described",
        /// The source doesn't state it.
        NotStated = "not_stated",
        /// This far.
        Distance(Distance) = "distance",
        /// Up to some faces.
        ToFaces(ToFaces) = "to_faces",
    }
}

/// A thread that ends at faces.
///
/// ```
/// use dutchman_module::history::ToFaces;
/// let end: ToFaces = serde_json::from_str(r#"{"faces": [], "offset": null}"#)?;
/// assert_eq!(end.offset, None);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ToFaces {
    /// The faces.
    pub faces: Vec<Pick>,
    /// How far from them it ends. The file doesn't state which side a positive one lies on.
    #[serde(deserialize_with = "nullable")]
    pub offset: Option<Dimension>,
}

kinds! {
    /// Where the length of a thread counts from.
    ///
    /// ```
    /// use dutchman_module::history::ThreadStart;
    /// let start: ThreadStart = serde_json::from_str(r#"{"kind": "hole_start"}"#)?;
    /// assert_eq!(start, ThreadStart::HoleStart);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    ThreadStart, "the start of a thread", "kind" {
        /// Where the depth of the hole counts from too.
        HoleStart = "hole_start",
        /// The file doesn't state everything about it.
        NotStated = "not_stated",
        /// The edges or faces the source names.
        Picks(Picks) = "picks",
    }
}

/// Picked edges or faces.
///
/// ```
/// use dutchman_module::history::Picks;
/// let picks: Picks = serde_json::from_str(r#"{"picks": []}"#)?;
/// assert!(picks.picks.is_empty());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Picks {
    /// The picks.
    pub picks: Vec<Pick>,
}
