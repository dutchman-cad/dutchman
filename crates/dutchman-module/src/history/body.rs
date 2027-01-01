//! The bodies of the final shape.

use serde::de::Deserializer;
use serde::Deserialize;

use super::Face;
use crate::value::{both, kinds};
use crate::Id;

kinds! {
    /// What a body is made of, as geometry.
    ///
    /// ```
    /// use dutchman_module::history::BodyKind;
    /// let kind: BodyKind = serde_json::from_str(r#"{"kind": "solid"}"#)?;
    /// assert_eq!(kind, BodyKind::Solid);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    BodyKind, "a body", "kind" {
        /// A solid.
        Solid = "solid",
        /// Faces that enclose nothing.
        Surface = "surface",
        /// Edges without faces.
        Wire = "wire",
        /// More than one of the others.
        Mixed = "mixed",
    }
}

/// A body of the final shape.
///
/// A field that is `None` means that the file doesn't state it. Don't fill in a default as if it
/// did.
///
/// ```
/// use dutchman_module::history::{Body, ShapeItems};
/// let text = r##"{"id": "b1", "kind": "solid", "name": "Lid", "shape_items": {"state": "found",
///     "items": [{"entity": "#176", "type": "MANIFOLD_SOLID_BREP"}]}}"##;
/// let lid: Body = serde_json::from_str(text)?;
/// let Some(ShapeItems::Found(found)) = &lid.shape_items else { panic!() };
/// assert_eq!(found.items[0].entity, "#176");
/// assert_eq!(lid.visible, None);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    /// Its id.
    pub id: Id,
    /// Its name in the source.
    pub name: Option<String>,
    /// What it is made of, as geometry.
    pub kind: BodyKind,
    /// The last step that made or changed it, when we know it.
    pub step: Option<Id>,
    /// Which items of `shape.step` are this body.
    pub shape_items: Option<ShapeItems>,
    /// Its color.
    pub color: Option<Color>,
    /// The faces with another color than the body's.
    pub face_colors: Vec<FaceColor>,
    /// Its material.
    pub material: Option<BodyMaterial>,
    /// Whether the source shows it.
    pub visible: Option<bool>,
    /// The source record for `instance_colors`. Missing and null stay distinct.
    pub instance_colors: crate::Field<serde_json::Value>,
    /// The source record for `surface_properties`. Missing and null stay distinct.
    pub surface_properties: crate::Field<serde_json::Value>,
    /// The source record for `instance_materials`. Missing and null stay distinct.
    pub instance_materials: crate::Field<serde_json::Value>,
    /// The source record for `earlier_colors`. Missing and null stay distinct.
    pub earlier_colors: crate::Field<serde_json::Value>,
    /// The source record for `earlier_materials`. Missing and null stay distinct.
    pub earlier_materials: crate::Field<serde_json::Value>,
}

impl<'de> Deserialize<'de> for Body {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Beside {
            #[serde(default)]
            instance_materials: crate::Field<serde_json::Value>,
            #[serde(default)]
            earlier_colors: crate::Field<serde_json::Value>,
            #[serde(default)]
            earlier_materials: crate::Field<serde_json::Value>,
            #[serde(default)]
            instance_colors: crate::Field<serde_json::Value>,
            #[serde(default)]
            surface_properties: crate::Field<serde_json::Value>,
            id: Id,
            name: Option<String>,
            step: Option<Id>,
            shape_items: Option<ShapeItems>,
            color: Option<Color>,
            #[serde(default)]
            face_colors: Vec<FaceColor>,
            material: Option<BodyMaterial>,
            visible: Option<bool>,
        }
        let (beside, kind): (Beside, BodyKind) = both(deserializer)?;
        Ok(Self {
            instance_materials: beside.instance_materials,
            earlier_colors: beside.earlier_colors,
            earlier_materials: beside.earlier_materials,
            instance_colors: beside.instance_colors,
            surface_properties: beside.surface_properties,
            id: beside.id,
            name: beside.name,
            kind,
            step: beside.step,
            shape_items: beside.shape_items,
            color: beside.color,
            face_colors: beside.face_colors,
            material: beside.material,
            visible: beside.visible,
        })
    }
}

