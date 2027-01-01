//! `dutchman.assembly/1`: the parts of an assembly, where each one is placed, and the joints.
//!
//! The types follow `docs/module-assembly.md`, which says what each field means. This document
//! describes one level. A sub-assembly has a folder of its own with its own `assembly.json`, and
//! [`Handover::placed_instances`](crate::Handover::placed_instances) puts all levels together.

use serde::de::Deserializer;
use serde::Deserialize;

use crate::value::{both, kinds, nullable, words};
use crate::{Counted, Error, Field, Id, Source, Units, Vec3};

/// The schema name of `assembly.json`.
///
/// ```
/// assert_eq!(dutchman_module::assembly::SCHEMA, "dutchman.assembly/1");
/// ```
pub const SCHEMA: &str = "dutchman.assembly/1";

/// Ids of instances from the top assembly down. The first is in this `assembly.json`, and each
/// next one is in the `assembly.json` of the folder that the one before uses.
///
/// ```
/// let bolt_in_lid: dutchman_module::assembly::InstancePath =
///     vec!["instance-2".to_owned(), "instance-1".to_owned()];
/// assert_eq!(bolt_in_lid.len(), 2);
/// ```
pub type InstancePath = Vec<Id>;

/// A whole `assembly.json`.
///
/// ```
/// use dutchman_module::assembly::Assembly;
/// let assembly = Assembly::from_json(br#"{"schema": "dutchman.assembly/1", "name": "frame",
///     "source": {"format": "inventor_assembly"}, "units": {"length": "mm", "angle": "rad"},
///     "parts": [], "own_part": null, "instances": [], "held": [],
///     "joints": "not_described", "joints_in_source": 0}"#)?;
/// assert!(assembly.joint_list.is_empty());
/// assert_eq!(assembly.held_in_source, None); // The document doesn't say.
/// # Ok::<(), dutchman_module::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Assembly {
    /// Always [`SCHEMA`].
    pub schema: String,
    /// The assembly's display name.
    pub name: String,
    /// Where it came from.
    pub source: Source,
    /// Millimeters and radians.
    pub units: Units,
    /// The distinct parts.
    pub parts: Vec<Part>,
    /// The part that holds the assembly's own loose bodies. `None`: it has none.
    #[serde(deserialize_with = "nullable")]
    pub own_part: Option<Id>,
    /// Every placement of a part, and then every placement the file records that we could not
    /// place.
    pub instances: Vec<Instance>,
    /// The instances the source holds where they are.
    pub held: Vec<InstancePath>,
    /// How many held paths the file records. When it is more than `held` has, some are left out.
    pub held_in_source: Option<u64>,
    /// Whether the document has joints.
    pub joints: Joints,
    /// How many joints we found.
    pub joints_in_source: u64,
    /// Every joint we found, also the ones we can't describe.
    #[serde(default)]
    pub joint_list: Vec<Joint>,
    /// The instances a joint fixes to the ground. The ones in `held` are fixed too.
    #[serde(default)]
    pub grounded: Vec<InstancePath>,
}

impl Assembly {
    /// Reads an assembly from the bytes of an `assembly.json`. It checks the schema and the units.
    ///
    /// ```
    /// use dutchman_module::assembly::Assembly;
    /// let other = Assembly::from_json(br#"{"schema": "dutchman.history/1"}"#).unwrap_err();
    /// assert!(other.to_string().contains("dutchman.history/1"));
    /// ```
    pub fn from_json(bytes: &[u8]) -> Result<Self, Error> {
        let assembly: Self = crate::folder::document(bytes, SCHEMA)?;
        crate::folder::known_units(&assembly.units)?;
        Ok(assembly)
    }

    /// The part with this id.
    ///
    /// ```
    /// # use dutchman_module::assembly::Assembly;
    /// # let assembly = Assembly::from_json(br#"{"schema": "dutchman.assembly/1", "name": "a",
    /// #     "source": {"format": "x"}, "units": {"length": "mm", "angle": "rad"}, "parts": [],
    /// #     "own_part": null, "instances": [], "held": [], "joints": "not_described",
    /// #     "joints_in_source": 0}"#)?;
    /// assert!(assembly.part("no such part").is_none());
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn part(&self, id: &str) -> Option<&Part> {
        self.parts.iter().find(|part| part.id == id)
    }

