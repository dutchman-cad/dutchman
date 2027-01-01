//! Steps, and what each one does.

use serde::de::{Deserializer, Error as _};
use serde::Deserialize;
use serde_json::Value;

use super::{
    Blend, Coil, Distance, Draft, Faces, HelicalSweep, Hole, Loft, Mirror, Pattern, Pick, PointAt,
    Profile, SheetAttachedPlate, SheetBase, SheetBend, SheetContourFlange, SheetCorner,
    SheetEdgeFlange, SheetHem, SketchCurves, Sweep, ThinExtrude, ThinRevolve, Thread, WholeSketch,
};
use crate::value::{both, kinds, nullable, words, Unknown};
use crate::{Axis, Dimension, Frame, Id, Vec3};

/// A step of the source's timeline.
///
/// Every step is in the list, also those that are suppressed, rolled back, or `unread`.
///
/// ```
/// use dutchman_module::history::{Operation, Step};
/// let text = r#"{"id": "s1", "name": "Sketch 1", "suppressed": null, "rolled_back": false,
///     "bodies_before": [], "operation": {"kind": "sketch", "sketch": "k1"}}"#;
/// let step: Step = serde_json::from_str(text)?;
/// assert!(matches!(step.operation, Operation::Sketch(_)));
/// assert_eq!(step.suppressed, None); // The file doesn't state it.
/// assert_eq!(step.bodies_before, Some(vec![])); // The file stores that shape, and it is empty.
/// assert_eq!(step.makes, None); // Not known.
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Step {
    /// Its id.
    pub id: Id,
    /// Its name in the source.
    pub name: String,
    /// The component it belongs to, when the file has several.
    pub component: Option<Id>,
    /// The step a sketch is kept inside of. The sketch comes right before that step.
    pub part_of: Option<Id>,
    /// Whether it is suppressed. `None`: the file doesn't state it.
    #[serde(deserialize_with = "nullable")]
    pub suppressed: Option<bool>,
    /// Whether the source had rolled its timeline back to before this step. The final shape
    /// doesn't include it then.
    pub rolled_back: bool,
    /// The earlier steps it refers to, as far as Dutchman knows them.
    pub uses: Option<Vec<Id>>,
    /// The parameters its sizes are bound to.
    pub uses_parameters: Option<Vec<Id>>,
    /// The bodies just before this step. `None`: the file doesn't store that shape.
    pub bodies_before: Option<Vec<Id>>,
    /// The bodies it makes or changes. `None`: not known.
    pub makes: Option<Vec<Id>>,
    /// What it does.
    pub operation: Operation,
    /// The source record for `shape_after`. Missing and null stay distinct.
    #[serde(default)]
    pub shape_after: crate::Field<serde_json::Value>,
    /// The source record for `shape_after_bodies`. Missing and null stay distinct.
    #[serde(default)]
    pub shape_after_bodies: crate::Field<serde_json::Value>,
    /// The source record for `shape_after_reason`. Missing and null stay distinct.
    #[serde(default)]
    pub shape_after_reason: crate::Field<serde_json::Value>,
}

