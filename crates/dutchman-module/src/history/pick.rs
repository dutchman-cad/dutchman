//! Picked edges and faces, and how well each is known.

use serde::Deserialize;

use super::{Curve, UnreadShape};
use crate::value::{kinds, words};
use crate::{Field, Id, Vec3};

words! {
    /// Whether a pick is an edge or a face.
    ///
    /// ```
    /// use dutchman_module::history::PickOf;
    /// assert_eq!(PickOf::Edge.as_str(), "edge");
    /// ```
    PickOf {
        /// An edge.
        Edge = "edge",
        /// A face.
        Face = "face",
    }
}

words! {
    /// How well a picked edge or face is known.
    ///
    /// ```
    /// use dutchman_module::history::Known;
    /// assert_eq!(serde_json::from_str::<Known>(r#""no""#)?, Known::No);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Known {
        /// Dutchman found it on the shape the file stores from just before this step. Its geometry
        /// is as it was there.
        Stored = "stored",
        /// The pick only says something about itself. Some fields are missing.
        Described = "described",
        /// Nobody knows which one it is. [`Pick::reason`] says why.
        No = "no",
    }
}

/// An edge or a face that a step names.
///
/// ```
/// use dutchman_module::history::{Known, Pick};
/// let text = r#"{"of": "edge", "known": "no", "reason": "the file stores no shape"}"#;
/// let pick: Pick = serde_json::from_str(text)?;
/// assert_eq!(pick.known, Known::No);
/// assert!(pick.edge.is_none());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Pick {
    /// Whether it is an edge or a face.
    pub of: PickOf,
    /// How well it is known. Look at this before you use the rest.
    pub known: Known,
    /// Its id on the stored shape. A `stored` pick has it.
    pub id: Option<Id>,
    /// Why it isn't `stored`, ready to show to a person.
    pub reason: Option<String>,
    /// What is known of the edge.
    pub edge: Option<Edge>,
    /// What is known of the face.
    pub face: Option<Face>,
}

/// What is known of an edge. A `stored` edge has all of it, a `described` one only some.
///
/// ```
/// use dutchman_module::history::Edge;
/// let text = r#"{"from": 0, "to": 1,
///     "curve": {"kind": "line", "start": [0, 0, 0], "end": [0, 0, 8]}}"#;
/// let edge: Edge = serde_json::from_str(text)?;
/// assert_eq!(edge.ends(), Some(([0.0, 0.0, 0.0], [0.0, 0.0, 8.0])));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Edge {
    /// The point at `from`.
    pub start: Option<Vec3>,
    /// The point at `to`.
    pub end: Option<Vec3>,
    /// A point on the edge between its ends.
    pub middle: Option<Vec3>,
    /// The direction from start to end at `middle`.
    pub direction: Option<Vec3>,
    /// The curve it runs along.
    pub curve: Option<Curve>,
    /// Where on the curve it begins.
    pub from: Option<f64>,
    /// Where on the curve it ends. It is above `from`.
    pub to: Option<f64>,
    /// The faces beside it. `None`: not known.
    pub faces: Option<Vec<Face>>,
}

/// What is known of a face.
///
/// ```
/// use dutchman_module::history::{Face, Surface};
/// let text = r#"{"id": "f1", "body": "b1", "point": [1, 1, 5], "point_on": "inside",
///     "surface": {"kind": "plane", "origin": [0, 0, 5], "normal": [0, 0, 1]}}"#;
/// let face: Face = serde_json::from_str(text)?;
/// assert!(matches!(face.surface, Some(Surface::Plane(plane)) if plane.normal[2] == 1.0));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Face {
    /// Its id. A `described` face has none.
    pub id: Option<Id>,
    /// The body it is on. [`Field::Null`]: the stored shape doesn't say.
    #[serde(default)]
    pub body: Field<Id>,
    /// Its surface, on a `stored` face. A plane's normal points out of the body.
    pub surface: Option<Surface>,
    /// The surface a `described` face lies on. Nobody knows on which side of it the body is: a
    /// plane's normal can point either way.
    pub lies_on: Option<Surface>,
    /// A point on the face.
    pub point: Option<Vec3>,
    /// Whether `point` is inside the face or on its border. `None`: not stated.
    pub point_on: Option<PointOn>,
}

words! {
    /// Where on a face its point is.
    ///
    /// ```
    /// use dutchman_module::history::PointOn;
    /// assert_eq!(PointOn::Border.as_str(), "border");
    /// ```
    PointOn {
        /// Inside the face.
        Inside = "inside",
        /// On one of its edges, so a neighbor has the point too.
        Border = "border",
    }
}

