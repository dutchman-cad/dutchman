//! Sheet metal.

use serde::Deserialize;

use super::{ExtrudeEnd, Pick, Profile, Walk};
use crate::value::{kinds, nullable, words};
use crate::{Dimension, Id, Vec3};

/// A closed profile given a thickness: the base of a sheet.
///
/// ```
/// use dutchman_module::history::{SheetBase, SheetSide};
/// let text = r#"{"profile": {"kind": "areas", "sketch": "k1", "areas": []},
///     "normal": [0, 0, 1], "thickness": {"value": 1.5, "unit": "mm"}, "side": "along_normal",
///     "bend_radius": null, "k_factor": 0.44}"#;
/// let base: SheetBase = serde_json::from_str(text)?;
/// assert_eq!((base.side, base.bend_radius), (SheetSide::AlongNormal, None));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetBase {
    /// The outline of the sheet.
    pub profile: Profile,
    /// The normal of the profile's sketch.
    pub normal: Vec3,
    /// The thickness of the sheet.
    pub thickness: Dimension,
    /// Where the thickness lies against `normal`.
    pub side: SheetSide,
    /// The inside radius of the bends that follow. `None`: the design states none.
    #[serde(deserialize_with = "nullable")]
    pub bend_radius: Option<Dimension>,
    /// The position of the neutral axis as a fraction of the thickness, from the inside face.
    /// `None`: the design states none.
    #[serde(deserialize_with = "nullable")]
    pub k_factor: Option<f64>,
    /// The id of its rule in [`History::sheet_rules`](super::History::sheet_rules). The step's own
    /// values win over the rule's.
    pub rule: Option<Id>,
    /// The source record for `source_options`. Missing and null stay distinct.
    #[serde(default)]
    pub source_options: crate::Field<serde_json::Value>,
}

words! {
    /// Where the thickness of a sheet lies against the normal of its profile.
    ///
    /// ```
    /// use dutchman_module::history::SheetSide;
    /// assert_eq!(SheetSide::Symmetric.as_str(), "symmetric");
    /// ```
    SheetSide {
        /// The way the normal points.
        AlongNormal = "along_normal",
        /// The other way.
        AgainstNormal = "against_normal",
        /// Half on each side.
        Symmetric = "symmetric",
    }
}

/// A wall grown from edges of the sheet.
///
/// ```
/// use dutchman_module::history::{HeightFrom, SheetEdgeFlange};
/// let text = r#"{"edges": [], "height": {"value": 20, "unit": "mm"},
///     "height_from": "outer_sharp", "angle": {"value": 1.57, "unit": "rad"},
///     "bend_radius": {"value": 1, "unit": "mm"}, "bend_position": "material_inside",
///     "thickness": null, "k_factor": null}"#;
/// let flange: SheetEdgeFlange = serde_json::from_str(text)?;
/// assert_eq!(flange.height_from, HeightFrom::OuterSharp);
/// assert_eq!(flange.thickness, None); // The sheet's own.
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetEdgeFlange {
    /// The edges, along their whole length.
    pub edges: Vec<Pick>,
    /// The height of the wall.
    pub height: Dimension,
    /// Where the height counts from.
    pub height_from: HeightFrom,
    /// The angle the wall turns through. A right-angled flange is π/2.
    pub angle: Dimension,
    /// The inside radius of the bend.
    pub bend_radius: Dimension,
    /// Where the bend lies.
    pub bend_position: BendPosition,
    /// The thickness of the wall. `None`: the sheet's own.
    #[serde(deserialize_with = "nullable")]
    pub thickness: Option<Dimension>,
    /// As in [`SheetBase::k_factor`].
    #[serde(deserialize_with = "nullable")]
    pub k_factor: Option<f64>,
    /// The id of its rule.
    pub rule: Option<Id>,
    /// The source record for `corners`. Missing and null stay distinct.
    #[serde(default)]
    pub corners: crate::Field<serde_json::Value>,
}