    /// The instance with this id, on this level.
    ///
    /// ```
    /// # use dutchman_module::assembly::Assembly;
    /// # let assembly = Assembly::from_json(br#"{"schema": "dutchman.assembly/1", "name": "a",
    /// #     "source": {"format": "x"}, "units": {"length": "mm", "angle": "rad"}, "parts": [],
    /// #     "own_part": null, "instances": [{"id": "left-out-1", "name": null, "part": null,
    /// #     "state": "unread", "reason": "not found"}], "held": [], "joints": "not_described",
    /// #     "joints_in_source": 0}"#)?;
    /// // A placement we could not place stays in the list, with the reason.
    /// let lost = assembly.instance("left-out-1");
    /// assert!(lost.is_some_and(|lost| lost.placement.is_none() && lost.reason.is_some()));
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn instance(&self, id: &str) -> Option<&Instance> {
        self.instances.iter().find(|instance| instance.id == id)
    }
}

words! {
    /// Whether an assembly document has joints.
    ///
    /// ```
    /// use dutchman_module::assembly::Joints;
    /// assert_eq!(Joints::NotDescribed.as_str(), "not_described");
    /// ```
    Joints {
        /// They are in [`Assembly::joint_list`].
        InJointList = "in_joint_list",
        /// We found none. That doesn't prove the file has none.
        NotDescribed = "not_described",
    }
}

kinds! {
    /// What a part is.
    ///
    /// ```
    /// use dutchman_module::assembly::PartKind;
    /// let kind: PartKind = serde_json::from_str(r#"{"kind": "assembly"}"#)?;
    /// assert_eq!(kind, PartKind::Assembly);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    PartKind, "a part", "kind" {
        /// A single part.
        Part = "part",
        /// A sub-assembly. Its folder has an `assembly.json` of its own.
        Assembly = "assembly",
    }
}

words! {
    /// Whether a part has a folder.
    ///
    /// ```
    /// use dutchman_module::assembly::PartState;
    /// assert_eq!(PartState::HandedOver.as_str(), "handed_over");
    /// ```
    PartState {
        /// It has one.
        HandedOver = "handed_over",
        /// It has none, and [`Part::reason`] says why.
        Unread = "unread",
    }
}

/// A distinct part of an assembly.
///
/// ```
/// use dutchman_module::{assembly::Part, Field};
/// let text = r#"{"id": "part-1", "name": "lid", "kind": "part", "state": "handed_over",
///     "folder": "parts/part-1", "history_withheld": null}"#;
/// let lid: Part = serde_json::from_str(text)?;
/// assert_eq!(lid.history_withheld, Field::Null); // Its history is its own.
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// Its id, which instances name.
    pub id: Id,
    /// What the source calls it.
    pub name: String,
    /// A part, or a sub-assembly.
    pub kind: PartKind,
    /// The component definition it was built from. `None`: not stated.
    pub definition: Option<String>,
    /// What identifies its source. `None`: not stated.
    pub identity: Option<String>,
    /// Whether it has a folder.
    pub state: PartState,
    /// Its folder, relative to the one with `assembly.json`. `None`: it is unread.
    /// [`Handover::part`](crate::Handover::part) opens it.
    pub folder: Option<String>,
    /// The steps of its history. `None`: it is unread.
    pub steps: Option<Counted>,
    /// Why it is unread, ready to show to a person.
    pub reason: Option<String>,
    /// Why its history has no steps. `Null`: the history is the part's own. `Missing`: the part is
    /// unread. A value: the source keeps one history for the whole design, and we don't know
    /// which steps are this part's.
    pub history_withheld: Field<String>,
}

impl<'de> Deserialize<'de> for Part {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Beside {
            id: Id,
            name: String,
            definition: Option<String>,
            identity: Option<String>,
            state: PartState,
            #[serde(deserialize_with = "nullable")]
            folder: Option<String>,
            steps: Option<Counted>,
            reason: Option<String>,
            #[serde(default)]
            history_withheld: Field<String>,
        }
        let (beside, kind): (Beside, PartKind) = both(deserializer)?;
        Ok(Self {
            id: beside.id,
            name: beside.name,
            kind,
            definition: beside.definition,
            identity: beside.identity,
            state: beside.state,
            folder: beside.folder,
            steps: beside.steps,
            reason: beside.reason,
            history_withheld: beside.history_withheld,
        })
    }
}

words! {
    /// Whether an instance has a place.
    ///
    /// ```
    /// use dutchman_module::assembly::InstanceState;
    /// assert_eq!(InstanceState::Placed.as_str(), "placed");
    /// ```
    InstanceState {
        /// It has one.
        Placed = "placed",
        /// It has none, and [`Instance::reason`] says why.
        Unread = "unread",
    }
}