kinds! {
    /// What a step does.
    ///
    /// Treat [`Operation::Unknown`] like [`Operation::Unread`]: new kinds can appear within
    /// version 1. [`Operation::unread_reason`] covers both, and new kinds inside a step too.
    ///
    /// ```
    /// use dutchman_module::history::Operation;
    /// let text = r#"{"kind": "unread", "source_kind": "x:knurl",
    ///     "reason": "only the source's own name for it is known"}"#;
    /// let step: Operation = serde_json::from_str(text)?;
    /// assert_eq!(step.kind(), "unread");
    /// assert!(step.unread_reason().is_some());
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Operation, "an operation", "kind" {
        /// Names an entry in [`History::sketches`](super::History::sketches).
        Sketch(WholeSketch) = "sketch",
        /// Names an entry in [`History::sketches_3d`](super::History::sketches_3d).
        Sketch3d(WholeSketch) = "sketch_3d",
        /// A profile moved along a straight line.
        Extrude(Extrude) = "extrude",
        /// A profile turned about an axis.
        Revolve(Revolve) = "revolve",
        /// An extrude that builds a wall. Never a solid.
        ThinExtrude(ThinExtrude) = "thin_extrude",
        /// A revolve that builds a wall. Never a solid.
        ThinRevolve(ThinRevolve) = "thin_revolve",
        /// Rounded edges.
        Fillet(Blend) = "fillet",
        /// Beveled edges.
        Chamfer(Blend) = "chamfer",
        /// Rounded edges, at least one set with a radius that changes along it.
        VariableFillet(Blend) = "variable_fillet",
        /// Faces tilted about a neutral plane.
        Draft(Draft) = "draft",
        /// One hole, or several alike.
        Hole(Hole) = "hole",
        /// A thread on a face that no hole step makes.
        Thread(Thread) = "thread",
        /// A solid hollowed out.
        Shell(Shell) = "shell",
        /// Something repeated in a layout.
        Pattern(Pattern) = "pattern",
        /// Something reflected.
        Mirror(Mirror) = "mirror",
        /// The base of a sheet.
        SheetBase(SheetBase) = "sheet_base",
        /// A wall grown from edges of a sheet.
        SheetEdgeFlange(SheetEdgeFlange) = "sheet_edge_flange",
        /// A plate that a later bend joins to the sheet.
        SheetAttachedPlate(SheetAttachedPlate) = "sheet_attached_plate",
        /// A bend that joins a plate to the sheet.
        SheetBend(SheetBend) = "sheet_bend",
        /// A sheet made from an open chain of curves.
        SheetContourFlange(SheetContourFlange) = "sheet_contour_flange",
        /// A corner that changes no shape.
        SheetCorner(SheetCorner) = "sheet_corner",
        /// A sheet folded back over itself.
        SheetHem(SheetHem) = "sheet_hem",
        /// A reference plane, where it ended up.
        Plane(ReferencePlane) = "plane",
        /// A reference axis, where it ended up.
        Axis(ReferenceAxis) = "axis",
        /// A reference point, where it ended up.
        Point(PointAt<Vec3>) = "point",
        /// A ready-made box.
        Box(BoxSolid) = "box",
        /// A ready-made cylinder.
        Cylinder(CylinderSolid) = "cylinder",
        /// A ready-made cone.
        Cone(ConeSolid) = "cone",
        /// A ready-made sphere.
        Sphere(SphereSolid) = "sphere",
        /// A ready-made torus.
        Torus(TorusSolid) = "torus",
        /// Bodies joined, cut, or intersected.
        Combine(CombineBodies) = "combine",
        /// Bodies cut in pieces.
        SplitBody(SplitBody) = "split_body",
        /// Bodies moved or copied.
        MoveBodies(MoveBodies) = "move_bodies",
        /// Bodies removed.
        DeleteBodies(DeleteBodies) = "delete_bodies",
        /// Faces moved.
        MoveFaces(MoveFaces) = "move_faces",
        /// Faces moved along their normals.
        OffsetFaces(OffsetFaces) = "offset_faces",
        /// Faces removed.
        DeleteFaces(DeleteFaces) = "delete_faces",
        /// Faces put in the place of others.
        ReplaceFaces(ReplaceFaces) = "replace_faces",
        /// Faces divided. The body keeps its shape.
        SplitFaces(SplitFaces) = "split_faces",
        /// A shape through several sections.
        Loft(Loft) = "loft",
        /// A section moved along a path.
        Sweep(Sweep) = "sweep",
        /// A section given by size, wound round a helix.
        Coil(Coil) = "coil",
        /// A sketch profile swept along a helix.
        HelicalSweep(HelicalSweep) = "helical_sweep",
        /// One step that extrudes or revolves several sketches.
        SweepsTogether(SweepsTogether) = "sweeps_together",
        /// An imported or copied body. It has no recipe.
        StoredShape = "stored_shape",
        /// The step changes no shape, such as a folder or a joint.
        NoShape(NoShape) = "no_shape",
        /// thin extrude two walls.
        ThinExtrudeTwoWalls(super::additional::ThinExtrudeTwoWalls) = "thin_extrude_two_walls",
        /// draft sets.
        DraftSets(super::additional::DraftSets) = "draft_sets",
        /// hole with exit.
        HoleWithExit(super::additional::HoleWithExit) = "hole_with_exit",
        /// hole both sides.
        HoleBothSides(super::additional::HoleBothSides) = "hole_both_sides",
        /// sheet from solid.
        SheetFromSolid(super::additional::SheetFromSolid) = "sheet_from_solid",
        /// sheet partial flange.
        SheetPartialFlange(super::additional::SheetPartialFlange) = "sheet_partial_flange",
        /// sheet mitered flange.
        SheetMiteredFlange(super::additional::SheetMiteredFlange) = "sheet_mitered_flange",
        /// sheet profile flange.
        SheetProfileFlange(super::additional::SheetProfileFlange) = "sheet_profile_flange",
        /// sheet fold.
        SheetFold(super::additional::SheetFold) = "sheet_fold",
        /// sheet rip.
        SheetRip(super::additional::SheetRip) = "sheet_rip",
        /// sheet corner seam.
        SheetCornerSeam(super::additional::SheetCornerSeam) = "sheet_corner_seam",
        /// split and keep.
        SplitAndKeep(super::additional::SplitAndKeep) = "split_and_keep",
        /// move bodies in order.
        MoveBodiesInOrder(super::additional::MoveBodiesInOrder) = "move_bodies_in_order",
        /// scale bodies.
        ScaleBodies(super::additional::ScaleBodies) = "scale_bodies",
        /// conical coil.
        ConicalCoil(super::additional::ConicalCoil) = "conical_coil",
        /// spiral coil.
        SpiralCoil(super::additional::SpiralCoil) = "spiral_coil",
        /// conical helical sweep.
        ConicalHelicalSweep(super::additional::ConicalHelicalSweep) = "conical_helical_sweep",
        /// spiral sweep.
        SpiralSweep(super::additional::SpiralSweep) = "spiral_sweep",
        /// Dutchman can't describe the step yet.
        Unread(UnreadStep) = "unread",
    }
}

