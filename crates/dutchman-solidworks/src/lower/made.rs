//! Steps written as plain steps: sheet metal as solids, bosses, frame members, grown tools,
//! boundary fills, parting drafts, corner chamfers, and healed chamfer faces. Each follows from
//! earlier steps of the history, or is refused.
use std::collections::HashMap;

use serde_json::{json, Value};

use super::{one_body, settings, unsupported, Drawing, Lowering};
use crate::datum;
use crate::generate::{decimal, quantity, text, vector};
use crate::planes::{along, axes_for, coordinates, cross, dot, frame, unit, Frame};

type Point = [f64; 3];

/// Lengths that differ by less than this, in mm, are the same.
const SAME: f64 = 1e-6;

/// Half the side of a block that takes away one side of a plane, in mm.
const REACH: f64 = 10_000.0;

/// What the steps so far say about the bodies, as far as they say it exactly.
#[derive(Default)]
pub(super) struct Known {
    /// Boxes, cylinders, and spheres no later step has changed, by body name.
    primitives: HashMap<String, Value>,
    /// Whether a step has made or changed bodies that are not followed here.
    other: bool,
    /// Edges of a box chamfered by one distance.
    bevels: Vec<Bevel>,
    /// A rectangular pocket cut into an unchanged box, while nothing has followed it.
    pocket: Option<Pocket>,
    /// The last base flange, while only its flanges have followed it.
    sheet: Option<Sheet>,
}

/// A chamfered edge of a box: where it starts, the way it runs, and the ways into its two faces.
#[derive(Clone)]
struct Bevel {
    body: String,
    start: Point,
    run: Point,
    long: f64,
    into: [Point; 2],
    distance: f64,
}

/// A rectangular pocket: its floor's corners in order, and the way and height up to its mouth.
#[derive(Clone)]
struct Pocket {
    body: String,
    floor: [Point; 4],
    up: Point,
    depth: f64,
}

/// A rectangular base flange.
#[derive(Clone)]
struct Sheet {
    body: Option<String>,
    /// The sketch plane's normal, or its opposite for a flipped base: the way the sheet lies.
    way: Point,
    /// The rectangle's corners on the sketch plane, in order round it.
    corners: [Point; 4],
    thickness: f64,
    /// The sides that carry a flange, and how far in from each its bend starts.
    flanged: Vec<(usize, f64)>,
}

fn minus(a: Point, b: Point) -> Point {
    along(a, b, -1.0)
}

fn length(a: Point) -> f64 {
    dot(a, a).sqrt()
}

fn same(a: Point, b: Point) -> bool {
    length(minus(a, b)) < SAME
}

/// An axis of the model, by number.
fn axis(number: usize) -> Point {
    let mut out = [0.0; 3];
    if let Some(part) = out.get_mut(number) {
        *part = 1.0;
    }
    out
}

fn millimeters(value: f64) -> Value {
    Value::String(format!("{} mm", decimal(value)))
}

/// Whether a setting is saved at a value that changes nothing.
fn nothing(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text
            .split_whitespace()
            .next()
            .is_none_or(|number| number.parse::<f64>() == Ok(0.0)),
        Some(value) => value.as_f64() == Some(0.0),
    }
}

impl Drawing {
    /// An arc, counterclockwise from `a` to `b` about `c`.
    fn arc(&mut self, c: usize, a: usize, b: usize) {
        let id = self.curves.len();
        self.curves
            .push(json!({"id": id, "type": "arc", "c": c, "a": a, "b": b}));
    }

    /// A rectangle about the origin with its corners rounded by `radius`.
    fn rounded(&mut self, width: f64, height: f64, radius: f64) {
        let (u, v) = (width / 2.0, height / 2.0);
        if radius <= 0.0 {
            self.outline(&[(-u, -v), (u, -v), (u, v), (-u, v)]);
            return;
        }
        // Each corner's arc, counterclockwise from the top right: its center and its ends.
        let (a, b) = (u - radius, v - radius);
        let corners = [
            ((a, b), (u, b), (a, v)),
            ((-a, b), (-a, v), (-u, b)),
            ((-a, -b), (-u, -b), (-a, -v)),
            ((a, -b), (a, -v), (u, -b)),
        ];
        let mut first = None;
        let mut last: Option<(usize, (f64, f64))> = None;
        for (center, from, to) in corners {
            let start = match last {
                // A side as long as its two corners leaves no straight part.
                Some((point, at)) if (at.0 - from.0).hypot(at.1 - from.1) < SAME => point,
                Some((point, _)) => {
                    let start = self.point(from.0, from.1);
                    self.line(point, start, false);
                    start
                }
                None => self.point(from.0, from.1),
            };
            first.get_or_insert((start, from));
            let c = self.point(center.0, center.1);
            let end = self.point(to.0, to.1);
            self.arc(c, start, end);
            last = Some((end, to));
        }
        let (Some((start, from)), Some((end, to))) = (first, last) else {
            return;
        };
        if (to.0 - from.0).hypot(to.1 - from.1) >= SAME {
            self.line(end, start, false);
        } else if let Some(curve) = self.curves.last_mut().and_then(Value::as_object_mut) {
            curve.insert("b".to_owned(), Value::from(start as u64));
        }
    }
}

/// A box's lowest corner and sides.
fn box_of(
    row: &Value,
    parameters: &std::collections::BTreeMap<String, String>,
) -> Option<(Point, Point)> {
    if text(row, "type") != Some("box") || row.get("turn").is_some_and(|turn| !turn.is_null()) {
        return None;
    }
    let corner = coordinates(row.get("corner"), parameters)?;
    let side = |key: &str| match row.get(key)? {
        Value::String(expression) => quantity(expression, parameters, 0).ok(),
        other => other.as_f64(),
    };
    let size = [side("length")?, side("width")?, side("height")?];
    if size.iter().any(|side| !(*side > 0.0 && side.is_finite())) {
        return None;
    }
    let centred = row.get("centred").and_then(Value::as_bool) == Some(true);
    let low = if centred {
        along(corner, size, -0.5)
    } else {
        corner
    };
    Some((low, size))
}

