//! The parameters of a saved design: a spreadsheet in the macro, and the settings that follow it.
//!
//! The rows the macro builds from hold values. This module adds, beside a value that the design
//! takes from a parameter, the FreeCAD expression for it (`bind` on the row, or on a sketch
//! constraint), and `parameters.py` sets it on the property the step made. A formula names a
//! parameter as `$n$`, its place in the table. The macro sets an expression only when FreeCAD
//! gets the value the property already has from it, so a wrong formula cannot change the shape.
//!
//! A new kind of step needs its fields in [`bindable`] and its properties in `parameters.py`.

use std::collections::HashMap;

use dutchman_solidcraft::saved::{
    evaluated_rows, expression_tokens, row_inputs, unit_size, RowInput, RowValue, SavedParameter,
    Token,
};
use serde_json::{json, Map, Value};

use crate::formula::{translate, Bare, Dims, ANGLE, LENGTH, NONE};
use crate::places::FOLLOW;
use crate::primitives::{self, Vector};
use crate::saved::Frame;
use crate::threads;

pub(crate) const PRELUDE: &str = include_str!("parameters.py");

/// Added after every other set of functions when a row has something to bind.
pub(crate) const INSTALL: &str = "param_install()\n";

/// How near a face a hole must start to follow it, in millimeters.
const ON_FACE: f64 = 1e-6;

/// The most construction planes followed from one plane.
const MAX_PLANES: usize = 64;

/// The fields of each kind of step that the macro can tie to a parameter.
fn bindable(kind: &str, field: &str) -> bool {
    match kind {
        "extrude" => matches!(
            field,
            "extent/distance"
                | "extent/distance2"
                | "extent/taper"
                | "extent/taper2"
                | "extent/to_offset"
                | "thin/thickness"
        ),
        "revolve" => field == "angle",
        "fillet" => field == "radius" || field.starts_with("edge_radii/"),
        "chamfer" => matches!(field, "distance" | "distance2" | "angle"),
        "shell" => field == "thickness",
        "draft" => field == "angle",
        "offset_face" => field == "distance",
        "hole" => matches!(
            field,
            "diameter"
                | "depth"
                | "hole/cb_diameter"
                | "hole/cb_depth"
                | "hole/cs_diameter"
                | "hole/cs_angle"
                | "hole/tip_angle"
        ),
        "sphere" => field == "radius" || field.starts_with("center/"),
        "torus" => matches!(field, "major" | "minor") || field.starts_with("center/"),
        "pattern" => matches!(
            field,
            "pattern/count"
                | "pattern/count1"
                | "pattern/count2"
                | "pattern/spacing"
                | "pattern/spacing1"
                | "pattern/spacing2"
                | "pattern/extent1"
                | "pattern/extent2"
                | "pattern/angle"
        ),
        "coil" => matches!(field, "pitch" | "turns" | "diameter" | "section_size"),
        "sweep" => field == "twist",
        _ => false,
    }
}

/// The powers of a parameter's unit, or why it is not carried.
fn dims_of(unit: &str) -> Result<Dims, String> {
    match unit.trim() {
        "" | "none" | "unitless" => Ok(NONE),
        unit => match unit_size(unit) {
            Some((_, [length, angle, 0])) => Ok([length, angle]),
            _ => Err("masses and unknown units are not carried into FreeCAD".to_owned()),
        },
    }
}

/// A reported value (millimeters, degrees) in millimeters and radians.
fn base(value: f64, dims: Dims) -> f64 {
    if dims == ANGLE {
        value.to_radians()
    } else {
        value
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1.0)
}

struct Table<'a> {
    parameters: &'a [SavedParameter],
    places: HashMap<&'a str, usize>,
    /// Each parameter's cell: its formula, or why it stays a number.
    cells: Vec<Result<String, String>>,
}