impl Operation {
    /// Why this step can't be rebuilt from the document: Dutchman could not read it, or this
    /// crate doesn't know its kind or the kind of a part that decides its shape, such as the end of
    /// an extrude or the layout of a pattern. For [`Operation::SweepsTogether`], it is the first
    /// reason among its steps. `None` for a step that is described.
    ///
    /// A picked edge or face, a set of bodies, and the facts of a thread can still be unknown when
    /// this is `None`. They say so themselves.
    ///
    /// ```
    /// use dutchman_module::history::Operation;
    /// let known: Operation = serde_json::from_str(r#"{"kind": "stored_shape"}"#)?;
    /// assert_eq!(known.unread_reason(), None);
    /// let newer: Operation = serde_json::from_str(r#"{"kind": "knurl"}"#)?;
    /// assert!(newer.unread_reason().is_some_and(|why| why.contains("knurl")));
    /// let part: Operation = serde_json::from_str(r#"{"kind": "move_faces", "faces": [],
    ///     "motions": [{"kind": "spiral"}]}"#)?;
    /// assert!(part.unread_reason().is_some_and(|why| why.contains("spiral")));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    pub fn unread_reason(&self) -> Option<String> {
        match self {
            Self::Unread(unread) if unread.reason.trim().is_empty() => {
                Some("Dutchman could not read this step.".to_owned())
            }
            Self::Unread(unread) => Some(unread.reason.clone()),
            Self::Unknown(unknown) => Some(format!(
                "This module does not know this kind of step yet ({}).",
                unknown.kind
            )),
            Self::ThinExtrudeTwoWalls(_) => Some("This module preserves this operation but does not interpret its geometry yet (thin_extrude_two_walls).".to_owned()),
            Self::DraftSets(_) => Some("This module preserves this operation but does not interpret its geometry yet (draft_sets).".to_owned()),
            Self::HoleWithExit(_) => Some("This module preserves this operation but does not interpret its geometry yet (hole_with_exit).".to_owned()),
            Self::HoleBothSides(_) => Some("This module preserves this operation but does not interpret its geometry yet (hole_both_sides).".to_owned()),
            Self::SheetFromSolid(_) => Some("This module preserves this operation but does not interpret its geometry yet (sheet_from_solid).".to_owned()),
            Self::SheetPartialFlange(_) => Some("This module preserves this operation but does not interpret its geometry yet (sheet_partial_flange).".to_owned()),
            Self::SheetMiteredFlange(_) => Some("This module preserves this operation but does not interpret its geometry yet (sheet_mitered_flange).".to_owned()),
            Self::SheetProfileFlange(_) => Some("This module preserves this operation but does not interpret its geometry yet (sheet_profile_flange).".to_owned()),
            Self::SheetFold(_) => Some("This module preserves this operation but does not interpret its geometry yet (sheet_fold).".to_owned()),
            Self::SheetRip(_) => Some("This module preserves this operation but does not interpret its geometry yet (sheet_rip).".to_owned()),
            Self::SheetCornerSeam(_) => Some("This module preserves this operation but does not interpret its geometry yet (sheet_corner_seam).".to_owned()),
            Self::SplitAndKeep(_) => Some("This module preserves this operation but does not interpret its geometry yet (split_and_keep).".to_owned()),
            Self::MoveBodiesInOrder(_) => Some("This module preserves this operation but does not interpret its geometry yet (move_bodies_in_order).".to_owned()),
            Self::ScaleBodies(_) => Some("This module preserves this operation but does not interpret its geometry yet (scale_bodies).".to_owned()),
            Self::ConicalCoil(_) => Some("This module preserves this operation but does not interpret its geometry yet (conical_coil).".to_owned()),
            Self::SpiralCoil(_) => Some("This module preserves this operation but does not interpret its geometry yet (spiral_coil).".to_owned()),
            Self::ConicalHelicalSweep(_) => Some("This module preserves this operation but does not interpret its geometry yet (conical_helical_sweep).".to_owned()),
            Self::SpiralSweep(_) => Some("This module preserves this operation but does not interpret its geometry yet (spiral_sweep).".to_owned()),
            Self::SweepsTogether(together) => together.sweeps.iter().find_map(Self::unread_reason),
            _ => self.unknown_part().map(|part| {
                format!(
                    "This module does not know a part of this step yet ({}).",
                    part.kind
                )
            }),
        }
    }
}

/// A step Dutchman can't describe yet. You usually can't rebuild anything after it either.
///
/// ```
/// use dutchman_module::history::UnreadStep;
/// let text = r#"{"source_kind": "x:knurl", "reason": "its size is not stated"}"#;
/// assert_eq!(serde_json::from_str::<UnreadStep>(text)?.reason, "its size is not stated");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct UnreadStep {
    /// A label for logs. It can change.
    pub source_kind: String,
    /// Why, ready to show to a person.
    pub reason: String,
}

/// A step that changes no shape.
///
/// ```
/// use dutchman_module::history::NoShape;
/// let folder: NoShape = serde_json::from_str(r#"{"source_kind": "tree_node"}"#)?;
/// assert_eq!(folder.source_kind, "tree_node");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct NoShape {
    /// A label for logs. It can change.
    pub source_kind: String,
}

/// What a step does with its material, and to which bodies.
///
/// ```
/// use dutchman_module::history::{BodySet, Effect, EffectResult};
/// let text = r#"{"result": "cut", "bodies": {"stated": "listed", "ids": ["b1"]}}"#;
/// let effect: Effect = serde_json::from_str(text)?;
/// assert_eq!(effect.result, EffectResult::Cut);
/// let Some(BodySet::Listed(listed)) = effect.bodies else { panic!() };
/// assert_eq!(listed.ids, ["b1"]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Effect {
    /// What it does.
    pub result: EffectResult,
    /// The bodies it acts on. A `new_body` has none.
    pub bodies: Option<BodySet>,
}

words! {
    /// What a step does with its material.
    ///
    /// ```
    /// use dutchman_module::history::EffectResult;
    /// assert_eq!(EffectResult::NewBody.as_str(), "new_body");
    /// ```
    EffectResult {
        /// It makes a body.
        NewBody = "new_body",
        /// It adds to bodies.
        Join = "join",
        /// It takes from bodies.
        Cut = "cut",
        /// It keeps what it shares with bodies.
        Intersect = "intersect",
        /// The file doesn't say.
        NotStated = "not_stated",
    }
}

