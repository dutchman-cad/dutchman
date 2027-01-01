//! `dutchman.parts/1`: the package that a module which reads files hands back.
//!
//! [`Module::read`](crate::Module::read) gets a folder. Put the model files there, usually STEP,
//! fill a [`Package`], and write [`Package::to_json`] to `manifest.json` beside them. Dutchman
//! then reads each model, places the parts, and writes the design. `docs/modules.md` describes
//! every field.
//!
//! ```no_run
//! use std::path::Path;
//! use dutchman_module::{package::{Model, Package, PlacedPart}, Error};
//!
//! fn read(_file: &Path, out: &Path) -> Result<(), Error> {
//!     let step = "..."; // The model your module makes from the file.
//!     std::fs::write(out.join("plate.step"), step)?;
//!     let mut package = Package::new("Two plates");
//!     package.models.push(Model::step("plate", "plate.step"));
//!     package.parts.push(PlacedPart::new("Plate 1", "plate"));
//!     package.parts.push(PlacedPart::new("Plate 2", "plate").moved([0.0, 0.0, 20.0]));
//!     std::fs::write(out.join("manifest.json"), package.to_json()?)?;
//!     Ok(())
//! }
//! ```

use std::collections::HashSet;
use std::path::{Component, Path};

use serde::Serialize;

use crate::assembly::Placement;
use crate::contract::Severity;
use crate::{Error, Vec2, Vec3};

/// The schema name of the package's `manifest.json`.
///
/// ```
/// assert_eq!(dutchman_module::package::SCHEMA, "dutchman.parts/1");
/// ```
pub const SCHEMA: &str = "dutchman.parts/1";

/// The limits of Dutchman, which refuses a package over them.
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_MODELS: usize = 1_000;
const MAX_PARTS: usize = 100_000;
const MAX_OVERLAYS: usize = 64;

/// The unit of translations and of overlay coordinates. A model file has units of its own.
///
/// ```
/// use dutchman_module::package::LengthUnit;
/// assert_eq!(serde_json::to_value(LengthUnit::Inches)?, "in");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub enum LengthUnit {
    /// Millimeters.
    #[default]
    #[serde(rename = "mm")]
    Millimeters,
    /// Centimeters.
    #[serde(rename = "cm")]
    Centimeters,
    /// Meters.
    #[serde(rename = "m")]
    Meters,
    /// Inches.
    #[serde(rename = "in")]
    Inches,
}

/// A package of placed parts.
///
/// ```
/// use dutchman_module::package::{Model, Package, PlacedPart};
/// let mut package = Package::new("One plate");
/// package.models.push(Model::step("plate", "plate.step"));
/// package.parts.push(PlacedPart::new("Plate", "plate"));
/// assert!(package.to_json()?.contains("dutchman.parts/1"));
/// # Ok::<(), dutchman_module::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Package {
    schema: &'static str,
    /// The design's display name.
    pub name: String,
    /// The unit of the translations and the overlays.
    pub units: LengthUnit,
    /// Each model file once. At most 1,000.
    pub models: Vec<Model>,
    /// The placed parts. At most 100,000.
    pub parts: Vec<PlacedPart>,
    /// Flat graphics on parts, such as copper on a board. At most 64.
    pub overlays: Vec<Overlay>,
    /// What the module read but left out or changed.
    pub notes: Vec<PackageNote>,
}

impl Package {
    /// An empty package in millimeters.
    ///
    /// ```
    /// use dutchman_module::package::{LengthUnit, Package};
    /// assert_eq!(Package::new("Board").units, LengthUnit::Millimeters);
    /// ```
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            schema: SCHEMA,
            name: name.into(),
            units: LengthUnit::default(),
            models: Vec::new(),
            parts: Vec::new(),
            overlays: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// Adds a note, which goes into the conversion report as it is.
    ///
    /// ```
    /// use dutchman_module::{contract::Severity, package::Package};
    /// let mut package = Package::new("Board");
    /// package.note(Severity::Dropped, "The drawing layer was left out.");
    /// assert_eq!(package.notes.len(), 1);
    /// ```
    pub fn note(&mut self, severity: Severity, message: impl Into<String>) {
        self.notes.push(PackageNote {
            severity,
            message: message.into(),
        });
    }

