//! Patterns and mirrors.

use serde::Deserialize;

use super::{Pick, SketchCurves};
use crate::value::{kinds, words};
use crate::{Axis, Dimension, Id, Vec3};

fn one() -> f64 {
    1.0
}

/// A pattern: something repeated in a layout.
///
/// ```
/// use dutchman_module::history::{Layout, Pattern, Repeats};
/// let text = r#"{"repeats": {"kind": "steps", "steps": ["s2"]}, "copies": "plain",
///     "result": "as_seed_steps", "count_includes_original": true, "layout": {"kind": "linear",
///     "runs": [{"direction": [1, 0, 0], "count": {"value": 3},
///               "spacing": {"kind": "pitch", "pitch": {"value": 10, "unit": "mm"}}}]}}"#;
/// let pattern: Pattern = serde_json::from_str(text)?;
/// let Layout::Linear(layout) = &pattern.layout else { panic!() };
/// assert_eq!(layout.runs[0].count.value, 3); // The original and 2 copies.
/// assert!(matches!(pattern.repeats, Repeats::Steps(_)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Pattern {
    /// What is repeated.
    pub repeats: Repeats,
    /// How each copy is made. Only when steps are repeated.
    pub copies: Option<Copies>,
    /// What the copies do to the bodies.
    pub result: RepeatResult,
    /// Where the copies go.
    pub layout: Layout,
    /// Always true in version 1: a count of 3 makes 2 copies.
    pub count_includes_original: bool,
    /// The names of settings the source keeps with the step and Dutchman doesn't read.
    #[serde(default)]
    pub source_options: Vec<String>,
}

/// One reflection. The original stays.
///
/// ```
/// use dutchman_module::history::{Mirror, RepeatResult};
/// let text = r#"{"repeats": {"kind": "bodies", "bodies": ["b1"]}, "result": "new_bodies",
///     "plane": {"through": [0, 0, 0], "normal": [1, 0, 0]}}"#;
/// let mirror: Mirror = serde_json::from_str(text)?;
/// assert_eq!(mirror.result, RepeatResult::NewBodies);
/// assert_eq!(mirror.plane.reflect([2.0, 1.0, 0.0]), [-2.0, 1.0, 0.0]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Mirror {
    /// What is reflected.
    pub repeats: Repeats,
    /// How the copy is made. Only when steps are repeated.
    pub copies: Option<Copies>,
    /// What the copy does to the bodies.
    pub result: RepeatResult,
    /// The mirror plane.
    pub plane: MirrorPlane,
    /// How closely the reflection is joined to its original, when the source states it.
    pub stitch_tolerance: Option<Dimension>,
}

/// A mirror plane.
///
/// ```
/// use dutchman_module::history::MirrorPlane;
/// let text = r#"{"through": [5, 0, 0], "normal": [1, 0, 0]}"#;
/// let plane: MirrorPlane = serde_json::from_str(text)?;
/// assert_eq!(plane.reflect([0.0, 0.0, 0.0]), [10.0, 0.0, 0.0]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct MirrorPlane {
    /// A point on it.
    pub through: Vec3,
    /// Its normal, of length 1.
    pub normal: Vec3,
}

kinds! {
    /// What a pattern or a mirror repeats.
    ///
    /// ```
    /// use dutchman_module::history::Repeats;
    /// let text = r#"{"kind": "faces", "faces": []}"#;
    /// assert!(matches!(serde_json::from_str(text)?, Repeats::Faces(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Repeats, "what is repeated", "kind" {
        /// Earlier steps: each copy does again what they did.
        Steps(RepeatedSteps) = "steps",
        /// Whole bodies.
        Bodies(RepeatedBodies) = "bodies",
        /// Picked faces.
        Faces(super::Faces) = "faces",
    }
}

/// Steps a pattern repeats.
///
/// ```
/// use dutchman_module::history::RepeatedSteps;
/// let seeds: RepeatedSteps = serde_json::from_str(r#"{"steps": ["s2"]}"#)?;
/// assert_eq!(seeds.steps, ["s2"]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct RepeatedSteps {
    /// The ids of the steps.
    pub steps: Vec<Id>,
}

/// Bodies a pattern repeats.
///
/// ```
/// use dutchman_module::history::RepeatedBodies;
/// let seeds: RepeatedBodies = serde_json::from_str(r#"{"bodies": ["b1"]}"#)?;
/// assert_eq!(seeds.bodies, ["b1"]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct RepeatedBodies {
    /// The ids of the bodies.
    pub bodies: Vec<Id>,
}