kinds! {
    /// Which bodies a step names, in the ids of [`Step::bodies_before`].
    ///
    /// In a file with only one component, a single body in `bodies_before` can only be the one that
    /// `Unread` and `No` leave open. With several components that isn't certain.
    ///
    /// ```
    /// use dutchman_module::history::BodySet;
    /// assert_eq!(serde_json::from_str::<BodySet>(r#"{"stated": "all"}"#)?, BodySet::All);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    BodySet, "a set of bodies", "stated" {
        /// Every body there is at that step.
        All = "all",
        /// Only these.
        Listed(ListedBodies) = "listed",
        /// The file names bodies, but Dutchman can't tell which ones yet.
        Unread = "unread",
        /// The file doesn't state them.
        No = "no",
    }
}

/// Bodies by their ids.
///
/// ```
/// use dutchman_module::history::ListedBodies;
/// let bodies: ListedBodies = serde_json::from_str(r#"{"ids": ["b1", "b2"]}"#)?;
/// assert_eq!(bodies.ids.len(), 2);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ListedBodies {
    /// The ids.
    pub ids: Vec<Id>,
}

/// A profile moved along a straight line.
///
/// ```
/// use dutchman_module::history::{Extrude, ExtrudeUntil};
/// let text = r#"{"profile": {"kind": "areas", "sketch": "k1", "areas": []},
///     "direction": [0, 0, 1], "start": {"kind": "profile"}, "solid": true,
///     "first": {"kind": "distance", "distance": {"value": 10, "unit": "mm"}},
///     "effect": {"result": "new_body"}}"#;
/// let extrude: Extrude = serde_json::from_str(text)?;
/// let ExtrudeUntil::Distance(end) = &extrude.first.until else { panic!() };
/// assert_eq!(end.distance.value, 10.0);
/// assert!(extrude.second.is_none() && !extrude.symmetric);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Extrude {
    /// What is moved.
    pub profile: Profile,
    /// The way it goes, of length 1, already turned around if the source reverses it. `None`: the
    /// profile is a face of the body. Use the direction the face looks.
    #[serde(deserialize_with = "nullable")]
    pub direction: Option<Vec3>,
    /// Where it starts.
    pub start: ExtrudeStart,
    /// Where it ends along `direction`.
    pub first: ExtrudeEnd,
    /// Where it ends against `direction`. `None`: it goes one way only.
    pub second: Option<ExtrudeEnd>,
    /// Whether the source has one size for both ways. `first` and `second` each have their half.
    #[serde(default)]
    pub symmetric: bool,
    /// Whether it makes a solid, and not a surface. `None`: not stated.
    pub solid: Option<bool>,
    /// Whether the holes of the profile taper the way its outside does. `None`: not stated.
    pub holes_taper_with_outside: Option<bool>,
    /// What it does to the bodies.
    pub effect: Effect,
}

kinds! {
    /// Where an extrude starts.
    ///
    /// ```
    /// use dutchman_module::history::ExtrudeStart;
    /// let text = r#"{"kind": "offset", "distance": {"value": 3, "unit": "mm"}}"#;
    /// assert!(matches!(serde_json::from_str(text)?, ExtrudeStart::Offset(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    ExtrudeStart, "the start of an extrude", "kind" {
        /// At the sketch plane.
        Profile = "profile",
        /// This far from the sketch plane, along the sketch's normal.
        Offset(Distance) = "offset",
        /// At a face.
        Face(FaceAndOffset) = "face",
        /// At a plane.
        Plane(ReferencePlane) = "plane",
    }
}

/// A face, and a distance from it.
///
/// ```
/// use dutchman_module::history::FaceAndOffset;
/// let text = r#"{"faces": [], "offset": {"value": 1, "unit": "mm"}}"#;
/// let at: FaceAndOffset = serde_json::from_str(text)?;
/// assert_eq!(at.offset.map(|offset| offset.value), Some(1.0));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct FaceAndOffset {
    /// The picked face, with how well it is known.
    pub faces: Vec<Pick>,
    /// The distance. `None`: the end of an extrude is at the face itself.
    pub offset: Option<Dimension>,
}

/// One end of an extrude.
///
/// ```
/// use dutchman_module::history::{ExtrudeEnd, ExtrudeUntil};
/// let text = r#"{"kind": "through_all", "taper": {"value": -0.1, "unit": "rad"}}"#;
/// let end: ExtrudeEnd = serde_json::from_str(text)?;
/// assert_eq!(end.until, ExtrudeUntil::ThroughAll);
/// assert_eq!(end.taper.map(|taper| taper.value), Some(-0.1));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct ExtrudeEnd {
    /// Where it ends.
    pub until: ExtrudeUntil,
    /// How the section changes on the way. It is positive when the section grows. `None`: not
    /// stated.
    pub taper: Option<Dimension>,
}

impl<'de> Deserialize<'de> for ExtrudeEnd {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Beside {
            taper: Option<Dimension>,
        }
        let (beside, until): (Beside, ExtrudeUntil) = both(deserializer)?;
        Ok(Self {
            until,
            taper: beside.taper,
        })
    }
}

kinds! {
    /// Where an extrude ends.
    ///
    /// ```
    /// use dutchman_module::history::ExtrudeUntil;
    /// let end: ExtrudeUntil = serde_json::from_str(r#"{"kind": "point", "at": [0, 0, 9]}"#)?;
    /// assert!(matches!(end, ExtrudeUntil::Point(end) if end.at[2] == 9.0));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    ExtrudeUntil, "the end of an extrude", "kind" {
        /// After this distance.
        Distance(Distance) = "distance",
        /// Behind everything.
        ThroughAll = "through_all",
        /// At the next face.
        Next = "next",
        /// At a face.
        Face(FaceAndOffset) = "face",
        /// At a plane.
        Plane(ReferencePlane) = "plane",
        /// At a point.
        Point(PointAt<Vec3>) = "point",
    }
}

