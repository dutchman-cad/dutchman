//! Additional operation records from the history contract.
//! Fields with an unmodeled union retain their JSON, including unknown words.
use serde::Deserialize;
use serde_json::Value;
use crate::Field;
/// The `thin_extrude_two_walls` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ThinExtrudeTwoWalls {
    /// The source record for `profile`.
    pub profile: super::Profile,
    /// The source record for `direction`.
    pub direction: Value,
    /// The source record for `start`.
    pub start: super::ExtrudeStart,
    /// The source record for `first`.
    pub first: super::ExtrudeEnd,
    /// The source record for `second`.
    pub second: super::ExtrudeEnd,
    /// The source record for `solid`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub solid: Field<bool>,
    /// The source record for `holes_taper_with_outside`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub holes_taper_with_outside: Field<Value>,
    /// The source record for `walls`.
    pub walls: Value,
    /// The source record for `effect`.
    pub effect: super::Effect,
}
/// The `draft_sets` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct DraftSets {
    /// The source record for `sets`.
    pub sets: Vec<Value>,
    /// The source record for `neutral`.
    pub neutral: Value,
    /// The source record for `pull`.
    pub pull: crate::Vec3,
    /// The source record for `source_options`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub source_options: Field<Vec<String>>,
}
/// The `hole_with_exit` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct HoleWithExit {
    /// The source record for `places`.
    pub places: Vec<Value>,
    /// The source record for `start_faces`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub start_faces: Field<Vec<super::Pick>>,
    /// The step of the plane the hole starts on, when that isn't its sketch. `places` is on this plane already.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub start_plane: Field<Value>,
    /// The source record for `diameter`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub diameter: Field<crate::Dimension>,
    /// The source record for `end`.
    pub end: Value,
    /// The source record for `exit`.
    pub exit: Value,
    /// The source record for `head`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub head: Field<Value>,
    /// The source record for `bottom`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub bottom: Field<Value>,
    /// There is a thread. `thread_spec` describes it. This text stays for readers from before that field.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub thread: Field<Value>,
    /// The source record for `thread_spec`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub thread_spec: Field<super::ThreadSpec>,
    /// The source record for `effect`.
    pub effect: super::Effect,
}
/// The `hole_both_sides` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct HoleBothSides {
    /// The source record for `places`.
    pub places: Vec<Value>,
    /// The source record for `diameter`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub diameter: Field<crate::Dimension>,
    /// The end in `direction`.
    pub end: Value,
    /// The end against `direction`, from the same places.
    pub other_end: Value,
    /// Only on the side that `direction` points to.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub head: Field<Value>,
    /// The source record for `bottom`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub bottom: Field<Value>,
    /// There is a thread. `thread_spec` describes it. This text stays for readers from before that field.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub thread: Field<Value>,
    /// The source record for `thread_spec`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub thread_spec: Field<super::ThreadSpec>,
    /// The source record for `effect`.
    pub effect: super::Effect,
}
/// The `sheet_from_solid` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetFromSolid {
    /// The source record for `body`.
    pub body: super::BodySet,
    /// The source record for `fixed_face`.
    pub fixed_face: super::Pick,
    /// The source record for `thickness`.
    pub thickness: crate::Dimension,
    /// The source record for `bend_radius`.
    pub bend_radius: Value,
    /// The source record for `relief`.
    pub relief: Value,
    /// The source record for `keeps_solid`.
    pub keeps_solid: Value,
    /// The source record for `rule`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub rule: Field<crate::Id>,
    /// The source record for `source_options`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub source_options: Field<Vec<String>>,
}
/// The `sheet_partial_flange` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetPartialFlange {
    /// The source record for `edges`.
    pub edges: Vec<super::Pick>,
    /// The source record for `height`.
    pub height: crate::Dimension,
    /// The source record for `height_from`.
    pub height_from: Value,
    /// The source record for `angle`.
    pub angle: crate::Dimension,
    /// The source record for `bend_radius`.
    pub bend_radius: crate::Dimension,
    /// The source record for `bend_position`.
    pub bend_position: Value,
    /// The source record for `thickness`.
    pub thickness: Value,
    /// The source record for `k_factor`.
    pub k_factor: Value,
    /// One for each of `edges`, in the same order.
    pub spans: Vec<Value>,
    /// The source record for `corners`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub corners: Field<Value>,
    /// The source record for `relief`.
    pub relief: Value,
    /// The source record for `rule`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub rule: Field<crate::Id>,
}
/// The `sheet_mitered_flange` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetMiteredFlange {
    /// The source record for `edges`.
    pub edges: Vec<super::Pick>,
    /// The source record for `height`.
    pub height: crate::Dimension,
    /// The source record for `height_from`.
    pub height_from: Value,
    /// The source record for `angle`.
    pub angle: crate::Dimension,
    /// The source record for `bend_radius`.
    pub bend_radius: crate::Dimension,
    /// The source record for `bend_position`.
    pub bend_position: Value,
    /// The source record for `thickness`.
    pub thickness: Value,
    /// The source record for `k_factor`.
    pub k_factor: Value,
    /// The source record for `rule`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub rule: Field<crate::Id>,
    /// The source record for `miter`.
    pub miter: Value,
    /// The source record for `source_options`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub source_options: Field<Vec<String>>,
}
/// The `sheet_profile_flange` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetProfileFlange {
    /// The source record for `profile`.
    pub profile: super::Profile,
    /// The source record for `normal`.
    pub normal: crate::Vec3,
    /// The source record for `run`.
    pub run: Value,
    /// The source record for `thickness`.
    pub thickness: crate::Dimension,
    /// The source record for `side`.
    pub side: Value,
    /// The source record for `bend_radius`.
    pub bend_radius: crate::Dimension,
    /// The source record for `corner_radii`.
    pub corner_radii: Vec<Value>,
    /// The source record for `k_factor`.
    pub k_factor: Value,
    /// The source record for `relief`.
    pub relief: Value,
    /// The source record for `rule`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub rule: Field<crate::Id>,
}
/// The `sheet_fold` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetFold {
    /// The source record for `line`.
    pub line: Value,
    /// `left` is the side of d x m: d runs along the line, and m points out of the face that holds it.
    pub stays: Value,
    /// The source record for `turn`.
    pub turn: Value,
    /// The source record for `radius`.
    pub radius: crate::Dimension,
    /// The source record for `radius_side`.
    pub radius_side: Value,
    /// The source record for `zone`.
    pub zone: Value,
    /// The source record for `line_face`.
    pub line_face: Value,
    /// The source record for `k_factor`.
    pub k_factor: Value,
}
/// The `sheet_rip` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetRip {
    /// The source record for `cut`.
    pub cut: Value,
    /// Left out when the cut removes whole faces.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub opening: Field<Value>,
}
/// The `sheet_corner_seam` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SheetCornerSeam {
    /// The source record for `corners`.
    pub corners: Vec<Value>,
    /// The source record for `seam`.
    pub seam: Value,
    /// The source record for `relief`.
    pub relief: Value,
    /// The source record for `rule`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub rule: Field<crate::Id>,
}
/// The `split_and_keep` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SplitAndKeep {
    /// The source record for `bodies`.
    pub bodies: super::BodySet,
    /// The source record for `tool`.
    pub tool: Value,
    /// Whether the tool runs on past its edges. Null when the file doesn't say.
    pub tool_extended: Value,
    /// The source record for `kept`.
    pub kept: Value,
    /// The surface the split removes. Without this field, the tool stays.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub used_up: Field<super::BodySet>,
}
/// The `move_bodies_in_order` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct MoveBodiesInOrder {
    /// The source record for `bodies`.
    pub bodies: super::BodySet,
    /// The source record for `copy`.
    pub copy: bool,
    /// The source record for `copies`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub copies: Field<i64>,
    /// Applied from first to last. Copy k has the whole list applied k times, one time after another.
    pub motions: Vec<super::FaceMotion>,
    /// The source record for `source_options`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub source_options: Field<Vec<String>>,
}
/// The `scale_bodies` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ScaleBodies {
    /// The source record for `bodies`.
    pub bodies: super::BodySet,
    /// The source record for `copy`.
    pub copy: bool,
    /// The source record for `copies`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub copies: Field<i64>,
    /// The point that stays where it is.
    pub about: crate::Vec3,
    /// The source record for `scale`.
    pub scale: Value,
    /// The source record for `source_options`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub source_options: Field<Vec<String>>,
}
/// The `conical_coil` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ConicalCoil {
    /// The source record for `axis`.
    pub axis: crate::Axis,
    /// The source record for `start_direction`.
    pub start_direction: crate::Vec3,
    /// The source record for `diameter`.
    pub diameter: crate::Dimension,
    /// The source record for `pitch`.
    pub pitch: crate::Dimension,
    /// The source record for `height`.
    pub height: crate::Dimension,
    /// The source record for `turns`.
    pub turns: crate::Count,
    /// The source record for `stated`.
    pub stated: Vec<Value>,
    /// The source record for `radius_per_turn`.
    pub radius_per_turn: crate::Dimension,
    /// The source record for `taper`.
    pub taper: Value,
    /// The source record for `hand`.
    pub hand: Value,
    /// The source record for `section`.
    pub section: Value,
    /// The source record for `section_plane`.
    pub section_plane: Value,
    /// The source record for `section_placement`.
    pub section_placement: Value,
    /// The source record for `solid`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub solid: Field<bool>,
    /// The source record for `source_options`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub source_options: Field<Vec<String>>,
    /// The source record for `effect`.
    pub effect: super::Effect,
}
/// The `spiral_coil` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SpiralCoil {
    /// The source record for `axis`.
    pub axis: crate::Axis,
    /// The source record for `start_direction`.
    pub start_direction: crate::Vec3,
    /// The source record for `diameter`.
    pub diameter: crate::Dimension,
    /// The source record for `radius_per_turn`.
    pub radius_per_turn: crate::Dimension,
    /// The source record for `turns`.
    pub turns: crate::Count,
    /// The source record for `end_radius`.
    pub end_radius: crate::Dimension,
    /// The source record for `stated`.
    pub stated: Vec<Value>,
    /// The source record for `hand`.
    pub hand: Value,
    /// The source record for `section`.
    pub section: Value,
    /// The source record for `section_plane`.
    pub section_plane: Value,
    /// The source record for `section_placement`.
    pub section_placement: Value,
    /// The source record for `solid`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub solid: Field<bool>,
    /// The source record for `source_options`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub source_options: Field<Vec<String>>,
    /// The source record for `effect`.
    pub effect: super::Effect,
}
/// The `conical_helical_sweep` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ConicalHelicalSweep {
    /// The source record for `profile`.
    pub profile: super::Profile,
    /// The source record for `axis`.
    pub axis: crate::Axis,
    /// The source record for `pitch`.
    pub pitch: crate::Dimension,
    /// The source record for `height`.
    pub height: crate::Dimension,
    /// The source record for `turns`.
    pub turns: crate::Count,
    /// The source record for `stated`.
    pub stated: Vec<Value>,
    /// The source record for `radius_per_turn`.
    pub radius_per_turn: crate::Dimension,
    /// The source record for `taper`.
    pub taper: Value,
    /// Whether the profile keeps its angle to the axis or to the helix. We don't check that a profile stays clear of the axis when the helix narrows.
    pub orientation: Value,
    /// The source record for `hand`.
    pub hand: Value,
    /// The source record for `solid`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub solid: Field<bool>,
    /// The source record for `source_options`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub source_options: Field<Vec<String>>,
    /// The source record for `effect`.
    pub effect: super::Effect,
}
/// The `spiral_sweep` operation. See `docs/module-history.md` for its geometry.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SpiralSweep {
    /// The source record for `profile`.
    pub profile: super::Profile,
    /// The source record for `axis`.
    pub axis: crate::Axis,
    /// The source record for `radius_per_turn`.
    pub radius_per_turn: crate::Dimension,
    /// The source record for `turns`.
    pub turns: crate::Count,
    /// The source record for `end_radius`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub end_radius: Field<crate::Dimension>,
    /// The source record for `stated`.
    pub stated: Vec<Value>,
    /// Whether the profile keeps its angle to the axis or to the helix. We don't check that a profile stays clear of the axis when the helix narrows.
    pub orientation: Value,
    /// The source record for `hand`.
    pub hand: Value,
    /// The source record for `solid`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub solid: Field<bool>,
    /// The source record for `source_options`.
    /// May be absent; null stays distinct.
    #[serde(default)]
    pub source_options: Field<Vec<String>>,
    /// The source record for `effect`.
    pub effect: super::Effect,
}
