//! What every part of a document shares: kinds and words that can be unknown, fields that keep
//! `null` and a missing field apart, and the small pieces such as points and sizes.

use serde::de::{DeserializeOwned, Deserializer, Error as _};
use serde::Deserialize;
use serde_json::Value;

/// The id of a step, a sketch, a curve, a body, and so on. Compare ids, but don't take them apart.
///
/// ```
/// let step: dutchman_module::Id = "step-1".to_owned();
/// assert_eq!(step, "step-1");
/// ```
pub type Id = String;

/// A point or a direction in a sketch: `[x, y]`, in millimeters for a point.
///
/// ```
/// let corner: dutchman_module::Vec2 = [10.0, 0.0];
/// assert_eq!(corner[0], 10.0);
/// ```
pub type Vec2 = [f64; 2];

/// A point or a direction in the model: `[x, y, z]`, in millimeters for a point.
///
/// ```
/// let up: dutchman_module::Vec3 = [0.0, 0.0, 1.0];
/// assert_eq!(up[2], 1.0);
/// ```
pub type Vec3 = [f64; 3];

/// Something of a kind this version of the crate has no type for.
///
/// New kinds can appear within version 1 of a document. Treat one like something Dutchman could
/// not read: leave it out of your file, and say so.
///
/// ```
/// use dutchman_module::history::Operation;
/// let text = r#"{"kind": "knurl", "depth": 0.5}"#;
/// let operation: Operation = serde_json::from_str(text)?;
/// let Operation::Unknown(unknown) = &operation else { panic!() };
/// assert_eq!(unknown.kind, "knurl");
/// assert_eq!(unknown.raw["depth"], 0.5);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Unknown {
    /// The word the document uses for it.
    pub kind: String,
    /// The whole JSON object, as it was in the document.
    pub raw: Value,
}

/// A field for which `null` and a missing field mean different things.
///
/// Most fields need only an `Option`. This type is used where the documentation tells the two
/// apart, such as [`Part::history_withheld`](crate::assembly::Part::history_withheld).
///
/// ```
/// use dutchman_module::Field;
/// #[derive(serde::Deserialize)]
/// struct Row {
///     #[serde(default)]
///     file: Field<String>,
/// }
/// let read = |text| serde_json::from_str::<Row>(text).map(|row| row.file);
/// assert_eq!(read("{}")?, Field::Missing);
/// assert_eq!(read(r#"{"file": null}"#)?, Field::Null);
/// assert_eq!(read(r#"{"file": "lid.ipt"}"#)?.value().map(String::as_str), Some("lid.ipt"));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub enum Field<T> {
    /// The document doesn't have the field.
    Missing,
    /// The field is there and says `null`.
    Null,
    /// The field has a value.
    Value(T),
}

impl<T> Default for Field<T> {
    fn default() -> Self {
        Self::Missing
    }
}

impl<T> Field<T> {
    /// The value, when there is one.
    ///
    /// ```
    /// use dutchman_module::Field;
    /// assert_eq!(Field::Value(3).value(), Some(&3));
    /// assert_eq!(Field::<i32>::Null.value(), None);
    /// ```
    pub fn value(&self) -> Option<&T> {
        match self {
            Self::Value(value) => Some(value),
            Self::Missing | Self::Null => None,
        }
    }

    /// Whether the document has the field, with a value or with `null`.
    ///
    /// ```
    /// use dutchman_module::Field;
    /// assert!(Field::<i32>::Null.is_stated());
    /// assert!(!Field::<i32>::Missing.is_stated());
    /// ```
    pub fn is_stated(&self) -> bool {
        !matches!(self, Self::Missing)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Field<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Option::<T>::deserialize(deserializer)? {
            Some(value) => Self::Value(value),
            None => Self::Null,
        })
    }
}

/// Reads a field that has to be there but can be `null`. With this, a missing field is an error
/// and is never taken for a stated `null`.
pub(crate) fn nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer)
}

/// Reads two types from the same object: the fields beside a `kind`, and the `kind` itself.
pub(crate) fn both<'de, D, A, B>(deserializer: D) -> Result<(A, B), D::Error>
where
    D: Deserializer<'de>,
    A: DeserializeOwned,
    B: DeserializeOwned,
{
    let value = Value::deserialize(deserializer)?;
    let first = A::deserialize(&value).map_err(D::Error::custom)?;
    let second = B::deserialize(&value).map_err(D::Error::custom)?;
    Ok((first, second))
}

