//! Sheet-metal steps that the projected rows refuse or can't hold: a thickness other than the
//! rule's, a contour flange with more than one bend radius or with its thickness on both sides, and
//! walls cut where they meet.
//!
//! A refused step is read once more by the projection itself, with the one operand it stops at
//! taken out. What was taken out is then handed over from the design. So every other check of the
//! projection still holds.

use std::f64::consts::FRAC_PI_2;

use serde_json::{json, Map, Value};

use super::super::super::json::{kind, payload, rows, text, vector};
use super::super::super::{native_picks, ops, parameters::Binder, sheet, sketch::Sketches};
use super::super::geometry::{along, cross, dot, field3, number, P3};
use super::super::{loft, picks, repeat, Source};
use super::{amount, given};

/// How close two points of one corner lie, in millimeters.
const TOGETHER: f64 = 1e-6;
/// How close an angle is to a right angle, in radians.
const SQUARE: f64 = 1e-6;

fn apart(a: P3, b: P3) -> f64 {
    let between = along(a, b, -1.0);
    dot(between, between).sqrt()
}

/// The operands of a sheet-metal step, to change them.
pub(super) fn operands(raw: &mut Value) -> Option<&mut Map<String, Value>> {
    raw.pointer_mut("/value/kind/value")?.as_object_mut()
}

/// A length of the design as a number.
fn length(source: &Source<'_>, stated: Option<&Value>) -> Option<f64> {
    let stated = source.stated(stated.filter(|v| !v.is_null()), "mm").ok()?;
    number(&stated, "value")
}

/// The projection's row for `raw`.
pub(super) fn reread(source: &Source<'_>, id: &str, raw: &Value) -> Result<Value, String> {
    let plan = source.plan;
    let whole = native_picks::normalize(raw, id, &plan.whole_inputs(id));
    let (row, _) = sheet::project(
        payload(&whole),
        id,
        plan,
        &Sketches::new(source.design),
        &Binder::new(source.design),
    )?;
    Ok(payload(&row).clone())
}

/// Whether the projection took the radius of a rule for an inside radius.
pub(super) fn radius_assumed(row: &Value) -> bool {
    rows(row, "assumptions").any(|said| said.as_str() == Some(sheet::RADIUS_ASSUMED))
}

/// A base flange that states another thickness than its rule. The design gives a field that is
/// stated precedence over the rule, so the step's own thickness holds. `None` when that isn't why
/// the row was refused.
pub(super) fn base(source: &Source<'_>, id: &str, raw: &Value) -> Result<Option<Value>, String> {
    let Some(own) = length(source, given(raw).get("thickness")) else {
        return Ok(None);
    };
    let mut ruled = raw.clone();
    if let Some(fields) = operands(&mut ruled) {
        fields.remove("thickness");
    }
    // The thickness is the last thing the projection checks, so any other refusal is the row's.
    let Ok(mut row) = reread(source, id, &ruled) else {
        return Ok(None);
    };
    if number(&row, "thickness").is_none_or(|rule| rule == own) {
        return Ok(None);
    }
    let assumed = radius_assumed(&row);
    if let Some(fields) = row.as_object_mut() {
        fields.insert("thickness".into(), json!(own));
        // Nobody is told about an assumption of this second reading, so the radius stays in the
        // rule, which says that its side is not stated.
        if assumed {
            fields.remove("bend_radius");
        }
    }
    super::base_flange(source, id, &row, raw).map(Some)
}

/// The one rule a step names.
fn rule<'a>(source: &Source<'a>, given: &Value) -> Option<&'a Value> {
    let named = text(given, "rule")?;
    let mut found =
        rows(source.design, "sheet_metal_rules").filter(|rule| text(rule, "id") == Some(named));
    found.next().filter(|_| found.next().is_none())
}

/// Refuses a wall whose thickness only its rule states, when an earlier sheet under the same rule
/// states another one: the source doesn't say which of the two the wall has.
pub(super) fn thickness_settled(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    operands: &Value,
) -> Result<(), String> {
    let plan = source.plan;
    let (Some(ruled), Some(at)) = (number(row, "thickness"), plan.positions.get(id)) else {
        return Ok(());
    };
    let differs = plan.features.iter().any(|(other, feature)| {
        let Some(operation) = feature.pointer("/definition/operation") else {
            return false;
        };
        let stated = given(operation);
        let own = match super::sheet_kind(operation) {
            Some("wall" | "convert") => stated.get("thickness"),
            Some("contour_flange") => contour_thickness(stated),
            _ => return false,
        };
        plan.positions.get(other).is_some_and(|before| before < at)
            && !plan.order.rolled_back.contains(other)
            && !matches!(super::super::super::suppressed(feature), Ok(Some(true)))
            && plan.owners.get(other) == plan.owners.get(id)
            && text(stated, "rule") == text(operands, "rule")
            && length(source, own).is_some_and(|own| (own - ruled).abs() > TOGETHER)
    });
    if differs {
        return Err(
            "its rule gives another thickness than an earlier sheet under the same rule states for \
            itself, and the file doesn't say which of the two this wall has"
                .to_owned(),
        );
    }
    Ok(())
}

/// What a contour flange states beside what its row holds.
#[derive(Default)]
pub(super) struct Beyond {
    /// Its own thickness, where the row had to take the rule's.
    pub(super) thickness: Option<f64>,
    /// The thickness lies half on each side of the profile.
    pub(super) both_sides: bool,
    /// The corners with a bend of their own, as the design states them.
    corners: Vec<Value>,
}

/// The thickness a contour flange states, whichever side it lies on.
pub(super) fn contour_thickness(given: &Value) -> Option<&Value> {
    let thickness = given.get("thickness")?;
    match kind(thickness)? {
        "one_side" => payload(thickness).get("value"),
        "symmetric" => Some(payload(thickness)),
        _ => None,
    }
}

/// A contour flange whose thickness differs from its rule's, lies on both sides of the profile, or
/// has corners with a bend of their own. `None` when none of that is why the row was refused.
pub(super) fn contour(source: &Source<'_>, id: &str, raw: &Value) -> Result<Option<Value>, String> {
    let given = given(raw);
    let mut simple = raw.clone();
    let Some(fields) = operands(&mut simple) else {
        return Ok(None);
    };
    let mut beyond = Beyond::default();
    match fields.remove("vertex_bends") {
        Some(Value::Array(corners)) => beyond.corners = corners,
        // Not a list we can read, so the row's own reason holds.
        Some(other) if ops::stated(&other) => return Ok(None),
        _ => {}
    }
    let mut stated = contour_thickness(given).cloned();
    beyond.both_sides = given.get("thickness").and_then(kind) == Some("symmetric");
    let ruled = length(
        source,
        rule(source, given).and_then(|rule| rule.get("thickness")),
    );
    let own = length(source, stated.as_ref());
    if let (Some(ruled), Some(own)) = (ruled, own) {
        if ruled != own {
            beyond.thickness = Some(own);
            stated = Some(json!({"kind": "literal", "value": ruled}));
        }
    }
    if beyond.corners.is_empty() && !beyond.both_sides && beyond.thickness.is_none() {
        return Ok(None);
    }
    if beyond.both_sides {
        // The side is only a stand-in for the row. The step says `both`.
        fields.insert(
            "thickness".into(),
            json!({"kind": "one_side", "value": {"value": stated, "side": {"kind": "left"}}}),
        );
    } else if let Some(value) = fields
        .get_mut("thickness")
        .and_then(|thickness| thickness.pointer_mut("/value/value"))
    {
        *value = json!(stated);
    }
    let row = reread(source, id, &simple)?;
    super::contour(source, id, &row, raw, &beyond).map(Some)
}