words! {
    /// Where the height of an edge flange counts from.
    ///
    /// ```
    /// use dutchman_module::history::HeightFrom;
    /// assert_eq!(HeightFrom::InnerSharp.as_str(), "inner_sharp");
    /// ```
    HeightFrom {
        /// The line where the outer faces would meet if the bend were sharp.
        OuterSharp = "outer_sharp",
        /// The line where the inner faces would meet.
        InnerSharp = "inner_sharp",
    }
}

words! {
    /// Where the bend of an edge flange lies.
    ///
    /// ```
    /// use dutchman_module::history::BendPosition;
    /// assert_eq!(BendPosition::AtEdge.as_str(), "at_edge");
    /// ```
    BendPosition {
        /// It starts inside the outer edges, measured from the reference plane through the base's
        /// other edge.
        MaterialInside = "material_inside",
        /// The reference plane goes through the picked edge, with the material outside it.
        MaterialOutside = "material_outside",
        /// It starts at the picked edge.
        AtEdge = "at_edge",
    }
}

/// A flat plate that a later bend joins to the sheet.
///
/// ```
/// use dutchman_module::history::SheetAttachedPlate;
/// let text = r#"{"profile": {"kind": "areas", "sketch": "k1", "areas": []},
///     "normal": [0, 0, 1], "thickness": {"value": 1.5, "unit": "mm"}, "side": "symmetric",
///     "edges": []}"#;
/// let plate: SheetAttachedPlate = serde_json::from_str(text)?;
/// assert_eq!(plate.thickness.value, 1.5);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetAttachedPlate {
    /// The outline of the plate.
    pub profile: Profile,
    /// The normal of the profile's sketch.
    pub normal: Vec3,
    /// The thickness of the plate.
    pub thickness: Dimension,
    /// Where the thickness lies against `normal`.
    pub side: SheetSide,
    /// The sheet edges it is to be joined to. It doesn't touch them until the bend that names it.
    pub edges: Vec<Pick>,
}

/// A bend that joins a plate to the sheet.
///
/// ```
/// use dutchman_module::history::SheetBend;
/// let text = r#"{"plate": "s4", "edges": [], "inside_radius": {"value": 1, "unit": "mm"},
///     "relief": null, "transition": null}"#;
/// let bend: SheetBend = serde_json::from_str(text)?;
/// assert_eq!(bend.plate, "s4");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetBend {
    /// The step of the plate.
    pub plate: Id,
    /// The sheet edges.
    pub edges: Vec<Pick>,
    /// The inside radius.
    pub inside_radius: Dimension,
    /// The cut beside the bend. `None`: the design states none.
    #[serde(deserialize_with = "nullable")]
    pub relief: Option<BendRelief>,
    /// How the bend passes into the plate. `None`: the design states none.
    #[serde(deserialize_with = "nullable")]
    pub transition: Option<BendTransition>,
}

/// The cut beside a bend.
///
/// ```
/// use dutchman_module::history::BendRelief;
/// let text = r#"{"form": "style_default", "width": {"value": 1, "unit": "mm"},
///     "depth": {"value": 1, "unit": "mm"}, "minimum_remnant": {"value": 2, "unit": "mm"},
///     "seam_gap": {"value": 1, "unit": "mm"}}"#;
/// assert_eq!(serde_json::from_str::<BendRelief>(text)?.form, "style_default");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct BendRelief {
    /// Its shape, in the source's own word.
    pub form: String,
    /// Its width.
    pub width: Dimension,
    /// Its depth.
    pub depth: Dimension,
    /// The least material left beside it.
    pub minimum_remnant: Dimension,
    /// The gap between adjacent sheet edges.
    pub seam_gap: Dimension,
}

/// How a bend passes into its plate.
///
/// ```
/// use dutchman_module::history::BendTransition;
/// let text = r#"{"form": "arc", "radius": {"value": 1, "unit": "mm"}}"#;
/// assert_eq!(serde_json::from_str::<BendTransition>(text)?.radius.value, 1.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct BendTransition {
    /// Its shape, in the source's own word.
    pub form: String,
    /// Its radius.
    pub radius: Dimension,
}