/// One placement of a part.
///
/// ```
/// use dutchman_module::{assembly::Instance, Field};
/// let text = r#"{"id": "left-out-1", "name": "cover:1", "part": null, "state": "unread",
///     "reason": "cover.ipt: not found", "file": "cover.ipt", "stage": "input"}"#;
/// let lost: Instance = serde_json::from_str(text)?;
/// assert_eq!(lost.file, Field::Value("cover.ipt".to_owned()));
/// assert_eq!(lost.placement, None);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Instance {
    /// Its id, which paths name.
    pub id: Id,
    /// The occurrence's name in the source. `None`: not stated.
    #[serde(deserialize_with = "nullable")]
    pub name: Option<String>,
    /// The part it uses. `None`: we could not place it, and don't know its part.
    #[serde(deserialize_with = "nullable")]
    pub part: Option<Id>,
    /// `false` when the source hides or suppresses it, or hides every body of its part. It is
    /// placed all the same. `None`: the document doesn't say.
    pub visible: Option<bool>,
    /// Whether it has a place.
    pub state: InstanceState,
    /// Its place in the assembly that holds it, which is not always the top one. `None`: unread.
    pub placement: Option<Placement>,
    /// Whether the axes of `placement` are left-handed. They are given as stored.
    #[serde(default)]
    pub mirrored: bool,
    /// Why it is unread, ready to show to a person.
    pub reason: Option<String>,
    /// The part's file name. `Missing`: this is not a placement that was left out. `Null`: it is,
    /// and the source names no file.
    #[serde(default)]
    pub file: Field<String>,
    /// Where in reading it was lost. Only on a placement that was left out.
    pub stage: Option<String>,
}

/// Where a part is: its origin and its axes, in the assembly that holds it.
///
/// The axes are stored as they are, so they can be left-handed ([`is_mirrored`](Self::is_mirrored)).
///
/// ```
/// use dutchman_module::assembly::Placement;
/// // Turned a quarter around z, and then moved 10 mm along x.
/// let text = r#"{"origin": [10, 0, 0], "x_axis": [0, 1, 0], "y_axis": [-1, 0, 0],
///     "z_axis": [0, 0, 1]}"#;
/// let placement: Placement = serde_json::from_str(text)?;
/// assert_eq!(placement.to_parent([2.0, 0.0, 0.0]), [10.0, 2.0, 0.0]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Placement {
    /// Where the part's `[0, 0, 0]` is.
    pub origin: Vec3,
    /// Where the part's x axis points.
    pub x_axis: Vec3,
    /// Where the part's y axis points.
    pub y_axis: Vec3,
    /// Where the part's z axis points.
    pub z_axis: Vec3,
}

words! {
    /// Which motions a joint leaves free. See the table in `docs/module-assembly.md`.
    ///
    /// ```
    /// use dutchman_module::assembly::JointType;
    /// assert_eq!(JointType::PinSlot.as_str(), "pin_slot");
    /// ```
    JointType {
        /// None.
        Rigid = "rigid",
        /// Turns about the axis.
        Revolute = "revolute",
        /// Slides along the axis.
        Slider = "slider",
        /// Turns about the axis and slides along it.
        Cylindrical = "cylindrical",
        /// Turns about the axis and slides along [`Joint::slide_direction`].
        PinSlot = "pin_slot",
        /// Slides in the plane across the axis and turns about it.
        Planar = "planar",
        /// Turns every way about the origin.
        Ball = "ball",
        /// None: the second side is fixed to the assembly. It has no frames.
        Ground = "ground",
    }
}

words! {
    /// Whether a joint is described.
    ///
    /// ```
    /// use dutchman_module::assembly::JointState;
    /// assert_eq!(JointState::Described.as_str(), "described");
    /// ```
    JointState {
        /// It is.
        Described = "described",
        /// It is not, and [`Joint::reason`] says why.
        Unread = "unread",
    }
}