words! {
    /// On which side of a curved surface the material is.
    ///
    /// ```
    /// use dutchman_module::history::Material;
    /// assert_eq!(serde_json::from_str::<Material>(r#""outside""#)?, Material::Outside);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Material {
        /// Inside it: a shaft.
        Inside = "inside",
        /// Outside it: a hole.
        Outside = "outside",
    }
}

kinds! {
    /// The surface of a face.
    ///
    /// ```
    /// use dutchman_module::history::{Material, Surface};
    /// let text = r#"{"kind": "cylinder", "origin": [0, 0, 0], "axis": [0, 0, 1], "radius": 3,
    ///     "material": "outside"}"#;
    /// let Surface::Cylinder(bore) = serde_json::from_str(text)? else { panic!() };
    /// assert_eq!(bore.material, Some(Material::Outside));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Surface, "a surface", "kind" {
        /// A plane.
        Plane(PlaneSurface) = "plane",
        /// A cylinder.
        Cylinder(CylinderSurface) = "cylinder",
        /// A cone.
        Cone(ConeSurface) = "cone",
        /// A sphere.
        Sphere(SphereSurface) = "sphere",
        /// A torus.
        Torus(TorusSurface) = "torus",
        /// A surface Dutchman could not describe.
        Unread(UnreadShape) = "unread",
    }
}

/// A plane.
///
/// ```
/// use dutchman_module::history::PlaneSurface;
/// let text = r#"{"origin": [0, 0, 5], "normal": [0, 0, 1]}"#;
/// let plane: PlaneSurface = serde_json::from_str(text)?;
/// assert_eq!(plane.origin, [0.0, 0.0, 5.0]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct PlaneSurface {
    /// A point on it.
    pub origin: Vec3,
    /// Its normal, of length 1.
    pub normal: Vec3,
}

/// A cylinder.
///
/// ```
/// use dutchman_module::history::CylinderSurface;
/// let text = r#"{"origin": [0, 0, 0], "axis": [0, 0, 1], "radius": 3, "material": "inside"}"#;
/// let shaft: CylinderSurface = serde_json::from_str(text)?;
/// assert_eq!(shaft.radius, 3.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CylinderSurface {
    /// A point on its axis.
    pub origin: Vec3,
    /// The direction of its axis, of length 1.
    pub axis: Vec3,
    /// Its radius.
    pub radius: f64,
    /// Where the material is. `None` when the face only `lies_on` this surface.
    pub material: Option<Material>,
}

/// A cone.
///
/// ```
/// use dutchman_module::history::ConeSurface;
/// let text = r#"{"origin": [0, 0, 0], "axis": [0, 0, 1], "radius": 3, "half_angle": 0.5,
///     "material": "inside"}"#;
/// let cone: ConeSurface = serde_json::from_str(text)?;
/// assert_eq!(cone.half_angle, 0.5);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ConeSurface {
    /// A point on its axis.
    pub origin: Vec3,
    /// The direction of its axis, of length 1.
    pub axis: Vec3,
    /// Its radius at `origin`.
    pub radius: f64,
    /// The angle between its axis and its side. With a positive one, the cone widens along `axis`.
    pub half_angle: f64,
    /// Where the material is. `None` when the face only `lies_on` this surface.
    pub material: Option<Material>,
}

/// A sphere.
///
/// ```
/// use dutchman_module::history::SphereSurface;
/// let text = r#"{"center": [0, 0, 0], "radius": 3, "material": "inside"}"#;
/// let ball: SphereSurface = serde_json::from_str(text)?;
/// assert_eq!(ball.radius, 3.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SphereSurface {
    /// Its center.
    pub center: Vec3,
    /// Its radius.
    pub radius: f64,
    /// Where the material is. `None` when the face only `lies_on` this surface.
    pub material: Option<Material>,
}

/// A torus.
///
/// ```
/// use dutchman_module::history::TorusSurface;
/// let text = r#"{"center": [0, 0, 0], "axis": [0, 0, 1], "major_radius": 9,
///     "minor_radius": 1, "material": "inside"}"#;
/// let ring: TorusSurface = serde_json::from_str(text)?;
/// assert_eq!(ring.major_radius, 9.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TorusSurface {
    /// Its center.
    pub center: Vec3,
    /// The direction of its axis, of length 1.
    pub axis: Vec3,
    /// The distance from the center to the middle of the tube.
    pub major_radius: f64,
    /// The radius of the tube.
    pub minor_radius: f64,
    /// Where the material is. `None` when the face only `lies_on` this surface.
    pub material: Option<Material>,
}