kinds! {
    /// Which items of `shape.step` are a body.
    ///
    /// ```
    /// use dutchman_module::history::ShapeItems;
    /// let text = r#"{"state": "not_stated", "reason": "two bodies have this name"}"#;
    /// let items: ShapeItems = serde_json::from_str(text)?;
    /// assert!(matches!(items, ShapeItems::NotStated(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    ShapeItems, "a body's `shape_items`", "state" {
        /// These items of the file are the body.
        Found(FoundItems) = "found",
        /// The writer made no solid or surface for it, so it isn't in the file.
        LeftOut(Reason) = "left_out",
        /// Dutchman can't show which item it is.
        NotStated(Reason) = "not_stated",
    }
}

/// The items of `shape.step` that are one body.
///
/// ```
/// use dutchman_module::history::FoundItems;
/// let text = r##"{"items": [{"entity": "#9", "type": "BREP_WITH_VOIDS"}]}"##;
/// let found: FoundItems = serde_json::from_str(text)?;
/// assert_eq!(found.items.len(), 1);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct FoundItems {
    /// Each item, in file order. More than one means the STEP writer split the body.
    pub items: Vec<ShapeItem>,
}

/// One item of `shape.step`.
///
/// ```
/// use dutchman_module::history::ShapeItem;
/// let text = r##"{"entity": "#176", "type": "MANIFOLD_SOLID_BREP"}"##;
/// let item: ShapeItem = serde_json::from_str(text)?;
/// assert_eq!(item.step_type, "MANIFOLD_SOLID_BREP");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ShapeItem {
    /// Its number in the file, such as `#176`.
    pub entity: String,
    /// Its STEP type (`type` in the document).
    #[serde(rename = "type")]
    pub step_type: String,
}

/// Why something isn't there, ready to show to a person.
///
/// ```
/// use dutchman_module::history::Reason;
/// let why: Reason = serde_json::from_str(r#"{"reason": "it has no name"}"#)?;
/// assert_eq!(why.reason, "it has no name");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Reason {
    /// The reason.
    pub reason: String,
}

/// A color.
///
/// ```
/// use dutchman_module::history::Color;
/// let red: Color = serde_json::from_str(r#"{"rgb": [0.8, 0.1, 0.1], "opacity": 1}"#)?;
/// assert_eq!(red.rgb[0], 0.8);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Color {
    /// Red, green, and blue in sRGB, each from 0 to 1.
    pub rgb: [f64; 3],
    /// 1 for a solid color, 0 for an invisible one.
    pub opacity: f64,
}

/// A face with a color of its own.
///
/// ```
/// use dutchman_module::history::FaceColor;
/// let text = r#"{"color": {"rgb": [1, 1, 1], "opacity": 1}, "face": {"id": "f1", "body": "b1",
///     "surface": {"kind": "plane", "origin": [0, 0, 5], "normal": [0, 0, 1]},
///     "point": [1, 1, 5], "point_on": "inside"}}"#;
/// let white: FaceColor = serde_json::from_str(text)?;
/// assert_eq!(white.face.point, Some([1.0, 1.0, 5.0]));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct FaceColor {
    /// The face. Find it in `shape.step` by its surface and its point.
    pub face: Face,
    /// Its color.
    pub color: Color,
}

/// What a body is made of, as the source states it. One of the two can be missing.
///
/// ```
/// use dutchman_module::history::BodyMaterial;
/// let steel: BodyMaterial = serde_json::from_str(r#"{"name": "Steel", "density": 7.85}"#)?;
/// assert_eq!(steel.density, Some(7.85));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct BodyMaterial {
    /// The material's name.
    pub name: Option<String>,
    /// Its density in g/cm³.
    pub density: Option<f64>,
}
