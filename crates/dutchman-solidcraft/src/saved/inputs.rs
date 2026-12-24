//! Where each kind of feature holds its expressions. The order of the inputs is the order of
//! SolidCraft's `param_names`, so the two can be matched.
//!
//! The field names and their order follow the declarations of SolidCraft's feature kinds
//! (MIT OR Apache-2.0); no code is taken from it.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InputKind {
    Length,
    Angle,
    Unitless,
    /// A mass, volume, or area, which only parameters hold.
    Other,
}

impl InputKind {
    pub(super) fn unit(self) -> &'static str {
        match self {
            InputKind::Length => "mm",
            InputKind::Angle => "deg",
            InputKind::Unitless | InputKind::Other => "",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Role {
    /// A named feature input.
    Input,
    /// A coordinate or direction component, which has no parameter name.
    Placement,
}

#[derive(Debug)]
pub(super) struct Input {
    /// A JSON pointer into the row.
    pub(super) pointer: String,
    pub(super) kind: InputKind,
    pub(super) role: Role,
}

/// One field that holds expressions, by its path below the current object.
#[derive(Clone, Copy)]
enum Field {
    /// A length input.
    L(&'static str),
    /// An angle input.
    A(&'static str),
    /// A unitless input.
    U(&'static str),
    /// The three coordinates of a point.
    P(&'static str),
    /// The three components of a direction.
    D(&'static str),
    /// A plane, which may be offset or turned from another one.
    Plane(&'static str),
    /// Something picked for construction geometry, which may hold a plane.
    Geo(&'static str),
    /// Where a joint origin sits, which may be a plane.
    Snap(&'static str),
    /// Each item of an array, with the fields one item has.
    Each(&'static str, &'static [Field]),
}

use Field::{Each, Geo, Plane, Snap, A, D, L, P, U};

/// An item that is itself the expression.
const LENGTHS: &[Field] = &[L("")];
const UNITLESS: &[Field] = &[U("")];
const PLANES: &[Field] = &[Plane("")];

const EXTENT: &[Field] = &[
    L("extent/distance"),
    L("extent/distance2"),
    L("extent/start_offset"),
    A("extent/taper"),
    A("extent/taper2"),
    L("extent/to_offset"),
    L("extent/to_offset2"),
];

const REFERENCE: &[Field] = &[L("distance"), L("circle/x"), L("circle/y")];

/// The fields of each kind, in the order SolidCraft names them. `None` for a kind this reader
/// does not know.
fn fields(kind: &str) -> Option<&'static [Field]> {
    Some(match kind {
        "sketch" | "construction_plane" | "split" | "mirror" | "split_face" => &[Plane("plane")],
        "form" => &[L("tolerance")],
        "extrude" => &[
            L("extent/distance"),
            L("extent/distance2"),
            L("extent/start_offset"),
            A("extent/taper"),
            A("extent/taper2"),
            L("extent/to_offset"),
            L("extent/to_offset2"),
            L("thin/thickness"),
            L("thin/thickness2"),
        ],
        "revolve" => &[P("axis/origin"), A("angle"), A("angle2")],
        "fillet" => &[
            L("radius"),
            L("style/distance2"),
            L("style/radius2"),
            Each("style/mid", &[L("1")]),
            Each("style/radii", LENGTHS),
            Each("setbacks", &[L("distance")]),
            Each("edge_radii", LENGTHS),
        ],
        "chamfer" => &[L("distance"), L("distance2"), A("angle")],
        "vertex_chamfer" => &[L("distance"), L("distance2"), L("distance3")],
        "dogbone" => &[L("diameter"), L("gap"), A("max_angle")],
        "box" => &[P("corner"), L("length"), L("width"), L("height")],
        "cylinder" => &[
            P("base"),
            D("axis"),
            L("radius"),
            L("height"),
            Each("references", REFERENCE),
        ],
        "sphere" => &[P("center"), L("radius")],
        "torus" => &[P("center"), L("major"), L("minor")],
        "cone" => &[
            P("base"),
            D("axis"),
            L("radius"),
            L("top_radius"),
            L("height"),
            Each("references", REFERENCE),
        ],
        "wedge" => &[
            P("corner"),
            L("length"),
            L("width"),
            L("height"),
            L("top_x_min"),
            L("top_x_max"),
            L("top_z_min"),
            L("top_z_max"),
        ],
        "combine" => &[
            L("offset"),
            L("offset_radius"),
            Each(
                "placement",
                &[
                    Snap("target/snap"),
                    Snap("tool/snap"),
                    L("offset"),
                    A("angle"),
                ],
            ),
        ],
        "finger_joint" => &[L("clearance"), L("edge_offset")],
        // Each pattern layout has only its own keys, in this order.
        "pattern" => &[
            P("pattern/origin"),
            U("pattern/count1"),
            L("pattern/spacing1"),
            U("pattern/count2"),
            L("pattern/spacing2"),
            L("pattern/extent1"),
            L("pattern/extent2"),
            Each("pattern/spacing_list1", LENGTHS),
            Each("pattern/spacing_list2", LENGTHS),
            U("pattern/count"),
            A("pattern/angle"),
            L("pattern/spacing"),
            L("pattern/start"),
            U("pattern/start_fraction"),
        ],
        // Each hole shape and far seat has only its own keys, in this order.
        "hole" => &[
            P("at"),
            D("direction"),
            L("diameter"),
            L("depth"),
            L("hole/cb_diameter"),
            L("hole/cb_depth"),
            L("hole/cs_diameter"),
            A("hole/cs_angle"),
            A("hole/tip_angle"),
            L("hole/bridge"),
            L("hole/head_clearance"),
            L("thread_depth"),
            L("ease_out/length/length"),
            Each("references", REFERENCE),
            L("hardware/length"),
            L("far/cb_diameter"),
            L("far/cb_depth"),
            L("far/cs_diameter"),
            A("far/cs_angle"),
        ],
        "thread" => &[
            L("length"),
            L("offset"),
            L("ease_out/length/length"),
            A("chamfer_angle"),
            L("chamfer_depth"),
            L("clearance"),
        ],
        "sweep" | "surface_sweep" => &[A("twist"), U("scale")],
        "shell" => &[L("thickness")],
        "dome" => &[L("height")],
        "draft" => &[A("angle"), Plane("neutral")],
        "parting_draft" => &[Plane("plane"), A("angle")],
        "construction_axis" => &[
            Geo("def/face"),
            Geo("def/point"),
            Geo("def/a"),
            Geo("def/b"),
            Geo("def/edge"),
        ],
        "construction_point" => &[
            Geo("def/point"),
            Geo("def/a"),
            Geo("def/b"),
            Geo("def/c"),
            Geo("def/of"),
            Geo("def/edge"),
            Geo("def/plane"),
            Geo("def/path"),
            U("def/t"),
            Each("def/points", &[Geo("")]),
        ],
        "scale" => &[U("factor"), Each("factors", UNITLESS)],
        "offset_face" => &[L("distance")],
        "transform_face" | "move" => &[
            L("translate/0"),
            L("translate/1"),
            L("translate/2"),
            P("origin"),
            A("angle"),
        ],
        "bounding_solid" => &[L("margin"), Each("margins", LENGTHS)],
        "pipe" => &[L("diameter"), L("wall")],
        "solid_sweep" => &[
            D("axis"),
            P("origin"),
            L("distance"),
            A("angle"),
            L("pitch"),
        ],
        "frame_gusset" => &[
            L("leg1"),
            L("leg2"),
            L("thickness"),
            L("relief"),
            L("clip"),
            L("offset"),
        ],
        "frame_joint_plate" => &[
            Each("joints", &[Plane("plane"), Each("members", &[L("reach")])]),
            L("reach"),
            L("thickness"),
            L("cutback"),
            L("setback"),
            L("hole_diameter"),
            L("edge_distance"),
            L("pitch"),
            L("gauge"),
            L("end_clearance"),
        ],
        "frame_end_cap" => &[L("thickness"), L("offset"), U("ratio"), L("chamfer")],
        "frame_end_plate" => &[
            Each("ends", &[Plane("plane")]),
            L("plate/x0"),
            L("plate/x1"),
            L("plate/y0"),
            L("plate/y1"),
            L("plate/thickness"),
            L("plate/hole"),
            L("plate/edge_limit"),
            L("plate/chamfer/corner"),
            L("plate/chamfer/top"),
            L("plate/chamfer/bottom"),
            L("plate/chamfer/hole_top"),
            L("plate/chamfer/hole_bottom"),
            Each("holes", &[L("x"), L("y")]),
            L("bolt"),
            L("slot"),
            L("face/plate/x0"),
            L("face/plate/x1"),
            L("face/plate/y0"),
            L("face/plate/y1"),
            L("face/plate/thickness"),
            L("face/plate/hole"),
            L("face/plate/edge_limit"),
            L("face/plate/chamfer/corner"),
            L("face/plate/chamfer/top"),
            L("face/plate/chamfer/bottom"),
            L("face/plate/chamfer/hole_top"),
            L("face/plate/chamfer/hole_bottom"),
            L("face/slot"),
            L("mating/hole"),
            L("mating/slot"),
            L("mating/hole_top"),
            L("mating/hole_bottom"),
        ],
        "frame_member_turn" => &[A("angle")],
        "frame_member" => &[
            // A built-in profile's dimensions, which SolidCraft names in name order.
            L("profile/profile/corner_radius"),
            L("profile/profile/diameter"),
            L("profile/profile/flange"),
            A("profile/profile/flange_slope"),
            L("profile/profile/height"),
            L("profile/profile/inner_radius"),
            L("profile/profile/outer_radius"),
            L("profile/profile/root_radius"),
            L("profile/profile/thickness"),
            L("profile/profile/toe_radius"),
            L("profile/profile/wall"),
            L("profile/profile/web"),
            L("profile/profile/width"),
            Each("corners", &[L("gap")]),
            L("gap"),
            A("angle"),
            Each("groups", &[A("angle")]),
        ],
        "frame_trim" => &[L("gap")],
        "frame_plate" => &[
            Plane("plane"),
            L("shape/width"),
            L("shape/height"),
            L("shape/diameter"),
            L("holes/diameter"),
            L("holes/pitch_x"),
            L("holes/pitch_y"),
            L("holes/pitch_diameter"),
            A("holes/angle"),
            L("thickness"),
            L("offset"),
            L("x_offset"),
            L("y_offset"),
            A("angle"),
        ],
        "emboss" => &[L("depth"), L("offset_x"), L("offset_y"), A("angle")],
        "rib" => &[L("thickness"), L("depth")],
        "replace_face" => &[Plane("target")],
        "align" => &[
            Plane("from_plane"),
            Plane("to_plane"),
            Snap("from_frame/origin/snap"),
            Snap("to_frame/origin/snap"),
            A("angle"),
        ],
        "cell_grid" => &[
            U("sides"),
            L("size"),
            L("pitch_x"),
            L("pitch_y"),
            U("stagger"),
            A("cell_angle"),
            L("cell_origin_x"),
            L("cell_origin_y"),
            L("web"),
            A("angle"),
            P("anchor"),
            U("snap_inset"),
            U("seed"),
            U("irregularity"),
            L("corner_radius"),
            L("margin"),
            L("depth"),
        ],
        "living_hinge" => &[
            L("slot_length"),
            L("bridge"),
            L("row_spacing"),
            L("slot_width"),
            A("angle"),
            P("anchor"),
            L("margin"),
        ],
        "tab_slot" => &[
            U("count"),
            L("spacing"),
            L("tab_width"),
            L("end_distance"),
            L("clearance"),
            L("thickness_clearance"),
            L("protrusion"),
            U("seed"),
            L("width_jitter"),
            L("tip_chamfer"),
            L("bit_diameter"),
        ],
        "shaft_spline" => &[
            U("teeth"),
            L("length"),
            L("module"),
            A("pressure_angle"),
            U("addendum"),
            U("dedendum"),
            U("root_fillet"),
            U("profile_shift"),
            L("thinning"),
            U("hub_addendum"),
            L("tip_clearance"),
            L("form_clearance"),
            L("major_diameter"),
            L("minor_diameter"),
            L("tooth_width"),
            A("flank_angle"),
            L("root_round"),
            L("tip_size"),
            L("major_clearance"),
            L("minor_clearance"),
            L("hub_tip_round"),
            L("side_clearance"),
            L("hub_root_round"),
            L("hub_diameter"),
            A("master_angle"),
            L("cutter_diameter"),
            L("end_chamfer"),
            L("entry_chamfer"),
            L("end_chamfer_distance2"),
            A("end_chamfer_angle"),
            L("entry_chamfer_distance2"),
            A("entry_chamfer_angle"),
        ],
        "coil" => &[
            P("base"),
            D("axis"),
            P("axis_ref/origin"),
            L("diameter"),
            L("pitch"),
            U("turns"),
            L("section_size"),
            A("start_angle"),
        ],
        "sheet_contour" => &[L("distance"), L("radius")],
        "sheet_flange" => &[
            L("height"),
            A("angle"),
            L("radius"),
            Each(
                "edges",
                &[
                    A("angle"),
                    L("height"),
                    Each(
                        "segments",
                        &[
                            A("angle"),
                            L("height"),
                            L("relief/width"),
                            L("relief/depth"),
                        ],
                    ),
                ],
            ),
            L("corner_relief"),
            L("offset"),
            L("start_setback"),
            L("end_setback"),
            L("start_extension"),
            L("end_extension"),
            U("k_factor"),
            L("bend_allowance"),
            // Put on the row from the sheet rule, so SolidCraft names no parameter for them:
            // they stay last.
            L("sheet_rule/thickness"),
            L("sheet_rule/bend_radius"),
        ],
        "sheet_hem" => &[L("length"), L("gap")],
        "sheet_perforate" => &[L("diameter"), L("pitch"), L("margin")],
        "sheet_fold" => &[A("angle"), L("radius")],
        "sheet_path" => &[L("radius")],
        "sheet_jog" => &[L("offset"), A("angle"), L("radius")],
        "sheet_bead" => &[
            L("depth"),
            L("width"),
            A("angle"),
            L("crown_width"),
            L("base_radius"),
            L("crown_radius"),
            L("end_length"),
            L("margin"),
        ],
        "boss" => &[
            L("diameter"),
            L("height"),
            L("hole_diameter"),
            L("hole_depth"),
            A("draft"),
            L("fillet"),
            U("ribs"),
            L("rib_thickness"),
            L("rib_length"),
            L("rib_offset"),
        ],
        "lip" => &[L("width"), L("height"), L("gap")],
        "snap_fit" => &[
            L("length"),
            L("thickness"),
            L("width"),
            L("catch_depth"),
            L("catch_length"),
            L("base_height"),
        ],
        "rest" => &[
            L("width"),
            L("height"),
            L("length"),
            A("draft"),
            L("thickness"),
        ],
        "boundary_fill" => &[Each("planes", PLANES)],
        // Put on the row from the sheet rule it names.
        "sheet_base" => &[L("sheet_rule/thickness"), L("sheet_rule/bend_radius")],
        "stitch" => &[L("tolerance")],
        "thicken" => &[L("thickness")],
        "surface_extrude" => EXTENT,
        "surface_revolve" => &[P("axis/origin"), A("angle"), A("angle2")],
        "surface_offset" => &[L("distance"), L("tolerance")],
        "surface_midsurface" => &[
            L("max_thickness"),
            L("min_thickness"),
            L("suppress_holes_below"),
            L("tolerance"),
        ],
        "surface_ruled" | "surface_extend" => &[L("distance"), A("angle")],
        "surface_network" => &[Each("u", &[U("strength")]), Each("v", &[U("strength")])],
        "surface_fair" | "surface_rebuild" | "mesh_convert" => &[L("tolerance")],
        "surface_morph" => &[U("scale"), L("tolerance")],
        "surface_trim" => &[Plane("plane")],
        "surface_fillet" => &[L("radius")],
        "surface_chamfer" => &[L("distance"), L("distance2"), A("angle")],
        "repair" => &[L("gap")],
        "capture_position" => &[Each(
            "moves",
            &[
                L("translate/0"),
                L("translate/1"),
                L("translate/2"),
                P("origin"),
                A("angle"),
            ],
        )],
        "body_transfer"
        | "loft"
        | "delete_face"
        | "cable_body"
        | "frame_cope"
        | "sheet_corner_join"
        | "sheet_tab"
        | "sheet_unfold"
        | "sheet_convert"
        | "sheet_surface_convert"
        | "sheet_recognize"
        | "remove"
        | "patch"
        | "unstitch"
        | "reverse_normal"
        | "surface_untrim"
        | "surface_loft"
        | "surface_blend"
        | "surface_tspline"
        | "surface_boundary"
        | "surface_match"
        | "surface_from_net"
        | "edit_face"
        | "import"
        | "mesh_reduce"
        | "mesh_import" => &[],
        _ => return None,
    })
}

struct Walk<'a> {
    row: &'a Value,
    found: Vec<Input>,
}

fn join(base: &str, path: &str) -> String {
    if path.is_empty() {
        base.to_owned()
    } else {
        format!("{base}/{path}")
    }
}

impl<'a> Walk<'a> {
    fn add(&mut self, pointer: String, kind: InputKind, role: Role) {
        if self
            .row
            .pointer(&pointer)
            .is_some_and(|v| v.is_string() || v.is_number())
        {
            self.found.push(Input {
                pointer,
                kind,
                role,
            });
        }
    }

    fn point(&mut self, pointer: &str, kind: InputKind) {
        for axis in 0..3 {
            self.add(format!("{pointer}/{axis}"), kind, Role::Placement);
        }
    }

    fn fields(&mut self, base: &str, fields: &[Field]) {
        for field in fields {
            match *field {
                L(path) => self.add(join(base, path), InputKind::Length, Role::Input),
                A(path) => self.add(join(base, path), InputKind::Angle, Role::Input),
                U(path) => self.add(join(base, path), InputKind::Unitless, Role::Input),
                P(path) => self.point(&join(base, path), InputKind::Length),
                D(path) => self.point(&join(base, path), InputKind::Unitless),
                Plane(path) => self.plane(join(base, path)),
                Geo(path) => self.geo(join(base, path)),
                Snap(path) => self.snap(join(base, path)),
                Each(path, each) => {
                    let array = join(base, path);
                    let count = self
                        .row
                        .pointer(&array)
                        .and_then(Value::as_array)
                        .map_or(0, Vec::len);
                    for i in 0..count {
                        self.fields(&format!("{array}/{i}"), each);
                    }
                }
            }
        }
    }

    fn kind_at(&self, pointer: &str) -> Option<&'a str> {
        self.row
            .pointer(pointer)
            .and_then(|value| value.get("type"))
            .and_then(Value::as_str)
    }

    /// Follows a plane down to the planes it is made from, to any depth SolidCraft allows.
    fn plane(&mut self, mut pointer: String) {
        for _ in 0..64 {
            let step = match self.kind_at(&pointer) {
                Some("offset") => {
                    self.fields(&pointer, &[L("distance")]);
                    true
                }
                Some("at_angle") => {
                    self.fields(&pointer, &[A("angle"), P("axis_origin")]);
                    true
                }
                Some("flipped" | "through_point") => true,
                Some("along_path") => {
                    self.fields(&pointer, &[U("t")]);
                    false
                }
                Some("tangent") => {
                    self.fields(&pointer, &[A("angle")]);
                    false
                }
                Some("placed") => {
                    self.fields(&pointer, &[P("origin")]);
                    false
                }
                _ => false,
            };
            if !step {
                return;
            }
            pointer.push_str("/base");
        }
    }

    fn geo(&mut self, mut pointer: String) {
        for _ in 0..64 {
            match self.kind_at(&pointer) {
                Some("plane") => return self.plane(join(&pointer, "plane")),
                Some("snap") => pointer.push_str("/of"),
                _ => return,
            }
        }
    }

    fn snap(&mut self, mut pointer: String) {
        for _ in 0..64 {
            match self.kind_at(&pointer) {
                Some("plane") => return self.plane(join(&pointer, "plane")),
                Some("between_faces") => pointer.push_str("/snap"),
                _ => return,
            }
        }
    }
}

/// The expressions of one feature row, or `None` for a kind this reader does not know.
pub(super) fn known(row: &Value) -> Option<Vec<Input>> {
    let fields = fields(row.get("type").and_then(Value::as_str)?)?;
    let mut walk = Walk {
        row,
        found: Vec::new(),
    };
    walk.fields("", fields);
    Some(walk.found)
}

/// The expressions of one feature row.
pub(super) fn of(row: &Value) -> Vec<Input> {
    known(row).unwrap_or_default()
}