impl Beyond {
    /// The bend radius of each corner that has one of its own. A corner is named by the two curves
    /// that meet there.
    pub(super) fn corner_radii(
        &self,
        source: &Source<'_>,
        id: &str,
        sketch: Option<&str>,
        curves: &[Value],
    ) -> Result<Vec<Value>, String> {
        if self.corners.is_empty() {
            return Ok(Vec::new());
        }
        let chain = corner_points(source, sketch, curves)
            .ok_or("where the corners of its profile lie is not resolved")?;
        let mut out: Vec<Value> = Vec::new();
        for corner in &self.corners {
            ops::refuse_stated(corner, &["vertex", "radius", "radius_side"], &[])?;
            let at = corner
                .get("vertex")
                .and_then(|vertex| vertex_point(source, id, vertex))
                .ok_or("where a corner with a bend radius of its own lies is not known")?;
            let mut near = chain
                .iter()
                .filter(|(_, point)| apart(*point, at) <= TOGETHER);
            let (Some((between, _)), None) = (near.next(), near.next()) else {
                return Err(
                    "a corner with a bend radius of its own is not one corner of its profile"
                        .to_owned(),
                );
            };
            if text(corner, "radius_side") != Some("inside") {
                return Err(
                    "a corner has a bend radius of its own that is not stated as an inside radius"
                        .to_owned(),
                );
            }
            let radius = source
                .stated(corner.get("radius").filter(|v| !v.is_null()), "mm")
                .map_err(|why| format!("the bend radius of one of its corners: {why}"))?;
            if out.iter().any(|row| row.get("between") == Some(between)) {
                return Err("one of its corners states two bend radii".to_owned());
            }
            out.push(json!({"between": between, "bend_radius": radius}));
        }
        Ok(out)
    }
}

/// Where each two curves of a chain meet, in the model.
fn corner_points(
    source: &Source<'_>,
    sketch: Option<&str>,
    curves: &[Value],
) -> Option<Vec<(Value, P3)>> {
    let frame = source.sketches.get(sketch?)?.pointer("/placement/frame")?;
    let origin = field3(frame, "origin")?;
    let x = field3(frame, "u_axis")?;
    let y = cross(field3(frame, "normal")?, x);
    curves
        .iter()
        .zip(curves.iter().skip(1))
        .map(|(one, next)| {
            let ends = super::curve_ends(source, one)?;
            let others = super::curve_ends(source, next)?;
            let mut shared = ends
                .into_iter()
                .filter(|[u, v]| others.iter().any(|[x, y]| (x - u).hypot(y - v) <= TOGETHER));
            let [u, v] = shared.next()?;
            if shared.next().is_some() {
                return None;
            }
            Some((json!([one, next]), along(along(origin, x, u), y, v)))
        })
        .collect()
}

/// Where a picked vertex lies: where its own pick says, or where the shape stored before the step
/// has it.
fn vertex_point(source: &Source<'_>, id: &str, vertex: &Value) -> Option<P3> {
    let [pick] = vertex.pointer("/picks/value")?.as_array()?.as_slice() else {
        return None;
    };
    if let Some(point) = pick.pointer("/witness/point").and_then(vector) {
        return Some(point);
    }
    let named = ops::stated_vertex(vertex, Some(vertex))?;
    let state = source.plan.whole(picks::state_before(source, id)?);
    let found = rows(&state, "edge_geometry").find_map(|sample| {
        let ends = sample.get("ends_vertices")?;
        let end = ["start", "end"]
            .into_iter()
            .find(|end| text(ends, end) == Some(named.as_str()))?;
        field3(sample, end)
    });
    found
}

/// The relief a step states for its own bend.
pub(super) fn own_relief(source: &Source<'_>, relief: &Value) -> Value {
    let mut out = super::relief_row(source.design, source.values, relief);
    // The step asks for the relief of its rule by name.
    if relief.get("shape").and_then(kind) == Some("rule") {
        if let Some(fields) = out.as_object_mut() {
            fields.insert("shape".into(), json!("as_rule"));
        }
    }
    out
}

/// The K-factor option of FreeCAD's sheet-metal walls and folds, counted from the inside face.
pub(super) const FREECAD_FACTOR: &str = "fcstd:kfactor";
const FREECAD_MITER: &str = "fcstd:AutoMiter";
const FREECAD_GAP: &str = "fcstd:minGap";
/// How far a mitered wall may be extended. Its exact effect isn't established, so it is named to
/// the module.
const FREECAD_REACH: &str = "fcstd:maxExtendDist";

/// The K-factor of a Solid Edge contour flange, and the codes its reader has already turned into
/// the length along the edges and the side of the thickness.
const SOLID_EDGE_FACTOR: &str = "solidedge:neutral_factor";
const SOLID_EDGE_CODES: [&str; 3] = [
    "solidedge:extent_kind",
    "solidedge:thickness_side",
    "solidedge:projection_side",
];

/// The plain number an option holds.
pub(super) fn plain(source: &Source<'_>, option: &Value) -> Option<f64> {
    amount(source.design, Some(payload(option)))
}

/// The K-factor of its own that a contour flange attached to edges states as an option. Any other
/// option that isn't read refuses the step.
pub(super) fn attached_factor(
    source: &Source<'_>,
    row: &Value,
    raw: &Value,
) -> Result<Option<f64>, String> {
    if row.get("unread_sheet_options").is_none() {
        return Ok(None);
    }
    let step = payload(raw);
    let options = step.get("native_options").and_then(Value::as_object);
    let factor = options
        .and_then(|options| options.get(SOLID_EDGE_FACTOR))
        .and_then(|option| plain(source, option))
        .filter(|factor| (0.0..=1.0).contains(factor));
    let known = options.is_some_and(|options| {
        options.keys().map(String::as_str).all(|name| {
            SOLID_EDGE_CODES.contains(&name) || (name == SOLID_EDGE_FACTOR && factor.is_some())
        })
    });
    let ruled = rule(source, given(raw));
    let unread = [step.get("source_settings")]
        .into_iter()
        .chain(["native_options", "source_settings"].map(|key| ruled.and_then(|r| r.get(key))))
        .flatten()
        .any(ops::stated);
    if !known || unread {
        super::complete(row)?;
    }
    Ok(factor)
}

/// Whether a step of the design only applies a rule. The row counts the options of that rule with
/// those of each step after it.
fn applies_rule(source: &Source<'_>) -> bool {
    source.plan.features.values().any(|feature| {
        feature
            .pointer("/definition/operation")
            .and_then(super::sheet_kind)
            == Some("apply_rule")
    })
}

/// Whether every option of a step is one of `read`, and its rule adds none but Onshape's smallest
/// gap between walls.
fn only_options(source: &Source<'_>, raw: &Value, read: &[&str]) -> bool {
    let step = payload(raw);
    let known = step
        .get("native_options")
        .and_then(Value::as_object)
        .is_some_and(|options| options.keys().all(|name| read.contains(&name.as_str())));
    let ruled = rule(source, given(raw));
    let gap_only = ruled
        .and_then(|rule| rule.get("native_options"))
        .and_then(Value::as_object)
        .is_none_or(|options| options.keys().all(|name| name == ONSHAPE_GAP));
    let settings = [step.get("source_settings")]
        .into_iter()
        .chain([ruled.and_then(|rule| rule.get("source_settings"))])
        .flatten()
        .any(ops::stated);
    known && gap_only && !settings && !applies_rule(source)
}