impl Lowering<'_> {
    /// Notes what `row` leaves known about the bodies.
    pub(super) fn follow(&mut self, row: &Value) {
        let listed = |key: &str| -> Vec<String> {
            match row.get(key) {
                Some(Value::String(one)) => vec![one.clone()],
                Some(Value::Array(many)) => many
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect(),
                _ => Vec::new(),
            }
        };
        let kind = text(row, "type").unwrap_or("unknown");
        if !matches!(kind, "sketch" | "construction_plane") {
            self.known.pocket = None;
        }
        match kind {
            "sketch" | "construction_plane" | "sheet_flange" => {}
            "box" | "cylinder" | "sphere"
                if matches!(text(row, "operation"), None | Some("new_body")) =>
            {
                self.known.sheet = None;
                match one_body(row, "body_names") {
                    Some(body) => {
                        self.known.primitives.insert(body, row.clone());
                    }
                    None => self.known.other = true,
                }
            }
            "sheet_base" => {
                self.known.bevels.clear();
                self.known.other = true;
            }
            "remove" | "combine" | "boundary_fill" => {
                self.known.sheet = None;
                self.known.bevels.clear();
                for body in ["bodies", "target", "tools"].into_iter().flat_map(listed) {
                    self.known.primitives.remove(&body);
                }
                self.known.other |= kind != "remove";
            }
            kind => {
                let pocket = if kind == "extrude" {
                    self.pocketed(row)
                } else {
                    None
                };
                let bevels = if kind == "chamfer" {
                    self.bevelled(row)
                } else {
                    Vec::new()
                };
                self.known.primitives.clear();
                self.known.other = true;
                self.known.sheet = None;
                self.known.bevels = bevels;
                self.known.pocket = pocket;
            }
        }
    }

    /// The unchanged boxes a step on `body` may work on, or all of them when it names none.
    fn boxes(&self, body: Option<&str>) -> Vec<(&String, Point, Point)> {
        self.known
            .primitives
            .iter()
            .filter(|(name, _)| body.is_none_or(|body| body == name.as_str()))
            .filter_map(|(name, made)| {
                box_of(made, self.parameters).map(|(low, size)| (name, low, size))
            })
            .collect()
    }

    /// The box edges a chamfer of one distance takes, when every edge it picks is one.
    fn bevelled(&self, row: &Value) -> Vec<Bevel> {
        let uneven = ["distance2", "distance3", "angle"]
            .iter()
            .any(|key| !nothing(row.get(*key)));
        let distance = self.positive(row, "distance", "chamfers");
        let (false, Ok(distance), Some(edges)) =
            (uneven, distance, row.get("edges").and_then(Value::as_array))
        else {
            return Vec::new();
        };
        let found: Vec<Bevel> = edges
            .iter()
            .filter_map(|edge| {
                let at = vector(Some(edge))?;
                let mut on =
                    self.boxes(text(row, "body"))
                        .into_iter()
                        .filter_map(|(body, low, size)| {
                            let high = along(low, size, 1.0);
                            let mut start = at;
                            let mut into = Vec::new();
                            let mut run = None;
                            for (number, (((p, low), high), start)) in at
                                .iter()
                                .zip(low)
                                .zip(high)
                                .zip(start.iter_mut())
                                .enumerate()
                            {
                                if (p - low).abs() < SAME {
                                    into.push(axis(number));
                                } else if (p - high).abs() < SAME {
                                    into.push(axis(number).map(|v| -v));
                                } else if *p > low && *p < high && run.is_none() {
                                    run = Some((number, high - low));
                                    *start = low;
                                } else {
                                    return None;
                                }
                            }
                            let (number, long) = run?;
                            let [u, v] = into.as_slice() else {
                                return None;
                            };
                            Some(Bevel {
                                body: body.clone(),
                                start,
                                run: axis(number),
                                long,
                                into: [*u, *v],
                                distance,
                            })
                        });
                // Two boxes that share the edge do not say whose it is.
                on.next().filter(|_| on.next().is_none())
            })
            .collect();
        if found.len() == edges.len() {
            found
        } else {
            Vec::new()
        }
    }

    /// The pocket a blind cut of a rectangle leaves in the only body, an unchanged box.
    fn pocketed(&self, row: &Value) -> Option<Pocket> {
        if self.known.other
            || self.known.primitives.len() != 1
            || text(row, "operation") != Some("cut")
        {
            return None;
        }
        let plain = row.as_object()?.iter().all(|(key, value)| {
            matches!(
                key.as_str(),
                "id" | "name"
                    | "type"
                    | "sketch"
                    | "profiles"
                    | "extent"
                    | "operation"
                    | "suppressed"
                    | "param_names"
                    | "name_kept_by"
            ) || nothing(Some(value))
        });
        let extent = row.get("extent")?.as_object()?;
        let blind = extent
            .keys()
            .all(|key| matches!(key.as_str(), "distance" | "direction" | "convention"));
        if !plain || !blind {
            return None;
        }
        let depth = self
            .positive(row.get("extent")?, "distance", "pockets")
            .ok()?;
        let (normal, corners) = self.rectangle(row)?;
        let down = match extent.get("direction").and_then(Value::as_str) {
            None | Some("positive") => normal,
            Some("negative") => normal.map(|v| -v),
            Some(_) => return None,
        };
        let (body, made) = self.known.primitives.iter().next()?;
        let (low, size) = box_of(made, self.parameters)?;
        let high = along(low, size, 1.0);
        let number = (0..3_usize).find(|n| dot(down, axis(*n)).abs() > 1.0 - 1e-9)?;
        // The sketch lies on the face the cut goes in through, strictly inside it.
        let mouth = if dot(down, axis(number)) > 0.0 {
            dot(low, axis(number))
        } else {
            dot(high, axis(number))
        };
        let inside = corners.iter().all(|corner| {
            (0..3_usize).all(|n| {
                let at = dot(*corner, axis(n));
                if n == number {
                    (at - mouth).abs() < SAME
                } else {
                    at > dot(low, axis(n)) + SAME && at < dot(high, axis(n)) - SAME
                }
            })
        });
        let through = dot(size, axis(number));
        (inside && depth < through - SAME).then(|| Pocket {
            body: body.clone(),
            floor: corners.map(|corner| along(corner, down, depth)),
            up: down.map(|v| -v),
            depth,
        })
    }

    /// Dogbone reliefs of a rectangular pocket's floor: at each corner a circle through it,
    /// its center along the corner's bisector, cut the depth of the pocket.
    pub(super) fn dogbone(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "dogbones anywhere but a rectangular pocket's floor";
        settings(
            row,
            &[
                "faces",
                "edges",
                "diameter",
                "style",
                "gap",
                "max_angle",
                "body",
                "side",
                "along",
            ],
            "dogbones",
        )?;
        if row.get("along").is_some_and(|v| !v.is_null())
            || !matches!(text(row, "side"), None | Some("longer"))
            || row
                .get("edges")
                .and_then(Value::as_array)
                .is_some_and(|e| !e.is_empty())
        {
            return Err(unsupported("dogbones of chosen edges or sides"));
        }
        if row.get("max_angle").is_some_and(|v| !v.is_null())
            && self.angle(row, "max_angle", what)? < 90.0
        {
            return Err(unsupported("dogbones that leave the pocket's corners out"));
        }
        let pocket = self.known.pocket.clone().ok_or_else(|| unsupported(what))?;
        let face = match row
            .get("faces")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        {
            Some([face]) => vector(Some(face)),
            _ => None,
        }
        .ok_or_else(|| unsupported(what))?;
        let [a, b, _, d] = pocket.floor;
        let (ab, ad) = (minus(b, a), minus(d, a));
        let from = minus(face, a);
        let inside = |side: Point| {
            let share = dot(from, side) / dot(side, side);
            share > 0.0 && share < 1.0
        };
        if dot(from, pocket.up).abs() > SAME || !inside(ab) || !inside(ad) {
            return Err(unsupported(what));
        }
        let radius = self.positive(row, "diameter", what)? / 2.0;
        let reach = match text(row, "style") {
            None | Some("normal" | "dogbone") => radius,
            Some("minimal") => {
                let gap = match row.get("gap").filter(|v| !v.is_null()) {
                    Some(_) => self.size(row, "gap", what)?,
                    None => 0.1 * radius,
                };
                radius + gap
            }
            Some(_) => return Err(unsupported("dogbones of this style")),
        };
        // Circles that meet would not leave the walls between them.
        if 2.0 * (reach + radius) >= length(ab).min(length(ad)) {
            return Err(unsupported("dogbones too large for their pocket"));
        }
        let plane = Frame {
            origin: a,
            x: unit(ab).ok_or_else(|| unsupported(what))?,
            y: unit(ad).ok_or_else(|| unsupported(what))?,
        };
        let mut drawing = Drawing::default();
        let step = reach / std::f64::consts::SQRT_2;
        for u in [step, length(ab) - step] {
            for v in [step, length(ad) - step] {
                drawing.circle(u, v, radius);
            }
        }
        let depth = if dot(plane.normal(), pocket.up) > 0.0 {
            pocket.depth
        } else {
            -pocket.depth
        };
        Ok(self.raised(name, plane, drawing, depth, "cut", Some(&pocket.body)))
    }

    /// `rows` as rows of the step `name`.
    fn of_step(name: &str, mut rows: Vec<Value>) -> Vec<Value> {
        for row in &mut rows {
            if let Some(row) = row.as_object_mut() {
                row.insert("_of".to_owned(), Value::String(name.to_owned()));
            }
        }
        rows
    }

    /// A sketch and its extrusion, `depth` mm along the frame's normal or against it.
    fn raised(
        &mut self,
        name: &str,
        frame: Frame,
        drawing: Drawing,
        depth: f64,
        operation: &str,
        body: Option<&str>,
    ) -> Vec<Value> {
        let (sketch, id) = self.drawn(name, 1, frame, drawing);
        let label = self.unused(format!("{name} part"));
        let direction = if depth < 0.0 { "negative" } else { "positive" };
        let mut feature = json!({"id": self.id(), "name": label, "type": "extrude",
            "sketch": id, "operation": operation, "_of": name,
            "extent": {"distance": millimeters(depth.abs()), "direction": direction}});
        if let (Some(body), Some(feature)) = (body, feature.as_object_mut()) {
            let key = match operation {
                "cut" => "participants",
                "join" => "targets",
                _ => "body_names",
            };
            feature.insert(key.to_owned(), json!([body]));
        }
        vec![sketch, feature]
    }

    /// A value of the sheet rule the reader put on the step, in mm.
    fn sheet_value(&self, row: &Value, key: &str) -> Result<f64, String> {
        let what = "sheet metal steps whose rule could not be read";
        let rule = row.get("sheet_rule").ok_or_else(|| unsupported(what))?;
        let value = text(rule, key).ok_or_else(|| unsupported(what))?;
        let value = match text(rule, "thickness") {
            Some(thickness) if key != "thickness" => {
                value.replace("Thickness", &format!("({thickness})"))
            }
            _ => value.to_owned(),
        };
        let value = quantity(&value, self.parameters, 0)?;
        if value > 0.0 {
            Ok(value)
        } else {
            Err(unsupported(what))
        }
    }

    /// A base flange is its sketch extruded by the rule's thickness.
    pub(super) fn sheet_base(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        settings(
            row,
            &["sketch", "profiles", "rule", "flip", "sheet_rule"],
            "sheet metal bases",
        )?;
        let thickness = self.sheet_value(row, "thickness")?;
        let flip = row.get("flip").and_then(Value::as_bool) == Some(true);
        let direction = if flip { "negative" } else { "positive" };
        let mut feature = json!({"id": row.get("id"), "name": name, "type": "extrude",
            "sketch": row.get("sketch"), "operation": "new_body", "_of": name,
            "extent": {"distance": millimeters(thickness), "direction": direction},
            "_note": "sheet metal is built as a plain solid, which SolidWorks does not see as \
                      sheet metal"});
        if let Some(made) = feature.as_object_mut() {
            for key in ["profiles", "body_names"] {
                if let Some(value) = row.get(key) {
                    made.insert(key.to_owned(), value.clone());
                }
            }
        }
        self.known.sheet = self.rectangle(row).map(|(normal, corners)| Sheet {
            body: one_body(row, "body_names"),
            way: if flip { normal.map(|v| -v) } else { normal },
            corners,
            thickness,
            flanged: Vec::new(),
        });
        self.profiled(&feature, name)
    }

    /// The sketch of `row` as a rectangle: its plane's normal and corners in order.
    fn rectangle(&self, row: &Value) -> Option<(Point, [Point; 4])> {
        let sketch = self.sketches.get(&row.get("sketch")?.to_string())?;
        let plane = frame(sketch.get("plane"), self.parameters).ok()?;
        let geometry = sketch.get("sketch")?;
        let points = geometry.get("points")?.as_array()?;
        let at = |curve: &Value, key: &str| -> Option<Point> {
            let index = usize::try_from(curve.get(key)?.as_u64()?).ok()?;
            let pos = points.get(index)?.get("pos")?.as_array()?;
            Some(plane.point((pos.first()?.as_f64()?, pos.get(1)?.as_f64()?)))
        };
        let mut lines = Vec::new();
        for curve in geometry.get("curves")?.as_array()? {
            if curve.get("construction").and_then(Value::as_bool) == Some(true) {
                continue;
            }
            (text(curve, "type") == Some("line")).then_some(())?;
            lines.push([at(curve, "a")?, at(curve, "b")?]);
        }
        if lines.len() != 4 {
            return None;
        }
        // Walk round from the first line.
        let [first, mut end] = lines.pop()?;
        let mut corners = vec![first];
        while !lines.is_empty() {
            corners.push(end);
            let next = lines
                .iter()
                .position(|[a, b]| same(*a, end) || same(*b, end))?;
            let [a, b] = lines.remove(next);
            end = if same(a, end) { b } else { a };
        }
        let corners: [Point; 4] = corners.try_into().ok()?;
        let [a, b, c, d] = corners;
        let square = same(end, a)
            && [(a, b, c), (b, c, d), (c, d, a)]
                .iter()
                .all(|(p, q, r)| dot(minus(*q, *p), minus(*r, *q)).abs() < SAME);
        square.then(|| (plane.normal(), corners))
    }

    /// Flanges of a rectangular base: each cuts the strip the bend takes, and joins the bend
    /// and the flat part past it, drawn across the edge.
    pub(super) fn sheet_flange(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        settings(
            row,
            &[
                "edges",
                "height",
                "angle",
                "radius",
                "position",
                "flip",
                "body",
                "height_from",
                "sheet_rule",
                "corner_relief",
                "corner_relief_shape",
                "bend_relief_shape",
                "k_factor",
                "bend_allowance",
            ],
            "sheet metal flanges",
        )?;
        let thickness = self.sheet_value(row, "thickness")?;
        let radius = match row.get("radius").filter(|radius| !radius.is_null()) {
            Some(_) => self.positive(row, "radius", "sheet metal bends without a radius")?,
            None => self.sheet_value(row, "bend_radius")?,
        };
        let mut sheet = self
            .known
            .sheet
            .clone()
            .filter(|sheet| (sheet.thickness - thickness).abs() < SAME)
            .ok_or_else(|| {
                unsupported("flanges on anything but the edges of a rectangular base flange")
            })?;
        let edges = row
            .get("edges")
            .and_then(Value::as_array)
            .filter(|edges| !edges.is_empty() && edges.len() <= 4)
            .ok_or_else(|| unsupported("flanges without edges"))?;
        let mut out = Vec::new();
        for edge in edges {
            let (point, own) = match edge {
                Value::Object(_) => {
                    settings(edge, &["point", "angle", "height"], "flange edges")?;
                    (edge.get("point"), edge)
                }
                point => (Some(point), row),
            };
            let point = vector(point).ok_or_else(|| unsupported("flanges without edges"))?;
            let of_edge = |key: &str| {
                if own.get(key).is_some_and(|v| !v.is_null()) {
                    own
                } else {
                    row
                }
            };
            let degrees = self.angle(of_edge("angle"), "angle", "flanges without an angle")?;
            if degrees >= 180.0 {
                return Err(unsupported("flange angles of 180 degrees or more"));
            }
            let height = self.positive(of_edge("height"), "height", "flanges without a height")?;
            let turn = degrees.to_radians();
            let half = (turn / 2.0).tan();
            let start = match text(row, "position").unwrap_or("inside") {
                "inside" | "" => (radius + thickness) * half,
                "outside" => 0.0,
                "middle" | "mid" => (radius + thickness) * half / 2.0,
                "material_outside" => radius * half,
                _ => return Err(unsupported("flanges with this bend position")),
            };
            let before = match text(row, "height_from") {
                None | Some("outer") => (radius + thickness) * half,
                Some("inner") => radius * half,
                _ => return Err(unsupported("flange heights measured this way")),
            };
            let leg = height - before;
            if leg < -SAME {
                return Err(unsupported("flanges lower than their bend"));
            }
            // The side of the rectangle the point lies on, at the bottom or the top face.
            let rise = dot(
                minus(point, sheet.corners.first().copied().unwrap_or(point)),
                sheet.way,
            );
            let top = (rise - thickness).abs() < SAME;
            if !top && rise.abs() > SAME {
                return Err(unsupported(
                    "flanges on an edge that is not a side of the base",
                ));
            }
            let on_plane = along(point, sheet.way, -rise);
            let corner = |number: usize| {
                sheet
                    .corners
                    .get(number % 4)
                    .copied()
                    .unwrap_or([f64::NAN; 3])
            };
            let side = (0..4_usize)
                .find(|number| {
                    let (a, b) = (corner(*number), corner(number + 1));
                    let run = minus(b, a);
                    let from = minus(on_plane, a);
                    let share = dot(from, run) / dot(run, run);
                    length(cross(from, run)) < SAME * length(run) && share > 0.0 && share < 1.0
                })
                .ok_or_else(|| unsupported("flanges on an edge that is not a side of the base"))?;
            let (a, b) = (corner(side), corner(side + 1));
            let depth = minus(corner(side + 2), b);
            let taken = |wanted: usize| {
                sheet
                    .flanged
                    .iter()
                    .find(|(number, _)| *number == wanted % 4)
                    .map(|(_, start)| *start)
            };
            if taken(side).is_some() || taken(side + 1).is_some() || taken(side + 3).is_some() {
                return Err(unsupported("flanges that meet at a corner"));
            }
            if length(depth) - taken(side + 2).unwrap_or(0.0) < start - SAME {
                return Err(unsupported("flanges on a sheet too short for their bend"));
            }
            let outward = unit(depth.map(|v| -v)).ok_or_else(|| unsupported("flat sheets"))?;
            // A flange turns toward the face picked, away from the sheet, unless flipped.
            let face = sheet.way.map(|v| if top { v } else { -v });
            let flip = row.get("flip").and_then(Value::as_bool) == Some(true);
            let up = face.map(|v| if flip { -v } else { v });
            let lift = if top { thickness } else { 0.0 };
            // The face picked, and the far face from the side the flange turns to.
            let onto = |end: Point| along(end, sheet.way, lift);
            let normal = cross(outward, up);
            let (from, to) = (onto(a), onto(b));
            let long = length(minus(to, from));
            let begin = if dot(minus(to, from), normal) > 0.0 {
                from
            } else {
                to
            };
            let origin = if flip {
                begin
            } else {
                along(begin, face, -thickness)
            };
            let plane = Frame {
                origin,
                x: outward,
                y: up,
            };
            let body = sheet.body.clone();
            if start > SAME {
                let mut strip = Drawing::default();
                strip.outline(&[
                    (-start, 0.0),
                    (0.0, 0.0),
                    (0.0, thickness),
                    (-start, thickness),
                ]);
                out.extend(self.raised(name, plane, strip, long, "cut", body.as_deref()));
            }
            let bend = bend(start, leg.max(0.0), radius, thickness, turn);
            out.extend(self.raised(name, plane, bend, long, "join", body.as_deref()));
            sheet.flanged.push((side, start));
        }
        self.known.sheet = Some(sheet);
        if let Some(last) = out.last_mut().and_then(Value::as_object_mut) {
            last.insert(
                "_note".to_owned(),
                json!("the flange is built as a plain solid, which SolidWorks does not see as sheet metal"),
            );
        }
        Ok(out)
    }

    /// A boss is a post on its face and, with one, a blind hole down its middle.
    pub(super) fn boss(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "bosses with these settings";
        if !["draft", "fillet", "ribs"]
            .iter()
            .all(|key| nothing(row.get(*key)))
        {
            return Err(unsupported("bosses with a draft, a fillet, or ribs"));
        }
        let mut plain = row.clone();
        if let Some(plain) = plain.as_object_mut() {
            plain.retain(|key, _| {
                !matches!(
                    key.as_str(),
                    "draft" | "fillet" | "ribs" | "rib_thickness" | "rib_length" | "rib_offset"
                )
            });
        }
        settings(
            &plain,
            &[
                "position",
                "direction",
                "diameter",
                "height",
                "hole_diameter",
                "hole_depth",
                "body",
            ],
            "bosses",
        )?;
        let at =
            coordinates(row.get("position"), self.parameters).ok_or_else(|| unsupported(what))?;
        let way = match row.get("direction").filter(|v| !v.is_null()) {
            None => [0.0, 0.0, 1.0],
            Some(direction) => vector(Some(direction))
                .and_then(unit)
                .ok_or_else(|| unsupported(what))?,
        };
        let height = self.positive(row, "height", what)?;
        let radius = self.positive(row, "diameter", what)? / 2.0;
        let (x, y) = axes_for(way).ok_or_else(|| unsupported(what))?;
        let body = text(row, "body");
        let mut post = Drawing::default();
        post.circle(0.0, 0.0, radius);
        let plane = Frame { origin: at, x, y };
        let mut out = self.raised(name, plane, post, height, "join", body);
        if row.get("hole_diameter").is_some_and(|v| !v.is_null()) {
            let narrow = self.positive(row, "hole_diameter", what)? / 2.0;
            let depth = match row.get("hole_depth").filter(|v| !v.is_null()) {
                Some(_) => self.positive(row, "hole_depth", what)?,
                None => height,
            };
            if narrow >= radius || depth > height + SAME {
                return Err(unsupported("boss holes wider or deeper than their boss"));
            }
            let mut hole = Drawing::default();
            hole.circle(0.0, 0.0, narrow);
            let end = Frame {
                origin: along(at, way, height),
                x,
                y,
            };
            out.extend(self.raised(name, end, hole, -depth, "cut", body));
        }
        Ok(out)
    }

    /// A straight frame member is its section extruded along its line.
    pub(super) fn frame_member(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "frame members of this kind";
        let mut plain = row.clone();
        if let Some(plain) = plain.as_object_mut() {
            plain.remove("section_face_order");
        }
        settings(&plain, &["path_sketch", "lines", "names", "profile"], what)?;
        let profile = row
            .get("profile")
            .filter(|p| matches!(text(p, "source"), None | Some("library")))
            .and_then(|p| p.get("profile"))
            .ok_or_else(|| unsupported("frame members with profiles of their own"))?;
        let kind = text(profile, "kind").unwrap_or("unknown");
        let carried: &[&str] = match kind {
            "round_bar" => &["diameter"],
            "round_tube" => &["diameter", "wall"],
            "bar" => &["width", "height", "corner_radius"],
            "rect_tube" => &["width", "height", "wall", "outer_radius", "inner_radius"],
            _ => return Err(unsupported("frame members of this profile")),
        };
        let keys: Vec<&str> = carried.iter().copied().chain(["kind"]).collect();
        settings(profile, &keys, "frame profiles")?;
        let size = |key: &str| -> Result<Option<f64>, String> {
            match profile.get(key).filter(|v| !v.is_null()) {
                None => Ok(None),
                Some(_) => self.size(profile, key, what).map(Some),
            }
        };
        let needed = |key: &str| -> Result<f64, String> {
            size(key)?
                .filter(|value| *value > 0.0)
                .ok_or_else(|| unsupported(what))
        };
        let mut section = Drawing::default();
        let square = match kind {
            "round_bar" | "round_tube" => {
                let radius = needed("diameter")? / 2.0;
                section.circle(0.0, 0.0, radius);
                if kind == "round_tube" {
                    let wall = needed("wall")?;
                    if wall >= radius {
                        return Err(unsupported("tubes without a bore"));
                    }
                    section.circle(0.0, 0.0, radius - wall);
                }
                true
            }
            _ => {
                let (width, height) = (needed("width")?, needed("height")?);
                let half = width.min(height) / 2.0;
                if kind == "bar" {
                    let radius = size("corner_radius")?.unwrap_or(0.0);
                    if radius > half {
                        return Err(unsupported(what));
                    }
                    section.rounded(width, height, radius);
                } else {
                    let wall = needed("wall")?;
                    let outer = size("outer_radius")?.unwrap_or((2.0 * wall).min(half));
                    let inner = size("inner_radius")?.unwrap_or(if outer - wall >= 0.01 {
                        outer - wall
                    } else {
                        0.0
                    });
                    if wall >= half || outer > half || inner > half - wall {
                        return Err(unsupported("tubes whose wall or corners do not fit"));
                    }
                    section.rounded(width, height, outer);
                    section.rounded(width - 2.0 * wall, height - 2.0 * wall, inner);
                }
                (width - height).abs() < SAME
            }
        };
        let sketch = row
            .get("path_sketch")
            .and_then(|id| self.sketches.get(&id.to_string()))
            .ok_or_else(|| unsupported(what))?;
        let plane = frame(sketch.get("plane"), self.parameters)?;
        let lines = row
            .get("lines")
            .and_then(Value::as_array)
            .filter(|lines| !lines.is_empty() && lines.len() <= 50)
            .ok_or_else(|| unsupported(what))?;
        let mut runs: Vec<(String, Point, Point)> = Vec::new();
        for wanted in lines {
            let geometry = sketch.get("sketch");
            let list = |key: &str| geometry.and_then(|g| g.get(key)).and_then(Value::as_array);
            let curve = list("curves")
                .and_then(|curves| curves.iter().find(|c| c.get("id") == Some(wanted)))
                .filter(|curve| text(curve, "type") == Some("line"))
                .ok_or_else(|| unsupported("frame members along curves"))?;
            let end = |key: &str| -> Option<Point> {
                let index = usize::try_from(curve.get(key)?.as_u64()?).ok()?;
                let pos = list("points")?.get(index)?.get("pos")?.as_array()?;
                Some(plane.point((pos.first()?.as_f64()?, pos.get(1)?.as_f64()?)))
            };
            let (Some(a), Some(b)) = (end("a"), end("b")) else {
                return Err(unsupported(what));
            };
            if runs
                .iter()
                .any(|(_, c, d)| [a, b].iter().any(|p| same(*p, *c) || same(*p, *d)))
            {
                return Err(unsupported("frame members that meet at a corner"));
            }
            let line = wanted.as_str().unwrap_or_default().to_owned();
            runs.push((line, a, b));
        }
        let mut out = Vec::new();
        for (line, start, end) in runs {
            let run = minus(end, start);
            let way = unit(run).ok_or_else(|| unsupported(what))?;
            let [_, _, climb] = way;
            // A profile's height stands as near upright as the line allows.
            let (x, y) = if climb.abs() < 1.0 - 1e-6 {
                let upright =
                    unit(along([0.0, 0.0, 1.0], way, -climb)).ok_or_else(|| unsupported(what))?;
                (cross(upright, way), upright)
            } else if square {
                ([1.0, 0.0, 0.0], cross(way, [1.0, 0.0, 0.0]))
            } else {
                return Err(unsupported("upright members with unequal sections"));
            };
            let body = row
                .get("names")
                .and_then(|names| text(names, &line))
                .unwrap_or(&line)
                .to_owned();
            let drawing = Drawing {
                points: section.points.clone(),
                curves: section.curves.clone(),
            };
            let at = Frame {
                origin: start,
                x,
                y,
            };
            out.extend(self.raised(name, at, drawing, length(run), "new_body", Some(&body)));
        }
        Ok(out)
    }

    /// A combine that grows its tools first: an unchanged box or cylinder grown by the offset,
    /// its corners sharp, is a larger one, which takes the tool's place.
    pub(super) fn grown_combine(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        if nothing(row.get("offset")) {
            return Ok(vec![row.clone()]);
        }
        let what = "combines that offset these tools";
        let offset = self.size(row, "offset", what)?;
        if !matches!(text(row, "offset_edges"), None | Some("" | "sharp"))
            || row
                .get("offset_faces")
                .and_then(Value::as_array)
                .is_some_and(|faces| !faces.is_empty())
        {
            return Err(unsupported(what));
        }
        let tools = row
            .get("tools")
            .and_then(Value::as_array)
            .filter(|tools| !tools.is_empty() && tools.len() <= 20)
            .ok_or_else(|| unsupported(what))?;
        let keep = row.get("keep_tools").and_then(Value::as_bool) == Some(true);
        let mut out = Vec::new();
        let mut grown = Vec::new();
        for tool in tools {
            let tool = tool.as_str().ok_or_else(|| unsupported(what))?;
            let made = self
                .known
                .primitives
                .get(tool)
                .cloned()
                .ok_or_else(|| unsupported(what))?;
            let body = format!("{tool} grown");
            let label = self.unused(format!("{name} {body}"));
            let rows = if let Some((low, size)) = box_of(&made, self.parameters) {
                let [length, width, height] = size.map(|side| side + 2.0 * offset);
                if length <= 0.0 || width <= 0.0 || height <= 0.0 {
                    return Err(unsupported(what));
                }
                let block = json!({"type": "box", "corner": low.map(|c| c - offset),
                    "length": millimeters(length), "width": millimeters(width),
                    "height": millimeters(height),
                    "operation": "new_body", "body_names": [body]});
                self.cuboid(&block, &label)?
            } else if text(&made, "type") == Some("cylinder") {
                let base = coordinates(made.get("base"), self.parameters)
                    .ok_or_else(|| unsupported(what))?;
                let way = match made.get("axis").filter(|v| !v.is_null()) {
                    None => [0.0, 0.0, 1.0],
                    Some(axis) => vector(Some(axis))
                        .and_then(unit)
                        .ok_or_else(|| unsupported(what))?,
                };
                let radius = self.positive(&made, "radius", what)? + offset;
                let height = self.positive(&made, "height", what)? + 2.0 * offset;
                if radius <= 0.0 || height <= 0.0 {
                    return Err(unsupported(what));
                }
                let block = json!({"type": "cylinder", "base": along(base, way, -offset),
                    "axis": way, "radius": millimeters(radius), "height": millimeters(height),
                    "operation": "new_body", "body_names": [body]});
                self.cylinder(&block, &label)?
            } else {
                return Err(unsupported(what));
            };
            out.extend(rows);
            if !keep {
                let drop = self.unused(format!("{name} drop {tool}"));
                out.push(json!({"id": self.id(), "name": drop, "type": "remove",
                    "bodies": [tool]}));
            }
            grown.push(Value::String(body));
        }
        let mut combine = row.clone();
        if let Some(combine) = combine.as_object_mut() {
            for key in ["offset", "offset_edges", "offset_faces", "keep_tools"] {
                combine.remove(key);
            }
            combine.insert("tools".to_owned(), Value::Array(grown));
        }
        out.push(combine);
        Ok(Self::of_step(name, out))
    }

    /// One box or cylinder cut by planes, keeping the piece that holds the picked point: a
    /// copy of it with a block taken from the other side of each plane.
    pub(super) fn boundary_fill(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "boundary fills of this kind";
        let mut plain = row.clone();
        if let Some(plain) = plain.as_object_mut() {
            plain.retain(|key, _| !matches!(key.as_str(), "body_names" | "requested_body_names"));
        }
        settings(
            &plain,
            &["tools", "planes", "cells", "operation", "remove_tools"],
            what,
        )?;
        let one = |key: &str| match row.get(key).and_then(Value::as_array).map(Vec::as_slice) {
            Some([one]) => Some(one),
            _ => None,
        };
        let tool = one("tools")
            .and_then(Value::as_str)
            .ok_or_else(|| unsupported(what))?;
        let cell = one("cells")
            .and_then(|cell| vector(Some(cell)))
            .ok_or_else(|| unsupported(what))?;
        if !matches!(text(row, "operation"), None | Some("new_body")) {
            return Err(unsupported(what));
        }
        let made = self
            .known
            .primitives
            .get(tool)
            .ok_or_else(|| unsupported(what))?;
        // Points that hold the tool's extent in every direction, and whether the cell is in it.
        let (ends, round, holds) = if let Some((low, size)) = box_of(made, self.parameters) {
            let high = along(low, size, 1.0);
            let ends: Vec<Point> = (0..8_u8)
                .map(|bits| {
                    let mut at = low;
                    for (number, (part, high)) in at.iter_mut().zip(high).enumerate() {
                        if bits & (1 << number) != 0 {
                            *part = high;
                        }
                    }
                    at
                })
                .collect();
            let holds = cell
                .iter()
                .zip(low)
                .zip(high)
                .all(|((p, low), high)| *p > low && *p < high);
            (ends, None, holds)
        } else if text(made, "type") == Some("cylinder") {
            let base =
                coordinates(made.get("base"), self.parameters).ok_or_else(|| unsupported(what))?;
            let way = match made.get("axis").filter(|v| !v.is_null()) {
                None => [0.0, 0.0, 1.0],
                Some(axis) => vector(Some(axis))
                    .and_then(unit)
                    .ok_or_else(|| unsupported(what))?,
            };
            let radius = self.positive(made, "radius", what)?;
            let height = self.positive(made, "height", what)?;
            let from = minus(cell, base);
            let up = dot(from, way);
            let holds = up > 0.0 && up < height && length(along(from, way, -up)) < radius;
            (
                vec![base, along(base, way, height)],
                Some((way, radius)),
                holds,
            )
        } else {
            return Err(unsupported(what));
        };
        if !holds {
            return Err(unsupported("boundary fills of a cell outside their tool"));
        }
        let planes = row
            .get("planes")
            .and_then(Value::as_array)
            .filter(|planes| !planes.is_empty() && planes.len() <= 6)
            .ok_or_else(|| unsupported(what))?;
        let mut cuts = Vec::new();
        for plane in planes {
            let plane = datum::resolved(plane, &self.datums, 0);
            let plane = frame(Some(&plane), self.parameters)?;
            let normal = plane.normal();
            let spread = round.map_or(0.0, |(way, radius)| {
                radius * (1.0 - dot(way, normal).powi(2)).max(0.0).sqrt()
            });
            let sides = ends
                .iter()
                .map(|end| dot(minus(*end, plane.origin), normal));
            let low = sides.clone().fold(f64::INFINITY, f64::min) - spread;
            let high = sides.fold(f64::NEG_INFINITY, f64::max) + spread;
            let side = dot(minus(cell, plane.origin), normal);
            if !(low < -SAME && high > SAME && side.abs() > SAME) {
                return Err(unsupported("boundary fill planes that miss their tool"));
            }
            cuts.push((plane, side > 0.0));
        }
        let fill = one_body(row, "body_names")
            .or_else(|| one_body(row, "requested_body_names"))
            .unwrap_or_else(|| "Fill".to_owned());
        let copy = self.unused(format!("{name} copy"));
        let mut out = vec![json!({"id": self.id(), "name": copy, "type": "move",
            "bodies": [tool], "translate": ["0", "0", "0"], "copy": true,
            "body_names": [fill]})];
        for (plane, above) in cuts {
            let mut block = Drawing::default();
            block.outline(&[
                (-REACH, -REACH),
                (REACH, -REACH),
                (REACH, REACH),
                (-REACH, REACH),
            ]);
            let body = self.unused(format!("{name} block"));
            let away = if above { -REACH } else { REACH };
            out.extend(self.raised(name, plane, block, away, "new_body", Some(&body)));
            let trim = self.unused(format!("{name} trim"));
            out.push(json!({"id": self.id(), "name": trim, "type": "combine",
                "operation": "cut", "target": fill, "tools": [body]}));
        }
        if row.get("remove_tools").and_then(Value::as_bool) == Some(true) {
            let drop = self.unused(format!("{name} drop"));
            out.push(json!({"id": self.id(), "name": drop, "type": "remove", "bodies": [tool]}));
        }
        Ok(Self::of_step(name, out))
    }

    /// A parting draft of an unchanged box: the box goes, and each side of the parting plane is
    /// its rectangle extruded from the plane with the draft.
    pub(super) fn parting_draft(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "parting drafts of anything but an unchanged box";
        settings(
            row,
            &["plane", "angle", "method", "normal", "body"],
            "parting drafts",
        )?;
        let (body, made) = match text(row, "body") {
            Some(body) => self.known.primitives.get_key_value(body),
            None if !self.known.other && self.known.primitives.len() == 1 => {
                self.known.primitives.iter().next()
            }
            None => None,
        }
        .map(|(body, made)| (body.clone(), made.clone()))
        .ok_or_else(|| unsupported(what))?;
        let (low, size) = box_of(&made, self.parameters).ok_or_else(|| unsupported(what))?;
        let angle = self.angle(row, "angle", "parting drafts without an angle")?;
        let shrink = match text(row, "method") {
            Some("shrink") => true,
            None | Some("enlarge") => false,
            Some(_) => return Err(unsupported("parting drafts of this method")),
        };
        let placed = datum::resolved(row.get("plane").unwrap_or(&Value::Null), &self.datums, 0);
        let plane = frame(Some(&placed), self.parameters)?;
        let normal = plane.normal();
        let number = (0..3_usize)
            .find(|number| dot(normal, axis(*number)).abs() > 1.0 - 1e-9)
            .ok_or_else(|| unsupported("parting planes at an angle to the box"))?;
        let pull = vector(row.get("normal")).and_then(unit);
        if pull.is_none_or(|pull| dot(pull, normal).abs() < 1.0 - 1e-9) {
            return Err(unsupported(
                "parting drafts pulled at an angle to their plane",
            ));
        }
        let level = dot(plane.origin, axis(number));
        let (near, far) = (
            dot(low, axis(number)),
            dot(along(low, size, 1.0), axis(number)),
        );
        if !(near - SAME..=far + SAME).contains(&level) || angle >= 89.0 {
            return Err(unsupported(what));
        }
        let (below, above) = (level - near, far - level);
        let tan = angle.to_radians().tan();
        // Enlarge keeps the outline where the taller side ends, so it grows at the plane.
        let grow = if shrink { 0.0 } else { below.max(above) * tan };
        // The plane's axes are the two after its own, in turn, so that they face along it.
        let (first, second) = ((number + 1) % 3, (number + 2) % 3);
        let (x, y) = (axis(first), axis(second));
        let origin = along([0.0; 3], axis(number), level);
        let span = |axis_of: Point| {
            let start = dot(low, axis_of);
            (start - grow, start + dot(size, axis_of) + grow)
        };
        let ((u0, u1), (v0, v1)) = (span(x), span(y));
        let narrowest = (u1 - u0).min(v1 - v0);
        if narrowest <= 2.0 * below.max(above) * tan {
            return Err(unsupported("parting drafts that close the box"));
        }
        let drop = self.unused(format!("{name} drop"));
        let mut out = vec![json!({"id": self.id(), "name": drop, "type": "remove",
            "bodies": [body]})];
        let mut operation = "new_body";
        for depth in [above, -below] {
            if depth.abs() <= SAME {
                continue;
            }
            let mut drawing = Drawing::default();
            drawing.outline(&[(u0, v0), (u1, v0), (u1, v1), (u0, v1)]);
            let frame = Frame { origin, x, y };
            let mut rows = self.raised(name, frame, drawing, depth, operation, Some(&body));
            if let Some(extent) = rows
                .last_mut()
                .and_then(|feature| feature.get_mut("extent"))
                .and_then(Value::as_object_mut)
            {
                extent.insert("taper".to_owned(), Value::String(decimal(-angle)));
            }
            out.extend(rows);
            operation = "join";
        }
        Ok(Self::of_step(name, out))
    }

    /// A vertex chamfer of an unchanged box cuts the corner's tetrahedron: a triangle on the
    /// slanted face, cut out toward the corner.
    pub(super) fn vertex_chamfer(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "vertex chamfers of anything but an unchanged box";
        settings(
            row,
            &["vertices", "distance", "distance2", "distance3", "body"],
            "vertex chamfers",
        )?;
        let first = self.positive(row, "distance", what)?;
        let mut sizes = [first; 3];
        for (size, key) in sizes.iter_mut().skip(1).zip(["distance2", "distance3"]) {
            if !nothing(row.get(key)) {
                *size = self.positive(row, key, what)?;
            }
        }
        let vertices = row
            .get("vertices")
            .and_then(Value::as_array)
            .filter(|vertices| !vertices.is_empty() && vertices.len() <= 8)
            .ok_or_else(|| unsupported(what))?;
        let mut out = Vec::new();
        for vertex in vertices {
            let at = vector(Some(vertex)).ok_or_else(|| unsupported(what))?;
            let corners: Vec<(String, Point, Point)> = self
                .boxes(text(row, "body"))
                .into_iter()
                .filter(|(_, low, size)| {
                    at.iter().zip(low).zip(size).all(|((p, low), side)| {
                        (p - low).abs() < SAME || (p - low - side).abs() < SAME
                    })
                })
                .map(|(body, low, size)| (body.clone(), low, size))
                .collect();
            // Two boxes that share the corner do not say whose it is.
            let (body, low, size) = match corners.as_slice() {
                [one] => one.clone(),
                [] => return Err(unsupported(what)),
                _ => return Err(unsupported("vertex chamfers where two bodies meet")),
            };
            // With several corners, no two may reach each other along an edge.
            let share = if vertices.len() > 1 { 0.5 } else { 1.0 };
            let mut points = [at; 3];
            for (number, ((point, reach), side)) in
                points.iter_mut().zip(sizes).zip(size).enumerate()
            {
                if reach > side * share + SAME {
                    return Err(unsupported("vertex chamfers longer than their edges"));
                }
                let into = if (dot(at, axis(number)) - dot(low, axis(number))).abs() < SAME {
                    reach
                } else {
                    -reach
                };
                *point = along(at, axis(number), into);
            }
            let [a, b, c] = points;
            let across = unit(minus(b, a)).ok_or_else(|| unsupported(what))?;
            let mut normal =
                unit(cross(minus(b, a), minus(c, a))).ok_or_else(|| unsupported(what))?;
            let mut height = dot(minus(at, a), normal);
            if height < 0.0 {
                (normal, height) = (normal.map(|v| -v), -height);
            }
            let plane = Frame {
                origin: a,
                x: across,
                y: cross(normal, across),
            };
            let flat = |p: Point| (dot(minus(p, a), plane.x), dot(minus(p, a), plane.y));
            let mut drawing = Drawing::default();
            drawing.outline(&[flat(a), flat(b), flat(c)]);
            out.extend(self.raised(name, plane, drawing, height, "cut", Some(&body)));
        }
        Ok(out)
    }

    /// Deleting the face a chamfer of one distance left on a box's edge puts the edge back: the
    /// triangle it cut off, joined again.
    pub(super) fn delete_face(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "deleted faces other than a box's chamfered edge";
        let mut plain = row.clone();
        if let Some(plain) = plain.as_object_mut() {
            plain.retain(|key, _| !matches!(key.as_str(), "grow" | "heal"));
        }
        settings(&plain, &["faces", "body"], "deleted faces")?;
        if row.get("heal").and_then(Value::as_bool) == Some(false) {
            return Err(unsupported(what));
        }
        let at = match row
            .get("faces")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        {
            Some([face]) => vector(Some(face)),
            _ => None,
        }
        .ok_or_else(|| unsupported(what))?;
        let bevel = self
            .known
            .bevels
            .iter()
            .filter(|bevel| text(row, "body").is_none_or(|body| body == bevel.body))
            .find(|bevel| {
                let from = minus(at, bevel.start);
                let [u, v] = bevel.into;
                let (a, b) = (dot(from, u), dot(from, v));
                let far = dot(from, bevel.run);
                a > SAME
                    && b > SAME
                    && (a + b - bevel.distance).abs() < SAME
                    && far > 0.0
                    && far < bevel.long
            })
            .ok_or_else(|| unsupported(what))?;
        // Another chamfer meeting this edge's end would change what the face's removal leaves.
        let ends = |b: &Bevel| [b.start, along(b.start, b.run, b.long)];
        let meets = self
            .known
            .bevels
            .iter()
            .filter(|other| !same(other.start, bevel.start) || !same(other.run, bevel.run))
            .any(|other| {
                ends(other)
                    .iter()
                    .any(|end| ends(bevel).iter().any(|own| same(*end, *own)))
            });
        if meets {
            return Err(unsupported("deleted faces that meet another chamfer"));
        }
        let [u, v] = bevel.into;
        let plane = Frame {
            origin: bevel.start,
            x: u,
            y: v,
        };
        let way = plane.normal();
        let depth = if dot(way, bevel.run) > 0.0 {
            bevel.long
        } else {
            -bevel.long
        };
        let (distance, body) = (bevel.distance, bevel.body.clone());
        let mut drawing = Drawing::default();
        drawing.outline(&[(0.0, 0.0), (distance, 0.0), (0.0, distance)]);
        Ok(self.raised(name, plane, drawing, depth, "join", Some(&body)))
    }

    /// A face moved straight along its own normal is a face replaced by the plane there.
    pub(super) fn transform_face(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "moved faces that turn or slide";
        let mut plain = row.clone();
        if let Some(plain) = plain.as_object_mut() {
            plain.remove("rotate_axis");
        }
        if !nothing(row.get("angle")) || !nothing(row.get("rotate")) {
            return Err(unsupported(what));
        }
        if let Some(plain) = plain.as_object_mut() {
            plain.remove("angle");
            plain.remove("rotate");
        }
        settings(&plain, &["face", "body", "translate"], "moved faces")?;
        let face = vector(row.get("face")).ok_or_else(|| unsupported(what))?;
        let shift =
            coordinates(row.get("translate"), self.parameters).ok_or_else(|| unsupported(what))?;
        let (x, y) = unit(shift)
            .and_then(axes_for)
            .ok_or_else(|| unsupported(what))?;
        let target = Frame {
            origin: along(face, shift, 1.0),
            x,
            y,
        };
        Ok(vec![
            json!({"id": row.get("id"), "name": name, "type": "replace_face",
            "faces": [face], "target": target.row(), "_of": name}),
        ])
    }
}

