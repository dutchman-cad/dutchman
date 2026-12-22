//! Steps written as other steps: selected regions and start offsets as a copy of the sketch,
//! primitives as sketches with extrusions or revolves, and holes as plain and revolved cuts.
//! Every row made here carries `_of`, the name of the step it stands for.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{json, Value};

use crate::expr;
use crate::features::only;
use crate::generate::{decimal, quantity, text, vector};
use crate::planes::{along, axes_for, coordinates, cross, dot, frame, unit, Frame};
use crate::regions;

fn unsupported(what: &str) -> String {
    format!("{what} are not supported yet in SolidWorks output")
}

pub(crate) struct Lowering<'a> {
    parameters: &'a BTreeMap<String, String>,
    /// The sketch rows seen so far, by id.
    sketches: HashMap<String, Value>,
    made: usize,
    /// Names in use, in lower case, as SolidWorks compares them.
    taken: BTreeSet<String>,
}

/// Refuses a setting of `row` that the steps written in its place would drop. `false` and an
/// empty list are a setting left unset.
fn settings(row: &Value, keys: &[&str], what: &str) -> Result<(), String> {
    let mut row = row.clone();
    if let Some(row) = row.as_object_mut() {
        row.retain(|_, value| {
            value.as_bool() != Some(false) && value.as_array().is_none_or(|list| !list.is_empty())
        });
    }
    only(&row, keys, what)
}

/// A sketch of points, lines, circles and arcs being put together.
#[derive(Default)]
struct Drawing {
    points: Vec<Value>,
    curves: Vec<Value>,
}

impl Drawing {
    fn point(&mut self, u: f64, v: f64) -> usize {
        self.points.push(json!({"pos": [u, v]}));
        self.points.len().saturating_sub(1)
    }

    fn line(&mut self, a: usize, b: usize, construction: bool) -> usize {
        let id = self.curves.len();
        self.curves
            .push(json!({"id": id, "type": "line", "a": a, "b": b, "construction": construction}));
        id
    }

    fn circle(&mut self, u: f64, v: f64, r: f64) {
        let c = self.point(u, v);
        let id = self.curves.len();
        self.curves
            .push(json!({"id": id, "type": "circle", "c": c, "r": r}));
    }

    /// The closed outline through `corners`; its sides are lines 0, 1, and so on.
    fn outline(&mut self, corners: &[(f64, f64)]) {
        let first = self.points.len();
        for &(u, v) in corners {
            self.point(u, v);
        }
        for number in 0..corners.len() {
            let next = (number + 1) % corners.len().max(1);
            self.line(first + number, first + next, false);
        }
    }
}

impl<'a> Lowering<'a> {
    pub(crate) fn new(parameters: &'a BTreeMap<String, String>, rows: &[Value]) -> Self {
        Self {
            parameters,
            sketches: HashMap::new(),
            made: 0,
            taken: rows
                .iter()
                .filter_map(|row| text(row, "name"))
                .map(str::to_lowercase)
                .collect(),
        }
    }

    /// `wanted`, or the next name like it that no step and no made sketch or feature has.
    fn unused(&mut self, wanted: String) -> String {
        let mut name = wanted.clone();
        let mut number = 1_usize;
        while !self.taken.insert(name.to_lowercase()) {
            number += 1;
            name = format!("{wanted} ({number})");
        }
        name
    }

    fn size(&self, row: &Value, key: &str, what: &str) -> Result<f64, String> {
        let value = match row.get(key) {
            Some(Value::String(expression)) => quantity(expression, self.parameters, 0)?,
            Some(other) => other.as_f64().ok_or_else(|| unsupported(what))?,
            None => return Err(unsupported(what)),
        };
        Ok(value)
    }

    fn positive(&self, row: &Value, key: &str, what: &str) -> Result<f64, String> {
        let value = self.size(row, key, what)?;
        if value > 0.0 {
            Ok(value)
        } else {
            Err(unsupported(what))
        }
    }