/// The smallest gap between two walls of an Onshape sheet. The start of the sheet and its rule both
/// keep it.
const ONSHAPE_GAP: &str = "onshape:minimalClearance";

/// What an Onshape sheet states at its start for the corners where walls of later steps meet.
const ONSHAPE_DEFAULTS: [&str; 4] = [
    ONSHAPE_GAP,
    "onshape:defaultCornerStyle",
    "onshape:defaultRoundReliefDiameter",
    "onshape:defaultSquareReliefWidth",
];

/// The names of the options of a step that starts a sheet, when all of them are only about corners
/// of later walls. Any other option refuses the step.
pub(super) fn corner_defaults<'a>(
    source: &Source<'_>,
    raw: &'a Value,
) -> Result<Vec<&'a str>, String> {
    if !only_options(source, raw, &ONSHAPE_DEFAULTS) {
        return Err(
            "it has sheet-metal options that are not read, so it can't be rebuilt from what is \
            stated"
                .to_owned(),
        );
    }
    Ok(loft::source_options(payload(raw)).unwrap_or_default())
}

/// The names of the options of a mitered flange that are not read, for the module to know. Only
/// the limit of the extension may be among them; any other one refuses the step.
fn miter_options(
    source: &Source<'_>,
    row: &Value,
    raw: &Value,
) -> Result<Vec<&'static str>, String> {
    if row.get("unread_sheet_options").is_none() {
        return Ok(Vec::new());
    }
    let sheet = payload(raw);
    let read = |name: &str, option: &Value| match name {
        FREECAD_MITER | FREECAD_GAP | FREECAD_REACH => true,
        FREECAD_FACTOR => {
            let factor = plain(source, option);
            factor.is_some() && factor == number(row, "neutral_factor")
        }
        _ => false,
    };
    let options = sheet.get("native_options").and_then(Value::as_object);
    let known = options.is_some_and(|options| options.iter().all(|(name, o)| read(name, o)));
    // A rule brings options of its own, which this list wouldn't show.
    let ruled = given(raw).get("rule").is_some_and(ops::stated) || applies_rule(source);
    if !known || ruled || sheet.get("source_settings").is_some_and(ops::stated) {
        super::complete(row)?;
    }
    Ok(options
        .filter(|options| options.contains_key(FREECAD_REACH))
        .map(|_| vec![FREECAD_REACH])
        .unwrap_or_default())
}

/// How the walls of one flange are cut where two of them meet.
pub(super) struct Cut {
    /// How far each wall ends short of the inner face of the other one.
    gap: f64,
    /// What the design states for the gap, where that is a dimension.
    stated: Option<Value>,
    /// The hole where the two bends meet, or `null` when the file states none.
    relief: Value,
    /// Where the bends may lie against the picked edges for the meaning of the gap to be known.
    places: &'static [&'static str],
    /// Which faces of the walls lie on the picked edges then, in words.
    faces: &'static str,
    /// The file asks for this cut itself, so walls that never meet contradict it. Otherwise it is a
    /// setting that such walls just don't use.
    pub(super) asked: bool,
    /// The names of the options that are not read, for the module to know.
    unread: Vec<&'static str>,
}

/// How the walls of the flange `row` are cut where they meet. `None` when the file doesn't say.
pub(super) fn cut(source: &Source<'_>, row: &Value, raw: &Value) -> Result<Option<Cut>, String> {
    let Some(gap) = number(row, "miter_gap") else {
        return onshape_cut(source, row, raw);
    };
    Ok(Some(Cut {
        gap,
        stated: payload(raw)
            .pointer(&format!("/native_options/{FREECAD_GAP}/value"))
            .cloned(),
        relief: Value::Null,
        places: &["material_inside"],
        faces: "their outer faces",
        asked: true,
        unread: miter_options(source, row, raw)?,
    }))
}

/// The options of an Onshape flange that say how its walls are cut where they meet. The row has
/// read both when it states a `corner`.
const ONSHAPE_CORNER: [&str; 2] = ["onshape:autoMiter", "onshape:holdAdjacentEdges"];

/// The corners of an Onshape flange, whose gap and relief the row takes from the start of the
/// sheet.
fn onshape_cut(source: &Source<'_>, row: &Value, raw: &Value) -> Result<Option<Cut>, String> {
    let Some(corner) = row.get("corner") else {
        return Ok(None);
    };
    if !only_options(source, raw, &ONSHAPE_CORNER) {
        super::complete(row)?;
    }
    let relief = match corner.get("relief").filter(|relief| !relief.is_null()) {
        None => json!({"kind": "none"}),
        Some(relief) => {
            let size =
                number(relief, "size").ok_or("the size of its corner relief is not known")?;
            let size = source.dimension(size, "mm", None);
            match text(relief, "shape") {
                Some("round") => json!({"kind": "round", "diameter": size}),
                Some("rectangular") => json!({"kind": "square", "width": size}),
                _ => return Err("the shape of its corner relief is not known".to_owned()),
            }
        }
    };
    Ok(Some(Cut {
        gap: number(corner, "gap").ok_or("the gap between its walls is not known")?,
        stated: None,
        relief,
        places: &["material_inside", "material_outside"],
        faces: "one of their faces",
        asked: false,
        unread: Vec::new(),
    }))
}

/// The ends of each edge of a step, in its own order.
fn ends(out: &Value) -> Vec<Option<[P3; 2]>> {
    rows(out, "edges")
        .map(|pick| {
            let edge = pick.get("edge")?;
            Some([field3(edge, "start")?, field3(edge, "end")?])
        })
        .collect()
}

/// Two edges of a step that share an end.
struct Corner {
    /// Their positions in the step's own list.
    edges: [usize; 2],
    at: P3,
    /// The way each of the two runs from there to its other end.
    away: [P3; 2],
}

fn corners(ends: &[Option<[P3; 2]>]) -> Vec<Corner> {
    let mut found = Vec::new();
    for (i, one) in ends.iter().enumerate() {
        for (j, other) in ends.iter().enumerate().skip(i + 1) {
            let met = one
                .as_ref()
                .zip(other.as_ref())
                .and_then(|(one, other)| meeting(one, other));
            if let Some((at, away)) = met {
                found.push(Corner {
                    edges: [i, j],
                    at,
                    away,
                });
            }
        }
    }
    found
}

/// The corners where two walls of the flange `out` meet and the file doesn't say how they are cut.
pub(super) fn open_corners(out: &Value) -> Vec<Value> {
    corners(&ends(out))
        .into_iter()
        .map(|corner| json!({"edges": corner.edges, "at": corner.at, "cut": "not_stated"}))
        .collect()
}