    /// The text of the package's `manifest.json`, after [`check`](Self::check).
    ///
    /// ```
    /// use dutchman_module::package::{Package, PlacedPart};
    /// let mut package = Package::new("Board");
    /// package.parts.push(PlacedPart::new("Plate", "plate"));
    /// // The part names a model that isn't there.
    /// assert!(package.to_json().is_err());
    /// ```
    pub fn to_json(&self) -> Result<String, Error> {
        self.check()?;
        let text = serde_json::to_string(self)?;
        if text.len() > MAX_BYTES {
            return Err("the package's manifest is over 16 MiB, the most Dutchman reads".into());
        }
        Ok(text)
    }

    /// Checks what makes Dutchman refuse the package, leave a part out, or ignore an arc: the
    /// counts, the ids and file names of the models, the points an arc names, and that every number
    /// is one. It doesn't look at the files, not at whether the loops of an overlay cross, and not
    /// at whether the points of an arc lie on its circle.
    ///
    /// ```
    /// use dutchman_module::package::{Model, Package};
    /// let mut package = Package::new("Board");
    /// package.models.push(Model::step("plate", "../plate.step"));
    /// assert!(package.check().unwrap_err().to_string().contains("../plate.step"));
    /// ```
    pub fn check(&self) -> Result<(), Error> {
        for (what, count, most) in [
            ("models", self.models.len(), MAX_MODELS),
            ("parts", self.parts.len(), MAX_PARTS),
            ("overlays", self.overlays.len(), MAX_OVERLAYS),
        ] {
            if count > most {
                return Err(format!(
                    "the package has {count} {what}, and Dutchman reads at most {most}"
                )
                .into());
            }
        }
        let mut models = HashSet::with_capacity(self.models.len());
        for model in &self.models {
            if !models.insert(model.id.as_str()) {
                return Err(format!("two models have the id {:?}", model.id).into());
            }
            let inside = !model.file.is_empty()
                && !model.file.contains(['\\', ':'])
                && Path::new(&model.file)
                    .components()
                    .all(|one| matches!(one, Component::Normal(_)));
            if !inside {
                return Err(format!(
                    "the model file {:?} has to be a name inside the package, with / between folders",
                    model.file
                )
                .into());
            }
        }
        let mut parts = HashSet::with_capacity(self.parts.len());
        for part in &self.parts {
            let name = &part.name;
            parts.insert(name.as_str());
            if !models.contains(part.model.as_str()) {
                return Err(format!(
                    "the part {name:?} names no model of the package: {:?}",
                    part.model
                )
                .into());
            }
            if !part.transform.iter().flatten().all(|x| x.is_finite()) {
                return Err(format!("the place of the part {name:?} is not a number").into());
            }
            look(name, part.color.as_deref(), [part.metallic, part.roughness])?;
        }
        for overlay in &self.overlays {
            let name = &overlay.name;
            if !parts.contains(overlay.part.as_str()) {
                return Err(format!(
                    "the overlay {name:?} names no part of the package: {:?}",
                    overlay.part
                )
                .into());
            }
            let mut points = overlay
                .areas
                .iter()
                .flat_map(|area| area.holes.iter().flatten().chain(&area.outer));
            if !overlay.z.is_finite() || !points.all(|[x, y]| x.is_finite() && y.is_finite()) {
                return Err(
                    format!("the overlay {name:?} has a point that is not a number").into(),
                );
            }
            for area in &overlay.areas {
                area.check_arcs()
                    .map_err(|err| err.at(format!("the overlay {name:?}")))?;
            }
            if overlay
                .thickness
                .is_some_and(|thick| !(0.0..=1.0).contains(&thick))
            {
                return Err(format!("the overlay {name:?} can be 0 to 1 mm thick").into());
            }
            look(
                name,
                overlay.color.as_deref(),
                [overlay.metallic, overlay.roughness],
            )?;
            look(name, None, [overlay.opacity, None])?;
        }
        Ok(())
    }
}