words! {
    /// How the copies of repeated steps are made.
    ///
    /// ```
    /// use dutchman_module::history::Copies;
    /// assert_eq!(Copies::Plain.as_str(), "plain");
    /// ```
    Copies {
        /// Each copy is the seed's result moved to its place, not rebuilt.
        Plain = "plain",
        /// The source doesn't say.
        NotStated = "not_stated",
    }
}

words! {
    /// What copies do to the bodies.
    ///
    /// ```
    /// use dutchman_module::history::RepeatResult;
    /// assert_eq!(RepeatResult::MergedWithSeed.as_str(), "merged_with_seed");
    /// ```
    RepeatResult {
        /// Each copy does what its seed step does: it adds, joins, or cuts.
        AsSeedSteps = "as_seed_steps",
        /// Copies of bodies join the body they came from.
        MergedWithSeed = "merged_with_seed",
        /// Copies of bodies are bodies of their own.
        NewBodies = "new_bodies",
        /// Each copy of the faces changes the body they are on, as the originals did.
        FacesRepeatedOnBody = "faces_repeated_on_body",
        /// The source doesn't say.
        NotStated = "not_stated",
    }
}

/// The copies a source leaves out. Each is named by its step along every run, where the original
/// is `[0]` or `[0, 0]`.
///
/// ```
/// let skipped: dutchman_module::history::Skipped = vec![vec![1, 0], vec![2, 1]];
/// assert!(skipped.contains(&vec![2, 1]));
/// ```
pub type Skipped = Vec<Vec<i64>>;

kinds! {
    /// Where the copies of a pattern go.
    ///
    /// A layout this crate doesn't know makes the whole step like `unread`: the copies would be
    /// missing or in the wrong place.
    ///
    /// ```
    /// use dutchman_module::history::Layout;
    /// let text = r#"{"kind": "points", "at": [[5, 0, 0]], "reference": {"kind": "centroid"}}"#;
    /// assert!(matches!(serde_json::from_str(text)?, Layout::Points(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Layout, "the layout of a pattern", "kind" {
        /// Along one or two directions.
        Linear(LinearLayout) = "linear",
        /// Around an axis.
        Circular(CircularLayout) = "circular",
        /// Along a path.
        Path(PathLayout) = "path",
        /// Like `linear`, with instances on both sides of the original.
        LinearArms(LinearArms) = "linear_arms",
        /// Like `circular`, with instances on both sides of the original.
        CircularArms(CircularArms) = "circular_arms",
        /// Like `path`, with instances on both sides of the original.
        PathArms(PathArms) = "path_arms",
        /// Several layouts, one after the other.
        Stages(StagesLayout) = "stages",
        /// One copy for each point.
        Points(PointsLayout) = "points",
        /// One copy for each row of sizes.
        Table(TableLayout) = "table",
    }
}

/// How many instances, with the original. Like a size, it names its parameter when it has one.
///
/// ```
/// use dutchman_module::history::InstanceCount;
/// let count: InstanceCount = serde_json::from_str(r#"{"value": 4, "parameter": "p1"}"#)?;
/// assert_eq!((count.value, count.factor), (4, 1.0));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct InstanceCount {
    /// The number of instances.
    pub value: u64,
    /// The parameter behind it.
    pub parameter: Option<Id>,
    /// What the parameter's value is multiplied by.
    #[serde(default = "one")]
    pub factor: f64,
}

/// A pattern along one or two directions.
///
/// ```
/// use dutchman_module::history::LinearLayout;
/// let text = r#"{"runs": [{"direction": [1, 0, 0], "count": {"value": 3}, "symmetric": true,
///     "spacing": {"kind": "span", "span": {"value": 20, "unit": "mm"}}}], "skipped": [[2]]}"#;
/// let layout: LinearLayout = serde_json::from_str(text)?;
/// assert!(layout.runs[0].symmetric);
/// assert_eq!(layout.skipped, [[2]]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct LinearLayout {
    /// One or two runs.
    pub runs: Vec<LinearRun>,
    /// How two runs go together.
    pub combine: Option<Combine>,
    /// The instances the source leaves out.
    #[serde(default)]
    pub skipped: Skipped,
}

