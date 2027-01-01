//! Fillets, chamfers, walls, and drafts.

use serde::Deserialize;

use super::{Extrude, Faces, Pick, Revolve};
use crate::value::{both, kinds, nullable, words};
use crate::{Dimension, Vec3};

/// A fillet or a chamfer: sets of edges, each with its own size.
///
/// ```
/// use dutchman_module::history::{Blend, BlendSize};
/// let text = r#"{"sets": [{"edges": [], "along_tangent_edges": true,
///     "size": {"kind": "radius", "radius": {"value": 2, "unit": "mm"}}}]}"#;
/// let fillet: Blend = serde_json::from_str(text)?;
/// let BlendSize::Radius(size) = &fillet.sets[0].size else { panic!() };
/// assert_eq!(size.radius.value, 2.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Blend {
    /// The sets.
    pub sets: Vec<BlendSet>,
}

/// Some edges and the size they get.
///
/// ```
/// use dutchman_module::history::BlendSet;
/// let text = r#"{"edges": [], "along_tangent_edges": false,
///     "size": {"kind": "distance", "distance": {"value": 1, "unit": "mm"}}}"#;
/// let set: BlendSet = serde_json::from_str(text)?;
/// assert_eq!(set.flipped, None);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct BlendSet {
    /// The picked edges, each with how well it is known.
    pub edges: Vec<Pick>,
    /// Whether the source also runs on along every edge that continues a picked one smoothly.
    pub along_tangent_edges: bool,
    /// The size.
    pub size: BlendSize,
    /// Whether the two sides of a chamfer are swapped, when the source says it.
    pub flipped: Option<bool>,
}

kinds! {
    /// The size of a fillet or a chamfer.
    ///
    /// ```
    /// use dutchman_module::history::BlendSize;
    /// let text = r#"{"kind": "chord", "length": {"value": 3, "unit": "mm"}}"#;
    /// assert!(matches!(serde_json::from_str(text)?, BlendSize::Chord(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    BlendSize, "the size of an edge set", "kind" {
        /// A radius.
        Radius(RadiusSize) = "radius",
        /// The width of the fillet, straight across.
        Chord(ChordSize) = "chord",
        /// The same distance on both faces.
        Distance(Distance) = "distance",
        /// A distance on each face.
        TwoDistances(TwoDistances) = "two_distances",
        /// A distance on one face and the angle from it.
        DistanceAndAngle(DistanceAndAngle) = "distance_and_angle",
        /// A radius that changes along the edges. Only in a
        /// [`VariableFillet`](super::Operation::VariableFillet).
        Variable(VariableRadius) = "variable",
    }
}

/// A radius.
///
/// ```
/// use dutchman_module::history::RadiusSize;
/// let size: RadiusSize = serde_json::from_str(r#"{"radius": {"value": 2, "unit": "mm"}}"#)?;
/// assert_eq!(size.radius.value, 2.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RadiusSize {
    /// The radius.
    pub radius: Dimension,
}

/// The width of a fillet, straight across.
///
/// ```
/// use dutchman_module::history::ChordSize;
/// let size: ChordSize = serde_json::from_str(r#"{"length": {"value": 3, "unit": "mm"}}"#)?;
/// assert_eq!(size.length.value, 3.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ChordSize {
    /// The length of the chord.
    pub length: Dimension,
}

/// One distance.
///
/// ```
/// use dutchman_module::history::Distance;
/// let far: Distance = serde_json::from_str(r#"{"distance": {"value": 10, "unit": "mm"}}"#)?;
/// assert_eq!(far.distance.value, 10.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Distance {
    /// The distance.
    pub distance: Dimension,
}

/// A distance on each of the two faces beside an edge.
///
/// The document doesn't say yet which face the first one is measured on.
///
/// ```
/// use dutchman_module::history::TwoDistances;
/// let text = r#"{"first": {"value": 1, "unit": "mm"}, "second": {"value": 2, "unit": "mm"}}"#;
/// let size: TwoDistances = serde_json::from_str(text)?;
/// assert!(size.first.value < size.second.value);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TwoDistances {
    /// The first distance.
    pub first: Dimension,
    /// The second distance.
    pub second: Dimension,
}