/// Checks a color, and numbers that go from 0 to 1.
fn look(name: &str, color: Option<&str>, shares: [Option<f64>; 2]) -> Result<(), Error> {
    if let Some(color) = color {
        let digits = color.strip_prefix('#').unwrap_or_default();
        if digits.len() != 6 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("the color {color:?} of {name:?} has to look like #1f7a3d").into());
        }
    }
    if shares
        .iter()
        .flatten()
        .any(|share| !(0.0..=1.0).contains(share))
    {
        return Err(format!("the look of {name:?} has a number that is not from 0 to 1").into());
    }
    Ok(())
}

/// A model file. A model that many parts use is one file and one definition in the design.
///
/// ```
/// use dutchman_module::package::Model;
/// let model = Model::step("plate", "models/plate.step");
/// assert_eq!(serde_json::to_value(model)?["file"], "models/plate.step");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Model {
    /// Its id, which parts name.
    pub id: String,
    /// Its file, relative to the package folder, with `/` between folders.
    pub file: String,
    /// Its name for people.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `step`, `sldprt`, or `sat`. `None` is `step`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

impl Model {
    /// A STEP file.
    ///
    /// ```
    /// use dutchman_module::package::Model;
    /// assert_eq!(Model::step("plate", "plate.step").format, None);
    /// ```
    pub fn step(id: impl Into<String>, file: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            file: file.into(),
            name: None,
            format: None,
        }
    }
}

/// Three rows of four numbers: a turn in the first three columns, and a translation in the last.
/// A point p of the model goes to `R p + t`.
///
/// ```
/// use dutchman_module::package::{PlacedPart, Transform};
/// let transform: Transform = PlacedPart::new("Plate", "plate").transform;
/// assert_eq!(transform[0], [1.0, 0.0, 0.0, 0.0]);
/// ```
pub type Transform = [[f64; 4]; 3];

/// A placed part.
///
/// ```
/// use dutchman_module::package::PlacedPart;
/// let mut part = PlacedPart::new("U1", "chip").moved([5.0, 0.0, 1.6]);
/// part.color = Some("#202020".to_owned());
/// part.group = Some("Components top".to_owned());
/// assert_eq!(part.transform[2][3], 1.6);
/// ```
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlacedPart {
    /// Its name, which should be the same each time the file is read. Names must be unique:
    /// Dutchman adds ` (2)` to a repeated one, with a note.
    pub name: String,
    /// The id of its model.
    pub model: String,
    /// Its place, with the translation in the package's units.
    pub transform: Transform,
    /// The folder of the design's browser it goes in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Its color, as `#rrggbb` in sRGB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// How metallic it looks, from 0 to 1. It needs a color.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metallic: Option<f64>,
    /// How rough it looks, from 0 to 1. It needs a color.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f64>,
    /// What was left out of or changed in this part.
    pub notes: Vec<PackageNote>,
}

