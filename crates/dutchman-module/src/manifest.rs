//! `dutchman.handover/1`: the `manifest.json` of a folder, which names the other files in it.

use serde::Deserialize;

use crate::value::{nullable, words};
use crate::{Counted, Source, Units};

/// The schema name of `manifest.json`.
///
/// ```
/// assert_eq!(dutchman_module::manifest::SCHEMA, "dutchman.handover/1");
/// ```
pub const SCHEMA: &str = "dutchman.handover/1";

words! {
    /// What a folder holds, when it isn't a single part.
    ///
    /// ```
    /// use dutchman_module::manifest::Kind;
    /// assert_eq!(serde_json::from_str::<Kind>(r#""assembly""#)?, Kind::Assembly);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Kind {
        /// An assembly, with a folder for each distinct part.
        Assembly = "assembly",
    }
}

/// A whole `manifest.json`.
///
/// ```
/// use dutchman_module::manifest::Manifest;
/// let text = r#"{"schema": "dutchman.handover/1", "name": "bracket",
///     "source": {"format": "freecad_document"}, "units": {"length": "mm", "angle": "rad"},
///     "history": "history.json", "shape": null, "shape_missing": "the design has no body",
///     "steps": {"total": 5, "unread": 1}}"#;
/// let manifest: Manifest = serde_json::from_str(text)?;
/// assert_eq!(manifest.kind, None); // A part.
/// assert_eq!(manifest.shape, None);
/// assert_eq!(manifest.shape_missing.as_deref(), Some("the design has no body"));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Manifest {
    /// Always [`SCHEMA`].
    pub schema: String,
    /// The version of Dutchman that wrote the folder.
    pub dutchman: Option<String>,
    /// The design's display name.
    pub name: String,
    /// `None` for a part.
    pub kind: Option<Kind>,
    /// Where the design came from.
    pub source: Source,
    /// Millimeters and radians.
    pub units: Units,
    /// The file name of the history.
    pub history: String,
    /// The file name of the exact shape. `None`: there is none, and `shape_missing` says why.
    #[serde(deserialize_with = "nullable")]
    pub shape: Option<String>,
    /// Why there is no shape.
    pub shape_missing: Option<String>,
    /// The file name of the assembly document. Only for an assembly.
    pub assembly: Option<String>,
    /// The steps of the history.
    pub steps: Counted,
    /// The distinct parts. Only for an assembly.
    pub parts: Option<Counted>,
    /// The placements. Only for an assembly.
    pub instances: Option<Counted>,
}