    fn angle(&self, row: &Value, key: &str, what: &str) -> Result<f64, String> {
        let degrees = match row.get(key) {
            Some(Value::String(expression)) => {
                expr::angle(expression, self.parameters).map_err(|_| unsupported(what))?
            }
            Some(other) => other.as_f64().ok_or_else(|| unsupported(what))?,
            None => return Err(unsupported(what)),
        };
        if degrees > 0.0 {
            Ok(degrees)
        } else {
            Err(unsupported(what))
        }
    }

    fn id(&mut self) -> Value {
        self.made += 1;
        Value::String(format!("dutchman-{}", self.made))
    }

    /// A made sketch row, and its id.
    fn sketch(&mut self, of: &str, number: usize, plane: Value, geometry: Value) -> (Value, Value) {
        let id = self.id();
        let name = if number == 1 {
            format!("{of} sketch")
        } else {
            format!("{of} sketch {number}")
        };
        let name = self.unused(name);
        let row = json!({"id": id, "name": name, "type": "sketch", "plane": plane,
            "sketch": geometry, "_of": of});
        (row, id)
    }

    fn drawn(&mut self, of: &str, number: usize, frame: Frame, drawing: Drawing) -> (Value, Value) {
        let geometry = json!({"points": drawing.points, "curves": drawing.curves,
            "constraints": []});
        self.sketch(of, number, frame.row(), geometry)
    }

    /// The rows that stand for `row`.
    pub(crate) fn rows(&mut self, row: &Value) -> Result<Vec<Value>, String> {
        if row.get("suppressed").and_then(Value::as_bool) == Some(true) {
            return Ok(vec![row.clone()]);
        }
        let name = text(row, "name").unwrap_or("unnamed");
        match text(row, "type").unwrap_or("unknown") {
            "sketch" => {
                if let Some(id) = row.get("id") {
                    self.sketches.insert(id.to_string(), row.clone());
                }
                Ok(vec![row.clone()])
            }
            "extrude" | "revolve" => self.profiled(row, name),
            "box" => self.cuboid(row, name),
            "cylinder" => self.cylinder(row, name),
            "sphere" => self.sphere(row, name),
            "torus" => self.torus(row, name),
            "hole" => self.hole(row, name),
            _ => Ok(vec![row.clone()]),
        }
    }

    /// An extrusion or revolve of selected regions, or an extrusion that starts off its sketch
    /// plane, takes a copy of the sketch instead.
    fn profiled(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let row = &self.axis_resolved(row)?;
        let same = vec![row.clone()];
        let Some(source) = row
            .get("sketch")
            .and_then(|id| self.sketches.get(&id.to_string()))
            .cloned()
        else {
            return Ok(same);
        };
        let Some(geometry) = source.get("sketch") else {
            return Ok(same);
        };
        let keep = regions::boundary(row.get("profiles"), geometry).map_err(|reason| {
            if text(row, "type") == Some("revolve") {
                unsupported("revolves of selected sketch regions")
            } else {
                reason
            }
        })?;
        let start = match row.get("extent").and_then(|e| e.get("start_offset")) {
            None | Some(Value::Null) => 0.0,
            Some(Value::String(expression)) => quantity(expression, self.parameters, 0)?,
            Some(other) => other
                .as_f64()
                .ok_or_else(|| unsupported("extrusions that start off the sketch plane"))?,
        };
        if keep.is_none() && start == 0.0 {
            return Ok(same);
        }
        let mut geometry = geometry.clone();
        let mut plane = source.get("plane").cloned().unwrap_or(Value::Null);
        if start != 0.0 {
            let base = frame(source.get("plane"), self.parameters)?;
            plane = Frame {
                origin: along(base.origin, base.normal(), start),
                ..base
            }
            .row();
        }
        if let Some(keep) = keep {
            let axis = row
                .get("axis")
                .filter(|axis| text(axis, "type") == Some("sketch_line"))
                .and_then(|axis| axis.get("curve"));
            let curves: Vec<Value> = geometry
                .get("curves")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .enumerate()
                .filter_map(|(index, curve)| {
                    if keep.contains(&index) {
                        Some(curve.clone())
                    } else if axis.is_some() && curve.get("id") == axis {
                        let mut line = curve.clone();
                        if let Some(line) = line.as_object_mut() {
                            line.insert("construction".to_owned(), Value::Bool(true));
                        }
                        Some(line)
                    } else {
                        None
                    }
                })
                .collect();
            if let Some(geometry) = geometry.as_object_mut() {
                geometry.insert("curves".to_owned(), Value::Array(curves));
                geometry.insert("constraints".to_owned(), Value::Array(Vec::new()));
            }
        }
        let (sketch, id) = self.sketch(name, 1, plane, geometry);
        let mut feature = row.clone();
        if let Some(feature) = feature.as_object_mut() {
            feature.insert("sketch".to_owned(), id);
            feature.remove("profiles");
            feature.insert("_of".to_owned(), Value::String(name.to_owned()));
            if let Some(extent) = feature.get_mut("extent").and_then(Value::as_object_mut) {
                extent.remove("start_offset");
            }
        }
        Ok(vec![sketch, feature])
    }