/// One direction of a linear pattern. Instance k lies k steps along it from the original.
///
/// ```
/// use dutchman_module::history::LinearRun;
/// let text = r#"{"direction": [0, 1, 0], "count": {"value": 2},
///     "spacing": {"kind": "pitch", "pitch": {"value": 5, "unit": "mm"}}}"#;
/// let run: LinearRun = serde_json::from_str(text)?;
/// assert!(!run.symmetric);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct LinearRun {
    /// The direction, of length 1.
    pub direction: Vec3,
    /// How many instances, with the original.
    pub count: InstanceCount,
    /// How far apart they are, in millimeters.
    pub spacing: Spacing,
    /// Whether the run is centered on the original. Its count is then odd, and instance k lies at
    /// (k - (count - 1) / 2) times the pitch.
    #[serde(default)]
    pub symmetric: bool,
}

words! {
    /// How the two runs of a pattern go together.
    ///
    /// ```
    /// use dutchman_module::history::Combine;
    /// assert_eq!(Combine::EveryPair.as_str(), "every_pair");
    /// ```
    Combine {
        /// Every step of the first run with every step of the second.
        EveryPair = "every_pair",
        /// The second run repeats only the original.
        OneRunAtATime = "one_run_at_a_time",
    }
}

kinds! {
    /// How far apart the instances of a run are, in the form the source states.
    ///
    /// [`Spacing::offsets`] gives the place of each instance.
    ///
    /// ```
    /// use dutchman_module::history::Spacing;
    /// let text = r#"{"kind": "span", "span": {"value": 20, "unit": "mm"}}"#;
    /// let spacing: Spacing = serde_json::from_str(text)?;
    /// assert_eq!(spacing.offsets(3), Some(vec![0.0, 10.0, 20.0]));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Spacing, "the spacing of a pattern", "kind" {
        /// The distance between neighbors.
        Pitch(PitchSpacing) = "pitch",
        /// The distance from the first instance to the last.
        Span(SpanSpacing) = "span",
        /// Both. The count is then 1 + `span` / `pitch`.
        PitchAndSpan(PitchAndSpan) = "pitch_and_span",
        /// The distance from each instance to the next.
        Gaps(GapsSpacing) = "gaps",
        /// Evenly around a full turn, 2π / count apart. Only around an axis.
        FullTurn = "full_turn",
        /// The distance from the original to the last instance on each side. Only on an [`Arm`].
        SpanPerSide(SpanPerSide) = "span_per_side",
    }
}

/// The distance between neighbors.
///
/// ```
/// use dutchman_module::history::PitchSpacing;
/// let text = r#"{"pitch": {"value": 10, "unit": "mm"}}"#;
/// assert_eq!(serde_json::from_str::<PitchSpacing>(text)?.pitch.value, 10.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PitchSpacing {
    /// Millimeters, or radians around an axis.
    pub pitch: Dimension,
}

/// The distance from the first instance to the last.
///
/// ```
/// use dutchman_module::history::SpanSpacing;
/// let text = r#"{"span": {"value": 20, "unit": "mm"}}"#;
/// assert_eq!(serde_json::from_str::<SpanSpacing>(text)?.span.value, 20.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SpanSpacing {
    /// Millimeters, or radians around an axis.
    pub span: Dimension,
}

/// The distance between neighbors and the one from the first instance to the last.
///
/// ```
/// use dutchman_module::history::PitchAndSpan;
/// let text = r#"{"pitch": {"value": 10, "unit": "mm"}, "span": {"value": 20, "unit": "mm"}}"#;
/// let both: PitchAndSpan = serde_json::from_str(text)?;
/// assert_eq!(1.0 + both.span.value / both.pitch.value, 3.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PitchAndSpan {
    /// Between neighbors.
    pub pitch: Dimension,
    /// From the first instance to the last.
    pub span: Dimension,
}

/// The distance from each instance to the next. The count is one more than the list.
///
/// ```
/// use dutchman_module::history::GapsSpacing;
/// let text = r#"{"gaps": [{"value": 10, "unit": "mm"}, {"value": 4, "unit": "mm"}]}"#;
/// assert_eq!(serde_json::from_str::<GapsSpacing>(text)?.gaps.len(), 2);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct GapsSpacing {
    /// The distances, in order.
    pub gaps: Vec<Dimension>,
}

/// The distance from the original to the last instance on each side of it.
///
/// ```
/// use dutchman_module::history::SpanPerSide;
/// let text = r#"{"span": {"value": 20, "unit": "mm"}}"#;
/// assert_eq!(serde_json::from_str::<SpanPerSide>(text)?.pitch, None);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SpanPerSide {
    /// The distance. The pitch is this divided by the arm's `to`.
    pub span: Dimension,
    /// The distance between neighbors, when the source states it too.
    pub pitch: Option<Dimension>,
}