/// A distance on one face and the angle from it.
///
/// ```
/// use dutchman_module::history::DistanceAndAngle;
/// let text = r#"{"distance": {"value": 1, "unit": "mm"},
///     "angle": {"value": 0.5, "unit": "rad"}}"#;
/// let size: DistanceAndAngle = serde_json::from_str(text)?;
/// assert_eq!(size.angle.value, 0.5);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct DistanceAndAngle {
    /// The distance.
    pub distance: Dimension,
    /// The angle.
    pub angle: Dimension,
}

/// A radius that changes along a chain of edges.
///
/// ```
/// use dutchman_module::history::{Between, VariableRadius};
/// let text = r#"{"between": "linear", "start": {"kind": "first_edge_start"}, "stations": [
///     {"at": {"along": "chain", "fraction": 0}, "radius": {"value": 2, "unit": "mm"}},
///     {"at": {"along": "chain", "fraction": 1}, "radius": {"value": 5, "unit": "mm"}}]}"#;
/// let radius: VariableRadius = serde_json::from_str(text)?;
/// assert_eq!((radius.between, radius.stations.len()), (Between::Linear, 2));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct VariableRadius {
    /// Where the radius is stated.
    pub stations: Vec<Station>,
    /// How it runs from one station to the next.
    pub between: Between,
    /// Where the chain begins.
    pub start: ChainStart,
}

/// A place on the edges and the radius there.
///
/// ```
/// use dutchman_module::history::Station;
/// let text = r#"{"at": {"along": "chain", "fraction": 0.5},
///     "radius": {"value": 2, "unit": "mm"}}"#;
/// let station: Station = serde_json::from_str(text)?;
/// assert_eq!(station.at.fraction, 0.5);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Station {
    /// The place.
    pub at: StationPlace,
    /// The radius there. It is never a diameter.
    pub radius: Dimension,
}

/// Where a station is.
///
/// The file doesn't say whether a fraction counts by length or by the curve's own parameter. On
/// lines and arcs the two are the same.
///
/// ```
/// use dutchman_module::history::{Along, StationPlace};
/// let place: StationPlace = serde_json::from_str(r#"{"along": "chain", "fraction": 1}"#)?;
/// assert_eq!((place.along, place.fraction), (Along::Chain, 1.0));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct StationPlace {
    /// What the fraction counts along.
    pub along: Along,
    /// 0 at the start, 1 at the end.
    pub fraction: f64,
    /// The edge, with [`Along::Edge`].
    pub edge: Option<Pick>,
}

words! {
    /// What the fraction of a station counts along.
    ///
    /// ```
    /// use dutchman_module::history::Along;
    /// assert_eq!(Along::Edge.as_str(), "edge");
    /// ```
    Along {
        /// The whole chain of the set's edges.
        Chain = "chain",
        /// One edge, from its `start` to its `end` as it is handed over.
        Edge = "edge",
    }
}

words! {
    /// How a changing radius runs from one station to the next.
    ///
    /// ```
    /// use dutchman_module::history::Between;
    /// assert_eq!(serde_json::from_str::<Between>(r#""not_stated""#)?, Between::NotStated);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Between {
        /// A straight blend between stations.
        Linear = "linear",
        /// One smooth surface through all of them.
        Smooth = "smooth",
        /// The source doesn't say.
        NotStated = "not_stated",
    }
}

kinds! {
    /// Where the chain of a changing radius begins.
    ///
    /// ```
    /// use dutchman_module::history::ChainStart;
    /// let start: ChainStart = serde_json::from_str(r#"{"kind": "vertex", "at": [0, 0, 5]}"#)?;
    /// assert!(matches!(start, ChainStart::Vertex(at) if at.at == [0.0, 0.0, 5.0]));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    ChainStart, "the start of an edge chain", "kind" {
        /// At the `start` of the first edge of the set, as that edge is handed over.
        FirstEdgeStart = "first_edge_start",
        /// At this vertex of the stored shape.
        Vertex(super::PointAt<Vec3>) = "vertex",
    }
}

/// An extrude that builds a wall about its profile instead of filling it.
///
/// ```
/// use dutchman_module::history::{Operation, WallThickness};
/// let text = r#"{"kind": "thin_extrude", "direction": [0, 0, 1], "start": {"kind": "profile"},
///     "profile": {"kind": "curves", "sketch": "k1", "curves": ["c1"]},
///     "first": {"kind": "distance", "distance": {"value": 10, "unit": "mm"}},
///     "effect": {"result": "new_body"},
///     "wall": {"thickness": {"kind": "both_sides", "total": {"value": 2, "unit": "mm"}},
///              "ends": null, "corners": null}}"#;
/// let Operation::ThinExtrude(thin) = serde_json::from_str(text)? else { panic!() };
/// assert!(matches!(thin.wall.thickness, WallThickness::BothSides(_)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct ThinExtrude {
    /// Everything a plain extrude has. Don't build it as a solid.
    pub extrude: Extrude,
    /// The wall.
    pub wall: Wall,
}