/// The bend and the flat part past it, across the edge: u runs out from the edge, and v from
/// the sheet's far face to the side the flange turns to.
fn bend(start: f64, leg: f64, radius: f64, thickness: f64, turn: f64) -> Drawing {
    let center = (-start, thickness + radius);
    let turned = turn - std::f64::consts::FRAC_PI_2;
    let on = |r: f64, phi: f64| (center.0 + r * phi.cos(), center.1 + r * phi.sin());
    let low = -std::f64::consts::FRAC_PI_2;
    let mut drawing = Drawing::default();
    let c = drawing.point(center.0, center.1);
    let outer = [on(radius + thickness, low), on(radius + thickness, turned)];
    let inner = [on(radius, low), on(radius, turned)];
    let [o0, o1] = outer.map(|(u, v)| drawing.point(u, v));
    let [i0, i1] = inner.map(|(u, v)| drawing.point(u, v));
    drawing.arc(c, o0, o1);
    drawing.arc(c, i0, i1);
    drawing.line(i0, o0, false);
    if leg <= SAME {
        drawing.line(o1, i1, false);
        return drawing;
    }
    let way = (turn.cos() * leg, turn.sin() * leg);
    let [_, out_end] = outer;
    let [_, in_end] = inner;
    let far = drawing.point(out_end.0 + way.0, out_end.1 + way.1);
    let top = drawing.point(in_end.0 + way.0, in_end.1 + way.1);
    drawing.line(o1, far, false);
    drawing.line(far, top, false);
    drawing.line(top, i1, false);
    drawing
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{bend, Drawing};

    fn has(drawing: &Drawing, u: f64, v: f64) -> bool {
        drawing.points.iter().any(|point| {
            let at = point.get("pos").unwrap();
            let part = |n: usize| at.get(n).unwrap().as_f64().unwrap();
            (part(0) - u).hypot(part(1) - v) < 1e-9
        })
    }

    #[test]
    fn a_right_angle_bend_reaches_its_flange_height() {
        // Thickness 1, radius 1, height 20: the bend starts 2 in and the leg is 18.
        let drawing = bend(2.0, 18.0, 1.0, 1.0, std::f64::consts::FRAC_PI_2);
        for (u, v) in [
            (-2.0, 0.0),
            (0.0, 2.0),
            (-2.0, 1.0),
            (-1.0, 2.0),
            (0.0, 20.0),
            (-1.0, 20.0),
        ] {
            assert!(has(&drawing, u, v), "({u}, {v})");
        }
        assert_eq!(drawing.curves.len(), 6);
    }

    #[test]
    fn rounded_rectangles_leave_out_sides_of_no_length() {
        let mut full = Drawing::default();
        full.rounded(20.0, 20.0, 4.0);
        assert_eq!(full.curves.len(), 8);
        // A side as long as its two corners has no straight part.
        let mut slot = Drawing::default();
        slot.rounded(20.0, 8.0, 4.0);
        assert_eq!(slot.curves.len(), 6);
    }
}