    /// A revolve about a line of another sketch turns about that line in model space. Curve
    /// ids repeat between sketches, so the id alone would name a line of the profile's sketch.
    fn axis_resolved(&self, row: &Value) -> Result<Value, String> {
        let Some(axis) = row.get("axis").filter(|axis| {
            text(axis, "type") == Some("sketch_line")
                && axis
                    .get("sketch")
                    .is_some_and(|owner| !owner.is_null() && Some(owner) != row.get("sketch"))
        }) else {
            return Ok(row.clone());
        };
        let (origin, dir) = self
            .line_of(axis)
            .ok_or_else(|| unsupported("revolves about this line of another sketch"))?;
        let mut row = row.clone();
        if let Some(row) = row.as_object_mut() {
            row.insert(
                "axis".to_owned(),
                json!({"type": "line", "origin": origin, "dir": dir}),
            );
        }
        Ok(row)
    }

    /// The start and direction in model space of the sketch line `axis` names.
    fn line_of(&self, axis: &Value) -> Option<([f64; 3], [f64; 3])> {
        let source = self.sketches.get(&axis.get("sketch")?.to_string())?;
        let plane = frame(source.get("plane"), self.parameters).ok()?;
        let geometry = source.get("sketch")?;
        let line = geometry
            .get("curves")?
            .as_array()?
            .iter()
            .find(|curve| curve.get("id") == axis.get("curve"))
            .filter(|curve| text(curve, "type") == Some("line"))?;
        let end = |key: &str| -> Option<[f64; 3]> {
            let index = usize::try_from(line.get(key)?.as_u64()?).ok()?;
            let pos = geometry.get("points")?.as_array()?.get(index)?.get("pos")?;
            let pos = pos.as_array()?;
            Some(plane.point((pos.first()?.as_f64()?, pos.get(1)?.as_f64()?)))
        };
        let origin = end("a")?;
        Some((origin, along(end("b")?, origin, -1.0)))
    }

    fn operation(row: &Value) -> Value {
        row.get("operation")
            .filter(|operation| !operation.is_null())
            .cloned()
            .unwrap_or_else(|| Value::String("new_body".to_owned()))
    }

    fn extrusion(
        &mut self,
        name: &str,
        label: String,
        sketch: Value,
        depth: &Value,
        row: &Value,
    ) -> Result<Value, String> {
        let millimeters = match depth {
            Value::String(expression) => quantity(expression, self.parameters, 0)?,
            other => other.as_f64().unwrap_or(0.0),
        };
        // A positive size keeps its expression, so that it can stay linked to parameters.
        let extent = match depth {
            Value::String(expression) if millimeters > 0.0 => json!({"distance": expression}),
            _ if millimeters < 0.0 => json!({
                "distance": format!("{} mm", decimal(-millimeters)), "direction": "negative"}),
            _ => json!({"distance": format!("{} mm", decimal(millimeters))}),
        };
        let mut feature = json!({"id": self.id(), "name": label, "type": "extrude",
            "sketch": sketch, "extent": extent, "operation": Self::operation(row), "_of": name});
        Self::keep_body_names(row, &mut feature);
        Ok(feature)
    }