/// The word in the field `tag` of an object, which says what the object is.
pub(crate) fn word_of(value: &Value, what: &str, tag: &str) -> Result<String, String> {
    let Some(fields) = value.as_object() else {
        return Err(format!("{what} is not a JSON object"));
    };
    match fields.get(tag) {
        Some(Value::String(word)) => Ok(word.clone()),
        Some(_) => Err(format!("{what} has a `{tag}` that is not text")),
        None => Err(format!("{what} has no `{tag}`")),
    }
}

/// Reads the fields of an object whose kind is known, and names the kind when one doesn't fit.
pub(crate) fn body<T: DeserializeOwned>(
    value: &Value,
    what: &str,
    word: &str,
) -> Result<T, String> {
    T::deserialize(value).map_err(|err| format!("{what} `{word}`: {err}"))
}

/// Makes an enum of the kinds of something. A kind that isn't listed becomes `Unknown`, with its
/// raw JSON. `$what` names the thing in an error, and `$tag` is the field that has the word.
macro_rules! kinds {
    (
        $(#[$meta:meta])*
        $name:ident, $what:literal, $tag:literal {
            $( $(#[$arm:meta])* $variant:ident $(($body:ty))? = $word:literal, )+
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq)]
        // Boxing the large ones would show in every `match` a module writes.
        #[allow(clippy::large_enum_variant)]
        pub enum $name {
            $( $(#[$arm])* $variant $(($body))?, )+
            /// A kind this version of the crate doesn't know, with its raw JSON.
            Unknown($crate::value::Unknown),
        }

        impl $name {
            /// Whether this crate has a record for this kind.
            pub fn knows_kind(word: &str) -> bool {
                matches!(word, $( $word )|+)
            }

            /// The word the document uses for this kind.
            #[allow(clippy::unneeded_struct_pattern)] // One arm fits kinds with and without fields.
            pub fn kind(&self) -> &str {
                match self {
                    $( Self::$variant { .. } => $word, )+
                    Self::Unknown(unknown) => &unknown.kind,
                }
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                use serde::de::Error as _;
                let value = <serde_json::Value as serde::Deserialize>::deserialize(deserializer)?;
                let word =
                    $crate::value::word_of(&value, $what, $tag).map_err(D::Error::custom)?;
                match word.as_str() {
                    $(
                        $word => Ok(Self::$variant $((
                            $crate::value::body::<$body>(&value, $what, $word)
                                .map_err(D::Error::custom)?
                        ))?),
                    )+
                    _ => Ok(Self::Unknown($crate::value::Unknown {
                        kind: word.clone(),
                        raw: value,
                    })),
                }
            }
        }
    };
}
pub(crate) use kinds;

/// Makes an enum of the words a field can have. A word that isn't listed becomes `Unknown`.
macro_rules! words {
    (
        $(#[$meta:meta])*
        $name:ident {
            $( $(#[$arm:meta])* $variant:ident = $word:literal, )+
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $( $(#[$arm])* $variant, )+
            /// A word this version of the crate doesn't know. Treat it as not stated.
            Unknown(String),
        }

        impl $name {
            /// The word the document uses.
            pub fn as_str(&self) -> &str {
                match self {
                    $( Self::$variant => $word, )+
                    Self::Unknown(word) => word,
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let word = <String as serde::Deserialize>::deserialize(deserializer)?;
                Ok(match word.as_str() {
                    $( $word => Self::$variant, )+
                    _ => Self::Unknown(word),
                })
            }
        }
    };
}
pub(crate) use words;

/// The source of a design.
///
/// ```
/// let text = r#"{"format": "freecad_document", "name": "bracket"}"#;
/// let source: dutchman_module::Source = serde_json::from_str(text)?;
/// assert_eq!(source.format, "freecad_document");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Source {
    /// The source format's id, as `dutchman formats --json` lists it.
    pub format: String,
    /// The design's display name. Only `history.json` has it here.
    pub name: Option<String>,
}

/// The units of a whole document. Version 1 always says `mm` and `rad`, and reading a folder
/// refuses anything else.
///
/// ```
/// let text = r#"{"length": "mm", "angle": "rad"}"#;
/// let units: dutchman_module::Units = serde_json::from_str(text)?;
/// assert!(units.are_known());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Units {
    /// The unit of every length: `mm`.
    pub length: String,
    /// The unit of every angle: `rad`.
    pub angle: String,
}

impl Units {
    /// Whether these are millimeters and radians, the only units this crate reads.
    ///
    /// ```
    /// use dutchman_module::Units;
    /// let inches = Units { length: "in".to_owned(), angle: "rad".to_owned() };
    /// assert!(!inches.are_known());
    /// ```
    pub fn are_known(&self) -> bool {
        self.length == "mm" && self.angle == "rad"
    }
}

/// How many there are, and how many of them Dutchman could not read.
///
/// ```
/// let text = r#"{"total": 5, "unread": 1}"#;
/// let steps: dutchman_module::Counted = serde_json::from_str(text)?;
/// assert_eq!(steps.total - steps.unread, 4);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct Counted {
    /// All of them.
    pub total: u64,
    /// Those that are `unread`.
    pub unread: u64,
}

words! {
    /// The unit of one size or parameter.
    ///
    /// ```
    /// use dutchman_module::Unit;
    /// assert_eq!(serde_json::from_str::<Unit>(r#""rad""#)?, Unit::Radians);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Unit {
        /// Millimeters.
        Millimeters = "mm",
        /// Radians.
        Radians = "rad",
        /// A number without a unit. Only parameters have it.
        None = "none",
    }
}

fn one() -> f64 {
    1.0
}

/// A size: its value, its unit, and the parameter behind it when there is one.
///
/// `value` = `factor` × the parameter's value.
///
/// ```
/// use dutchman_module::{Dimension, Unit};
/// let text = r#"{"value": 5.0, "unit": "mm", "parameter": "width", "factor": 0.5}"#;
/// let half: Dimension = serde_json::from_str(text)?;
/// assert_eq!((half.value, half.unit), (5.0, Unit::Millimeters));
/// assert_eq!(half.parameter.as_deref(), Some("width"));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Dimension {
    /// The number the step uses.
    pub value: f64,
    /// Its unit.
    pub unit: Unit,
    /// The parameter behind it. `None`: the file has a plain number there, or we don't know the
    /// parameter.
    pub parameter: Option<Id>,
    /// What the parameter's value is multiplied by. A document leaves it out when it is 1.
    #[serde(default = "one")]
    pub factor: f64,
}

/// A number without a unit, such as the turns of a coil. Like a [`Dimension`], it names its
/// parameter when it has one.
///
/// ```
/// let turns: dutchman_module::Count = serde_json::from_str(r#"{"value": 4.5}"#)?;
/// assert_eq!((turns.value, turns.factor), (4.5, 1.0));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Count {
    /// The number the step uses.
    pub value: f64,
    /// The parameter behind it.
    pub parameter: Option<Id>,
    /// What the parameter's value is multiplied by.
    #[serde(default = "one")]
    pub factor: f64,
}

/// A plane with its directions: a sketch plane, a reference plane, or the base of a ready-made
/// solid. See [`Frame::to_model`] for how sketch coordinates become model coordinates.
///
/// ```
/// let text = r#"{"origin": [0, 0, 10], "x_axis": [1, 0, 0], "y_axis": [0, 1, 0],
///     "normal": [0, 0, 1]}"#;
/// let frame: dutchman_module::Frame = serde_json::from_str(text)?;
/// assert_eq!(frame.to_model([2.0, 3.0]), [2.0, 3.0, 10.0]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Frame {
    /// Where the sketch's `[0, 0]` lies in the model.
    pub origin: Vec3,
    /// The direction of the sketch's x axis, of length 1.
    pub x_axis: Vec3,
    /// The direction of the sketch's y axis, of length 1.
    pub y_axis: Vec3,
    /// `x_axis` × `y_axis`, of length 1.
    pub normal: Vec3,
}

/// A line to turn about.
///
/// ```
/// let text = r#"{"through": [0, 0, 0], "direction": [0, 0, 1]}"#;
/// let axis: dutchman_module::Axis = serde_json::from_str(text)?;
/// assert_eq!(axis.direction, [0.0, 0.0, 1.0]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Axis {
    /// A point on it.
    pub through: Vec3,
    /// Its direction, of length 1. Turns are right-handed about it.
    pub direction: Vec3,
}
