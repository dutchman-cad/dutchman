//! `dutchman.history/1`: the steps, sketches, parameters, and bodies of one design.
//!
//! The types follow `docs/module-history.md`, which says what each field means. Lengths are in
//! millimeters and angles in radians.
//!
//! What the source doesn't state stays visible. A field that is `None` is missing or `null`, and
//! its description says what that means. A word such as `not_stated` is a value of its own.
//!
//! ```
//! use dutchman_module::history::{History, Operation};
//! let history = History::from_json(br#"{
//!     "schema": "dutchman.history/1",
//!     "source": {"format": "freecad_document", "name": "part"},
//!     "units": {"length": "mm", "angle": "rad"},
//!     "state": "read", "parameters": [], "sketches": [], "bodies": [], "notes": [],
//!     "steps": [{"id": "s1", "name": "Import", "suppressed": null, "rolled_back": false,
//!                "operation": {"kind": "stored_shape"}}]
//! }"#)?;
//! assert_eq!(history.steps[0].operation, Operation::StoredShape);
//! # Ok::<(), dutchman_module::Error>(())
//! ```

mod additional;
pub use additional::*;
mod blend;
mod body;
mod hole;
mod pattern;
mod pick;
mod profile;
mod sheet;
mod sketch;
mod step;
mod sweep;
mod unknown;

pub use blend::*;
pub use body::*;
pub use hole::*;
pub use pattern::*;
pub use pick::*;
pub use profile::*;
pub use sheet::*;
pub use sketch::*;
pub use step::*;
pub use sweep::*;

use serde::de::Deserializer;
use serde::Deserialize;
use serde_json::Value;

use crate::value::words;
use crate::{Error, Id, Source, Unit, Units};

/// The schema name of `history.json`.
///
/// ```
/// assert_eq!(dutchman_module::history::SCHEMA, "dutchman.history/1");
/// ```
pub const SCHEMA: &str = "dutchman.history/1";

words! {
    /// How much of the history Dutchman could describe.
    ///
    /// ```
    /// use dutchman_module::history::State;
    /// assert_eq!(serde_json::from_str::<State>(r#""partial""#)?, State::Partial);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    State {
        /// Every step is described.
        Read = "read",
        /// At least one step is `unread`.
        Partial = "partial",
        /// There are no steps. [`History::reason`] says why.
        None = "none",
    }
}

/// A whole `history.json`.
///
/// [`History::from_json`] reads one.
///
/// ```
/// use dutchman_module::history::{History, State};
/// let text = r#"{"schema": "dutchman.history/1", "source": {"format": "step"},
///     "units": {"length": "mm", "angle": "rad"}, "state": "none",
///     "reason": "the file holds no history", "parameters": [], "sketches": [], "steps": [],
///     "bodies": [], "notes": []}"#;
/// let history = History::from_json(text.as_bytes())?;
/// assert_eq!(history.state, State::None);
/// assert_eq!(history.reason.as_deref(), Some("the file holds no history"));
/// # Ok::<(), dutchman_module::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct History {
    /// Always [`SCHEMA`].
    pub schema: String,
    /// Where the design came from.
    pub source: Source,
    /// Millimeters and radians.
    pub units: Units,
    /// How much of the history is described.
    pub state: State,
    /// Why there are no steps. Only with [`State::None`].
    pub reason: Option<String>,
    /// The design's parameters.
    pub parameters: Vec<Parameter>,
    /// The flat sketches.
    pub sketches: Vec<Sketch>,
    /// The 3D sketches. The document leaves the list out when there are none.
    #[serde(default)]
    pub sketches_3d: Vec<Sketch3d>,
    /// The sheet-metal rules. The document leaves the list out when there are none.
    #[serde(default)]
    pub sheet_rules: Vec<SheetRule>,
    /// Every step of the source's timeline, in the source's order.
    pub steps: Vec<Step>,
    /// The bodies of the final shape.
    pub bodies: Vec<Body>,
    /// What was assumed, approximated, or left out while the file was read.
    pub notes: Vec<Note>,
}

impl History {
    /// Reads a history from the bytes of a `history.json`. It checks the schema and the units.
    ///
    /// ```
    /// use dutchman_module::history::History;
    /// let newer = History::from_json(br#"{"schema": "dutchman.history/2"}"#).unwrap_err();
    /// assert!(newer.to_string().contains("dutchman.history/2"));
    /// ```
    pub fn from_json(bytes: &[u8]) -> Result<Self, Error> {
        let history: Self = crate::folder::document(bytes, SCHEMA)?;
        crate::folder::known_units(&history.units)?;
        Ok(history)
    }

    /// The step with this id.
    ///
    /// ```
    /// # use dutchman_module::history::History;
    /// # let history = History::from_json(br#"{"schema": "dutchman.history/1",
    /// #     "source": {"format": "x"}, "units": {"length": "mm", "angle": "rad"}, "state": "none",
    /// #     "parameters": [], "sketches": [], "steps": [], "bodies": [], "notes": []}"#)?;
    /// assert!(history.step("no such step").is_none());
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn step(&self, id: &str) -> Option<&Step> {
        self.steps.iter().find(|step| step.id == id)
    }