    fn keep_body_names(row: &Value, feature: &mut Value) {
        if let (Some(names), Some(feature)) = (row.get("body_names"), feature.as_object_mut()) {
            feature.insert("body_names".to_owned(), names.clone());
        }
    }

    fn revolution(
        &mut self,
        name: &str,
        label: String,
        sketch: Value,
        axis: Value,
        operation: Value,
    ) -> Value {
        json!({"id": self.id(), "name": label, "type": "revolve", "sketch": sketch,
            "axis": axis, "angle": "360 deg", "convention": "sketch_normal",
            "operation": operation, "_of": name})
    }

    fn cuboid(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "boxes with these settings";
        if row.get("turn").is_some_and(|turn| !turn.is_null()) {
            return Err(unsupported("turned boxes"));
        }
        settings(
            row,
            &[
                "corner",
                "length",
                "width",
                "height",
                "operation",
                "centred",
            ],
            "boxes",
        )?;
        let [x, y, z] =
            coordinates(row.get("corner"), self.parameters).ok_or_else(|| unsupported(what))?;
        let length = self.size(row, "length", what)?;
        let width = self.size(row, "width", what)?;
        let height = self.size(row, "height", what)?;
        let (x, y, z) = if row.get("centred").and_then(Value::as_bool) == Some(true) {
            (x - length / 2.0, y - width / 2.0, z - height / 2.0)
        } else {
            (x, y, z)
        };
        if length == 0.0 || width == 0.0 || height == 0.0 {
            return Err(unsupported("boxes without a positive size"));
        }
        let mut drawing = Drawing::default();
        drawing.outline(&[
            (x, y),
            (x + length, y),
            (x + length, y + width),
            (x, y + width),
        ]);
        let plane = Frame {
            origin: [0.0, 0.0, z],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
        };
        let (sketch, id) = self.drawn(name, 1, plane, drawing);
        let depth = row.get("height").cloned().unwrap_or(Value::Null);
        let feature = self.extrusion(name, name.to_owned(), id, &depth, row)?;
        Ok(vec![sketch, feature])
    }

    fn cylinder(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "cylinders with these settings";
        settings(
            row,
            &["base", "axis", "radius", "height", "operation"],
            "cylinders",
        )?;
        let base =
            coordinates(row.get("base"), self.parameters).ok_or_else(|| unsupported(what))?;
        let axis = match row.get("axis") {
            None | Some(Value::Null) => [0.0, 0.0, 1.0],
            Some(axis) => vector(Some(axis)).ok_or_else(|| unsupported(what))?,
        };
        let normal = unit(axis).ok_or_else(|| unsupported(what))?;
        let radius = self.positive(row, "radius", what)?;
        let (x, y) = axes_for(normal).ok_or_else(|| unsupported(what))?;
        let mut drawing = Drawing::default();
        drawing.circle(0.0, 0.0, radius);
        let plane = Frame { origin: base, x, y };
        let (sketch, id) = self.drawn(name, 1, plane, drawing);
        let depth = row.get("height").cloned().unwrap_or(Value::Null);
        let feature = self.extrusion(name, name.to_owned(), id, &depth, row)?;
        Ok(vec![sketch, feature])
    }

    /// The plane through a center that holds the Z axis, as spheres and tori are drawn.
    fn upright(center: [f64; 3]) -> Frame {
        Frame {
            origin: center,
            x: [1.0, 0.0, 0.0],
            y: [0.0, 0.0, 1.0],
        }
    }