impl<'a> Table<'a> {
    fn new(parameters: &'a [SavedParameter]) -> Table<'a> {
        let places = parameters
            .iter()
            .enumerate()
            .map(|(place, p)| (p.name.as_str(), place))
            .collect();
        let mut table = Table {
            parameters,
            places,
            cells: Vec::new(),
        };
        table.cells = parameters.iter().map(|p| table.formula(p)).collect();
        table
    }

    /// The parameter `name` as a formula sees it.
    fn lookup(&self, name: &str) -> Option<Result<(usize, f64, Dims), String>> {
        let place = *self.places.get(name)?;
        let parameter = self.parameters.get(place)?;
        Some(dims_of(&parameter.unit).and_then(|dims| {
            let value = parameter
                .value
                .ok_or_else(|| format!("parameter {name:?} has no value"))?;
            Ok((place, base(value, dims), dims))
        }))
    }

    fn formula(&self, parameter: &SavedParameter) -> Result<String, String> {
        let dims = dims_of(&parameter.unit)?;
        let value = parameter.value.ok_or("it could not be evaluated")?;
        let (formula, found) = translate(
            &parameter.expression,
            &|name| self.lookup(name),
            dims,
            Bare::of(&parameter.unit),
        )?;
        if close(found, base(value, dims)) {
            Ok(formula)
        } else {
            Err("its FreeCAD form would not give the same value".to_owned())
        }
    }

    /// Whether `text` names a parameter.
    fn names_one(&self, text: &str) -> bool {
        let Ok(tokens) = expression_tokens(text) else {
            return false;
        };
        let mut tokens = tokens.into_iter().map(|t| t.token).peekable();
        while let Some(token) = tokens.next() {
            if let Token::Word(word) = token {
                if self.places.contains_key(word.as_str())
                    && tokens.peek() != Some(&Token::Sign('('))
                {
                    return true;
                }
            }
        }
        false
    }

    /// The cell of the parameter `name`, when it follows what the design says.
    fn cell(&self, name: &str) -> Option<String> {
        let place = *self.places.get(name)?;
        let parameter = self.parameters.get(place)?;
        parameter.value?;
        match self.cells.get(place)? {
            Ok(_) => Some(format!("${place}$")),
            Err(_) => None,
        }
    }

    /// The formula for one field of a saved row: the cell of the parameter that names it, or
    /// the field's own expression when it names parameters. `None` when it is just a number,
    /// and an error when it follows parameters in SolidCraft and cannot in FreeCAD.
    fn field(&self, row: &Value, input: &RowInput) -> Option<Result<String, String>> {
        let text = match row.pointer(&input.pointer)? {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            _ => return None,
        };
        let follows = self.names_one(&text);
        if let Some(name) = input.parameter.as_deref() {
            if let Some(cell) = self.cell(name) {
                return Some(Ok(cell));
            }
        }
        if !follows {
            return None;
        }
        let dims = match input.value {
            RowValue::Length => LENGTH,
            RowValue::Angle => ANGLE,
            RowValue::Unitless => NONE,
        };
        Some(
            translate(&text, &|name| self.lookup(name), dims, Bare::of(""))
                .map(|(formula, _)| formula),
        )
    }

    /// Whether the field follows a parameter in SolidCraft.
    fn follows(&self, row: &Value, pointer: &str) -> bool {
        row.pointer(pointer)
            .and_then(Value::as_str)
            .is_some_and(|text| self.names_one(text))
    }
}

fn kind_of(row: &Value) -> &str {
    row.get("type").and_then(Value::as_str).unwrap_or("unknown")
}

fn id_of(row: &Value) -> Option<u64> {
    row.get("id").and_then(Value::as_u64)
}

fn position(rows: &[Value], id: u64) -> Option<usize> {
    rows.iter().position(|row| id_of(row) == Some(id))
}

/// Ties `key` of `target` (a row, or a sketch constraint) to `formula`.
fn tie(target: &mut Value, key: &str, formula: String) {
    let Some(fields) = target.as_object_mut() else {
        return;
    };
    let bind = fields
        .entry("bind")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(bind) = bind.as_object_mut() {
        bind.insert(key.to_owned(), Value::String(formula));
    }
}

/// Records, on a row, a setting that follows a parameter in SolidCraft and not in FreeCAD.
fn left(row: &mut Value, note: String) {
    let Some(fields) = row.as_object_mut() else {
        return;
    };
    let notes = fields
        .entry("unfollowed")
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Some(notes) = notes.as_array_mut() {
        notes.push(Value::String(note));
    }
}

fn stays(field: &str, why: &str) -> String {
    let field = field.replace(['/', '_'], " ");
    format!("its {field} stays a number: {why}")
}

const NOT_TIED: &str = "tying this setting to a parameter is not supported yet";

/// The saved row's fields that the prepared row of the same id takes as they are.
fn plain(table: &Table<'_>, ready: &mut [Value], saved: &Value) {
    let Some(row) = id_of(saved)
        .and_then(|id| position(ready, id))
        .and_then(|place| ready.get_mut(place))
    else {
        return;
    };
    let kind = kind_of(saved);
    let extent = |key: &str| saved.pointer(&format!("/extent/{key}"));
    let per_side = extent("direction").and_then(Value::as_str) == Some("symmetric")
        && extent("convention").and_then(Value::as_str) != Some("total_distance");
    let through = extent("through_all").and_then(Value::as_bool) == Some(true);
    // Where a hole placed by position starts is `hole_start`'s, and a thread's depth is its
    // thread's, or changes no solid when the thread is only drawn.
    let placed = kind == "hole" && saved.get("points").is_none();
    let modeled = threads::tapped(saved) && saved.get("modeled") == Some(&Value::Bool(true));
    for input in row_inputs(saved) {
        let field = input.pointer.trim_start_matches('/');
        if (placed && field.starts_with("at/"))
            || (threads::tapped(saved) && field == "thread_depth")
        {
            continue;
        }
        // A modeled thread's designation gives the diameter drilled for it.
        if modeled && field == "diameter" {
            continue;
        }
        // A through-all extrude takes nothing from its distance.
        if through && field == "extent/distance" {
            continue;
        }
        let tied = bindable(kind, field) && row.pointer(&input.pointer).is_some();
        match table.field(saved, &input) {
            Some(Ok(formula)) if tied => {
                let formula = if per_side && field == "extent/distance" {
                    format!("({formula} * 2)")
                } else {
                    formula
                };
                tie(row, field, formula);
            }
            Some(Err(why)) if table.follows(saved, &input.pointer) => left(row, stays(field, &why)),
            _ if !tied && table.follows(saved, &input.pointer) => left(row, stays(field, NOT_TIED)),
            _ => {}
        }
    }
}

/// A length of a saved box or cylinder: its value, and its formula when it has one.
#[derive(Clone)]
struct Length {
    value: f64,
    formula: Option<String>,
}

impl Length {
    fn text(&self) -> String {
        self.formula
            .clone()
            .unwrap_or_else(|| format!("({} mm)", self.value))
    }
}

/// The fields of a box or cylinder row by name.
struct Solid {
    saved: Value,
    evaluated: Value,
    inputs: Vec<RowInput>,
}

impl Solid {
    fn of(saved: &Value, parameters: &[SavedParameter]) -> Option<Solid> {
        let evaluated = evaluated_rows(std::slice::from_ref(saved), parameters)
            .ok()?
            .pop()?;
        Some(Solid {
            saved: saved.clone(),
            evaluated,
            inputs: row_inputs(saved),
        })
    }

    fn length(&self, table: &Table<'_>, pointer: &str) -> Option<Length> {
        let value = match self.evaluated.pointer(pointer)? {
            Value::String(text) => text.strip_suffix(" mm")?.parse().ok()?,
            value => value.as_f64()?,
        };
        let formula = self
            .inputs
            .iter()
            .find(|input| input.pointer == pointer)
            .and_then(|input| table.field(&self.saved, input))
            .and_then(Result::ok);
        Some(Length { value, formula })
    }

    /// The formula of coordinate `k` of a box's lowest corner, or of a face of it: `far` is the
    /// axis of the face on the far side of the box. Its value, and whether anything in it is
    /// tied.
    fn corner(&self, table: &Table<'_>, k: usize, far: Option<usize>) -> Option<Level> {
        let axes = primitives::axes(self.evaluated.get("turn")).ok()?;
        let centred = self.evaluated.get("centred").and_then(Value::as_bool) == Some(true);
        let corner = self.length(table, &format!("/corner/{k}"))?;
        let mut tied = corner.formula.is_some();
        let mut value = corner.value;
        let mut text = corner.text();
        for (i, (axis, size)) in axes
            .iter()
            .zip(["/length", "/width", "/height"])
            .enumerate()
        {
            let size = self.length(table, size)?;
            let mut times = if centred { -0.5 } else { 0.0 };
            if size.value < 0.0 {
                times += 1.0;
            }
            if far == Some(i) {
                times += size.value.signum();
            }
            let times = times * axis.get(k)?;
            if times == 0.0 {
                continue;
            }
            tied |= size.formula.is_some();
            value += times * size.value;
            text = format!("{text} + ({times}) * {}", size.text());
        }
        Some(Level { text, value, tied })
    }