/// A profile turned about an axis.
///
/// ```
/// use dutchman_module::history::{Revolve, Turn};
/// let text = r#"{"profile": {"kind": "areas", "sketch": "k1", "areas": []},
///     "axis": {"through": [0, 0, 0], "direction": [0, 1, 0]},
///     "first": {"kind": "angle", "angle": {"value": 6.283185307179586, "unit": "rad"}},
///     "effect": {"result": "new_body"}}"#;
/// let revolve: Revolve = serde_json::from_str(text)?;
/// assert!(matches!(revolve.first, Turn::Angle(_)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Revolve {
    /// What is turned.
    pub profile: Profile,
    /// The axis.
    pub axis: Axis,
    /// How far it turns, right-handed about the axis.
    pub first: Turn,
    /// How far it turns the other way. `None`: it goes one way only.
    pub second: Option<Turn>,
    /// Whether the source has one size for both ways. `first` and `second` each have their half.
    #[serde(default)]
    pub symmetric: bool,
    /// Whether it makes a solid, and not a surface. `None`: not stated.
    pub solid: Option<bool>,
    /// What it does to the bodies.
    pub effect: Effect,
}

kinds! {
    /// How far a revolve turns.
    ///
    /// ```
    /// use dutchman_module::history::Turn;
    /// assert_eq!(serde_json::from_str::<Turn>(r#"{"kind": "next"}"#)?, Turn::Next);
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Turn, "the turn of a revolve", "kind" {
        /// Through this angle.
        Angle(TurnAngle) = "angle",
        /// Up to the next face.
        Next = "next",
    }
}

/// An angle to turn through.
///
/// ```
/// use dutchman_module::history::TurnAngle;
/// let turn: TurnAngle = serde_json::from_str(r#"{"angle": {"value": 1.5, "unit": "rad"}}"#)?;
/// assert_eq!(turn.angle.value, 1.5);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TurnAngle {
    /// The angle.
    pub angle: Dimension,
}

/// A solid hollowed out.
///
/// ```
/// use dutchman_module::history::Shell;
/// let text = r#"{"thickness": {"value": 2, "unit": "mm"}, "outward": false, "open_faces": []}"#;
/// let shell: Shell = serde_json::from_str(text)?;
/// assert!(!shell.outward);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Shell {
    /// The thickness of the wall.
    pub thickness: Dimension,
    /// Whether the wall lies outside the old faces.
    pub outward: bool,
    /// The faces that are left open.
    pub open_faces: Vec<Pick>,
    /// What happens at the corners of the wall. `None`: not stated.
    pub corners: Option<ShellCorners>,
}

words! {
    /// What a shell does at the corners of its wall.
    ///
    /// ```
    /// use dutchman_module::history::ShellCorners;
    /// assert_eq!(ShellCorners::Sharp.as_str(), "sharp");
    /// ```
    ShellCorners {
        /// They stay sharp.
        Sharp = "sharp",
    }
}

/// A plane by its frame.
///
/// ```
/// use dutchman_module::history::ReferencePlane;
/// let text = r#"{"plane": {"origin": [0, 0, 4], "x_axis": [1, 0, 0], "y_axis": [0, 1, 0],
///     "normal": [0, 0, 1]}}"#;
/// assert_eq!(serde_json::from_str::<ReferencePlane>(text)?.plane.origin[2], 4.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct ReferencePlane {
    /// The plane.
    pub plane: Frame,
}

/// An axis.
///
/// ```
/// use dutchman_module::history::ReferenceAxis;
/// let text = r#"{"axis": {"through": [0, 0, 0], "direction": [0, 0, 1]}}"#;
/// assert_eq!(serde_json::from_str::<ReferenceAxis>(text)?.axis.direction[2], 1.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct ReferenceAxis {
    /// The axis.
    pub axis: Axis,
}

/// A ready-made box.
///
/// ```
/// use dutchman_module::history::BoxSolid;
/// let text = r#"{"size": [{"value": 1, "unit": "mm"}, {"value": 2, "unit": "mm"},
///     {"value": 3, "unit": "mm"}], "effect": {"result": "new_body"}, "frame":
///     {"origin": [0, 0, 0], "x_axis": [1, 0, 0], "y_axis": [0, 1, 0], "normal": [0, 0, 1]}}"#;
/// assert_eq!(serde_json::from_str::<BoxSolid>(text)?.size[2].value, 3.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct BoxSolid {
    /// Its sizes along the frame's x axis, y axis, and normal.
    pub size: [Dimension; 3],
    /// Its corner and its directions.
    pub frame: Frame,
    /// What it does to the bodies.
    pub effect: Effect,
}

/// A ready-made cylinder, or a sector of one.
///
/// ```
/// use dutchman_module::history::CylinderSolid;
/// let text = r#"{"radius": {"value": 3, "unit": "mm"}, "height": {"value": 9, "unit": "mm"},
///     "angle": {"value": 6.283185307179586, "unit": "rad"}, "effect": {"result": "new_body"},
///     "frame": {"origin": [0, 0, 0], "x_axis": [1, 0, 0], "y_axis": [0, 1, 0],
///               "normal": [0, 0, 1]}}"#;
/// assert_eq!(serde_json::from_str::<CylinderSolid>(text)?.height.value, 9.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CylinderSolid {
    /// Its radius.
    pub radius: Dimension,
    /// Its height, along the frame's normal.
    pub height: Dimension,
    /// The angle it covers. A whole cylinder has 2π.
    pub angle: Dimension,
    /// The center of its base, and its directions.
    pub frame: Frame,
    /// What it does to the bodies.
    pub effect: Effect,
}