/// A revolve that builds a wall about its profile instead of filling it.
///
/// ```
/// use dutchman_module::history::Operation;
/// let text = r#"{"kind": "thin_revolve", "effect": {"result": "new_body"},
///     "profile": {"kind": "curves", "sketch": "k1", "curves": ["c1"]},
///     "axis": {"through": [0, 0, 0], "direction": [0, 1, 0]},
///     "first": {"kind": "angle", "angle": {"value": 3.14, "unit": "rad"}},
///     "wall": {"thickness": {"kind": "both_sides", "total": {"value": 2, "unit": "mm"}},
///              "ends": null, "corners": {"kind": "sharp"}}}"#;
/// let Operation::ThinRevolve(thin) = serde_json::from_str(text)? else { panic!() };
/// assert!(thin.wall.corners.is_some());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct ThinRevolve {
    /// Everything a plain revolve has. Don't build it as a solid.
    pub revolve: Revolve,
    /// The wall.
    pub wall: Wall,
}

#[derive(Deserialize)]
struct WithWall {
    wall: Wall,
}

impl<'de> Deserialize<'de> for ThinExtrude {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (extrude, with): (Extrude, WithWall) = both(deserializer)?;
        Ok(Self {
            extrude,
            wall: with.wall,
        })
    }
}

impl<'de> Deserialize<'de> for ThinRevolve {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (revolve, with): (Revolve, WithWall) = both(deserializer)?;
        Ok(Self {
            revolve,
            wall: with.wall,
        })
    }
}

/// A wall about a profile.
///
/// ```
/// use dutchman_module::history::Wall;
/// let text = r#"{"ends": {"kind": "merged"}, "corners": null, "thickness":
///     {"kind": "one_side", "side": "inside", "thickness": {"value": 2, "unit": "mm"}}}"#;
/// let wall: Wall = serde_json::from_str(text)?;
/// assert!(wall.ends.is_some() && wall.corners.is_none());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Wall {
    /// How thick it is, and on which side of the profile.
    pub thickness: WallThickness,
    /// What happens where the profile is open. `None`: the source doesn't say.
    #[serde(deserialize_with = "nullable")]
    pub ends: Option<WallEnds>,
    /// What happens at the corners. `None`: the source doesn't say.
    #[serde(deserialize_with = "nullable")]
    pub corners: Option<WallCorners>,
}

kinds! {
    /// How thick a wall is, and on which side of its profile.
    ///
    /// ```
    /// use dutchman_module::history::WallThickness;
    /// let text = r#"{"kind": "two_sides", "outside": {"value": 1, "unit": "mm"},
    ///     "inside": {"value": 2, "unit": "mm"}}"#;
    /// assert!(matches!(serde_json::from_str(text)?, WallThickness::TwoSides(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    WallThickness, "the thickness of a wall", "kind" {
        /// All of it on one side.
        OneSide(OneSide) = "one_side",
        /// Half of it on each side.
        BothSides(BothSides) = "both_sides",
        /// A thickness on each side.
        TwoSides(TwoSides) = "two_sides",
    }
}

/// A wall on one side of its profile.
///
/// ```
/// use dutchman_module::history::{OneSide, WallSide};
/// let text = r#"{"side": "left", "walk": "not_stated",
///     "thickness": {"value": 2, "unit": "mm"}}"#;
/// let wall: OneSide = serde_json::from_str(text)?;
/// assert_eq!(wall.side, WallSide::Left);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct OneSide {
    /// The side.
    pub side: WallSide,
    /// How thick it is.
    pub thickness: Dimension,
    /// Which way along the curve you walk, with `left` and `right`. The design doesn't state it,
    /// so don't guess the side.
    pub walk: Option<Walk>,
}