impl PlacedPart {
    /// A part at the origin.
    ///
    /// ```
    /// use dutchman_module::package::PlacedPart;
    /// assert_eq!(PlacedPart::new("Plate", "plate").model, "plate");
    /// ```
    pub fn new(name: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            model: model.into(),
            transform: Placement::IDENTITY.transform(),
            group: None,
            color: None,
            metallic: None,
            roughness: None,
            notes: Vec::new(),
        }
    }

    /// The same part, moved by this much in the package's units, and not turned.
    ///
    /// ```
    /// use dutchman_module::package::PlacedPart;
    /// let part = PlacedPart::new("Plate", "plate").moved([1.0, 2.0, 3.0]);
    /// assert_eq!(part.transform[1], [0.0, 1.0, 0.0, 2.0]);
    /// ```
    #[must_use]
    pub fn moved(self, by: Vec3) -> Self {
        self.at(&Placement {
            origin: by,
            ..Placement::IDENTITY
        })
    }

    /// The same part at this place.
    ///
    /// ```
    /// use dutchman_module::{assembly::Placement, package::PlacedPart};
    /// let turned = Placement {
    ///     x_axis: [0.0, 1.0, 0.0],
    ///     y_axis: [-1.0, 0.0, 0.0],
    ///     ..Placement::IDENTITY
    /// };
    /// let part = PlacedPart::new("Plate", "plate").at(&turned);
    /// assert_eq!(part.transform[0], [0.0, -1.0, 0.0, 0.0]);
    /// ```
    #[must_use]
    pub fn at(mut self, place: &Placement) -> Self {
        self.transform = place.transform();
        self
    }
}

impl Placement {
    /// This placement as three rows of four numbers: the axes are the first three columns, and the
    /// origin is the last.
    ///
    /// ```
    /// use dutchman_module::assembly::Placement;
    /// let place = Placement { origin: [7.0, 8.0, 9.0], ..Placement::IDENTITY };
    /// assert_eq!(place.transform()[2], [0.0, 0.0, 1.0, 9.0]);
    /// ```
    pub fn transform(&self) -> Transform {
        let [ox, oy, oz] = self.origin;
        let [xx, xy, xz] = self.x_axis;
        let [yx, yy, yz] = self.y_axis;
        let [zx, zy, zz] = self.z_axis;
        [[xx, yx, zx, ox], [xy, yy, zy, oy], [xz, yz, zz, oz]]
    }
}

/// A flat layer on one part.
///
/// ```
/// use dutchman_module::package::{Area, Overlay};
/// let mut overlay = Overlay::new("Copper top", "copper", "Board", 1.601);
/// overlay.areas.push(Area::new(vec![[0.0, 0.0], [5.0, 0.0], [5.0, 5.0]]));
/// assert_eq!(serde_json::to_value(overlay)?["part"], "Board");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Overlay {
    /// Its name.
    pub name: String,
    /// `copper`, `silkscreen`, `mask`, or `laminate`.
    pub kind: String,
    /// The name of the part it is drawn on. It takes the place of that part.
    pub part: String,
    /// The height of its face in the part's frame, in the package's units.
    pub z: f64,
    /// `masked` or `bare`. Only for copper.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish: Option<String>,
    /// `top`, `bottom`, or `inner`. A thick overlay grows down for `bottom`, and up otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<String>,
    /// The board's name for the layer of an `inner` overlay, such as `In1.Cu`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer: Option<String>,
    /// The folder of the design's browser it goes in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// How thick it is, always in mm, up to 1. `None` or 0: a sheet without thickness.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thickness: Option<f64>,
    /// Its color, as `#rrggbb` in sRGB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// How opaque it is, from 0 to 1. Only for a mask.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// How metallic it looks, from 0 to 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metallic: Option<f64>,
    /// How rough it looks, from 0 to 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roughness: Option<f64>,
    /// Its filled areas, which must not overlap or touch.
    pub areas: Vec<Area>,
}

impl Overlay {
    /// An overlay without areas, at the height `z` on a part.
    ///
    /// ```
    /// use dutchman_module::package::Overlay;
    /// assert_eq!(Overlay::new("Mask", "mask", "Board", 1.605).thickness, None);
    /// ```
    pub fn new(
        name: impl Into<String>,
        kind: impl Into<String>,
        part: impl Into<String>,
        z: f64,
    ) -> Self {
        Self {
            name: name.into(),
            kind: kind.into(),
            part: part.into(),
            z,
            finish: None,
            side: None,
            layer: None,
            group: None,
            thickness: None,
            color: None,
            opacity: None,
            metallic: None,
            roughness: None,
            areas: Vec::new(),
        }
    }
}