/// A ready-made cone, or a sector of one.
///
/// ```
/// use dutchman_module::history::ConeSolid;
/// let text = r#"{"bottom_radius": {"value": 3, "unit": "mm"}, "top_radius":
///     {"value": 0, "unit": "mm"}, "height": {"value": 9, "unit": "mm"},
///     "angle": {"value": 6.283185307179586, "unit": "rad"}, "effect": {"result": "new_body"},
///     "frame": {"origin": [0, 0, 0], "x_axis": [1, 0, 0], "y_axis": [0, 1, 0],
///               "normal": [0, 0, 1]}}"#;
/// assert_eq!(serde_json::from_str::<ConeSolid>(text)?.top_radius.value, 0.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ConeSolid {
    /// Its radius at the base.
    pub bottom_radius: Dimension,
    /// Its radius at the top. 0 for a pointed one.
    pub top_radius: Dimension,
    /// Its height, along the frame's normal.
    pub height: Dimension,
    /// The angle it covers. A whole cone has 2π.
    pub angle: Dimension,
    /// The center of its base, and its directions.
    pub frame: Frame,
    /// What it does to the bodies.
    pub effect: Effect,
}

/// A ready-made sphere.
///
/// ```
/// use dutchman_module::history::SphereSolid;
/// let text = r#"{"center": [0, 0, 0], "radius": {"value": 3, "unit": "mm"},
///     "effect": {"result": "new_body"}}"#;
/// assert_eq!(serde_json::from_str::<SphereSolid>(text)?.radius.value, 3.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SphereSolid {
    /// Its center.
    pub center: Vec3,
    /// Its radius.
    pub radius: Dimension,
    /// What it does to the bodies.
    pub effect: Effect,
}

/// A ready-made torus.
///
/// ```
/// use dutchman_module::history::TorusSolid;
/// let text = r#"{"center": [0, 0, 0], "axis": [0, 0, 1], "major_radius":
///     {"value": 9, "unit": "mm"}, "minor_radius": {"value": 1, "unit": "mm"},
///     "effect": {"result": "new_body"}}"#;
/// assert_eq!(serde_json::from_str::<TorusSolid>(text)?.major_radius.value, 9.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TorusSolid {
    /// Its center.
    pub center: Vec3,
    /// The direction of its axis, of length 1.
    pub axis: Vec3,
    /// The distance from the center to the middle of the tube.
    pub major_radius: Dimension,
    /// The radius of the tube.
    pub minor_radius: Dimension,
    /// What it does to the bodies.
    pub effect: Effect,
}

/// Bodies joined, cut, or intersected.
///
/// ```
/// use dutchman_module::history::{CombineBodies, CombineOperation};
/// let text = r#"{"operation": "cut", "target": {"stated": "listed", "ids": ["b1"]},
///     "tools": {"stated": "unread"}, "keep_tools": false}"#;
/// let combine: CombineBodies = serde_json::from_str(text)?;
/// assert_eq!(combine.operation, CombineOperation::Cut);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CombineBodies {
    /// What is done.
    pub operation: CombineOperation,
    /// The body that keeps its identity in the result.
    pub target: BodySet,
    /// The bodies it is combined with.
    pub tools: BodySet,
    /// Whether the tools are still there afterward.
    pub keep_tools: bool,
}

words! {
    /// How bodies are combined.
    ///
    /// ```
    /// use dutchman_module::history::CombineOperation;
    /// assert_eq!(CombineOperation::Join.as_str(), "join");
    /// ```
    CombineOperation {
        /// The tools are added to the target.
        Join = "join",
        /// The tools are taken from the target.
        Cut = "cut",
        /// What all of them share is kept.
        Intersect = "intersect",
    }
}

/// Bodies cut in pieces.
///
/// ```
/// use dutchman_module::history::{SplitBody, SplitTool};
/// let text = r#"{"bodies": {"stated": "all"}, "tool": {"kind": "plane", "step": "s3"},
///     "tool_extended": false, "pieces_kept": "not_stated"}"#;
/// let split: SplitBody = serde_json::from_str(text)?;
/// assert!(matches!(split.tool, SplitTool::Plane(_)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SplitBody {
    /// The bodies that are cut.
    pub bodies: BodySet,
    /// What cuts them.
    pub tool: SplitTool,
    /// Whether the tool runs on past its own edges. Always false in version 1.
    pub tool_extended: bool,
    /// Which pieces stay. Always `not_stated` in version 1.
    pub pieces_kept: PiecesKept,
}

words! {
    /// Which pieces of a split body stay.
    ///
    /// ```
    /// use dutchman_module::history::PiecesKept;
    /// assert_eq!(PiecesKept::NotStated.as_str(), "not_stated");
    /// ```
    PiecesKept {
        /// The file doesn't say.
        NotStated = "not_stated",
    }
}

kinds! {
    /// What cuts a body or a face.
    ///
    /// ```
    /// use dutchman_module::history::SplitTool;
    /// let text = r#"{"kind": "curves", "sketch": "k1", "curves": ["c1"]}"#;
    /// assert!(matches!(serde_json::from_str(text)?, SplitTool::Curves(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    SplitTool, "the tool of a split", "kind" {
        /// The plane of an earlier step.
        Plane(PlaneStep) = "plane",
        /// Bodies.
        Bodies(ToolBodies) = "bodies",
        /// Faces.
        Faces(Faces) = "faces",
        /// A whole sketch.
        Sketch(WholeSketch) = "sketch",
        /// Some curves of a sketch. Only for faces.
        Curves(SketchCurves) = "curves",
    }
}

/// The step of a plane.
///
/// ```
/// use dutchman_module::history::PlaneStep;
/// assert_eq!(serde_json::from_str::<PlaneStep>(r#"{"step": "s3"}"#)?.step, "s3");
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct PlaneStep {
    /// The id of the step.
    pub step: Id,
}