/// A sheet made from an open chain of curves, with a bend at each corner.
///
/// ```
/// use dutchman_module::history::{ContourSide, SheetContourFlange, Walk};
/// let text = r#"{"profile": {"kind": "curves", "sketch": "k1", "curves": ["c1", "c2"]},
///     "normal": [0, 0, 1], "direction": [0, 0, 1], "first": {"kind": "distance",
///     "distance": {"value": 50, "unit": "mm"}}, "thickness": {"value": 1, "unit": "mm"},
///     "side": {"side": "left", "walk": "as_listed"},
///     "bend_radius": {"value": 1, "unit": "mm"}, "k_factor": null}"#;
/// let flange: SheetContourFlange = serde_json::from_str(text)?;
/// assert_eq!((flange.side.side, flange.side.walk), (ContourSide::Left, Walk::AsListed));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetContourFlange {
    /// The open chain.
    pub profile: Profile,
    /// The normal of the profile's sketch.
    pub normal: Vec3,
    /// The way the sheet is extruded, of length 1.
    pub direction: Vec3,
    /// How far it goes along `direction`.
    pub first: ExtrudeEnd,
    /// How far it goes against `direction`. `None`: it goes one way only.
    pub second: Option<ExtrudeEnd>,
    /// Whether the source has one size for both ways. Each has its half.
    #[serde(default)]
    pub symmetric: bool,
    /// The thickness of the sheet.
    pub thickness: Dimension,
    /// The side of the profile the thickness lies on.
    pub side: SideAlongWalk,
    /// The inside radius of the bend at each corner.
    pub bend_radius: Dimension,
    /// As in [`SheetBase::k_factor`].
    #[serde(deserialize_with = "nullable")]
    pub k_factor: Option<f64>,
    /// The id of its rule.
    pub rule: Option<Id>,
}

/// A side of a chain, seen while you walk it with the sketch's normal pointing at you.
///
/// ```
/// use dutchman_module::history::{SideAlongWalk, Walk};
/// let side: SideAlongWalk = serde_json::from_str(r#"{"side": "right", "walk": "not_stated"}"#)?;
/// assert_eq!(side.walk, Walk::NotStated); // Don't guess the side then.
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SideAlongWalk {
    /// The side.
    pub side: ContourSide,
    /// Which way you walk.
    pub walk: Walk,
}

words! {
    /// The side of a chain a sheet lies on.
    ///
    /// ```
    /// use dutchman_module::history::ContourSide;
    /// assert_eq!(ContourSide::Left.as_str(), "left");
    /// ```
    ContourSide {
        /// Left of the walk.
        Left = "left",
        /// Right of the walk.
        Right = "right",
    }
}

/// A corner the source keeps as a step after a bend. The shape after it is the same as before.
///
/// ```
/// use dutchman_module::history::SheetCorner;
/// let text = r#"{"bend": "s5", "changes_shape": false}"#;
/// assert!(!serde_json::from_str::<SheetCorner>(text)?.changes_shape);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct SheetCorner {
    /// The step of the bend.
    pub bend: Id,
    /// Always false in version 1, so you can skip the step.
    pub changes_shape: bool,
}

/// A sheet folded back over itself.
///
/// ```
/// use dutchman_module::history::{FoldsOver, HemForm, SheetHem};
/// let text = r#"{"edges": [], "form": {"kind": "rolled", "inside_radius":
///     {"value": 2, "unit": "mm"}, "angle": {"value": 4.7, "unit": "rad"}},
///     "over": "opposite_face", "fold_position": "at_edge"}"#;
/// let hem: SheetHem = serde_json::from_str(text)?;
/// assert_eq!(hem.over, FoldsOver::OppositeFace);
/// assert!(matches!(hem.form, HemForm::Rolled(_)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetHem {
    /// The edges it folds at.
    pub edges: Vec<Pick>,
    /// How it folds.
    pub form: HemForm,
    /// The face it folds over.
    pub over: FoldsOver,
    /// Where the fold starts.
    pub fold_position: FoldPosition,
    /// The bend radius of the sheet's rule, when the source keeps it here. The hem doesn't fold
    /// with it: `form` says how it folds.
    pub rule_bend_radius: Option<Dimension>,
    /// The id of its rule.
    pub rule: Option<Id>,
}