/// Turns the edge flange `out` into one whose walls are mitered where its edges meet. That is a
/// kind of its own: a reader of the plain flange would leave the walls apart or run them into each
/// other.
///
/// The gap is known for walls that stand square to the sheet and to each other at an outward corner
/// of it: it is how far each wall ends short of the corner of their inner faces.
pub(super) fn miter(
    source: &Source<'_>,
    id: &str,
    cut: &Cut,
    out: &mut Value,
) -> Result<(), String> {
    let turned = out.pointer("/angle/value").and_then(Value::as_f64);
    if turned.is_none_or(|angle| (angle - FRAC_PI_2).abs() > SQUARE) {
        return Err(
            "its mitered walls don't stand square to the sheet, and what their gap is measured \
            from is only known for walls that do"
                .to_owned(),
        );
    }
    if text(out, "bend_position").is_none_or(|place| !cut.places.contains(&place)) {
        return Err(format!(
            "its mitered walls don't have {} on the picked edges, and what their gap is measured \
            from is only known for walls that do",
            cut.faces
        ));
    }
    if cut.gap <= 0.0 {
        return Err(
            "its walls are mitered without a gap between them, and how such walls meet is not known"
                .to_owned(),
        );
    }
    let straight = |pick: &Value| pick.pointer("/edge/curve").and_then(kind) == Some("line");
    let ends = ends(out);
    if ends.iter().any(Option::is_none) || !rows(out, "edges").all(straight) {
        return Err(
            "its walls are mitered, and one of their edges is not a straight edge we know"
                .to_owned(),
        );
    }
    let mut stated = Vec::new();
    for Corner { edges, at, away } in corners(&ends) {
        let [first, second] = away;
        let angle = dot(first, second).clamp(-1.0, 1.0).acos();
        if (angle - FRAC_PI_2).abs() > SQUARE {
            return Err(
                "two of its mitered walls don't meet at a right angle, and what their gap is \
                measured from is only known for walls that do"
                    .to_owned(),
            );
        }
        let [one, other] = edges.map(|n| {
            let edge = rows(out, "edges").nth(n)?.get("edge")?;
            on_shape(source, id, edge)
        });
        match one
            .zip(other)
            .and_then(|(one, other)| outward(&one, &other, away))
        {
            Some(true) => {}
            Some(false) => {
                return Err(
                    "two of its mitered walls meet at a corner that points into the sheet, and \
                    what their gap is measured from is only known for a corner that points out"
                        .to_owned(),
                )
            }
            None => {
                return Err(
                    "two of its walls are mitered, and the file doesn't show on which side of \
                    their edges the sheet lies"
                        .to_owned(),
                )
            }
        }
        stated.push(json!({"edges": edges, "at": at,
            "angle": source.dimension(angle, "rad", None)}));
    }
    if stated.is_empty() {
        return Err("its walls are mitered, but no two of their edges meet".to_owned());
    }
    let fields = out.as_object_mut().ok_or("its walls are not stated")?;
    fields.insert("kind".into(), json!("sheet_mitered_flange"));
    fields.insert(
        "miter".into(),
        json!({"gap": source.dimension(cut.gap, "mm", cut.stated.as_ref()),
            "corners": stated, "relief": cut.relief}),
    );
    if !cut.unread.is_empty() {
        fields.insert("source_options".into(), json!(cut.unread));
    }
    Ok(())
}

/// The point two edges share, and the way each of them runs from there to its other end.
fn meeting(one: &[P3; 2], other: &[P3; 2]) -> Option<(P3, [P3; 2])> {
    let ([a, b], [c, d]) = (*one, *other);
    [(a, b, c, d), (a, b, d, c), (b, a, c, d), (b, a, d, c)]
        .into_iter()
        .find(|(at, _, shared, _)| apart(*at, *shared) <= TOGETHER)
        .and_then(|(at, far, _, end)| {
            let first = repeat::unit(along(far, at, -1.0))?;
            let second = repeat::unit(along(end, at, -1.0))?;
            Some((at, [first, second]))
        })
}

/// An edge with the faces beside it. An edge that the file gives only by its two ends has them when
/// the shape stored before the step holds that very edge.
fn on_shape(source: &Source<'_>, id: &str, edge: &Value) -> Option<Value> {
    if edge.get("faces").is_some() {
        return Some(edge.clone());
    }
    let (start, end) = (field3(edge, "start")?, field3(edge, "end")?);
    let state = picks::state_before(source, id)?;
    let whole = source.plan.whole(state);
    let mut same = rows(&whole, "edge_geometry").filter(|sample| {
        let ends = field3(sample, "start").zip(field3(sample, "end"));
        text(sample, "curve_kind") == Some("line")
            && ends.is_some_and(|(a, b)| {
                (apart(a, start) <= TOGETHER && apart(b, end) <= TOGETHER)
                    || (apart(a, end) <= TOGETHER && apart(b, start) <= TOGETHER)
            })
    });
    let found = same.next().filter(|_| same.next().is_none())?;
    let row = json!({"kind": "historical", "value": {"state": text(state, "id")?,
        "edges": [text(found, "edge")?]}});
    let [pick] = <[Value; 1]>::try_from(picks::of_row(source, id, &row, "edge")).ok()?;
    pick.get("edge").cloned()
}

/// The flat faces beside an edge, each with its normal, which points out of the body.
fn flat_faces(edge: &Value) -> Vec<(&str, P3)> {
    rows(edge, "faces")
        .filter_map(|face| {
            let surface = face.get("surface").filter(|s| kind(s) == Some("plane"))?;
            Some((text(face, "id")?, field3(surface, "normal")?))
        })
        .collect()
}