    /// The flat sketch with this id.
    ///
    /// ```
    /// # use dutchman_module::history::History;
    /// # let history = History::from_json(br#"{"schema": "dutchman.history/1",
    /// #     "source": {"format": "x"}, "units": {"length": "mm", "angle": "rad"}, "state": "none",
    /// #     "parameters": [], "sketches": [{"id": "k", "plane": null, "curves": [],
    /// #     "constraints": []}], "steps": [], "bodies": [], "notes": []}"#)?;
    /// // This sketch has no stated position, so it can't be put in the model.
    /// assert!(history.sketch("k").is_some_and(|sketch| sketch.plane.is_none()));
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn sketch(&self, id: &str) -> Option<&Sketch> {
        self.sketches.iter().find(|sketch| sketch.id == id)
    }

    /// The 3D sketch with this id.
    ///
    /// ```
    /// # use dutchman_module::history::History;
    /// # let history = History::from_json(br#"{"schema": "dutchman.history/1",
    /// #     "source": {"format": "x"}, "units": {"length": "mm", "angle": "rad"}, "state": "none",
    /// #     "parameters": [], "sketches": [], "steps": [], "bodies": [], "notes": []}"#)?;
    /// // A design without 3D sketches has no `sketches_3d` at all.
    /// assert!(history.sketch_3d("k").is_none());
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn sketch_3d(&self, id: &str) -> Option<&Sketch3d> {
        self.sketches_3d.iter().find(|sketch| sketch.id == id)
    }

    /// The parameter with this id.
    ///
    /// ```
    /// # use dutchman_module::history::{History, ParameterValue};
    /// # let history = History::from_json(br#"{"schema": "dutchman.history/1",
    /// #     "source": {"format": "x"}, "units": {"length": "mm", "angle": "rad"}, "state": "none",
    /// #     "parameters": [{"id": "p", "value": 4}], "sketches": [], "steps": [], "bodies": [],
    /// #     "notes": []}"#)?;
    /// let width = history.parameter("p").map(|parameter| &parameter.value);
    /// assert_eq!(width, Some(&ParameterValue::Number(4.0)));
    /// # Ok::<(), dutchman_module::Error>(())
    /// ```
    pub fn parameter(&self, id: &str) -> Option<&Parameter> {
        self.parameters.iter().find(|parameter| parameter.id == id)
    }
}

/// The value of a parameter.
///
/// ```
/// use dutchman_module::history::ParameterValue;
/// assert_eq!(serde_json::from_str::<ParameterValue>("null")?, ParameterValue::NotStated);
/// assert_eq!(serde_json::from_str::<ParameterValue>("2.5")?, ParameterValue::Number(2.5));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub enum ParameterValue {
    /// A number, in the parameter's unit.
    Number(f64),
    /// Yes or no.
    Boolean(bool),
    /// A text.
    Text(String),
    /// `null`: the file doesn't state a value we can read.
    NotStated,
    /// A form this version of the crate doesn't know, as it was in the document.
    Unknown(Value),
}

impl<'de> Deserialize<'de> for ParameterValue {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Value::deserialize(deserializer)? {
            Value::Null => Self::NotStated,
            Value::Bool(value) => Self::Boolean(value),
            Value::String(text) => Self::Text(text),
            Value::Number(number) => match number.as_f64() {
                Some(value) => Self::Number(value),
                None => Self::Unknown(Value::Number(number)),
            },
            other => Self::Unknown(other),
        })
    }
}

/// A parameter of the design.
///
/// ```
/// use dutchman_module::{history::Parameter, Unit};
/// let text = r#"{"id": "p2", "name": "width", "value": 20, "unit": "mm",
///     "expression": "2 * height", "reads": ["p1"]}"#;
/// let width: Parameter = serde_json::from_str(text)?;
/// assert_eq!(width.unit, Some(Unit::Millimeters));
/// assert_eq!(width.reads.as_deref(), Some(&["p1".to_owned()][..]));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Parameter {
    /// Its id, which sizes name.
    pub id: Id,
    /// Its name in the source.
    pub name: Option<String>,
    /// The step it belongs to, when it belongs to one.
    pub step: Option<Id>,
    /// Its value.
    pub value: ParameterValue,
    /// The unit of its value. `None`: we could not read the parameter completely.
    pub unit: Option<Unit>,
    /// Its expression in the source's own words. `None`: not stated completely.
    pub expression: Option<String>,
    /// The parameters its expression reads. `None`: none, or not stated completely.
    pub reads: Option<Vec<Id>>,
}

words! {
    /// How much a [`Note`] matters.
    ///
    /// ```
    /// use dutchman_module::history::NoteSeverity;
    /// assert_eq!(serde_json::from_str::<NoteSeverity>(r#""dropped""#)?, NoteSeverity::Dropped);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    NoteSeverity {
        /// Nothing was lost.
        Info = "info",
        /// Something was approximated or assumed.
        Degraded = "degraded",
        /// Something was left out.
        Dropped = "dropped",
    }
}

/// Something that was assumed, approximated, or left out while the file was read.
///
/// ```
/// use dutchman_module::history::Note;
/// let text = r#"{"severity": "degraded", "message": "Assumed the top face.", "steps": ["s2"]}"#;
/// let note: Note = serde_json::from_str(text)?;
/// assert_eq!(note.steps, ["s2"]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Note {
    /// How much it matters.
    pub severity: NoteSeverity,
    /// A stable name for this kind of note, when it has one.
    pub code: Option<String>,
    /// What happened, for a person to read.
    pub message: String,
    /// The steps it is about. When this is empty, the note is about something else and can matter
    /// for any step.
    #[serde(default)]
    pub steps: Vec<Id>,
    /// What it is about in the source's words, when it names no step.
    pub about: Option<String>,
}