words! {
    /// The face a hem folds over.
    ///
    /// ```
    /// use dutchman_module::history::FoldsOver;
    /// assert_eq!(FoldsOver::NotStated.as_str(), "not_stated");
    /// ```
    FoldsOver {
        /// The face of the picked edge.
        FaceOfPickedEdge = "face_of_picked_edge",
        /// The opposite face of the sheet.
        OppositeFace = "opposite_face",
        /// The file doesn't say.
        NotStated = "not_stated",
    }
}

words! {
    /// Where the fold of a hem starts.
    ///
    /// ```
    /// use dutchman_module::history::FoldPosition;
    /// assert_eq!(FoldPosition::TangentToSide.as_str(), "tangent_to_side");
    /// ```
    FoldPosition {
        /// At the picked edge.
        AtEdge = "at_edge",
        /// The fold is tangent to the plane of the sheet's end face.
        TangentToSide = "tangent_to_side",
        /// The file doesn't say.
        NotStated = "not_stated",
    }
}

kinds! {
    /// How a hem folds.
    ///
    /// ```
    /// use dutchman_module::history::HemForm;
    /// let text = r#"{"kind": "flat", "length": {"value": 6, "unit": "mm"},
    ///     "length_from": "outer_apex", "gap": null}"#;
    /// let HemForm::Flat(flat) = serde_json::from_str(text)? else { panic!() };
    /// assert_eq!(flat.gap, None); // The file states none.
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    HemForm, "the form of a hem", "kind" {
        /// Through half a turn, then straight back, closed.
        Flat(FoldedHem) = "flat",
        /// The same, with a gap.
        Open(FoldedHem) = "open",
        /// The file doesn't say which of the two it is.
        FlatOrOpen(FoldedHem) = "flat_or_open",
        /// Past half a turn, then straight back.
        Teardrop(TeardropHem) = "teardrop",
        /// An arc with no straight part.
        Rolled(RolledHem) = "rolled",
    }
}

/// A flat or an open hem. The inside radius of its fold is half the gap.
///
/// ```
/// use dutchman_module::history::{FoldedHem, LengthFrom};
/// let text = r#"{"length": {"value": 6, "unit": "mm"}, "length_from": "developed",
///     "gap": {"value": 1, "unit": "mm"}}"#;
/// assert_eq!(serde_json::from_str::<FoldedHem>(text)?.length_from, LengthFrom::Developed);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct FoldedHem {
    /// The length of the hem.
    pub length: Dimension,
    /// Where the length counts from.
    pub length_from: LengthFrom,
    /// The gap between the hem and the face. `None`: the file states none.
    #[serde(deserialize_with = "nullable")]
    pub gap: Option<Dimension>,
}

/// A teardrop hem.
///
/// ```
/// use dutchman_module::history::TeardropHem;
/// let text = r#"{"inside_radius": {"value": 2, "unit": "mm"}, "length":
///     {"value": 9, "unit": "mm"}, "length_from": "outer_apex", "gap": {"value": 0, "unit": "mm"}}"#;
/// assert_eq!(serde_json::from_str::<TeardropHem>(text)?.inside_radius.value, 2.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TeardropHem {
    /// The inside radius of the fold.
    pub inside_radius: Dimension,
    /// The length of the hem.
    pub length: Dimension,
    /// Where the length counts from.
    pub length_from: LengthFrom,
    /// How far the inner face of the straight part ends from the sheet's face.
    pub gap: Dimension,
}

/// A rolled hem.
///
/// ```
/// use dutchman_module::history::RolledHem;
/// let text = r#"{"inside_radius": {"value": 2, "unit": "mm"},
///     "angle": {"value": 4.7, "unit": "rad"}}"#;
/// assert_eq!(serde_json::from_str::<RolledHem>(text)?.angle.value, 4.7);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RolledHem {
    /// The inside radius of the arc.
    pub inside_radius: Dimension,
    /// The angle it turns through.
    pub angle: Dimension,
}

words! {
    /// Where the length of a hem counts from.
    ///
    /// ```
    /// use dutchman_module::history::LengthFrom;
    /// assert_eq!(LengthFrom::OuterApex.as_str(), "outer_apex");
    /// ```
    LengthFrom {
        /// The outermost point of the fold, along the face to the free end.
        OuterApex = "outer_apex",
        /// It is the length of flat sheet the hem takes.
        Developed = "developed",
        /// The file doesn't say.
        NotStated = "not_stated",
    }
}