    fn sphere(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "spheres with these settings";
        settings(row, &["center", "radius", "operation"], "spheres")?;
        let center =
            coordinates(row.get("center"), self.parameters).ok_or_else(|| unsupported(what))?;
        let radius = self.positive(row, "radius", what)?;
        let mut drawing = Drawing::default();
        let c = drawing.point(0.0, 0.0);
        let low = drawing.point(0.0, -radius);
        let high = drawing.point(0.0, radius);
        let line = drawing.line(high, low, false);
        drawing
            .curves
            .push(json!({"id": 1, "type": "arc", "c": c, "a": low, "b": high}));
        let (mut sketch, id) = self.drawn(name, 1, Self::upright(center), drawing);
        // Half a disk lies on one side of its straight edge.
        if let Some(sketch) = sketch.as_object_mut() {
            sketch.insert("_one_side".to_owned(), Value::Bool(true));
        }
        let axis = json!({"type": "sketch_line", "curve": line});
        let mut feature = self.revolution(name, name.to_owned(), id, axis, Self::operation(row));
        Self::keep_body_names(row, &mut feature);
        Ok(vec![sketch, feature])
    }

    fn torus(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "tori with these settings";
        settings(row, &["center", "major", "minor", "operation"], "tori")?;
        let center =
            coordinates(row.get("center"), self.parameters).ok_or_else(|| unsupported(what))?;
        let major = self.positive(row, "major", what)?;
        let minor = self.positive(row, "minor", what)?;
        if minor >= major {
            return Err(unsupported("tori that cross their own axis"));
        }
        let mut drawing = Drawing::default();
        drawing.circle(major, 0.0, minor);
        let (sketch, id) = self.drawn(name, 1, Self::upright(center), drawing);
        let axis = json!({"type": "line", "origin": center, "dir": [0.0, 0.0, 1.0]});
        let mut feature = self.revolution(name, name.to_owned(), id, axis, Self::operation(row));
        Self::keep_body_names(row, &mut feature);
        Ok(vec![sketch, feature])
    }

    /// Where a hole's sketch points are in model space.
    fn hole_points(&self, points: &Value) -> Option<Vec<[f64; 3]>> {
        if points.get("flip").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        let sketch = self.sketches.get(&points.get("sketch")?.to_string())?;
        let plane = frame(sketch.get("plane"), self.parameters).ok()?;
        let all = sketch.get("sketch")?.get("points")?.as_array()?;
        points
            .get("ids")?
            .as_array()?
            .iter()
            .map(|wanted| -> Option<[f64; 3]> {
                let point = all
                    .iter()
                    .find(|point| point.get("id") == Some(wanted))
                    .or_else(|| all.get(usize::try_from(wanted.as_u64()?).ok()?))?;
                let pos = point.get("pos")?.as_array()?;
                Some(plane.point((pos.first()?.as_f64()?, pos.get(1)?.as_f64()?)))
            })
            .collect()
    }

    fn sketch_normal(&self, points: &Value) -> Option<[f64; 3]> {
        let sketch = self.sketches.get(&points.get("sketch")?.to_string())?;
        unit(frame(sketch.get("plane"), self.parameters).ok()?.normal())
    }