    /// The formula of coordinate `k` of an end of a cylinder, `top` or bottom.
    fn end(&self, table: &Table<'_>, k: usize, top: bool) -> Option<Level> {
        let base = self.length(table, &format!("/base/{k}"))?;
        let height = self.length(table, "/height")?;
        let axis = match self.evaluated.get("axis") {
            None => [0.0, 0.0, 1.0],
            axis => primitives::point(axis).and_then(primitives::unit)?,
        };
        // As `primitives::face` picks the end.
        if (height.value > 0.0) != top {
            return Some(Level {
                text: base.text(),
                value: base.value,
                tied: base.formula.is_some(),
            });
        }
        let along = *axis.get(k)?;
        let tied = base.formula.is_some() || (along != 0.0 && height.formula.is_some());
        let value = base.value + along * height.value;
        let text = format!("{} + ({along}) * {}", base.text(), height.text());
        Some(Level { text, value, tied })
    }
}

/// Where a face of a step lies along one coordinate, as a formula.
struct Level {
    text: String,
    value: f64,
    tied: bool,
}

/// A box or cylinder, which the macro builds as a sketch and an extrude.
fn primitive(table: &Table<'_>, ready: &mut [Value], saved: &Value) {
    let Some(solid) = Solid::of(saved, table.parameters) else {
        return;
    };
    let Some(extrude) = id_of(saved).and_then(|id| position(ready, id)) else {
        return;
    };
    let Some(sketch) = ready
        .get(extrude)
        .and_then(|row| row.get("sketch")?.as_u64())
        .and_then(|id| position(ready, id))
    else {
        return;
    };
    let boxed = kind_of(saved) == "box";
    for input in &solid.inputs {
        if let Some(Err(why)) = table.field(saved, input) {
            if table.follows(saved, &input.pointer) {
                let note = stays(input.pointer.trim_start_matches('/'), &why);
                if let Some(row) = ready.get_mut(extrude) {
                    left(row, note);
                }
            }
        }
    }
    if !boxed && (0..3).any(|k| table.follows(saved, &format!("/axis/{k}"))) {
        if let Some(row) = ready.get_mut(extrude) {
            left(row, stays("axis", NOT_TIED));
        }
    }
    if let Some(height) = solid
        .length(table, "/height")
        .and_then(|height| height.formula)
    {
        if let Some(row) = ready.get_mut(extrude) {
            tie(row, "extent/distance", height);
        }
    }
    let Some(row) = ready.get_mut(sketch) else {
        return;
    };
    let sizes: Vec<Option<String>> = if boxed {
        ["/length", "/width"]
            .iter()
            .map(|size| solid.length(table, size).and_then(|size| size.formula))
            .collect()
    } else {
        vec![solid
            .length(table, "/radius")
            .and_then(|radius| radius.formula)
            .map(|radius| format!("({radius} * 2)"))]
    };
    let dimensions = row
        .pointer_mut("/sketch/constraints")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter(|c| matches!(kind_of(c), "length" | "diameter"));
    for (constraint, formula) in dimensions.zip(sizes) {
        if let (Some(formula), Some(fields)) = (formula, constraint.as_object_mut()) {
            fields.insert("bind".to_owned(), Value::String(formula));
        }
    }
    for k in 0..3 {
        let origin = if boxed {
            solid
                .corner(table, k, None)
                .filter(|corner| corner.tied)
                .map(|corner| corner.text)
        } else {
            solid
                .length(table, &format!("/base/{k}"))
                .and_then(|base| base.formula)
        };
        if let Some(formula) = origin {
            tie(row, &format!("plane/{k}"), formula);
        }
    }
}

/// The offsets a saved plane is made of: each distance's saved row and pointer, and -1 for one
/// that a flipped plane below it turns the other way.
fn offsets<'a>(written: &'a [Value], row: &'a Value) -> Vec<(&'a Value, String, f64)> {
    let mut found: Vec<(&Value, String, f64)> = Vec::new();
    let (mut row, mut pointer) = (row, "/plane".to_owned());
    for _ in 0..MAX_PLANES {
        let Some(plane) = row.pointer(&pointer) else {
            break;
        };
        match plane.get("type").and_then(Value::as_str) {
            Some("offset") => {
                found.push((row, format!("{pointer}/distance"), 1.0));
                pointer.push_str("/base");
            }
            Some("flipped") => {
                for (_, _, sign) in &mut found {
                    *sign = -*sign;
                }
                pointer.push_str("/base");
            }
            Some("construction") => {
                let Some(next) = plane
                    .get("feature")
                    .and_then(Value::as_u64)
                    .and_then(|id| position(written, id))
                    .and_then(|place| written.get(place))
                else {
                    break;
                };
                row = next;
                pointer = "/plane".to_owned();
            }
            _ => break,
        }
    }
    found
}

/// A sketch: its dimensions by their parameters, and its plane's offsets.
fn sketch(table: &Table<'_>, ready: &mut [Value], written: &[Value], saved: &Value) {
    let Some(row) = id_of(saved)
        .and_then(|id| position(ready, id))
        .and_then(|place| ready.get_mut(place))
    else {
        return;
    };
    let mut kept = Vec::new();
    let constraints = row
        .pointer_mut("/sketch/constraints")
        .and_then(Value::as_array_mut);
    for constraint in constraints.into_iter().flatten() {
        if constraint.get("driven").and_then(Value::as_bool) == Some(true)
            || constraint.get("value").is_none()
        {
            continue;
        }
        let Some(name) = constraint.get("param").and_then(Value::as_str) else {
            continue;
        };
        if let Some(formula) = table.cell(name) {
            if let Some(fields) = constraint.as_object_mut() {
                fields.insert("bind".to_owned(), Value::String(formula));
            }
        } else if let Some(parameter) = table
            .places
            .get(name)
            .and_then(|place| table.parameters.get(*place))
        {
            if table.names_one(&parameter.expression) {
                kept.push(format!("its dimension {name} stays a number"));
            }
        }
    }
    for note in kept {
        left(row, note);
    }
    offset_plane(table, row, written, saved);
    face_offset(table, row, written, saved);
}

/// The offsets of a saved plane that follow parameters, each as its formula, its value in
/// millimeters, and its sign. One that follows and cannot is named on `row`.
fn offset_terms(
    table: &Table<'_>,
    row: &mut Value,
    written: &[Value],
    saved: &Value,
) -> Vec<(String, f64, f64)> {
    let mut terms = Vec::new();
    for (owner, pointer, sign) in offsets(written, saved) {
        let Some(input) = row_inputs(owner)
            .into_iter()
            .find(|input| input.pointer == pointer)
        else {
            continue;
        };
        let value = evaluated_rows(std::slice::from_ref(owner), table.parameters)
            .ok()
            .and_then(|rows| {
                rows.first()?
                    .pointer(&pointer)
                    .and_then(crate::saved::millimeters)
            });
        match (table.field(owner, &input), value) {
            (Some(Ok(formula)), Some(value)) => terms.push((formula, value, sign)),
            (Some(Err(why)), _) if table.follows(owner, &pointer) => {
                left(row, stays("plane offset", &why));
            }
            _ => {}
        }
    }
    terms
}

/// How far a sketch on a face stands off that face, by its parameters. The sketch is tied to the
/// face by `places.py`, which takes this formula into what it sets, so the sketch plane itself is
/// not bound here.
fn face_offset(table: &Table<'_>, row: &mut Value, written: &[Value], saved: &Value) {
    let Some(follow) = saved.get(FOLLOW) else {
        return;
    };
    let (Some(from), Some(offset)) = (
        follow.get("from"),
        follow.get("offset").and_then(Value::as_f64),
    ) else {
        return;
    };
    let mut original = saved.clone();
    if let Some(fields) = original.as_object_mut() {
        fields.insert("plane".to_owned(), from.clone());
    }
    let terms = offset_terms(table, row, written, &original);
    if terms.is_empty() {
        return;
    }
    let rest = terms
        .iter()
        .fold(offset, |rest, (_, value, sign)| rest - sign * value);
    let formula = terms
        .iter()
        .fold(format!("({rest} mm)"), |text, (formula, _, sign)| {
            format!("{text} + ({sign}) * {formula}")
        });
    if let Some(follow) = row.get_mut(FOLLOW).and_then(Value::as_object_mut) {
        follow.insert("bind".to_owned(), Value::String(formula));
    }
}