/// Sizes that several sheet-metal steps share. A step's own size wins over its rule's.
///
/// ```
/// use dutchman_module::history::{BendAllowance, SheetRule};
/// let text = r#"{"id": "r1", "thickness": {"value": 1.5, "unit": "mm"}, "bend_radius": null,
///     "bend_radius_side": "not_stated", "bend_allowance": "k_factor", "k_factor": 0.44,
///     "relief": null}"#;
/// let rule: SheetRule = serde_json::from_str(text)?;
/// assert_eq!(rule.bend_allowance, BendAllowance::KFactor);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetRule {
    /// Its id, which steps name in `rule`.
    pub id: Id,
    /// Its name in the source.
    pub name: Option<String>,
    /// The thickness of the sheet. `None`: the file states nothing, or we can't read it.
    #[serde(deserialize_with = "nullable")]
    pub thickness: Option<Dimension>,
    /// The radius of a bend. `None` as above.
    #[serde(deserialize_with = "nullable")]
    pub bend_radius: Option<Dimension>,
    /// Which radius of the bend that is.
    pub bend_radius_side: BendRadiusSide,
    /// How the flat length of a bend is found.
    pub bend_allowance: BendAllowance,
    /// The K-factor, counted as in [`SheetBase::k_factor`].
    #[serde(deserialize_with = "nullable")]
    pub k_factor: Option<f64>,
    /// The cut beside a bend.
    #[serde(deserialize_with = "nullable")]
    pub relief: Option<RuleRelief>,
    /// The names of settings of the rule that Dutchman doesn't read.
    #[serde(default)]
    pub source_options: Vec<String>,
}

words! {
    /// Which radius of a bend a rule states.
    ///
    /// ```
    /// use dutchman_module::history::BendRadiusSide;
    /// assert_eq!(BendRadiusSide::Inside.as_str(), "inside");
    /// ```
    BendRadiusSide {
        /// The inside one.
        Inside = "inside",
        /// The outside one.
        Outside = "outside",
        /// The file doesn't say which.
        NotStated = "not_stated",
    }
}

words! {
    /// How the flat length of a bend is found.
    ///
    /// ```
    /// use dutchman_module::history::BendAllowance;
    /// assert_eq!(BendAllowance::NotDescribed.as_str(), "not_described");
    /// ```
    BendAllowance {
        /// By [`SheetRule::k_factor`].
        KFactor = "k_factor",
        /// By a table or a formula Dutchman can't describe yet.
        NotDescribed = "not_described",
        /// The file doesn't say.
        NotStated = "not_stated",
    }
}

/// The cut beside a bend, as a rule states it.
///
/// ```
/// use dutchman_module::history::{ReliefShape, RuleRelief};
/// let text = r#"{"shape": "obround", "width": null, "width_in_thicknesses": 1, "depth": null}"#;
/// let relief: RuleRelief = serde_json::from_str(text)?;
/// assert_eq!(relief.shape, ReliefShape::Obround);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RuleRelief {
    /// Its shape.
    pub shape: ReliefShape,
    /// Its width. `None`: not stated as a length.
    #[serde(deserialize_with = "nullable")]
    pub width: Option<Dimension>,
    /// Its width as a multiple of the thickness. `None`: not stated that way.
    #[serde(deserialize_with = "nullable")]
    pub width_in_thicknesses: Option<f64>,
    /// Its depth. `None`: not stated.
    #[serde(deserialize_with = "nullable")]
    pub depth: Option<Dimension>,
}

words! {
    /// The shape of the cut beside a bend.
    ///
    /// ```
    /// use dutchman_module::history::ReliefShape;
    /// assert_eq!(ReliefShape::Obround.as_str(), "obround");
    /// ```
    ReliefShape {
        /// A slot with round ends.
        Obround = "obround",
        /// The file states a shape Dutchman can't describe.
        NotDescribed = "not_described",
        /// The file doesn't state it.
        NotStated = "not_stated",
    }
}