/// A pattern around an axis. Instance k is the original turned k steps, right-handed.
///
/// ```
/// use dutchman_module::history::{CircularLayout, Spacing};
/// let text = r#"{"axis": {"through": [0, 0, 0], "direction": [0, 0, 1]}, "count": {"value": 6},
///     "spacing": {"kind": "full_turn"}, "orientation": "turns_with_axis"}"#;
/// let layout: CircularLayout = serde_json::from_str(text)?;
/// assert_eq!(layout.spacing, Spacing::FullTurn);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CircularLayout {
    /// The axis.
    pub axis: Axis,
    /// How many instances, with the original.
    pub count: InstanceCount,
    /// How far apart they are, in radians.
    pub spacing: Spacing,
    /// Whether each copy turns with the layout.
    pub orientation: Orientation,
}

words! {
    /// Whether a copy turns on its way.
    ///
    /// ```
    /// use dutchman_module::history::Orientation;
    /// assert_eq!(Orientation::Fixed.as_str(), "fixed");
    /// ```
    Orientation {
        /// It turns about the axis with the layout.
        TurnsWithAxis = "turns_with_axis",
        /// It keeps the original's orientation and is only shifted.
        Fixed = "fixed",
        /// It turns with the tangent of the path.
        TurnsWithPath = "turns_with_path",
        /// It follows the Frenet frame of the path.
        Frenet = "frenet",
        /// The source doesn't say.
        NotStated = "not_stated",
    }
}

/// A pattern along a path.
///
/// ```
/// use dutchman_module::history::{PathDirection, PathLayout};
/// let text = r#"{"path": {"kind": "sketch", "sketch": "k1"}, "count": {"value": 4},
///     "spacing": {"kind": "pitch", "pitch": {"value": 9, "unit": "mm"}},
///     "measured": "arc_length_from_seed", "path_direction": "not_stated",
///     "orientation": "fixed"}"#;
/// let layout: PathLayout = serde_json::from_str(text)?;
/// assert_eq!(layout.path_direction, PathDirection::NotStated);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PathLayout {
    /// The path.
    pub path: PatternPath,
    /// How many instances, with the original.
    pub count: InstanceCount,
    /// How far apart they are, in millimeters along the path.
    pub spacing: Spacing,
    /// How distances are measured along the path.
    pub measured: Measured,
    /// Which way the run goes along the path.
    pub path_direction: PathDirection,
    /// Whether each copy keeps the original's orientation.
    pub orientation: Orientation,
}

kinds! {
    /// The path of a pattern.
    ///
    /// ```
    /// use dutchman_module::history::PatternPath;
    /// let text = r#"{"kind": "curves", "sketch": "k1", "curves": ["c1", "c2"]}"#;
    /// assert!(matches!(serde_json::from_str(text)?, PatternPath::Curves(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    PatternPath, "the path of a pattern", "kind" {
        /// A whole sketch.
        Sketch(WholeSketch) = "sketch",
        /// Some curves of a sketch.
        Curves(SketchCurves) = "curves",
    }
}

/// A whole sketch.
///
/// ```
/// use dutchman_module::history::WholeSketch;
/// let whole: WholeSketch = serde_json::from_str(r#"{"sketch": "k1"}"#)?;
/// assert_eq!(whole.sketch, "k1");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct WholeSketch {
    /// The sketch.
    pub sketch: Id,
}

words! {
    /// How distances along a pattern's path are measured.
    ///
    /// ```
    /// use dutchman_module::history::Measured;
    /// assert_eq!(Measured::ArcLengthFromSeed.as_str(), "arc_length_from_seed");
    /// ```
    Measured {
        /// The path's arc length from the original.
        ArcLengthFromSeed = "arc_length_from_seed",
    }
}

words! {
    /// Which way a path runs.
    ///
    /// ```
    /// use dutchman_module::history::PathDirection;
    /// assert_eq!(PathDirection::AsListed.as_str(), "as_listed");
    /// ```
    PathDirection {
        /// From the first of its curves or edges toward the next.
        AsListed = "as_listed",
        /// The file doesn't say, as with a single curve. Don't take it to run from its start to
        /// its end.
        NotStated = "not_stated",
    }
}