/// Bodies that cut others.
///
/// ```
/// use dutchman_module::history::{BodySet, ToolBodies};
/// let tool: ToolBodies = serde_json::from_str(r#"{"bodies": {"stated": "unread"}}"#)?;
/// assert_eq!(tool.bodies, BodySet::Unread);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ToolBodies {
    /// The bodies.
    pub bodies: BodySet,
}

/// Bodies moved or copied.
///
/// ```
/// use dutchman_module::history::{BodyMotion, MoveBodies};
/// let text = r#"{"bodies": {"stated": "all"}, "copy": true, "copies": 2,
///     "motion": {"kind": "translate", "by": [5, 0, 0]}}"#;
/// let step: MoveBodies = serde_json::from_str(text)?;
/// assert_eq!(step.copies, Some(2));
/// assert!(matches!(step.motion, BodyMotion::Translate(_)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct MoveBodies {
    /// The bodies.
    pub bodies: BodySet,
    /// Whether the originals stay.
    pub copy: bool,
    /// How many new ones appear, with `copy`. Copy k has the motion applied k times.
    pub copies: Option<u64>,
    /// How they move.
    pub motion: BodyMotion,
}

kinds! {
    /// How bodies move.
    ///
    /// ```
    /// use dutchman_module::history::BodyMotion;
    /// let text = r#"{"kind": "rotate", "axis": {"through": [0, 0, 0], "direction": [0, 0, 1]},
    ///     "angle": {"value": 1.57, "unit": "rad"}}"#;
    /// assert!(matches!(serde_json::from_str(text)?, BodyMotion::Rotate(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    BodyMotion, "the motion of a body", "kind" {
        /// By a vector.
        Translate(TranslateBy) = "translate",
        /// Right-handed about an axis.
        Rotate(RotateAbout) = "rotate",
    }
}

/// A shift by a vector.
///
/// ```
/// use dutchman_module::history::TranslateBy;
/// let shift: TranslateBy = serde_json::from_str(r#"{"by": [5, 0, 0]}"#)?;
/// assert_eq!(shift.by, [5.0, 0.0, 0.0]);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct TranslateBy {
    /// The vector, in millimeters.
    pub by: Vec3,
}

/// A right-handed turn about an axis that is fixed in the model.
///
/// ```
/// use dutchman_module::history::RotateAbout;
/// let text = r#"{"axis": {"through": [0, 0, 0], "direction": [0, 0, 1]},
///     "angle": {"value": 1.57, "unit": "rad"}}"#;
/// assert_eq!(serde_json::from_str::<RotateAbout>(text)?.angle.value, 1.57);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct RotateAbout {
    /// The axis.
    pub axis: Axis,
    /// The angle.
    pub angle: Dimension,
}

/// Bodies removed.
///
/// ```
/// use dutchman_module::history::{DeleteBodies, Removes};
/// let text = r#"{"bodies": {"stated": "unread"}, "removes": "all_unselected"}"#;
/// assert_eq!(serde_json::from_str::<DeleteBodies>(text)?.removes, Removes::AllUnselected);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct DeleteBodies {
    /// The bodies the source selects.
    pub bodies: BodySet,
    /// Whether it removes those or the others.
    pub removes: Removes,
}

words! {
    /// Which bodies a [`DeleteBodies`] removes.
    ///
    /// ```
    /// use dutchman_module::history::Removes;
    /// assert_eq!(Removes::Selected.as_str(), "selected");
    /// ```
    Removes {
        /// The selected ones.
        Selected = "selected",
        /// Every other body.
        AllUnselected = "all_unselected",
        /// The file doesn't say.
        NotStated = "not_stated",
    }
}

/// Faces moved rigidly.
///
/// ```
/// use dutchman_module::history::{FaceMotion, MoveFaces};
/// let text = r#"{"faces": [], "motions": [{"kind": "translate", "direction": [0, 0, 1],
///     "distance": {"value": -2, "unit": "mm"}}]}"#;
/// let step: MoveFaces = serde_json::from_str(text)?;
/// assert!(matches!(step.motions[0], FaceMotion::Translate(_)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct MoveFaces {
    /// The faces.
    pub faces: Vec<Pick>,
    /// The motions, applied in order. Directions and axes don't move along with the faces.
    pub motions: Vec<FaceMotion>,
    /// The names of settings the source keeps with the step that don't change its result.
    #[serde(default)]
    pub source_options: Vec<String>,
}

kinds! {
    /// One motion of moved faces.
    ///
    /// ```
    /// use dutchman_module::history::FaceMotion;
    /// let text = r#"{"kind": "rotate", "axis": {"through": [0, 0, 0], "direction": [0, 0, 1]},
    ///     "angle": {"value": 0.1, "unit": "rad"}}"#;
    /// assert!(matches!(serde_json::from_str(text)?, FaceMotion::Rotate(_)));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    FaceMotion, "the motion of a face", "kind" {
        /// Along a direction.
        Translate(TranslateAlong) = "translate",
        /// Right-handed about an axis.
        Rotate(RotateAbout) = "rotate",
    }
}

/// A shift along a direction.
///
/// ```
/// use dutchman_module::history::TranslateAlong;
/// let text = r#"{"direction": [0, 0, 1], "distance": {"value": -2, "unit": "mm"}}"#;
/// assert_eq!(serde_json::from_str::<TranslateAlong>(text)?.distance.value, -2.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TranslateAlong {
    /// The direction, of length 1.
    pub direction: Vec3,
    /// How far. A negative distance goes against the direction.
    pub distance: Dimension,
}