/// The plane of a sketch, a mirror, or a split, offset by its parameters.
fn offset_plane(table: &Table<'_>, row: &mut Value, written: &[Value], saved: &Value) {
    let Some(frame) = row.get("plane").and_then(|plane| Frame::of(plane).ok()) else {
        return;
    };
    let terms = offset_terms(table, row, written, saved);
    if terms.is_empty() {
        return;
    }
    let normal = frame.normal();
    for (k, (origin, along)) in frame.origin.into_iter().zip(normal).enumerate() {
        if along == 0.0 {
            continue;
        }
        let rest = terms
            .iter()
            .fold(origin, |rest, (_, value, sign)| rest - along * sign * value);
        let formula = terms
            .iter()
            .fold(format!("({rest} mm)"), |text, (formula, _, sign)| {
                format!("{text} + ({}) * {formula}", along * sign)
            });
        tie(row, &format!("plane/{k}"), formula);
    }
}

/// The row of the prepared step that the saved step became.
fn prepared_row<'a>(ready: &'a mut [Value], saved: &Value) -> Option<&'a mut Value> {
    let place = position(ready, id_of(saved)?)?;
    ready.get_mut(place)
}

/// A move of bodies: its whole placement, as the macro makes it from the distances, the angle,
/// the axis, and the center.
fn motion(table: &Table<'_>, ready: &mut [Value], saved: &Value) {
    let Some(row) = prepared_row(ready, saved) else {
        return;
    };
    let inputs = row_inputs(saved);
    let mut tied = false;
    let mut follow = |pointer: &str, row: &mut Value| -> Option<String> {
        let input = inputs.iter().find(|input| input.pointer == pointer)?;
        match table.field(saved, input)? {
            Ok(formula) => {
                tied = true;
                Some(formula)
            }
            Err(why) => {
                if table.follows(saved, pointer) {
                    left(row, stays(pointer.trim_start_matches('/'), &why));
                }
                None
            }
        }
    };
    let by: Vec<Option<String>> = (0..3)
        .map(|k| follow(&format!("/translate/{k}"), &mut *row))
        .collect();
    let angle = follow("/angle", &mut *row);
    if !tied {
        return;
    }
    let number = |value: &Value| {
        let text = value.as_str();
        text.and_then(|text| text.split_whitespace().next()?.parse::<f64>().ok())
            .or_else(|| value.as_f64())
    };
    let by: Vec<String> = by
        .into_iter()
        .enumerate()
        .map(|(k, formula)| {
            formula.unwrap_or_else(|| {
                let value = row.pointer(&format!("/translate/{k}")).and_then(number);
                format!("({} mm)", value.unwrap_or(0.0))
            })
        })
        .collect();
    let angle = angle.unwrap_or_else(|| {
        let value = row.get("angle").and_then(number);
        format!("({} deg)", value.unwrap_or(0.0))
    });
    let axis = primitives::point(row.get("rotate_axis")).unwrap_or([0.0, 0.0, 1.0]);
    let center = primitives::point(row.get("origin")).unwrap_or([0.0; 3]);
    let [x, y, z] = axis;
    let [u, v, w] = center;
    let formula = format!(
        "placement(vector({}); rotation(vector({x}; {y}; {z}); {angle}); \
         vector({u} mm; {v} mm; {w} mm))",
        by.join("; ")
    );
    tie(row, "motion", formula);
}

/// The formula of coordinate `k` of the face `face` that the saved step `seed` makes, at
/// `level`. `None` when nothing in it is tied, or it cannot be written.
fn face_level(
    table: &Table<'_>,
    ready: &[Value],
    seed: &Value,
    face: &str,
    k: usize,
    level: f64,
) -> Option<String> {
    let level_of = |found: Level| found.tied.then_some((found.text, found.value));
    let (formula, value) = match kind_of(seed) {
        "box" => {
            let solid = Solid::of(seed, table.parameters)?;
            let mut letters = face.chars();
            let far = letters.next()? == '+';
            let axis = "xyz".find(letters.next()?)?;
            level_of(solid.corner(table, k, far.then_some(axis))?)?
        }
        "cylinder" => level_of(Solid::of(seed, table.parameters)?.end(table, k, face == "top")?)?,
        "extrude" => {
            let extrude = ready.get(position(ready, id_of(seed)?)?)?;
            let sketch = ready.get(position(ready, extrude.get("sketch")?.as_u64()?)?)?;
            // Its sketch moves with a face of the model, which no formula here says.
            if sketch.get(FOLLOW).is_some() {
                return None;
            }
            let frame = Frame::of(sketch.get("plane")?).ok()?;
            let origin = *frame.origin.get(k)?;
            let plane = sketch
                .get("bind")
                .and_then(|bind| bind.get(format!("plane/{k}")))
                .and_then(Value::as_str);
            let along = *frame.normal().get(k)?;
            let distance = extrude
                .pointer("/extent/distance")
                .and_then(crate::saved::millimeters)?;
            let tied = extrude
                .get("bind")
                .and_then(|bind| bind.get("extent/distance"))
                .and_then(Value::as_str);
            let symmetric =
                extrude.pointer("/extent/direction").and_then(Value::as_str) == Some("symmetric");
            let times: &[f64] = match (face, symmetric) {
                ("top", true) => &[0.5, -0.5],
                ("top", false) => &[1.0, -1.0],
                ("bottom", true) => &[-0.5, 0.5],
                ("bottom", false) => &[0.0],
                _ => return None,
            };
            let times = times
                .iter()
                .map(|times| times * along)
                .find(|times| (origin + times * distance - level).abs() <= ON_FACE)?;
            if plane.is_none() && (times == 0.0 || tied.is_none()) {
                return None;
            }
            let mut text = plane.map_or_else(|| format!("({origin} mm)"), str::to_owned);
            if times != 0.0 {
                let distance =
                    tied.map_or_else(|| format!("({distance} mm)"), |tied| format!("abs({tied})"));
                text = format!("{text} + ({times}) * {distance}");
            }
            (text, level)
        }
        _ => return None,
    };
    ((value - level).abs() <= ON_FACE).then_some(formula)
}

/// Whether the step `seed` was drawn in a sketch that follows a face of the model.
fn on_a_face(ready: &[Value], seed: &Value) -> bool {
    id_of(seed)
        .and_then(|id| ready.get(position(ready, id)?))
        .and_then(|row| row.get("sketch")?.as_u64())
        .and_then(|id| ready.get(position(ready, id)?))
        .is_some_and(|sketch| sketch.get(FOLLOW).is_some())
}

/// The coordinate axis that the unit direction `way` runs along, and which way.
fn aligned(way: Vector) -> Option<(usize, f64)> {
    way.into_iter()
        .enumerate()
        .find(|(_, along)| along.abs() > 1.0 - 1e-9)
        .map(|(k, along)| (k, along.signum()))
}