/// A filled area of an [`Overlay`], in the part's own frame and the package's units.
///
/// ```
/// use dutchman_module::package::Area;
/// let mut area = Area::new(vec![[0.0, 0.0], [5.0, 0.0], [5.0, 5.0], [0.0, 5.0]]);
/// area.holes.push(vec![[1.0, 1.0], [1.0, 4.0], [4.0, 4.0]]);
/// assert_eq!(area.outer.len(), 4);
/// ```
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Area {
    /// Its boundary, counterclockwise, with at least 3 points. The last point isn't the first one
    /// again.
    pub outer: Vec<Vec2>,
    /// Its holes, clockwise, each inside `outer`.
    pub holes: Vec<Vec<Vec2>>,
    /// The stretches of `outer` that are arcs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub outer_arcs: Vec<ArcRun>,
    /// The stretches of the holes that are arcs: a list for each hole, or nothing at all.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub holes_arcs: Vec<Vec<ArcRun>>,
}

impl Area {
    /// An area without holes.
    ///
    /// ```
    /// use dutchman_module::package::Area;
    /// assert!(Area::new(vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]).holes.is_empty());
    /// ```
    pub fn new(outer: Vec<Vec2>) -> Self {
        Self {
            outer,
            holes: Vec::new(),
            outer_arcs: Vec::new(),
            holes_arcs: Vec::new(),
        }
    }

    /// Checks that each arc names points of its own boundary and has a circle.
    fn check_arcs(&self) -> Result<(), Error> {
        if !self.holes_arcs.is_empty() && self.holes_arcs.len() != self.holes.len() {
            return Err(format!(
                "`holes_arcs` has {} lists for {} holes, and it needs one for each",
                self.holes_arcs.len(),
                self.holes.len()
            )
            .into());
        }
        let holes = self.holes.iter().zip(&self.holes_arcs);
        for (points, arcs) in std::iter::once((&self.outer, &self.outer_arcs)).chain(holes) {
            for arc in arcs {
                if arc.from >= points.len() || arc.to >= points.len() {
                    return Err(format!(
                        "an arc goes from point {} to {}, and its boundary has {} points, from 0",
                        arc.from,
                        arc.to,
                        points.len()
                    )
                    .into());
                }
                let [x, y] = arc.center;
                let round = arc.radius.is_finite() && arc.radius > 0.0;
                if !round || !x.is_finite() || !y.is_finite() {
                    return Err("an arc needs a center and a radius over 0".into());
                }
            }
        }
        Ok(())
    }
}

/// A stretch of a boundary that is an arc. The points between are still there, for a reader that
/// uses straight lines.
///
/// ```
/// use dutchman_module::package::ArcRun;
/// let arc = ArcRun { from: 0, to: 2, center: [1.0, 1.0], radius: 1.0, ccw: true };
/// assert_eq!(serde_json::to_value(arc)?["to"], 2);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ArcRun {
    /// The number of the point it begins at, from 0.
    pub from: usize,
    /// The number of the point it ends at. The same as `from` is a whole circle.
    pub to: usize,
    /// Its center.
    pub center: Vec2,
    /// Its radius.
    pub radius: f64,
    /// Whether it turns counterclockwise.
    pub ccw: bool,
}

/// Something the module read but left out or changed.
///
/// ```
/// use dutchman_module::{contract::Severity, package::PackageNote};
/// let note = PackageNote { severity: Severity::Info, message: "Read 2 plates.".to_owned() };
/// assert_eq!(serde_json::to_value(note)?["severity"], "Info");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PackageNote {
    /// How much it matters.
    pub severity: Severity,
    /// What happened, for a person to read.
    pub message: String,
}