/// Whether two edges of a sheet meet at a corner that points out of it. `away` is the way each runs
/// from the corner. `None` when the faces beside them don't show it.
fn outward(one: &Value, other: &Value, away: [P3; 2]) -> Option<bool> {
    let [first, second] = away;
    let (mine, theirs) = (flat_faces(one), flat_faces(other));
    // The face of the sheet that both edges bound.
    let shared = mine.iter().any(|(id, normal)| {
        theirs.iter().any(|(same, _)| same == id)
            && dot(*normal, first).abs() <= SQUARE
            && dot(*normal, second).abs() <= SQUARE
    });
    // The end face under an edge looks along the other edge, or away from it.
    let looks_away = |faces: &[(&str, P3)], along: P3| {
        let mut across = faces
            .iter()
            .map(|(_, normal)| dot(*normal, along))
            .filter(|across| (across.abs() - 1.0).abs() <= SQUARE);
        let found = across.next()?;
        across.next().is_none().then_some(found < 0.0)
    };
    if !shared {
        return None;
    }
    Some(looks_away(&mine, second)? && looks_away(&theirs, first)?)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
pub(super) mod tests {
    use std::collections::BTreeMap;

    use super::super::super::super::tests::{feature_id, sketch_id, square_sketch};
    use super::super::super::super::Plan;
    use super::super::tests::{edges, flange_row, lit, plan, raw, with_design, with_source, STEP};
    use super::*;

    const RULE: &str = "test:design:sheet-metal-rule#1";

    /// A selection of the design that names `targets`.
    pub(in super::super) fn named(targets: Vec<Value>) -> Value {
        let picks: Vec<Value> = targets
            .into_iter()
            .map(|target| json!({"target": target}))
            .collect();
        json!({"at": {"kind": "input"}, "picks": {"kind": "named", "value": picks}})
    }

    pub(in super::super) fn curve(n: u32) -> Value {
        json!({"kind": "sketch_entity", "value": format!("test:design:sketch-entity#1{n}")})
    }

    /// The step of a sheet-metal operation after a sketch of a square, whose curves 0 to 3 run
    /// around it from the origin. The projection reads it first, as it does for a whole file.
    pub(in super::super) fn described(
        sheet_step: &Value,
        states: Vec<Value>,
        change: impl FnOnce(&mut Value),
    ) -> Result<Value, String> {
        let (sketch, entities) = square_sketch(1, 1);
        let operation = json!({"kind": "sheet_metal", "value": sheet_step});
        let mut design = json!({"scopes": [{"definition": "part", "roots": ["root"]}],
            "containers": [{"kind": "ordered", "value": {"id": "root", "kind": "timeline",
                "members": [{"kind": "feature", "value": feature_id(1)},
                    {"kind": "feature", "value": feature_id(2)}]}}],
            "features": [
                {"id": feature_id(1), "definition": {"operation":
                    {"kind": "sketch", "value": sketch_id(1)}}},
                {"id": feature_id(2), "definition": {"operation": operation}}],
            "sketches": [sketch], "sketch_entities": entities,
            "sheet_metal_rules": [{"id": RULE, "scope": "part", "thickness": lit(1.5),
                "bend": {"radius": lit(2.0), "radius_side": "inside"},
                "allowance": {"kind": "k_factor", "value": lit(0.4)},
                "native_options": {}, "source_settings": {}}]});
        change(&mut design);
        let mut plan = Plan::new(&design).unwrap();
        plan.input_topologies.extend(states);
        let sketches = Sketches::new(&design);
        let (record, curves, _) = sketches.build(&sketch_id(1)).unwrap();
        let sketch = sketch_id(1);
        let unmoved = |_: &str, _: &str| true;
        let values = BTreeMap::new();
        let source = Source {
            space: super::super::super::Space::default(),
            design: &design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: BTreeMap::from([(sketch.as_str(), &record)]),
            curves: curves
                .iter()
                .map(|row| (row["id"].as_str().unwrap(), row))
                .collect(),
            values: &values,
        };
        let id = feature_id(2);
        let binder = Binder::new(&design);
        match sheet::project(sheet_step, &id, &plan, &sketches, &binder) {
            Ok((row, _)) => match kind(&row) {
                Some("sheet_metal_base_flange") => {
                    super::super::base_flange(&source, &id, payload(&row), &operation)
                }
                Some("sheet_metal_contour_flange") => {
                    super::super::contour_flange(&source, &id, payload(&row), &operation)
                }
                _ => super::super::refused(&source, &id, payload(&row), &operation),
            },
            Err(why) => {
                let row = json!({"projection_reason": why});
                super::super::refused(&source, &id, &row, &operation)
            }
        }
    }

    pub(in super::super) fn step(kind: &str, value: Value) -> Value {
        json!({"kind": {"kind": kind, "value": value}, "native_options": {}, "source_settings": {}})
    }

    fn wall(thickness: f64) -> Value {
        let ring: Vec<Value> = (0..4)
            .map(|n| json!({"entity": curve(n)["value"]}))
            .collect();
        step(
            "wall",
            json!({"profile": named(vec![json!({"kind": "sketch_region", "value": {
                    "sketch": sketch_id(1), "region": {"outer": ring, "holes": []}}})]),
                "thickness": lit(thickness), "side": "along", "rule": RULE}),
        )
    }

    #[test]
    fn a_base_that_states_another_thickness_than_its_rule_keeps_both() {
        let plain = described(&wall(1.5), Vec::new(), |_| {}).unwrap();
        let own = described(&wall(2.5), Vec::new(), |_| {}).unwrap();
        assert_eq!(own["kind"], "sheet_base");
        assert_eq!(own["thickness"], json!({"value": 2.5, "unit": "mm"}));
        assert_eq!(own["rule"], RULE);
        assert_eq!(own["bend_radius"], json!({"value": 2.0, "unit": "mm"}));
        assert_eq!(own["k_factor"], 0.4);
        // Nothing else differs from the step that agrees with its rule.
        let mut same = own;
        same["thickness"] = plain["thickness"].clone();
        assert_eq!(same, plain);
    }

    #[test]
    fn a_rule_radius_without_a_side_stays_in_the_rule_when_the_thickness_differs() {
        let own = described(&wall(2.5), Vec::new(), |design| {
            design["sheet_metal_rules"][0]["bend"] = json!({"radius": lit(2.0)});
        })
        .unwrap();
        assert_eq!(own["bend_radius"], Value::Null);
        assert_eq!(own["k_factor"], 0.4);
    }

    #[test]
    fn a_base_refused_for_another_reason_keeps_that_reason() {
        let why = described(&wall(2.5), Vec::new(), |design| {
            design["sheet_metal_rules"][0]["bend"]["radius_side"] = json!("outside");
        })
        .unwrap_err();
        assert!(why.contains("radius side"), "{why}");
        let mut other = wall(2.5);
        other["native_options"] = json!({"test:other": {"kind": "bool", "value": lit(1.0)}});
        let why = described(&other, Vec::new(), |_| {}).unwrap_err();
        assert!(why.contains("options"), "{why}");
    }

    #[test]
    fn a_wall_under_a_rule_that_its_sheet_departs_from_is_refused() {
        let run = |sheet_rule: &str, thickness: f64, with: Value| {
            let mut plan = plan(true);
            let earlier = json!({"definition": {"operation": raw("wall",
                json!({"rule": sheet_rule, "thickness": lit(thickness)}))}});
            plan.features
                .insert("base".to_owned(), Box::leak(Box::new(earlier)));
            plan.positions.insert("base".to_owned(), 0);
            plan.positions.insert(STEP.to_owned(), 1);
            let mut row = flange_row();
            row["thickness"] = with;
            with_source(&plan, |s| {
                super::super::edge_flange(s, STEP, &row, &raw("flange", json!({"rule": "r1"})))
            })
        };
        let why = run("r1", 2.5, json!(1.5)).unwrap_err();
        assert!(why.contains("doesn't say which of the two"), "{why}");
        // The same thickness, another rule, or a wall that leaves its thickness open.
        assert_eq!(
            run("r1", 1.5, json!(1.5)).unwrap()["thickness"]["value"],
            1.5
        );
        assert_eq!(
            run("r2", 2.5, json!(1.5)).unwrap()["thickness"]["value"],
            1.5
        );
        assert_eq!(
            run("r1", 2.5, Value::Null).unwrap()["thickness"],
            Value::Null
        );
    }

    /// A contour flange along two sides of the square, 12 mm wide.
    fn contour_step() -> Value {
        step(
            "contour_flange",
            json!({"profile": named(vec![curve(0), curve(1)]),
                "extent": {"kind": "between", "start": {"kind": "at_origin"},
                    "end": {"kind": "amount", "value": lit(12.0)}},
                "thickness": {"kind": "one_side",
                    "value": {"value": lit(1.5), "side": {"kind": "right"}}},
                "bend": {"radius": lit(3.0), "radius_side": "inside"},
                "vertex_bends": [], "rule": RULE}),
        )
    }

    fn at_corner(point: [f64; 3], radius: f64) -> Value {
        let [x, y, z] = point;
        json!({"vertex": {"at": {"kind": "input"}, "picks": {"kind": "named", "value": [
                {"target": {"kind": "native", "value": {}},
                    "witness": {"point": {"x": x, "y": y, "z": z}}}]}},
            "radius": lit(radius), "radius_side": "inside"})
    }

    #[test]
    fn a_contour_flange_with_its_own_thickness_keeps_the_plain_kind() {
        let plain = described(&contour_step(), Vec::new(), |_| {}).unwrap();
        assert_eq!(plain["kind"], "sheet_contour_flange");
        assert!(plain.get("run").is_none());
        let mut own = contour_step();
        own["kind"]["value"]["thickness"]["value"]["value"] = lit(2.5);
        let mut own = described(&own, Vec::new(), |_| {}).unwrap();
        assert_eq!(own["thickness"], json!({"value": 2.5, "unit": "mm"}));
        assert_eq!(own["rule"], RULE);
        own["thickness"] = plain["thickness"].clone();
        assert_eq!(own, plain);
    }

    #[test]
    fn a_contour_flange_thickened_to_both_sides_is_a_kind_of_its_own() {
        for thickness in [1.5, 2.5] {
            let mut both = contour_step();
            both["kind"]["value"]["thickness"] =
                json!({"kind": "symmetric", "value": lit(thickness)});
            let out = described(&both, Vec::new(), |_| {}).unwrap();
            assert_eq!(out["kind"], "sheet_profile_flange");
            assert_eq!(out["side"]["side"], "both");
            assert_eq!(out["thickness"], json!({"value": thickness, "unit": "mm"}));
            assert_eq!(out["run"]["kind"], "extruded");
            assert_eq!(out["run"]["direction"], json!([0.0, 0.0, 1.0]));
            assert_eq!(out["run"]["first"]["distance"]["value"], 12.0);
            assert_eq!(out["corner_radii"], json!([]));
            assert_eq!(out["relief"], Value::Null);
            assert_eq!(out["bend_radius"]["value"], 3.0);
            assert_eq!(out["k_factor"], 0.4);
        }
    }

    #[test]
    fn a_corner_with_its_own_bend_radius_is_named_by_its_two_curves() {
        let mut sharp = contour_step();
        sharp["kind"]["value"]["vertex_bends"] = json!([at_corner([10.0, 0.0, 0.0], 0.5)]);
        let out = described(&sharp, Vec::new(), |_| {}).unwrap();
        assert_eq!(out["kind"], "sheet_profile_flange");
        assert_eq!(out["side"]["side"], "right");
        assert_eq!(
            out["corner_radii"],
            json!([{"between": ["test:design:sketch-entity#10", "test:design:sketch-entity#11"],
                "bend_radius": {"value": 0.5, "unit": "mm"}}])
        );
        assert_eq!(out["bend_radius"]["value"], 3.0);
    }

    #[test]
    fn a_corner_radius_that_is_not_settled_is_refused() {
        let corner = at_corner([10.0, 0.0, 0.0], 0.5);
        let mut outside = corner.clone();
        outside["radius_side"] = json!("outside");
        let mut open = corner.clone();
        open.as_object_mut().unwrap().remove("radius");
        let mut unplaced = corner.clone();
        unplaced["vertex"]["picks"]["value"][0]
            .as_object_mut()
            .unwrap()
            .remove("witness");
        for (corners, reason) in [
            // The free end of the chain has no bend.
            (json!([at_corner([0.0, 0.0, 0.0], 0.5)]), "not one corner"),
            (json!([outside]), "inside radius"),
            (json!([open]), "bend radius of one"),
            (json!([unplaced]), "is not known"),
            (json!([corner, corner]), "two bend radii"),
        ] {
            let mut step = contour_step();
            step["kind"]["value"]["vertex_bends"] = corners;
            let why = described(&step, Vec::new(), |_| {}).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
    }

    /// The square's first curve as a stored edge of the shape before the step.
    fn before() -> Value {
        json!({"id": "before", "input_of": feature_id(2), "edges": ["e"],
            "edge_geometry": [{"edge": "e", "curve_kind": "line",
                "start": {"x": 0.0, "y": 0.0, "z": 0.0}, "end": {"x": 0.0, "y": 0.0, "z": 30.0},
                "tangent": {"x": 0.0, "y": 0.0, "z": 1.0},
                "interior": {"x": 0.0, "y": 0.0, "z": 15.0}, "faces": []}]})
    }

    fn attached() -> Value {
        let mut step = contour_step();
        let fields = step["kind"]["value"].as_object_mut().unwrap();
        fields.remove("extent");
        fields.insert("width".into(), json!({"kind": "full"}));
        let mut edges = named(vec![
            json!({"kind": "feature_result", "value": feature_id(1)}),
        ]);
        edges["picks"]["value"][0]["resolved"] = json!([{"kind": "edge", "value": "e"}]);
        fields.insert("edges".into(), edges);
        fields["bend"]["relief"] = json!({"shape": {"kind": "rule"}, "width": lit(1.0)});
        step
    }

    #[test]
    fn a_contour_flange_attached_to_an_edge_runs_along_it() {
        let out = described(&attached(), vec![before()], |_| {}).unwrap();
        assert_eq!(out["kind"], "sheet_profile_flange");
        assert_eq!(out["run"]["kind"], "along_edges");
        assert_eq!(out["run"]["edges"][0]["known"], "stored");
        assert_eq!(
            out["run"]["edges"][0]["edge"]["end"],
            json!([0.0, 0.0, 30.0])
        );
        assert!(out["run"].get("first").is_none());
        assert_eq!(out["side"], json!({"side": "right", "walk": "as_listed"}));
        assert_eq!(
            out["relief"],
            json!({"shape": "as_rule", "width": {"value": 1.0, "unit": "mm"},
                "width_in_thicknesses": null, "depth": null})
        );
        assert_eq!(out["k_factor"], Value::Null);
        assert_eq!(out["rule"], RULE);
        // Another thickness than the rule's, on both sides.
        let mut both = attached();
        both["kind"]["value"]["thickness"] = json!({"kind": "symmetric", "value": lit(2.5)});
        let out = described(&both, vec![before()], |_| {}).unwrap();
        assert_eq!(out["side"]["side"], "both");
        assert_eq!(out["thickness"]["value"], 2.5);
    }

    #[test]
    fn an_attached_contour_flange_reads_the_options_that_restate_its_operands() {
        let real = |value: f64| json!({"kind": "real", "value": lit(value)});
        let code = json!({"kind": "integer", "value": {"kind": "literal", "value": 3}});
        let mut step = attached();
        step["native_options"] = json!({"solidedge:neutral_factor": real(0.33),
            "solidedge:extent_kind": code, "solidedge:thickness_side": code,
            "solidedge:projection_side": code});
        let out = described(&step, vec![before()], |_| {}).unwrap();
        assert_eq!(out["k_factor"], 0.33);
        // A factor that is none, and an option we don't know.
        let mut wrong = step.clone();
        wrong["native_options"]["solidedge:neutral_factor"] = real(4.0);
        assert!(described(&wrong, vec![before()], |_| {}).is_err());
        step["native_options"]["test:other"] = real(1.0);
        let why = described(&step, vec![before()], |_| {}).unwrap_err();
        assert!(why.contains("options"), "{why}");
    }

    #[test]
    fn an_attached_contour_flange_without_its_edge_or_its_length_is_refused() {
        let why = described(&attached(), Vec::new(), |_| {}).unwrap_err();
        assert!(why.contains("input state"), "{why}");
        let mut step = attached();
        step["kind"]["value"]["width"] = json!({"kind": "centered"});
        let why = described(&step, vec![before()], |_| {}).unwrap_err();
        assert!(why.contains("only part of its edges"), "{why}");
    }

    /// The ends of two edges that meet at (10, 0, 0), and of one that meets neither.
    fn three_edges(second_end: [f64; 3]) -> [[[f64; 3]; 2]; 3] {
        [
            [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
            [[10.0, 0.0, 0.0], second_end],
            [[0.0, 50.0, 0.0], [10.0, 50.0, 0.0]],
        ]
    }

    fn point([x, y, z]: [f64; 3]) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    /// A shape before the step with the three edges around its top face. `out` is 1.0 when the
    /// sheet lies between the first two, and -1.0 when it lies around them.
    fn corner_plan(second_end: [f64; 3], out: f64) -> Plan<'static> {
        let ends = three_edges(second_end);
        let edge = |id: &str, [start, end]: [[f64; 3]; 2], beside: &str| {
            let middle = along([0.0; 3], along(start, end, 1.0), 0.5);
            json!({"edge": id, "curve_kind": "line", "start": point(start), "end": point(end),
                "interior": point(middle), "tangent": point(along(end, start, -1.0)),
                "faces": ["top", beside]})
        };
        let face = |id: &str, origin: [f64; 3], normal: [f64; 3]| {
            json!({"face": id, "reversed": false, "surface": {"kind": "plane",
                "origin": point(origin), "normal": point(normal)}})
        };
        let state = json!({"id": "corner", "input_of": STEP, "bodies": ["body"],
            "edges": ["c1", "c2", "c3"], "faces": ["top", "front", "right", "back"],
            "face_owners": [{"face": "top", "body": "body"}, {"face": "front", "body": "body"},
                {"face": "right", "body": "body"}, {"face": "back", "body": "body"}],
            "face_geometry": [face("top", ends[0][0], [0.0, 0.0, 1.0]),
                face("front", ends[0][0], [0.0, -out, 0.0]),
                face("right", ends[1][0], [out, 0.0, 0.0]),
                face("back", ends[2][0], [0.0, out, 0.0])],
            "edge_geometry": [edge("c1", ends[0], "front"), edge("c2", ends[1], "right"),
                edge("c3", ends[2], "back")]});
        let mut plan = plan(true);
        plan.input_topologies.insert(0, state);
        plan
    }

    /// The flange on the three edges of that shape, with square walls.
    fn corner_row() -> Value {
        let mut row = flange_row();
        row["angle"] = json!(FRAC_PI_2);
        row["edges"] = json!({"kind": "historical",
            "value": {"state": "corner", "edges": ["c1", "c2", "c3"]}});
        row
    }

    fn mitered_row() -> Value {
        let mut row = corner_row();
        row["miter_gap"] = json!(0.2);
        row["neutral_factor"] = json!(0.44);
        row
    }

    const SQUARE_END: [f64; 3] = [10.0, 20.0, 0.0];

    fn mitered_on(
        plan: &Plan,
        row: &Value,
        change: impl FnOnce(&mut Value),
    ) -> Result<Value, String> {
        let mut raw = raw("flange", json!({}));
        raw["value"]["native_options"] = json!({
            "fcstd:AutoMiter": {"kind": "bool", "value": {"kind": "literal", "value": true}},
            "fcstd:minGap": {"kind": "length", "value": lit(0.2)},
            "fcstd:maxExtendDist": {"kind": "length", "value": lit(5.0)},
            "fcstd:kfactor": {"kind": "real", "value": lit(0.44)}});
        raw["value"]["source_settings"] = json!({});
        change(&mut raw);
        with_source(plan, |s| super::super::edge_flange(s, STEP, row, &raw))
    }

    fn mitered(row: &Value, change: impl FnOnce(&mut Value)) -> Result<Value, String> {
        mitered_on(&corner_plan(SQUARE_END, 1.0), row, change)
    }

    #[test]
    fn mitered_walls_state_their_gap_their_angle_and_which_of_them_meet() {
        let mut row = mitered_row();
        let out = mitered(&row, |_| {}).unwrap();
        assert_eq!(out["kind"], "sheet_mitered_flange");
        assert_eq!(out["edges"][0]["known"], "stored");
        assert_eq!(
            out["miter"],
            json!({"gap": {"value": 0.2, "unit": "mm"}, "corners": [
                {"edges": [0, 1], "at": [10.0, 0.0, 0.0],
                    "angle": {"value": FRAC_PI_2, "unit": "rad"}}], "relief": null})
        );
        assert_eq!(out["edges"].as_array().unwrap().len(), 3);
        assert_eq!(out["k_factor"], 0.44);
        assert!(out.get("source_options").is_none());
        assert!(out.get("corners").is_none());
        // The row says that an option is left, and only the reach may be it.
        row["unread_sheet_options"] = json!(true);
        let out = mitered(&row, |_| {}).unwrap();
        assert_eq!(out["source_options"], json!(["fcstd:maxExtendDist"]));
    }

    #[test]
    fn mitered_edges_given_by_their_ends_are_looked_up_on_the_shape_before() {
        let mut row = mitered_row();
        let edges: Vec<Value> = three_edges(SQUARE_END)
            .into_iter()
            .map(|[start, end]| json!({"start": point(end), "end": point(start)}))
            .collect();
        row["edges"] = json!({"kind": "stored_edges", "value": edges});
        let out = mitered(&row, |_| {}).unwrap();
        assert_eq!(out["edges"][0]["known"], "described");
        assert_eq!(out["miter"]["corners"][0]["edges"], json!([0, 1]));
        // No stored shape has them, so nothing shows where the sheet lies.
        let why = mitered_on(&plan(true), &row, |_| {}).unwrap_err();
        assert!(why.contains("on which side of their edges"), "{why}");
    }

    #[test]
    fn a_miter_at_a_corner_that_points_into_the_sheet_is_refused() {
        let inward = corner_plan(SQUARE_END, -1.0);
        let why = mitered_on(&inward, &mitered_row(), |_| {}).unwrap_err();
        assert!(why.contains("points into the sheet"), "{why}");
    }

    #[test]
    fn a_miter_beside_a_face_that_is_not_flat_is_refused() {
        let mut plan = corner_plan(SQUARE_END, 1.0);
        plan.input_topologies[0]["face_geometry"][1]["surface"] = json!({"kind": "cylinder",
            "origin": point([0.0; 3]), "axis": point([1.0, 0.0, 0.0]), "radius": 2.0});
        let why = mitered_on(&plan, &mitered_row(), |_| {}).unwrap_err();
        assert!(why.contains("on which side of their edges"), "{why}");
    }

    #[test]
    fn a_miter_of_walls_in_another_place_is_refused() {
        for (place, reason) in [
            ("material_outside", "outer faces on the picked edges"),
            ("at_edge", "outer faces on the picked edges"),
            ("tangent_to_side", "tangent to the end face"),
        ] {
            let mut row = mitered_row();
            row["bend_position"] = json!(place);
            let why = mitered(&row, |_| {}).unwrap_err();
            assert!(why.contains(reason), "{why}");
        }
    }

    #[test]
    fn a_miter_without_a_gap_is_refused() {
        for gap in [0.0, -0.2] {
            let mut row = mitered_row();
            row["miter_gap"] = json!(gap);
            let why = mitered(&row, |_| {}).unwrap_err();
            assert!(why.contains("without a gap"), "{why}");
        }
    }

    #[test]
    fn a_miter_that_is_not_settled_is_refused() {
        let refused = |row: &Value| mitered(row, |_| {}).unwrap_err();
        let slanted = corner_plan([20.0, 10.0, 0.0], 1.0);
        let why = mitered_on(&slanted, &mitered_row(), |_| {}).unwrap_err();
        assert!(why.contains("right angle"), "{why}");
        let mut row = mitered_row();
        row["angle"] = json!(1.0);
        assert!(refused(&row).contains("square to the sheet"));
        let mut row = mitered_row();
        row["edges"] = edges();
        assert!(refused(&row).contains("no two of their edges meet"));
        let mut row = mitered_row();
        row["unread_sheet_options"] = json!(true);
        for (name, value) in [
            ("test:other", json!({"kind": "real", "value": lit(1.0)})),
            // Not the factor the row has.
            ("fcstd:kfactor", json!({"kind": "real", "value": lit(1.4)})),
        ] {
            let why =
                mitered(&row, |raw| raw["value"]["native_options"][name] = value).unwrap_err();
            assert!(why.contains("options"), "{why}");
        }
        let why = mitered(&row, |raw| {
            raw["value"]["kind"]["value"]["rule"] = json!("r1")
        })
        .unwrap_err();
        assert!(why.contains("options"), "{why}");
    }

    #[test]
    fn walls_that_meet_without_a_stated_cut_say_so() {
        let raw = raw("flange", json!({}));
        let plan = corner_plan(SQUARE_END, 1.0);
        let run = |row: &Value| {
            with_source(&plan, |s| super::super::edge_flange(s, STEP, row, &raw)).unwrap()
        };
        let out = run(&corner_row());
        assert_eq!(out["kind"], "sheet_edge_flange");
        assert_eq!(
            out["corners"],
            json!([{"edges": [0, 1], "at": [10.0, 0.0, 0.0], "cut": "not_stated"}])
        );
        // Walls that don't meet are written as before.
        let mut apart = corner_row();
        apart["edges"]["value"]["edges"] = json!(["c1", "c3"]);
        assert!(run(&apart).get("corners").is_none());
    }

    /// A flange with the settings of an Onshape one, whose row has read `corner`.
    fn onshape(row: &Value, change: impl FnOnce(&mut Value)) -> Result<Value, String> {
        let flag = |on: bool| json!({"kind": "bool", "value": {"kind": "literal", "value": on}});
        let mut raw = raw("flange", json!({}));
        raw["value"]["native_options"] = json!({"onshape:autoMiter": flag(true),
            "onshape:holdAdjacentEdges": flag(false)});
        raw["value"]["source_settings"] = json!({});
        change(&mut raw);
        with_source(&corner_plan(SQUARE_END, 1.0), |s| {
            super::super::edge_flange(s, STEP, row, &raw)
        })
    }

    fn onshape_row(relief: Value) -> Value {
        let mut row = corner_row();
        row["unread_sheet_options"] = json!(true);
        row["corner"] = json!({"gap": 0.6, "relief": relief});
        row
    }

    #[test]
    fn an_onshape_corner_states_its_gap_and_its_relief() {
        for (relief, stated) in [
            (Value::Null, json!({"kind": "none"})),
            (
                json!({"shape": "round", "size": 4.5}),
                json!({"kind": "round", "diameter": {"value": 4.5, "unit": "mm"}}),
            ),
            (
                json!({"shape": "rectangular", "size": 3.5}),
                json!({"kind": "square", "width": {"value": 3.5, "unit": "mm"}}),
            ),
        ] {
            for place in ["inside", "material_outside"] {
                let mut row = onshape_row(relief.clone());
                row["bend_position"] = json!(place);
                let out = onshape(&row, |_| {}).unwrap();
                assert_eq!(out["kind"], "sheet_mitered_flange");
                assert_eq!(out["miter"]["gap"], json!({"value": 0.6, "unit": "mm"}));
                assert_eq!(out["miter"]["relief"], stated);
                assert_eq!(out["miter"]["corners"][0]["edges"], json!([0, 1]));
                assert!(out.get("source_options").is_none());
            }
        }
    }

    #[test]
    fn the_rule_of_an_onshape_corner_can_only_add_the_smallest_gap() {
        let text = json!({"kind": "text", "value": {"kind": "literal", "value": "0.6 mm"}});
        let run = |options: Value| {
            let mut step = raw("flange", json!({"rule": RULE}));
            step["value"]["native_options"] =
                json!({"onshape:autoMiter": {}, "onshape:holdAdjacentEdges": {}});
            step["value"]["source_settings"] = json!({});
            let design = json!({"sheet_metal_rules": [{"id": RULE, "native_options": options}]});
            with_design(&design, &corner_plan(SQUARE_END, 1.0), |s| {
                super::super::edge_flange(s, STEP, &onshape_row(Value::Null), &step)
            })
        };
        let out = run(json!({"onshape:minimalClearance": text})).unwrap();
        assert_eq!(out["kind"], "sheet_mitered_flange");
        assert_eq!(out["rule"], RULE);
        let why = run(json!({"onshape:other": text})).unwrap_err();
        assert!(why.contains("options"), "{why}");
    }

    #[test]
    fn a_base_keeps_the_names_of_settings_for_later_corners() {
        let text = json!({"kind": "text", "value": {"kind": "literal", "value": "0.6 mm"}});
        let gap = json!({"onshape:minimalClearance": text});
        let mut start = wall(1.5);
        start["native_options"] = gap.clone();
        let ruled = |design: &mut Value| {
            design["sheet_metal_rules"][0]["native_options"] = gap.clone();
        };
        let plain = described(&wall(1.5), Vec::new(), |_| {}).unwrap();
        assert!(plain.get("source_options").is_none());
        let mut out = described(&start, Vec::new(), ruled).unwrap();
        assert_eq!(out["source_options"], json!(["onshape:minimalClearance"]));
        out.as_object_mut().unwrap().remove("source_options");
        assert_eq!(out, plain);
        start["native_options"]["onshape:clearance"] = text.clone();
        let why = described(&start, Vec::new(), ruled).unwrap_err();
        assert!(why.contains("options"), "{why}");
    }

    #[test]
    fn an_onshape_corner_that_is_not_settled_is_refused() {
        let mut row = onshape_row(Value::Null);
        row["bend_position"] = json!("at_edge");
        let why = onshape(&row, |_| {}).unwrap_err();
        assert!(why.contains("one of their faces"), "{why}");
        // An option we don't read.
        let why = onshape(&onshape_row(Value::Null), |raw| {
            raw["value"]["native_options"]["onshape:other"] = json!({"kind": "bool"});
        })
        .unwrap_err();
        assert!(why.contains("options"), "{why}");
        // The settings of the corner are there, but no two walls use them.
        let mut row = onshape_row(Value::Null);
        row["edges"]["value"]["edges"] = json!(["c1", "c3"]);
        assert!(onshape(&row, |_| {}).unwrap_err().contains("options"));
        // The row couldn't read the corner. That only matters where walls meet.
        let mut row = corner_row();
        row["corner_refusal"] = json!("the corner is not read");
        let why = onshape(&row, |_| {}).unwrap_err();
        assert_eq!(why, "the corner is not read");
        row["edges"]["value"]["edges"] = json!(["c1", "c3"]);
        assert_eq!(onshape(&row, |_| {}).unwrap()["kind"], "sheet_edge_flange");
    }

    #[test]
    fn corners_with_bends_of_their_own_that_are_no_list_keep_the_reason_of_the_row() {
        let mut step = contour_step();
        step["kind"]["value"]["vertex_bends"] = json!({"kind": "native"});
        assert!(described(&step, Vec::new(), |_| {}).is_err());
    }
}