/// The instances of one arm. There is one at every whole step from `from` to `to`, and step 0 is
/// the original. Step k lies k times the pitch along the run.
///
/// ```
/// use dutchman_module::history::Arm;
/// let text = r#"{"from": -1, "to": 2, "count": {"value": 4},
///     "spacing": {"kind": "pitch", "pitch": {"value": 10, "unit": "mm"}}}"#;
/// let arm: Arm = serde_json::from_str(text)?;
/// assert_eq!(arm.offsets(), Some(vec![-10.0, 0.0, 10.0, 20.0]));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Arm {
    /// The first step, 0 or below.
    pub from: i64,
    /// The last step, 0 or above.
    pub to: i64,
    /// The number of instances from `from` to `to`, with the original.
    pub count: InstanceCount,
    /// The count for each side of a symmetric run, with the original, when the source counts so.
    pub count_per_side: Option<InstanceCount>,
    /// How far apart they are.
    pub spacing: Spacing,
}

/// One direction of a [`LinearArms`] layout.
///
/// ```
/// use dutchman_module::history::ArmsRun;
/// let run: ArmsRun = serde_json::from_str(r#"{"direction": [1, 0, 0], "arms": []}"#)?;
/// assert_eq!(run.direction, [1.0, 0.0, 0.0]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ArmsRun {
    /// The direction, of length 1.
    pub direction: Vec3,
    /// One arm, or two: the first goes along the run and the second against it. Both have the
    /// original, which exists once.
    pub arms: Vec<Arm>,
}

/// A linear pattern with instances on both sides of the original.
///
/// ```
/// use dutchman_module::history::{Combine, LinearArms};
/// let text = r#"{"runs": [{"direction": [1, 0, 0], "arms": []},
///     {"direction": [0, 1, 0], "arms": []}], "combine": "one_run_at_a_time"}"#;
/// let layout: LinearArms = serde_json::from_str(text)?;
/// assert_eq!(layout.combine, Some(Combine::OneRunAtATime));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct LinearArms {
    /// One or two runs.
    pub runs: Vec<ArmsRun>,
    /// How two runs go together.
    pub combine: Option<Combine>,
    /// The instances the source leaves out.
    #[serde(default)]
    pub skipped: Skipped,
}

/// A circular pattern with instances on both sides of the original.
///
/// ```
/// use dutchman_module::history::{CircularArms, Orientation};
/// let text = r#"{"axis": {"through": [0, 0, 0], "direction": [0, 0, 1]}, "arms": [],
///     "orientation": "fixed", "carried_point": "not_stated"}"#;
/// let layout: CircularArms = serde_json::from_str(text)?;
/// assert_eq!(layout.orientation, Orientation::Fixed);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CircularArms {
    /// The axis.
    pub axis: Axis,
    /// One or two arms.
    pub arms: Vec<Arm>,
    /// Whether each copy turns with the layout.
    pub orientation: Orientation,
    /// Which point of the original goes around the axis, with [`Orientation::Fixed`]. The file
    /// doesn't say, so how far a copy is shifted isn't known either.
    pub carried_point: Option<CarriedPoint>,
    /// The instances the source leaves out.
    #[serde(default)]
    pub skipped: Skipped,
}

words! {
    /// Which point of the original goes around the axis.
    ///
    /// ```
    /// use dutchman_module::history::CarriedPoint;
    /// assert_eq!(CarriedPoint::NotStated.as_str(), "not_stated");
    /// ```
    CarriedPoint {
        /// The file doesn't say.
        NotStated = "not_stated",
    }
}

/// A pattern along a path, with instances on both sides of the original.
///
/// ```
/// use dutchman_module::history::PathArms;
/// let text = r#"{"path": {"kind": "sketch", "sketch": "k1"}, "arms": [],
///     "measured": "arc_length_from_seed", "path_direction": "as_listed",
///     "orientation": "frenet"}"#;
/// assert!(serde_json::from_str::<PathArms>(text)?.skipped.is_empty());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PathArms {
    /// The path.
    pub path: PatternPath,
    /// One or two arms.
    pub arms: Vec<Arm>,
    /// How distances are measured along the path.
    pub measured: Measured,
    /// Which way the run goes along the path.
    pub path_direction: PathDirection,
    /// How a copy turns on its way.
    pub orientation: Orientation,
    /// The instances the source leaves out.
    #[serde(default)]
    pub skipped: Skipped,
}