/// Faces moved along their own normals.
///
/// ```
/// use dutchman_module::history::OffsetFaces;
/// let text = r#"{"sets": [{"faces": [], "distance": {"value": 1, "unit": "mm"}}]}"#;
/// assert_eq!(serde_json::from_str::<OffsetFaces>(text)?.sets.len(), 1);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct OffsetFaces {
    /// Sets of faces, each with its distance.
    pub sets: Vec<OffsetSet>,
    /// The names of settings the source keeps with the step that don't change its result.
    #[serde(default)]
    pub source_options: Vec<String>,
}

/// Some faces and how far they move.
///
/// ```
/// use dutchman_module::history::OffsetSet;
/// let text = r#"{"faces": [], "distance": {"value": 1, "unit": "mm"}}"#;
/// assert_eq!(serde_json::from_str::<OffsetSet>(text)?.distance.value, 1.0);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct OffsetSet {
    /// The faces.
    pub faces: Vec<Pick>,
    /// How far, along each face's outward normal. A negative distance goes into the body, so 1
    /// makes a shaft 1 mm larger in radius and a hole 1 mm smaller.
    pub distance: Dimension,
}

/// Faces removed.
///
/// ```
/// use dutchman_module::history::{DeleteFaces, Gap};
/// let text = r#"{"faces": [], "gap": {"kind": "neighbors_extended"}}"#;
/// assert_eq!(serde_json::from_str::<DeleteFaces>(text)?.gap, Gap::NeighborsExtended);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct DeleteFaces {
    /// The faces.
    pub faces: Vec<Pick>,
    /// What becomes of the opening.
    pub gap: Gap,
    /// The names of settings the source keeps with the step that don't change its result.
    #[serde(default)]
    pub source_options: Vec<String>,
}

kinds! {
    /// What becomes of the opening that removed faces leave.
    ///
    /// ```
    /// use dutchman_module::history::Gap;
    /// let gap: Gap = serde_json::from_str(r#"{"kind": "new_face", "tangent": null}"#)?;
    /// assert!(matches!(gap, Gap::NewFace(face) if face.tangent.is_none()));
    /// # Ok::<(), serde_json::Error>(())
    /// ```
    Gap, "the gap of removed faces", "kind" {
        /// It stays open, and the result is a surface.
        LeftOpen = "left_open",
        /// The faces around it are extended until they meet.
        NeighborsExtended = "neighbors_extended",
        /// The source doesn't say.
        NotStated = "not_stated",
        /// One new face closes it.
        NewFace(NewFace) = "new_face",
    }
}

/// A face that closes an opening.
///
/// ```
/// use dutchman_module::history::NewFace;
/// let face: NewFace = serde_json::from_str(r#"{"tangent": true}"#)?;
/// assert_eq!(face.tangent, Some(true));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct NewFace {
    /// Whether it is tangent to its neighbors. `Some(false)`: it meets them at an angle. `None`:
    /// not stated.
    #[serde(deserialize_with = "nullable")]
    pub tangent: Option<bool>,
}

/// Faces put in the place of others.
///
/// ```
/// use dutchman_module::history::ReplaceFaces;
/// let text = r#"{"faces": [], "replacement": []}"#;
/// assert!(serde_json::from_str::<ReplaceFaces>(text)?.replacement.is_empty());
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ReplaceFaces {
    /// The faces that go.
    pub faces: Vec<Pick>,
    /// The faces that take their place.
    pub replacement: Vec<Pick>,
    /// The names of settings the source keeps with the step that don't change its result.
    #[serde(default)]
    pub source_options: Vec<String>,
}

/// Faces divided where a tool crosses them. All pieces stay.
///
/// ```
/// use dutchman_module::history::SplitFaces;
/// let text = r#"{"faces": [], "tool": {"kind": "sketch", "sketch": "k1"},
///     "tool_extended": true}"#;
/// assert!(serde_json::from_str::<SplitFaces>(text)?.tool_extended);
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SplitFaces {
    /// The faces.
    pub faces: Vec<Pick>,
    /// What divides them. A plane always cuts as a whole plane.
    pub tool: SplitTool,
    /// Whether the cut runs on past the tool's own edges until it divides the faces.
    pub tool_extended: bool,
}

/// One step that extrudes or revolves several sketches.
///
/// ```
/// use dutchman_module::history::{Operation, SweepsTogether};
/// let text = r#"{"sweeps": [{"kind": "stored_shape"}, {"kind": "sweeps_together", "sweeps": []}]}"#;
/// let together: SweepsTogether = serde_json::from_str(text)?;
/// assert_eq!(together.sweeps[0], Operation::StoredShape);
/// // The document never puts one inside another. A nested one is kept as something unknown.
/// assert!(matches!(together.sweeps[1], Operation::Unknown(_)));
/// # Ok::<(), serde_json::Error>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct SweepsTogether {
    /// A whole extrude or revolve for each sketch, to apply in order. They make one body: when the
    /// first is a `new_body`, a later `join` joins that body.
    pub sweeps: Vec<Operation>,
}

impl<'de> Deserialize<'de> for SweepsTogether {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Listed {
            sweeps: Vec<Value>,
        }
        const NESTED: &str = "sweeps_together";
        let mut sweeps = Vec::new();
        for raw in Listed::deserialize(deserializer)?.sweeps {
            // Kept flat, so a hostile document can't make this call itself over and over.
            if raw.get("kind").and_then(Value::as_str) == Some(NESTED) {
                sweeps.push(Operation::Unknown(Unknown {
                    kind: NESTED.to_owned(),
                    raw,
                }));
            } else {
                sweeps.push(Operation::deserialize(&raw).map_err(D::Error::custom)?);
            }
        }
        Ok(Self { sweeps })
    }
}