/// The step, and the face of it, that the saved row's first face name says.
fn named_face<'a>(before: &'a [Value], saved: &'a Value) -> Option<(&'a Value, &'a str)> {
    let (id, face) = saved
        .pointer("/face_names/0")?
        .as_str()?
        .strip_prefix('F')?
        .split_once(':')?;
    let seed = before.get(position(before, id.parse().ok()?)?)?;
    Some((seed, face))
}

fn sketch_of<'a>(before: &'a [Value], step: &Value) -> Option<&'a Value> {
    before.get(position(before, step.get("sketch")?.as_u64()?)?)
}

/// Whether a dimension of the sketch `sketch` follows a parameter.
fn dimensions_follow(table: &Table<'_>, sketch: &Value) -> bool {
    sketch
        .pointer("/sketch/constraints")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|constraint| constraint.get("driven").and_then(Value::as_bool) != Some(true))
        .filter_map(|constraint| constraint.get("param")?.as_str())
        .filter_map(|name| table.parameters.get(*table.places.get(name)?))
        .any(|parameter| table.names_one(&parameter.expression))
}

/// The settings of the step `step`, and of the sketch it is drawn in, that follow parameters.
fn following<'a>(
    table: &Table<'_>,
    before: &'a [Value],
    step: &'a Value,
) -> Vec<(&'a Value, RowInput)> {
    [Some(step), sketch_of(before, step)]
        .into_iter()
        .flatten()
        .flat_map(|row| row_inputs(row).into_iter().map(move |input| (row, input)))
        .filter(|(row, input)| table.follows(row, &input.pointer))
        .collect()
}

/// Whether anything about the step `step` changes with a parameter.
fn follows_any(table: &Table<'_>, before: &[Value], step: &Value) -> bool {
    !following(table, before, step).is_empty()
        || dimensions_follow(table, step)
        || sketch_of(before, step).is_some_and(|sketch| dimensions_follow(table, sketch))
}

/// Whether a setting of the step `step` follows a parameter in a way no formula says.
fn broken(table: &Table<'_>, before: &[Value], step: &Value) -> bool {
    following(table, before, step)
        .iter()
        .any(|(row, input)| matches!(table.field(row, input), Some(Err(_))))
}

/// The two faces of the step `seed` that face along the coordinate `k`, when the macro has
/// formulas for them.
fn faces_along(table: &Table<'_>, ready: &[Value], seed: &Value, k: usize) -> Option<[Level; 2]> {
    match kind_of(seed) {
        "box" => {
            let solid = Solid::of(seed, table.parameters)?;
            let axes = primitives::axes(solid.evaluated.get("turn")).ok()?;
            let along = axes
                .iter()
                .position(|axis| axis.get(k).is_some_and(|part| part.abs() > 1.0 - 1e-9))?;
            Some([
                solid.corner(table, k, None)?,
                solid.corner(table, k, Some(along))?,
            ])
        }
        "cylinder" => {
            let solid = Solid::of(seed, table.parameters)?;
            Some([solid.end(table, k, false)?, solid.end(table, k, true)?])
        }
        "extrude" => {
            let extrude = ready.get(position(ready, id_of(seed)?)?)?;
            let sketch = ready.get(position(ready, extrude.get("sketch")?.as_u64()?)?)?;
            let extent = extrude.get("extent")?;
            let other = ["distance2", "through_all", "to", "start_offset"];
            if sketch.get(FOLLOW).is_some() || other.iter().any(|key| extent.get(key).is_some()) {
                return None;
            }
            let frame = Frame::of(sketch.get("plane")?).ok()?;
            let origin = *frame.origin.get(k)?;
            let along = *frame.normal().get(k)?;
            let plane = sketch
                .get("bind")
                .and_then(|bind| bind.get(format!("plane/{k}")))
                .and_then(Value::as_str);
            let distance = extent.get("distance").and_then(crate::saved::millimeters)?;
            let tied = extrude
                .get("bind")
                .and_then(|bind| bind.get("extent/distance"))
                .and_then(Value::as_str);
            let length =
                tied.map_or_else(|| format!("({distance} mm)"), |tied| format!("abs({tied})"));
            let base = plane.map_or_else(|| format!("({origin} mm)"), str::to_owned);
            let times = match extent.get("direction").and_then(Value::as_str) {
                Some("symmetric") => [-0.5, 0.5],
                Some("negative") => [0.0, -1.0],
                _ => [0.0, 1.0],
            };
            Some(times.map(|times| {
                let times = times * along;
                let moves = times != 0.0;
                Level {
                    text: if moves {
                        format!("{base} + ({times}) * {length}")
                    } else {
                        base.clone()
                    },
                    value: origin + times * distance,
                    tied: plane.is_some() || (moves && tied.is_some()),
                }
            }))
        }
        _ => None,
    }
}

/// Where a hole placed by position starts: the sketch point it became follows the face it is
/// on along the hole, and its own position across it.
fn hole_start(table: &Table<'_>, ready: &mut [Value], before: &[Value], saved: &Value) {
    let Some(hole) = id_of(saved).and_then(|id| position(ready, id)) else {
        return;
    };
    let Some((sketch, into)) = ready.get(hole).and_then(|row| {
        let sketch = row.pointer("/points/sketch")?.as_u64()?;
        let into: Vector = primitives::point(row.get("direction"))?;
        Some((position(ready, sketch)?, into))
    }) else {
        return;
    };
    let Some(origin) = ready
        .get(sketch)
        .and_then(|row| Frame::of(row.get("plane")?).ok())
        .map(|frame| frame.origin)
    else {
        return;
    };
    let from_position = saved.get("from_position").and_then(Value::as_bool) == Some(true);
    let moved = before.iter().any(|row| follows_any(table, before, row));
    let way = aligned(into);
    let mut found: Vec<(usize, String)> = Vec::new();
    let mut lost: Option<String> = None;
    // A tilted hole takes nothing: its start is not one coordinate of a face.
    if way.is_none() && (moved || (0..3).any(|k| table.follows(saved, &format!("/at/{k}")))) {
        lost = Some(NOT_TIED.to_owned());
    }
    for (k, at) in origin.into_iter().enumerate() {
        let Some((axis, _)) = way else {
            continue;
        };
        if k == axis && !from_position {
            // The face the hole enters, when the design names it.
            let Some((seed, face)) = named_face(before, saved) else {
                if moved {
                    lost = Some(NOT_TIED.to_owned());
                }
                continue;
            };
            match face_level(table, ready, seed, face, k, at) {
                Some(formula) => found.push((k, formula)),
                // A face that moves with a parameter, and no formula to move with it.
                None => {
                    let shown = faces_along(table, ready, seed, k).is_some_and(|faces| {
                        faces.iter().any(|face| (face.value - at).abs() <= ON_FACE)
                    });
                    let moves = if shown {
                        broken(table, before, seed)
                    } else {
                        follows_any(table, before, seed)
                    };
                    if moves || on_a_face(ready, seed) {
                        lost = Some(NOT_TIED.to_owned());
                    }
                }
            }
            continue;
        }
        let pointer = format!("/at/{k}");
        if !table.follows(saved, &pointer) {
            continue;
        }
        let field = row_inputs(saved)
            .into_iter()
            .find(|input| input.pointer == pointer)
            .and_then(|input| table.field(saved, &input));
        match field {
            Some(Ok(formula)) => found.push((k, formula)),
            Some(Err(why)) => lost = Some(why),
            None => lost = Some(NOT_TIED.to_owned()),
        }
    }
    if let Some(row) = ready.get_mut(sketch) {
        for (k, formula) in found {
            tie(row, &format!("plane/{k}"), formula);
        }
    }
    if let (Some(why), Some(row)) = (lost, ready.get_mut(hole)) {
        left(row, stays("start", &why));
    }
}