/// Several layouts, applied in order: each stage repeats everything the ones before it made, with
/// the original.
///
/// ```
/// use dutchman_module::history::{Stage, StagesLayout};
/// let text = r#"{"stages": [{"kind": "mirror",
///     "plane": {"through": [0, 0, 0], "normal": [1, 0, 0]}}]}"#;
/// let layout: StagesLayout = serde_json::from_str(text)?;
/// assert!(matches!(layout.stages[0], Stage::Mirror(_)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct StagesLayout {
    /// The stages.
    pub stages: Vec<Stage>,
    /// The instances the source leaves out. The steps of all stages follow one another in one
    /// list, and the reflection of a mirror is step 1.
    #[serde(default)]
    pub skipped: Skipped,
}

kinds! {
    /// One stage of a [`StagesLayout`].
    ///
    /// ```
    /// use dutchman_module::history::Stage;
    /// let text = r#"{"kind": "linear_arms", "runs": []}"#;
    /// assert!(matches!(serde_json::from_str(text)?, Stage::LinearArms(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Stage, "a stage of a pattern", "kind" {
        /// Along one or two directions.
        LinearArms(LinearArms) = "linear_arms",
        /// Around an axis.
        CircularArms(CircularArms) = "circular_arms",
        /// Along a path.
        PathArms(PathArms) = "path_arms",
        /// One reflection.
        Mirror(MirrorStage) = "mirror",
    }
}

/// A stage that reflects everything before it.
///
/// ```
/// use dutchman_module::history::MirrorStage;
/// let text = r#"{"plane": {"through": [0, 0, 0], "normal": [1, 0, 0]}}"#;
/// assert_eq!(serde_json::from_str::<MirrorStage>(text)?.stitch_tolerance, None);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct MirrorStage {
    /// The mirror plane.
    pub plane: MirrorPlane,
    /// How closely the reflection is joined to its original, when the source states it.
    pub stitch_tolerance: Option<Dimension>,
}

/// One copy for each point, besides the original.
///
/// ```
/// use dutchman_module::history::{CopyReference, PointsLayout};
/// let text = r#"{"at": [[5, 0, 0], [9, 0, 0]], "reference": {"kind": "point", "at": [0, 0, 0]}}"#;
/// let layout: PointsLayout = serde_json::from_str(text)?;
/// assert_eq!(layout.at.len(), 2);
/// assert!(matches!(layout.reference, CopyReference::Point(_)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PointsLayout {
    /// Where the reference of each copy lands.
    pub at: Vec<Vec3>,
    /// What of the original lands on the point.
    pub reference: CopyReference,
    /// The copies the source leaves out. The copy at the first point is 1.
    #[serde(default)]
    pub skipped: Skipped,
}

kinds! {
    /// What of the original lands on each point of a [`PointsLayout`].
    ///
    /// ```
    /// use dutchman_module::history::CopyReference;
    /// let text = r#"{"kind": "not_stated"}"#;
    /// assert_eq!(serde_json::from_str::<CopyReference>(text)?, CopyReference::NotStated);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    CopyReference, "the reference of a pattern", "kind" {
        /// This point.
        Point(super::PointAt<Vec3>) = "point",
        /// Its centroid.
        Centroid = "centroid",
        /// The source doesn't say.
        NotStated = "not_stated",
    }
}

/// One copy for each row of sizes. Where a copy goes follows from its sizes.
///
/// ```
/// use dutchman_module::history::TableLayout;
/// let text = r#"{"parameters": ["p1", "p2"], "rows": [{"instance": 1,
///     "values": [{"value": 5, "unit": "mm"}, null]}]}"#;
/// let table: TableLayout = serde_json::from_str(text)?;
/// assert_eq!(table.rows[0].values[1], None); // This copy keeps the original's value.
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TableLayout {
    /// The parameters whose values the rows have.
    pub parameters: Vec<Id>,
    /// The copies.
    pub rows: Vec<TableRow>,
    /// The copies the source leaves out, by their `instance`.
    #[serde(default)]
    pub skipped: Skipped,
}

/// One copy of a [`TableLayout`].
///
/// ```
/// use dutchman_module::history::TableRow;
/// let row: TableRow = serde_json::from_str(r#"{"instance": 3, "values": [null]}"#)?;
/// assert_eq!(row.instance, 3);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TableRow {
    /// The number of the copy.
    pub instance: i64,
    /// The value of each parameter, in the order of the table's `parameters`. `None` keeps the
    /// original's value.
    pub values: Vec<Option<Dimension>>,
}