    fn hole(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "holes with these settings";
        // The macro requires each start to be on a face. From there, where the depths are
        // measured (`measure_from`) and how a point inside a body starts (`old_surface_start`)
        // make no difference. `mirror_outward` is settled by the check of the drill side.
        settings(
            row,
            &[
                "diameter",
                "direction",
                "hole",
                "position",
                "at",
                "points",
                "depth",
                "to",
                "measure_from",
                "old_surface_start",
                "mirror_outward",
            ],
            "holes",
        )?;
        if !matches!(
            text(row, "measure_from"),
            None | Some("entry_face" | "position")
        ) {
            return Err(unsupported("holes measured from there"));
        }
        let kind = row
            .get("hole")
            .cloned()
            .unwrap_or(json!({"type": "simple"}));
        if kind.get("bridge").is_some_and(|b| !b.is_null()) {
            return Err(unsupported("counterbores with a bridge"));
        }
        let diameter = self.positive(row, "diameter", what)?;
        let radius = diameter / 2.0;
        // At the points of a sketch (not a Single hole), SolidCraft ignores the saved direction
        // and drills toward the material: against the sketch normal when that side has any. The
        // macro lays the hole out that way, and turns it at run time where the faces at the
        // starts show the material is the other way.
        let spots = row
            .get("points")
            .filter(|p| !p.is_null() && p.get("single").and_then(Value::as_bool) != Some(true));
        let direction = match spots {
            Some(points) => self
                .sketch_normal(points)
                .map(|normal| normal.map(|part| 0.0 - part)),
            None => vector(row.get("direction")).and_then(unit),
        }
        .ok_or_else(|| unsupported("holes without a direction"))?;
        let entry =
            spots.is_none() && row.get("mirror_outward").and_then(Value::as_bool) == Some(true);
        let centers = match row.get("points").filter(|p| !p.is_null()) {
            Some(points) => self.hole_points(points).ok_or_else(|| unsupported(what))?,
            None => {
                let at = row
                    .get("at")
                    .filter(|at| !at.is_null())
                    .or_else(|| row.get("position"));
                vec![coordinates(at, self.parameters).ok_or_else(|| unsupported(what))?]
            }
        };
        let first = *centers.first().ok_or_else(|| unsupported(what))?;
        // The holes share one sketch plane through the first center, square to their axis.
        if centers
            .iter()
            .any(|c| dot(along(*c, first, -1.0), direction).abs() > 1e-6)
        {
            return Err(unsupported("holes whose centers are on different planes"));
        }
        let (x, y) = axes_for(direction).ok_or_else(|| unsupported(what))?;
        let face = Frame {
            origin: first,
            x,
            y,
        };
        let flat = |c: [f64; 3]| {
            let from = along(c, first, -1.0);
            (dot(from, x), dot(from, y))
        };
        // A hole at sketch points may reach its end point on either side; the macro then
        // requires the side that reaches it.
        let mut to_side = None;
        let to = match row.get("to").filter(|to| !to.is_null()) {
            Some(to) => {
                let ahead = coordinates(Some(to), self.parameters)
                    .map(|to| dot(along(to, first, -1.0), direction));
                if spots.is_some() {
                    to_side = ahead.map(|depth| if depth < 0.0 { -1 } else { 1 });
                }
                Some(
                    ahead
                        .map(|depth| if spots.is_some() { depth.abs() } else { depth })
                        .filter(|depth| *depth > 0.0)
                        .ok_or_else(|| unsupported("holes up to this face"))?,
                )
            }
            None => None,
        };
        let depth = match (to, row.get("depth").filter(|d| !d.is_null())) {
            (Some(to), _) => Some((Value::String(format!("{} mm", decimal(to))), to)),
            (None, Some(expression)) => Some((
                expression.clone(),
                self.positive(row, "depth", "holes without a positive depth")?,
            )),
            (None, None) => None,
        };
        let cut = json!({"operation": "cut"});
        let mut out = Vec::new();
        let mut sketches = 0;
        // The bore.
        let mut drawing = Drawing::default();
        for &center in &centers {
            let (u, v) = flat(center);
            drawing.circle(u, v, radius);
        }
        sketches += 1;
        let (sketch, id) = self.drawn(name, sketches, face, drawing);
        out.push(sketch);
        out.push(match &depth {
            Some((expression, _)) => self.extrusion(name, name.to_owned(), id, expression, &cut)?,
            None => json!({"id": self.id(), "name": name, "type": "extrude", "sketch": id,
                "extent": {"through_all": true}, "operation": "cut", "_of": name}),
        });
        let tangent = |angle: f64| (angle.to_radians() / 2.0).tan();
        match text(&kind, "type").unwrap_or("simple") {
            "simple" | "drilled" => {}
            "counterbore" => {
                let wide = self.positive(&kind, "cb_diameter", what)? / 2.0;
                let deep = self.positive(&kind, "cb_depth", what)?;
                let mut drawing = Drawing::default();
                for &center in &centers {
                    let (u, v) = flat(center);
                    drawing.circle(u, v, wide);
                }
                sketches += 1;
                let (sketch, id) = self.drawn(name, sketches, face, drawing);
                out.push(sketch);
                let expression = kind.get("cb_depth").cloned().unwrap_or(json!(deep));
                let label = self.unused(format!("{name} counterbore"));
                out.push(self.extrusion(name, label, id, &expression, &cut)?);
            }
            "countersink" => {
                let wide = self.positive(&kind, "cs_diameter", what)? / 2.0;
                let angle = self.angle(&kind, "cs_angle", what)?;
                let clearance = match kind.get("head_clearance") {
                    None | Some(Value::Null) => 0.0,
                    Some(_) => self.size(&kind, "head_clearance", what)?,
                };
                if wide <= radius || angle >= 180.0 || clearance < 0.0 {
                    return Err(unsupported(what));
                }
                let end = clearance + (wide - radius) / tangent(angle);
                let mut profile = vec![(0.0, 0.0), (wide, 0.0)];
                if clearance > 0.0 {
                    profile.push((wide, clearance));
                }
                profile.push((radius, end));
                profile.push((0.0, end));
                for (number, &center) in centers.iter().enumerate() {
                    sketches += 1;
                    let label = self.unused(format!("{name} countersink {}", number + 1));
                    out.extend(self.turned(name, sketches, label, center, x, direction, &profile));
                }
            }
            _ => return Err(unsupported(what)),
        }
        // A drill point below a blind hole.
        let tip = match kind.get("tip_angle") {
            None | Some(Value::Null) => 180.0,
            Some(_) => self.angle(&kind, "tip_angle", what)?,
        };
        if tip < 180.0 {
            if let Some((_, deep)) = depth {
                let profile = [
                    (0.0, deep),
                    (radius, deep),
                    (0.0, deep + radius / tangent(tip)),
                ];
                for (number, &center) in centers.iter().enumerate() {
                    sketches += 1;
                    let label = self.unused(format!("{name} point {}", number + 1));
                    out.extend(self.turned(name, sketches, label, center, x, direction, &profile));
                }
            }
        }
        // The macro checks that each hole starts on a face before cutting.
        if let Some(first) = out.first_mut().and_then(Value::as_object_mut) {
            first.insert("_on_faces".to_owned(), json!(centers));
            if entry {
                first.insert("_into".to_owned(), json!(direction));
            }
            if spots.is_some() {
                first.insert("_sides".to_owned(), json!(direction));
                if let Some(side) = to_side {
                    first.insert("_to_side".to_owned(), json!(side));
                }
            }
        }
        if spots.is_some() {
            let turns = json!({"at": first, "along": direction});
            for made in out.iter_mut().filter_map(Value::as_object_mut) {
                made.insert("_turns".to_owned(), turns.clone());
            }
        }
        Ok(out)
    }

    /// A cut turned about a hole's axis. `profile` is (radius, depth).
    #[allow(clippy::too_many_arguments)]
    fn turned(
        &mut self,
        name: &str,
        number: usize,
        label: String,
        center: [f64; 3],
        x: [f64; 3],
        direction: [f64; 3],
        profile: &[(f64, f64)],
    ) -> [Value; 2] {
        // The plane holds the axis: its second axis runs into the material.
        let x = unit(along(x, direction, -dot(x, direction)))
            .unwrap_or_else(|| cross(direction, [0.0, 0.0, 1.0]));
        let plane = Frame {
            origin: center,
            x,
            y: direction,
        };
        let mut drawing = Drawing::default();
        drawing.outline(profile);
        // The closing side runs along the axis.
        let line = profile.len().saturating_sub(1);
        let (sketch, id) = self.drawn(name, number, plane, drawing);
        let axis = json!({"type": "sketch_line", "curve": line});
        let feature = self.revolution(name, label, id, axis, Value::String("cut".to_owned()));
        [sketch, feature]
    }
}