/// A joint between two instances.
///
/// ```
/// use dutchman_module::{assembly::Joint, Field};
/// let text = r#"{"id": "joint-2", "source_id": null, "name": "Gears", "type": null,
///     "suppressed": null, "locked": null, "state": "unread",
///     "reason": "joints of its kind aren't described yet"}"#;
/// let gears: Joint = serde_json::from_str(text)?;
/// assert_eq!(gears.joint_type, None); // We have no word for it.
/// assert_eq!(gears.position, Field::Missing); // An unread joint has none of these fields.
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Joint {
    /// Its id.
    pub id: Id,
    /// Its id in the source. Copies of one design that is inserted more than once share it.
    #[serde(deserialize_with = "nullable")]
    pub source_id: Option<String>,
    /// Its name in the source.
    #[serde(deserialize_with = "nullable")]
    pub name: Option<String>,
    /// What it leaves free. `None`: we have no word for it.
    #[serde(rename = "type", deserialize_with = "nullable")]
    pub joint_type: Option<JointType>,
    /// Whether it is suppressed. `None`: the file doesn't say.
    #[serde(deserialize_with = "nullable")]
    pub suppressed: Option<bool>,
    /// Whether it is locked. `None`: the file doesn't say, or we can't read it.
    #[serde(deserialize_with = "nullable")]
    pub locked: Option<bool>,
    /// Whether it is described.
    pub state: JointState,
    /// Why it is unread, ready to show to a person.
    pub reason: Option<String>,
    /// Its first side.
    pub first: Option<JointSide>,
    /// Its second side.
    pub second: Option<JointSide>,
    /// The way the slot of a [`JointType::PinSlot`] runs.
    pub slide_direction: Option<Vec3>,
    /// Where each free motion is now. `Null`: the joint has none, or it is suppressed and doesn't
    /// hold its parts. `Missing`: the joint is unread, or fixes a part to the ground.
    #[serde(default)]
    pub position: Field<JointPosition>,
    /// The limits the file states.
    pub limits: Option<JointLimits>,
    /// Only there when the file states a rest position.
    pub rest_position: Option<RestPosition>,
}

/// One side of a joint.
///
/// ```
/// use dutchman_module::assembly::JointSide;
/// let ground: JointSide = serde_json::from_str(r#"{"instance": []}"#)?;
/// assert!(ground.instance.is_empty()); // The assembly itself.
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct JointSide {
    /// The instance on this side. An empty path is the assembly itself.
    pub instance: InstancePath,
    /// The joint's frame on this side. A joint that fixes a part to the ground has none.
    pub frame: Option<JointFrame>,
}

/// The frame of a joint on one side, in the space of this assembly and where the part is now.
///
/// ```
/// use dutchman_module::assembly::JointFrame;
/// let text = r#"{"origin": [30, 0, 0], "axis": [0, 0, 1], "second_direction": [1, 0, 0]}"#;
/// let frame: JointFrame = serde_json::from_str(text)?;
/// assert_eq!(frame.origin, [30.0, 0.0, 0.0]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct JointFrame {
    /// Where it is.
    pub origin: Vec3,
    /// The axis that motions turn about or slide along, of length 1.
    pub axis: Vec3,
    /// The direction turns are measured from, of length 1 and across `axis`.
    pub second_direction: Vec3,
}

/// Where the free motions of a joint are now. Each is only there when the joint has that motion.
///
/// ```
/// use dutchman_module::assembly::JointPosition;
/// let hinge: JointPosition = serde_json::from_str(r#"{"turn": 0.5}"#)?;
/// assert_eq!((hinge.turn, hinge.slide), (Some(0.5), None));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct JointPosition {
    /// The angle from the first `second_direction` to the second one, right-handed about the first
    /// axis.
    pub turn: Option<f64>,
    /// How far the second origin is from the first, along the first axis or the slot.
    pub slide: Option<f64>,
    /// How far the second origin is from the first, along the first `second_direction` and along
    /// `axis` × `second_direction`.
    pub shift: Option<[f64; 2]>,
}

/// The limits of a joint, measured like its [`JointPosition`].
///
/// ```
/// use dutchman_module::assembly::JointLimits;
/// let limits: JointLimits = serde_json::from_str(r#"{"turn": {"max": 1.5}}"#)?;
/// let turn = limits.turn.unwrap();
/// assert_eq!((turn.min, turn.max), (None, Some(1.5))); // No lower limit is stated.
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct JointLimits {
    /// The limits of the turn.
    pub turn: Option<Range>,
    /// The limits of the slide.
    pub slide: Option<Range>,
}

/// The limits of one motion.
///
/// ```
/// let range: dutchman_module::assembly::Range = serde_json::from_str(r#"{"min": 0}"#)?;
/// assert_eq!(range.max, None);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Range {
    /// The lowest value. `None`: not stated.
    pub min: Option<f64>,
    /// The highest value. `None`: not stated.
    pub max: Option<f64>,
}

words! {
    /// What we know of a joint's rest position.
    ///
    /// ```
    /// use dutchman_module::assembly::RestPosition;
    /// assert_eq!(RestPosition::NotDescribed.as_str(), "not_described");
    /// ```
    RestPosition {
        /// The file states one, and we don't describe it yet.
        NotDescribed = "not_described",
    }
}