/// Where a thread stands: what `threads.py` moves it by. Across its axis, `thread/at/k`; along
/// it, the two ends of the threaded face, `thread/end/0` and `thread/end/1`.
type Stand = Vec<(String, String)>;

/// The stand of a tapped hole's thread: that of the hole drilled for it. `None` when the hole
/// cannot follow and the thread cannot either.
fn drilled_stand(
    table: &Table<'_>,
    ready: &[Value],
    before: &[Value],
    saved: &Value,
    drill: u64,
) -> Option<Stand> {
    let hole = ready.get(position(ready, drill)?)?;
    let sketch = ready.get(position(ready, hole.pointer("/points/sketch")?.as_u64()?)?)?;
    let noted = |row: &Value, field: &str| {
        row.get("unfollowed")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|note| note.starts_with(&format!("its {field} stays")))
    };
    if noted(hole, "start") {
        return None;
    }
    let (axis, sign) = aligned(primitives::point(hole.get("direction"))?)?;
    let origin = Frame::of(sketch.get("plane")?).ok()?.origin;
    let tied = |row: &Value, key: &str| {
        row.get("bind")
            .and_then(|bind| bind.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let mut stand = Vec::new();
    for (k, at) in origin.into_iter().enumerate() {
        let formula = tied(sketch, &format!("plane/{k}"));
        if k != axis {
            stand.extend(formula.map(|formula| (format!("thread/at/{k}"), formula)));
            continue;
        }
        let mouth = formula.unwrap_or_else(|| format!("({at} mm)"));
        let far = if hole.get("to").is_some() {
            return None;
        } else if let Some(depth) = hole.get("depth").and_then(crate::saved::millimeters) {
            if table.follows(saved, "/depth") && tied(hole, "depth").is_none() {
                return None;
            }
            let depth = tied(hole, "depth").unwrap_or_else(|| format!("({depth} mm)"));
            format!("{mouth} + ({sign}) * {depth}")
        } else {
            // Through all: out of the face across from the one it enters.
            let (seed, _) = named_face(before, saved)?;
            if broken(table, before, seed) || on_a_face(ready, seed) {
                return None;
            }
            faces_along(table, ready, seed, k)?
                .into_iter()
                .find(|face| (face.value - at) * sign > ON_FACE)?
                .text
        };
        stand.push(("thread/end/0".to_owned(), mouth));
        stand.push(("thread/end/1".to_owned(), far));
    }
    Some(stand)
}

/// The stand of a thread on a shaft: that of the step that made its face.
fn face_stand(
    table: &Table<'_>,
    ready: &[Value],
    before: &[Value],
    saved: &Value,
) -> Option<Stand> {
    let (seed, face) = named_face(before, saved)?;
    if broken(table, before, seed) || on_a_face(ready, seed) {
        return None;
    }
    let mut stand = Vec::new();
    let axis = match kind_of(seed) {
        "cylinder" if face == "side" => {
            let solid = Solid::of(seed, table.parameters)?;
            let up = match solid.evaluated.get("axis") {
                None => [0.0, 0.0, 1.0],
                up => primitives::point(up).and_then(primitives::unit)?,
            };
            let (axis, _) = aligned(up)?;
            for k in (0..3).filter(|k| *k != axis) {
                if let Some(formula) = solid
                    .length(table, &format!("/base/{k}"))
                    .and_then(|base| base.formula)
                {
                    stand.push((format!("thread/at/{k}"), formula));
                }
            }
            axis
        }
        "extrude" if face.starts_with("side:") => {
            // Where its circle moves in the sketch is not said by any formula.
            if sketch_of(before, seed).is_some_and(|sketch| dimensions_follow(table, sketch)) {
                return None;
            }
            let extrude = ready.get(position(ready, id_of(seed)?)?)?;
            let sketch = ready.get(position(ready, extrude.get("sketch")?.as_u64()?)?)?;
            aligned(Frame::of(sketch.get("plane")?).ok()?.normal())?.0
        }
        _ => return None,
    };
    let [first, second] = faces_along(table, ready, seed, axis)?;
    stand.push(("thread/end/0".to_owned(), first.text));
    stand.push(("thread/end/1".to_owned(), second.text));
    Some(stand)
}

/// A modeled thread: its length, offset, and clearance, and where it stands. `drill` is the
/// row that drills a tapped hole for it.
fn thread(
    table: &Table<'_>,
    ready: &mut [Value],
    before: &[Value],
    saved: &Value,
    drill: Option<u64>,
) {
    let Some(place) = id_of(saved).and_then(|id| position(ready, id)) else {
        return;
    };
    let settings: &[(&str, &str)] = if drill.is_some() {
        &[("thread_depth", "thread/length")]
    } else {
        &[
            ("length", "thread/length"),
            ("offset", "thread/offset"),
            ("clearance", "thread/clearance"),
        ]
    };
    let mut ties: Vec<(String, String)> = Vec::new();
    let mut notes = Vec::new();
    for input in row_inputs(saved) {
        let field = input.pointer.trim_start_matches('/');
        let follows = table.follows(saved, &input.pointer);
        match settings.iter().find(|(name, _)| *name == field) {
            Some((_, key)) => match table.field(saved, &input) {
                Some(Ok(formula)) => ties.push(((*key).to_owned(), formula)),
                Some(Err(why)) if follows => {
                    let name = if drill.is_some() { "length" } else { field };
                    notes.push(stays(name, &why));
                }
                _ => {}
            },
            // A tapped hole's other settings are its drilled hole's.
            None if drill.is_none() && follows => notes.push(stays(field, NOT_TIED)),
            None => {}
        }
    }
    let stand = match drill {
        Some(drill) => drilled_stand(table, ready, before, saved, drill),
        None => face_stand(table, ready, before, saved),
    };
    let moved = before.iter().any(|row| follows_any(table, before, row))
        || (drill.is_some() && (0..3).any(|k| table.follows(saved, &format!("/at/{k}")))
            || table.follows(saved, "/depth"));
    match stand {
        Some(stand) => {
            if !ties.is_empty() || stand.iter().any(|(_, formula)| formula.contains('$')) {
                ties.extend(stand);
            }
        }
        None if moved => notes.push(stays("start", NOT_TIED)),
        None => {}
    }
    // SolidCraft sets the face to the thread's size again after a change; the macro does not.
    if drill.is_none()
        && named_face(before, saved).is_some_and(|(seed, _)| {
            table.follows(seed, "/radius") || table.follows(seed, "/diameter")
        })
    {
        notes.push("its face's size stays a number for the thread".to_owned());
    }
    // The macro keeps the kind of end the thread was made with.
    if ties.iter().any(|(key, _)| key == "thread/length") {
        notes.push(
            "its length follows its parameter only up to the end of its face; for a longer \
             thread, convert the design again"
                .to_owned(),
        );
    }
    let Some(row) = ready.get_mut(place) else {
        return;
    };
    for (key, formula) in ties {
        tie(row, &key, formula);
    }
    for note in notes {
        left(row, note);
    }
}

/// Adds to the prepared rows `ready` what follows a parameter. `written` are the rows as saved.
pub(crate) fn bind(ready: &mut [Value], written: &[Value], parameters: &[SavedParameter]) {
    // The row that drills each tapped hole's thread, by the saved hole's id.
    let mut drills = HashMap::new();
    // The saved plane of a sketch on a face is only read here, and stays out of the macro.
    for row in ready.iter_mut() {
        let id = id_of(row);
        if let Some(drill) = row
            .as_object_mut()
            .and_then(|fields| fields.remove(threads::DRILL)?.as_u64())
        {
            drills.extend(id.map(|id| (id, drill)));
        }
        if let Some(follow) = row.get_mut(FOLLOW).and_then(Value::as_object_mut) {
            follow.remove("from");
        }
    }
    if parameters.is_empty() {
        return;
    }
    let table = Table::new(parameters);
    for (place, saved) in written.iter().enumerate() {
        let before = written.get(..place).unwrap_or_default();
        match kind_of(saved) {
            "box" | "cylinder" => primitive(&table, ready, saved),
            "sketch" => sketch(&table, ready, written, saved),
            "construction_plane" | "combine" | "remove" => {}
            "move" => motion(&table, ready, saved),
            "mirror" | "split" => {
                if let Some(row) = prepared_row(ready, saved) {
                    offset_plane(&table, row, written, saved);
                }
            }
            "thread" => thread(&table, ready, before, saved, None),
            "hole" if saved.get("points").is_none() => {
                let drill = id_of(saved).and_then(|id| drills.get(&id).copied());
                // A tapped hole's own settings are those of the row drilled for its thread.
                let mut own = saved.clone();
                if let (Some(drill), Some(fields)) = (drill, own.as_object_mut()) {
                    fields.insert("id".to_owned(), drill.into());
                }
                plain(&table, ready, &own);
                hole_start(&table, ready, before, &own);
                if let Some(drill) = drill {
                    thread(&table, ready, before, saved, Some(drill));
                }
            }
            _ => plain(&table, ready, saved),
        }
    }
}

/// Whether any of the prepared rows has something to bind.
pub(crate) fn used_by(rows: &[Value]) -> bool {
    rows.iter().any(|row| {
        row.get("bind").is_some()
            || row
                .pointer("/sketch/constraints")
                .and_then(Value::as_array)
                .is_some_and(|all| all.iter().any(|c| c.get("bind").is_some()))
    })
}

/// What the report says about the settings of `rows` that do not follow their parameters.
pub(crate) fn unfollowed(rows: &[Value]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for row in rows {
        let name = row.get("name").and_then(Value::as_str).unwrap_or("feature");
        let notes = row.get("unfollowed").and_then(Value::as_array);
        for note in notes.into_iter().flatten().filter_map(Value::as_str) {
            found.push((name.to_owned(), note.to_owned()));
        }
    }
    found
}

/// The rows of the spreadsheet, and what the report says about the parameters kept as numbers.
pub(crate) fn sheet(parameters: &[SavedParameter]) -> (Value, Vec<String>) {
    let table = Table::new(parameters);
    let mut notes = Vec::new();
    let rows = parameters
        .iter()
        .zip(&table.cells)
        .map(|(p, cell)| {
            if let Err(why) = cell {
                if table.names_one(&p.expression) {
                    notes.push(format!(
                        "parameter {:?} stays a number in FreeCAD: {why}",
                        p.name
                    ));
                }
            }
            let literal = p
                .value
                .zip(dims_of(&p.unit).ok())
                .map(|(value, dims)| match dims {
                    NONE => format!("{value}"),
                    LENGTH => format!("{value} mm"),
                    ANGLE => format!("{value} deg"),
                    [length, _] => format!("{value} mm^{length}"),
                });
            json!({"name": p.name, "expression": p.expression, "comment": p.comment,
                "value": p.value, "formula": cell.as_ref().ok(), "literal": literal})
        })
        .collect();
    (Value::Array(rows), notes)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn parameter(name: &str, expression: &str, value: f64) -> SavedParameter {
        SavedParameter {
            name: name.to_owned(),
            expression: expression.to_owned(),
            unit: "mm".to_owned(),
            value: Some(value),
            model: false,
            comment: String::new(),
        }
    }

    #[test]
    fn a_parameter_that_names_another_keeps_its_formula() {
        let parameters = [
            parameter("L", "40 mm", 40.0),
            parameter("W", "L / 2 - 5", 15.0),
        ];
        let (rows, notes) = sheet(&parameters);
        assert_eq!(rows[1]["formula"], "(($0$ / 2) - (5 mm))");
        assert!(notes.is_empty());
    }

    #[test]
    fn a_box_follows_its_sizes_and_stays_centered() {
        let written = [
            json!({"id": 1, "type": "box", "name": "A", "corner": [0, 0, 5],
            "centred": true, "length": "L", "width": "30", "height": "10"}),
        ];
        let mut ready = vec![
            json!({"id": 2, "type": "sketch", "sketch": {"constraints": [
                {"type": "length", "value": 40.0}, {"type": "length", "value": 30.0}]}}),
            json!({"id": 1, "type": "extrude", "sketch": 2,
                "extent": {"distance": "10 mm"}}),
        ];
        bind(&mut ready, &written, &[parameter("L", "40 mm", 40.0)]);
        assert_eq!(ready[0]["sketch"]["constraints"][0]["bind"], "$0$");
        assert_eq!(ready[0]["bind"]["plane/0"], "(0 mm) + (-0.5) * $0$");
        assert!(ready[0]["bind"].get("plane/1").is_none());
    }

    #[test]
    fn a_distance_per_side_is_doubled_and_an_untied_setting_is_named() {
        let written = [json!({"id": 1, "type": "extrude", "name": "E", "extent":
            {"direction": "symmetric", "distance": "L", "start_offset": "L / 4"}})];
        let mut ready = vec![json!({"id": 1, "type": "extrude", "name": "E",
            "extent": {"distance": "80 mm", "start_offset": "10 mm"}})];
        bind(&mut ready, &written, &[parameter("L", "40 mm", 40.0)]);
        assert_eq!(ready[0]["bind"]["extent/distance"], "($0$ * 2)");
        let notes = unfollowed(&ready);
        assert!(notes[0].1.contains("start offset"), "{}", notes[0].1);
    }

    #[test]
    fn a_move_follows_as_one_placement_and_a_split_follows_its_plane() {
        let written = [
            json!({"id": 1, "type": "move", "name": "M", "translate": ["X", "0", "0"],
                "angle": "30"}),
            json!({"id": 2, "type": "split", "name": "S", "plane": {"type": "offset",
                "base": {"type": "origin", "name": "YZ"}, "distance": "X"}}),
        ];
        let mut ready = vec![
            json!({"id": 1, "type": "move", "translate": ["40 mm", "0 mm", "0 mm"],
                "angle": "30 deg"}),
            json!({"id": 2, "type": "split", "plane": {"type": "custom", "plane":
                {"origin": [40.0, 0.0, 0.0], "x_dir": [0.0, 1.0, 0.0],
                "y_dir": [0.0, 0.0, 1.0]}}}),
        ];
        bind(&mut ready, &written, &[parameter("X", "40 mm", 40.0)]);
        assert_eq!(
            ready[0]["bind"]["motion"],
            "placement(vector($0$; (0 mm); (0 mm)); rotation(vector(0; 0; 1); (30 deg)); \
             vector(0 mm; 0 mm; 0 mm))"
        );
        assert_eq!(ready[1]["bind"]["plane/0"], "(0 mm) + (1) * $0$");
    }

    /// A plate `T` thick with a tapped hole down from its top, as saved and as prepared: the
    /// drilled hole has its own id, and the thread keeps the saved one.
    fn tapped(extra: &Value) -> ([Value; 2], Vec<Value>) {
        let mut hole = json!({"id": 2, "name": "Tap", "type": "hole", "diameter": "5",
            "thread": "M6", "modeled": true, "direction": [0, 0, -1], "at": ["10", "15", "T"],
            "face_names": ["F1:+z"], "hole": {"type": "simple"}});
        let mut drill = json!({"id": 3, "name": "Tap drill", "type": "hole",
            "diameter": "4.9 mm", "direction": [0.0, 0.0, -1.0], "hole": {"type": "simple"},
            "points": {"sketch": 4, "ids": ["p1"]}});
        for (key, value) in extra.as_object().unwrap() {
            hole[key.as_str()] = value.clone();
            if key == "depth" {
                drill["depth"] = json!("7 mm");
            }
        }
        let written = [
            json!({"id": 1, "type": "box", "name": "Plate", "corner": [0, 0, 0],
                "length": "40", "width": "30", "height": "T"}),
            hole,
        ];
        let ready = vec![
            json!({"id": 4, "type": "sketch", "name": "Tap drill sketch",
                "plane": {"type": "custom", "plane": {"origin": [10.0, 15.0, 10.0],
                    "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]}},
                "sketch": {"points": [{"id": "p1", "pos": [0.0, 0.0]}], "constraints": []}}),
            drill,
            json!({"id": 2, "type": "thread", "name": "Tap", "drill": 3}),
        ];
        (written, ready)
    }

    #[test]
    fn a_tapped_hole_and_its_thread_follow_together() {
        let parameters = [parameter("T", "10 mm", 10.0), parameter("D", "7 mm", 7.0)];
        let (written, mut ready) = tapped(&json!({"depth": "D", "thread_depth": "D"}));
        bind(&mut ready, &written, &parameters);
        assert_eq!(ready[0]["bind"]["plane/2"], "(0 mm) + (1) * $0$");
        assert_eq!(ready[1]["bind"]["depth"], "$1$");
        assert!(ready[1]["bind"].get("diameter").is_none());
        assert_eq!(ready[2]["bind"]["thread/length"], "$1$");
        assert_eq!(ready[2]["bind"]["thread/end/0"], "(0 mm) + (1) * $0$");
        assert_eq!(
            ready[2]["bind"]["thread/end/1"],
            "(0 mm) + (1) * $0$ + (-1) * $1$"
        );
        assert!(ready[2].get("drill").is_none());
        // Everything follows, and the report says how far the length does.
        let notes = unfollowed(&ready);
        assert!(
            matches!(&notes[..], [(step, note)] if step == "Tap" && note.contains("end of its face")),
            "{notes:?}"
        );
    }

    #[test]
    fn a_thread_through_a_plate_ends_on_its_far_face() {
        let (written, mut ready) = tapped(&json!({}));
        bind(&mut ready, &written, &[parameter("T", "10 mm", 10.0)]);
        assert_eq!(ready[2]["bind"]["thread/end/0"], "(0 mm) + (1) * $0$");
        assert_eq!(ready[2]["bind"]["thread/end/1"], "(0 mm)");
        assert!(unfollowed(&ready).is_empty(), "{:?}", unfollowed(&ready));
    }

    #[test]
    fn a_tapped_hole_that_cannot_follow_is_named_with_its_thread() {
        let (mut written, mut ready) = tapped(&json!({}));
        written[1]["face_names"] = json!([]);
        bind(&mut ready, &written, &[parameter("T", "10 mm", 10.0)]);
        let notes = unfollowed(&ready);
        for name in ["Tap drill", "Tap"] {
            assert!(
                notes
                    .iter()
                    .any(|(step, note)| step == name && note.starts_with("its start stays")),
                "{notes:?}"
            );
        }
    }

    #[test]
    fn a_thread_on_a_shaft_follows_its_length() {
        let written = [
            json!({"id": 1, "type": "cylinder", "name": "Shank", "base": [0, 0, 5],
                "radius": "3", "height": "L"}),
            json!({"id": 2, "type": "thread", "name": "Screw", "modeled": true,
                "face_names": ["F1:side"], "designation": "M6", "length": "L - 4"}),
        ];
        let mut ready = vec![json!({"id": 2, "type": "thread", "name": "Screw"})];
        bind(&mut ready, &written, &[parameter("L", "16 mm", 16.0)]);
        assert_eq!(ready[0]["bind"]["thread/length"], "($0$ - (4 mm))");
        assert_eq!(ready[0]["bind"]["thread/end/0"], "(5 mm)");
        assert_eq!(ready[0]["bind"]["thread/end/1"], "(5 mm) + (1) * $0$");
    }

    #[test]
    fn an_offset_from_a_face_is_bound_once_on_the_face_it_follows() {
        let plane = json!({"type": "flipped", "base": {"type": "offset", "distance": "X",
            "base": {"type": "face", "at": [0, 0, 1]}}});
        let written = [json!({"id": 1, "type": "sketch", "name": "S",
            "plane": {"type": "custom", "plane": {"origin": [0.0, 0.0, 5.0],
                "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, -1.0, 0.0]}},
            "follow": {"at": [0, 0, 1], "offset": 4.0, "flip": true, "from": plane}})];
        let mut ready = written.to_vec();
        bind(&mut ready, &written, &[parameter("X", "4 mm", 4.0)]);
        assert_eq!(ready[0]["follow"]["bind"], "(0 mm) + (1) * $0$");
        assert!(ready[0]["follow"].get("from").is_none());
        assert!(ready[0].get("bind").is_none());
    }
}