words! {
    /// The side of a profile a wall lies on.
    ///
    /// ```
    /// use dutchman_module::history::WallSide;
    /// assert_eq!(WallSide::Outside.as_str(), "outside");
    /// ```
    WallSide {
        /// Into the material a closed profile bounds.
        Inside = "inside",
        /// Away from it.
        Outside = "outside",
        /// Left of one open curve, seen with the sketch's normal pointing at you.
        Left = "left",
        /// Right of it.
        Right = "right",
    }
}

words! {
    /// Which way you walk a chain of curves to tell left from right.
    ///
    /// ```
    /// use dutchman_module::history::Walk;
    /// assert_eq!(Walk::NotStated.as_str(), "not_stated");
    /// ```
    Walk {
        /// Along the first curve from its start to its end, then on through the others as listed.
        AsListed = "as_listed",
        /// Nobody knows.
        NotStated = "not_stated",
    }
}

/// A wall with half of its thickness on each side of the profile.
///
/// ```
/// use dutchman_module::history::BothSides;
/// let wall: BothSides = serde_json::from_str(r#"{"total": {"value": 2, "unit": "mm"}}"#)?;
/// assert_eq!(wall.total.value / 2.0, 1.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct BothSides {
    /// The whole thickness.
    pub total: Dimension,
}

/// A wall with a thickness on each side of the profile.
///
/// ```
/// use dutchman_module::history::TwoSides;
/// let text = r#"{"outside": {"value": 1, "unit": "mm"}, "inside": {"value": 2, "unit": "mm"}}"#;
/// let wall: TwoSides = serde_json::from_str(text)?;
/// assert_eq!(wall.outside.value + wall.inside.value, 3.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TwoSides {
    /// Away from the material a closed profile bounds.
    pub outside: Dimension,
    /// Into it.
    pub inside: Dimension,
}

kinds! {
    /// What a wall does where its profile is open.
    ///
    /// ```
    /// use dutchman_module::history::WallEnds;
    /// assert_eq!(serde_json::from_str::<WallEnds>(r#"{"kind": "merged"}"#)?, WallEnds::Merged);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    WallEnds, "the ends of a wall", "kind" {
        /// Each end is closed with this thickness.
        Capped(CappedEnds) = "capped",
        /// The ends are merged.
        Merged = "merged",
    }
}

/// How thick the caps of a wall are.
///
/// ```
/// use dutchman_module::history::CappedEnds;
/// let caps: CappedEnds = serde_json::from_str(r#"{"thickness": {"value": 1, "unit": "mm"}}"#)?;
/// assert_eq!(caps.thickness.value, 1.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CappedEnds {
    /// The thickness of each cap.
    pub thickness: Dimension,
}

kinds! {
    /// What a wall does at the corners of its profile.
    ///
    /// ```
    /// use dutchman_module::history::WallCorners;
    /// let text = r#"{"kind": "round", "radius": {"value": 1, "unit": "mm"}}"#;
    /// assert!(matches!(serde_json::from_str(text)?, WallCorners::Round(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    WallCorners, "the corners of a wall", "kind" {
        /// They stay sharp.
        Sharp = "sharp",
        /// They are rounded.
        Round(RadiusSize) = "round",
    }
}

/// Faces tilted about a flat neutral face, which stays where it is.
///
/// ```
/// use dutchman_module::history::{Draft, Neutral};
/// let text = r#"{"faces": [], "pull": [0, 0, 1], "angle": {"value": 0.05, "unit": "rad"},
///     "neutral": {"kind": "plane", "faces": []}}"#;
/// let draft: Draft = serde_json::from_str(text)?;
/// assert!(matches!(draft.neutral, Neutral::Plane(_)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Draft {
    /// The faces that tilt.
    pub faces: Vec<Pick>,
    /// The face they tilt about.
    pub neutral: Neutral,
    /// The direction of the draft, of length 1.
    pub pull: Vec3,
    /// The tilt of the faces from `pull`. A positive angle removes material on the side of the
    /// neutral plane that `pull` points to, and a negative one adds material there.
    pub angle: Dimension,
}

kinds! {
    /// What the faces of a draft tilt about.
    ///
    /// ```
    /// use dutchman_module::history::Neutral;
    /// let text = r#"{"kind": "plane", "faces": []}"#;
    /// assert_eq!(serde_json::from_str::<Neutral>(text)?.kind(), "plane");
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Neutral, "the neutral of a draft", "kind" {
        /// A flat face. The list has one.
        Plane(Faces) = "plane",
    }
}
