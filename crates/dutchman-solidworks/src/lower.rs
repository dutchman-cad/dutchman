//! Steps written as other steps: selected regions and start offsets as a copy of the sketch,
//! primitives as sketches with extrusions or revolves, and holes as plain and revolved cuts.
//! Every row made here carries `_of`, the name of the step it stands for.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{json, Value};

use crate::datum;
use crate::edges;
use crate::expr;
use crate::features::only;
use crate::generate::{decimal, quantity, text, vector};
use crate::planes::{along, axes_for, coordinates, cross, dot, frame, unit, Frame};
use crate::regions;
use crate::shaped;
use crate::spacing;

mod made;

fn unsupported(what: &str) -> String {
    format!("{what} are not supported yet in SolidWorks output")
}

type Spot = (f64, f64);

/// One end of the open chain of lines and arcs `path` names, and the direction the chain
/// leaves it in. The chain must be smooth and its arcs wider than the pipe: SolidWorks and
/// SolidCraft need not agree on a corner.
fn path_start(geometry: &Value, path: &[Value], radius: f64) -> Result<(Spot, Spot), &'static str> {
    let unreadable = "pipes along this path";
    let list = |key: &str| {
        geometry
            .get(key)
            .and_then(Value::as_array)
            .ok_or(unreadable)
    };
    let (curves, points) = (list("curves")?, list("points")?);
    let point = |curve: &Value, key: &str| -> Option<Spot> {
        let index = usize::try_from(curve.get(key)?.as_u64()?).ok()?;
        match points.get(index)?.get("pos")?.as_array()?.as_slice() {
            [u, v] => Some((u.as_f64()?, v.as_f64()?)),
            _ => None,
        }
    };
    let toward = |from: Spot, to: Spot| -> Option<Spot> {
        let (u, v) = (to.0 - from.0, to.1 - from.1);
        let length = u.hypot(v);
        (length > 1e-9 && length.is_finite()).then(|| (u / length, v / length))
    };
    // Each end of each curve, with the direction from it into the curve.
    let mut ends: Vec<(Spot, Spot, usize)> = Vec::new();
    for (number, id) in path.iter().enumerate() {
        let curve = curves
            .iter()
            .find(|curve| curve.get("id") == Some(id))
            .ok_or("pipes along the curves of several sketches")?;
        let (Some(a), Some(b)) = (point(curve, "a"), point(curve, "b")) else {
            return Err(unreadable);
        };
        let (into_a, into_b) = match text(curve, "type") {
            Some("line") => (toward(a, b), toward(b, a)),
            Some("arc") => {
                let center = point(curve, "c").ok_or(unreadable)?;
                if (a.0 - center.0).hypot(a.1 - center.1) <= radius + 1e-9 {
                    return Err("pipes wider than a bend of their path");
                }
                // An arc runs counterclockwise from a to b.
                (
                    toward(center, a).map(|(u, v)| (-v, u)),
                    toward(center, b).map(|(u, v)| (v, -u)),
                )
            }
            _ => return Err("pipes along curves other than lines and arcs"),
        };
        let (Some(into_a), Some(into_b)) = (into_a, into_b) else {
            return Err(unreadable);
        };
        ends.push((a, into_a, number));
        ends.push((b, into_b, number));
    }
    let meets = |a: Spot, b: Spot| (a.0 - b.0).hypot(a.1 - b.1) < 1e-6;
    // The other end that meets this one, when exactly one does.
    let partner = |at: usize| -> Result<Option<usize>, &'static str> {
        let (spot, into, number) = *ends.get(at).ok_or(unreadable)?;
        let mut found = ends
            .iter()
            .enumerate()
            .filter(|(other, end)| *other != at && meets(end.0, spot));
        let Some((other, end)) = found.next() else {
            return Ok(None);
        };
        if found.next().is_some() || end.2 == number {
            return Err("pipes along a path that branches");
        }
        if into.0 * end.1 .0 + into.1 * end.1 .1 > -1.0 + 1e-9 {
            return Err("pipes along a path with a corner");
        }
        Ok(Some(other))
    };
    let mut loose = Vec::new();
    for at in 0..ends.len() {
        if partner(at)?.is_none() {
            loose.push(at);
        }
    }
    let [first, _] = loose.as_slice() else {
        return Err("pipes along anything but one open path");
    };
    // Every curve must hang together, from one loose end to the other.
    let mut at = *first;
    let mut passed = 1_usize;
    // The two ends of a curve are neighbors in the list.
    while let Some(next) = partner(at ^ 1)? {
        at = next;
        passed += 1;
        if passed > path.len() {
            return Err("pipes along anything but one open path");
        }
    }
    if passed != path.len() {
        return Err("pipes along anything but one open path");
    }
    ends.get(*first)
        .map(|(spot, into, _)| (*spot, *into))
        .ok_or(unreadable)
}

pub(crate) struct Lowering<'a> {
    parameters: &'a BTreeMap<String, String>,
    /// The sketch rows seen so far, by id.
    sketches: HashMap<String, Value>,
    made: usize,
    /// What is known exactly about the bodies.
    known: made::Known,
    /// The thicken steps by the name of the one surface body each takes.
    thickened: HashMap<String, Value>,
    /// The sketch drawn for a surface that a later step thickens, by that body's name.
    walls: HashMap<String, (Value, Value)>,
    /// The frames of the construction planes seen so far, by step id.
    datums: HashMap<String, Value>,
    /// Names in use, in lower case, as SolidWorks compares them.
    taken: BTreeSet<String>,
}

/// The one body name a list of `row` holds.
fn one_body(row: &Value, key: &str) -> Option<String> {
    match row.get(key)?.as_array()?.as_slice() {
        [Value::String(body)] => Some(body.clone()),
        _ => None,
    }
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
            datums: HashMap::new(),
            walls: HashMap::new(),
            known: made::Known::default(),
            thickened: rows
                .iter()
                .filter(|row| text(row, "type") == Some("thicken"))
                .filter_map(|row| Some((one_body(row, "bodies")?, row.clone())))
                .collect(),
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

    fn read_sketches(&self) -> shaped::Drawn<'_> {
        shaped::Drawn {
            sketches: &self.sketches,
            parameters: self.parameters,
        }
    }

    /// An emboss on the flat face its sketch lies on is a boss or a cut from that face.
    fn emboss(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        settings(
            row,
            &[
                "sketch",
                "profiles",
                "face",
                "depth",
                "deboss",
                "targets",
                "participants",
                "face_names",
            ],
            "embosses",
        )?;
        if row
            .get("profiles")
            .is_some_and(|p| !p.is_null() && text(p, "type") != Some("all"))
        {
            return Err(unsupported("embosses of selected sketch regions"));
        }
        let (at, normal, points) = self.read_sketches().emboss(row)?;
        self.positive(row, "depth", "embosses without a positive depth")?;
        let cut = row.get("deboss").and_then(Value::as_bool) == Some(true);
        let mut made = json!({"id": row.get("id"), "name": name, "type": "extrude",
            "sketch": row.get("sketch"),
            "extent": {"direction": "positive", "distance": row.get("depth")},
            "operation": if cut { "cut" } else { "join" }, "_of": name,
            "_emboss": {"at": at, "normal": normal, "points": points, "cut": cut}});
        Self::keep_bodies(row, &mut made);
        Ok(vec![made])
    }

    /// `row` without a selection of linked faces that takes every curve of its sketch, whose
    /// loops are then the faces' own.
    fn whole_links(&self, row: &Value) -> Value {
        let mut out = row.clone();
        let Some(profiles) = row.get("profiles") else {
            return out;
        };
        if text(profiles, "type") != Some("linked_faces") {
            return out;
        }
        let links = profiles.get("links").and_then(Value::as_array);
        let curves = row
            .get("sketch")
            .and_then(|id| self.sketches.get(&id.to_string()))
            .and_then(|sketch| sketch.get("sketch")?.get("curves")?.as_array());
        let whole = links.zip(curves).is_some_and(|(links, curves)| {
            curves
                .iter()
                .filter(|curve| curve.get("construction").and_then(Value::as_bool) != Some(true))
                .all(|curve| curve.get("link").is_some_and(|link| links.contains(link)))
        });
        if let (true, Some(out)) = (whole, out.as_object_mut()) {
            out.remove("profiles");
        }
        out
    }

    /// `row` without the sides of a selection of loops of lines, when every side named is the
    /// loop's inside and nothing else is drawn in it: the loops alone say the same.
    fn inward(&self, row: &Value) -> Value {
        let mut out = row.clone();
        if self.sides_inward(row) == Some(true) {
            if let Some(profiles) = out.get_mut("profiles").and_then(Value::as_object_mut) {
                profiles.remove("sides");
            }
        }
        out
    }

    fn sides_inward(&self, row: &Value) -> Option<bool> {
        type At = (f64, f64);
        let profiles = row.get("profiles")?;
        let loops = profiles.get("loops")?.as_array()?;
        let sides = profiles.get("sides")?.as_array()?;
        let geometry = self
            .sketches
            .get(&row.get("sketch")?.to_string())?
            .get("sketch")?;
        let points = geometry.get("points")?.as_array()?;
        let curves = geometry.get("curves")?.as_array()?;
        if loops.len() != sides.len() || curves.len() > 2_000 {
            return Some(false);
        }
        let end = |curve: &Value, key: &str| -> Option<At> {
            let index = usize::try_from(curve.get(key)?.as_u64()?).ok()?;
            match points.get(index)?.get("pos")?.as_array()?.as_slice() {
                [u, v] => Some((u.as_f64()?, v.as_f64()?)),
                _ => None,
            }
        };
        let line = |id: &Value| -> Option<(At, At)> {
            let curve = curves
                .iter()
                .find(|curve| curve.get("id") == Some(id))
                .filter(|curve| text(curve, "type") == Some("line"))?;
            Some((end(curve, "a")?, end(curve, "b")?))
        };
        // Whether a ray to the right of a point crosses the loop's lines an odd number of times.
        let within = |outline: &[(At, At)], (u, v): At| {
            outline
                .iter()
                .filter(|(a, b)| {
                    (a.1 > v) != (b.1 > v) && u < a.0 + (v - a.1) / (b.1 - a.1) * (b.0 - a.0)
                })
                .count()
                % 2
                == 1
        };
        for (ids, named) in loops.iter().zip(sides) {
            let ids = ids.as_array().filter(|ids| ids.len() <= 200)?;
            let outline = ids.iter().map(line).collect::<Option<Vec<_>>>()?;
            for side in named.as_array()? {
                let id = side.get("curve")?;
                if !ids.contains(id) {
                    return Some(false);
                }
                let (a, b) = line(id)?;
                let (du, dv) = (b.0 - a.0, b.1 - a.1);
                let step = match text(side, "side")? {
                    "left" => 1e-6,
                    "right" => -1e-6,
                    _ => return Some(false),
                };
                let beside = ((a.0 + b.0) / 2.0 - dv * step, (a.1 + b.1) / 2.0 + du * step);
                if !within(&outline, beside) {
                    return Some(false);
                }
            }
            let holds_more = curves.iter().any(|curve| {
                curve.get("construction").and_then(Value::as_bool) != Some(true)
                    && curve.get("id").is_none_or(|id| !ids.contains(id))
                    && ["a", "b", "c"]
                        .iter()
                        .filter_map(|key| end(curve, key))
                        .any(|at| within(&outline, at))
            });
            if holds_more {
                return Some(false);
            }
        }
        Some(true)
    }

    /// A surface extruded from one line and then thickened is a plain block: its sketch is
    /// drawn where the surface was made.
    fn surface(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let body = one_body(row, "body_names");
        let thicken = body.as_ref().and_then(|body| self.thickened.get(body));
        let (Some(body), Some(thicken)) = (body.clone(), thicken.cloned()) else {
            return Ok(vec![row.clone()]);
        };
        let mut plain = row.clone();
        if let Some(plain) = plain.as_object_mut() {
            plain.remove("whole_curves");
        }
        let what = "thickened surfaces of this kind";
        settings(&plain, &["sketch", "curves", "extent"], what)?;
        let extent = row.get("extent").ok_or_else(|| unsupported(what))?;
        settings(extent, &["direction", "distance", "convention"], what)?;
        let (plane, corners) = self.read_sketches().wall(row, &thicken)?;
        let mut drawing = Drawing::default();
        let ends = corners.map(|(u, v)| drawing.point(u, v));
        for (a, b) in ends.iter().zip(ends.iter().cycle().skip(1)) {
            drawing.line(*a, *b, false);
        }
        let geometry = json!({"points": drawing.points, "curves": drawing.curves,
            "constraints": []});
        let (sketch, id) = self.sketch(name, 1, plane, geometry);
        self.walls.insert(body, (id, extent.clone()));
        Ok(vec![sketch])
    }

    fn thicken(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let Some((sketch, extent)) = one_body(row, "bodies").and_then(|b| self.walls.remove(&b))
        else {
            return Ok(vec![row.clone()]);
        };
        settings(
            row,
            &["bodies", "thickness", "symmetric", "operation"],
            "thickened surfaces",
        )?;
        let mut made = json!({"id": row.get("id"), "name": name, "type": "extrude",
            "sketch": sketch, "extent": extent, "operation": Self::operation(row), "_of": name});
        Self::keep_bodies(row, &mut made);
        Ok(vec![made])
    }

    /// A sweep with a twist, a scale, or a rail, written from what its sketches fix.
    fn shaped_sweep(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let set = |key: &str| {
            row.get(key)
                .is_some_and(|v| !v.is_null() && v.as_array().is_none_or(|l| !l.is_empty()))
        };
        let shaping = ["twist", "scale", "rails"].map(set);
        let [twist, ..] = shaping;
        if !shaping.contains(&true) {
            return self.path_cut_down(row, name);
        }
        let what = "sweeps with these settings";
        let mut plain = row.clone();
        if let Some(plain) = plain.as_object_mut() {
            if plain.get("orientation").and_then(Value::as_str) == Some("perpendicular") {
                plain.remove("orientation");
            }
            plain.remove("whole_curves");
        }
        settings(
            &plain,
            &[
                "sketch",
                "profiles",
                "path_sketch",
                "path",
                "operation",
                "twist",
                "scale",
                "rails",
            ],
            "sweeps",
        )?;
        if shaping.iter().filter(|kind| **kind).count() != 1
            || row
                .get("profiles")
                .is_some_and(|p| !p.is_null() && text(p, "type") != Some("all"))
        {
            return Err(unsupported(what));
        }
        if twist {
            let (degrees, at) = self.read_sketches().twist(row)?;
            let mut made = row.clone();
            if let Some(made) = made.as_object_mut() {
                made.remove("twist");
                made.insert("_twist".to_owned(), json!({"degrees": degrees, "at": at}));
            }
            return self.path_cut_down(&made, name);
        }
        let end = self.read_sketches().taper(row)?.end;
        let mut drawing = Drawing::default();
        drawing.circle(end.at.0, end.at.1, end.radius);
        let (sketch, id) = self.drawn(name, 1, end.frame, drawing);
        let mut loft = json!({"id": row.get("id"), "name": name, "type": "loft",
            "sections": [{"sketch": row.get("sketch")}, {"sketch": id}],
            "operation": Self::operation(row), "_of": name});
        Self::keep_bodies(row, &mut loft);
        Ok(vec![sketch, loft])
    }

    /// A loft whose rails or centerline change nothing is the plain loft, and a section that
    /// is a point gets a sketch holding that point.
    fn shaped_loft(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let mut made = row.clone();
        let set = |key: &str| {
            row.get(key)
                .is_some_and(|v| !v.is_null() && v.as_array().is_none_or(|l| !l.is_empty()))
        };
        if set("rails") || set("centerline") {
            self.read_sketches().plain_loft(row)?;
            if let Some(made) = made.as_object_mut() {
                made.remove("rails");
                made.remove("centerline");
            }
        }
        let mut out = Vec::new();
        let sections = made.get_mut("sections").and_then(Value::as_array_mut);
        for section in sections.into_iter().flatten() {
            if section.get("point").is_none_or(Value::is_null) {
                continue;
            }
            let (plane, at) = self.read_sketches().section_point(section)?;
            let at_model = frame(Some(&plane), self.parameters)?.point(at);
            let geometry = json!({"points": [{"pos": [at.0, at.1]}], "curves": [],
                "constraints": []});
            let (mut sketch, id) = self.sketch(name, out.len() + 1, plane, geometry);
            if let Some(sketch) = sketch.as_object_mut() {
                sketch.insert("_dot".to_owned(), json!([at.0, at.1]));
            }
            out.push(sketch);
            *section = json!({"sketch": id, "_tip": at_model});
        }
        if !out.is_empty() {
            if let Some(made) = made.as_object_mut() {
                made.insert("_of".to_owned(), Value::String(name.to_owned()));
            }
        }
        out.push(made);
        Ok(out)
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
        let out = self.written(row)?;
        self.follow(row);
        Ok(out)
    }

    fn written(&mut self, row: &Value) -> Result<Vec<Value>, String> {
        let row = &self.placed_planes(row);
        let name = text(row, "name").unwrap_or("unnamed");
        match text(row, "type").unwrap_or("unknown") {
            "construction_plane" => {
                if let (Some(id), Ok(plane)) =
                    (row.get("id"), frame(row.get("plane"), self.parameters))
                {
                    self.datums.insert(id.to_string(), plane.row());
                }
                Ok(vec![row.clone()])
            }
            "sketch" => {
                if let Some(id) = row.get("id") {
                    self.sketches.insert(id.to_string(), row.clone());
                }
                Ok(vec![row.clone()])
            }
            "extrude" if row.get("thin").is_some_and(|thin| !thin.is_null()) => {
                self.thin_ring(row, name)
            }
            "extrude" | "revolve" => self.profiled(&self.inward(&self.whole_links(row)), name),
            "split" => self.split(row, name),
            "coil" => self.coil(row, name),
            "sweep" => self.shaped_sweep(row, name),
            "pattern" => self.pattern(row, name),
            "emboss" => self.emboss(row, name),
            "sheet_base" => self.sheet_base(row, name),
            "sheet_flange" => self.sheet_flange(row, name),
            "boss" => self.boss(row, name),
            "frame_member" => self.frame_member(row, name),
            "combine" => self.grown_combine(row, name),
            "boundary_fill" => self.boundary_fill(row, name),
            "parting_draft" => self.parting_draft(row, name),
            "vertex_chamfer" => self.vertex_chamfer(row, name),
            "delete_face" => self.delete_face(row, name),
            "dogbone" => self.dogbone(row, name),
            "transform_face" => self.transform_face(row, name),
            "surface_extrude" => self.surface(row, name),
            "thicken" => self.thicken(row, name),
            "loft" => {
                for section in row
                    .get("sections")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                {
                    self.all_regions_stay(section)?;
                }
                self.shaped_loft(row, name)
            }
            "box" => self.cuboid(row, name),
            "cylinder" => self.cylinder(row, name),
            "sphere" => self.sphere(row, name),
            "torus" => self.torus(row, name),
            "cone" => self.cone(row, name),
            "wedge" => self.wedge(row, name),
            "pipe" => self.pipe(row, name),
            "hole" => self.hole(row, name),
            "fillet" | "chamfer" => Ok(self.per_edge(row, name)),
            _ => Ok(vec![row.clone()]),
        }
    }

    /// `row` with its references to construction planes written out. A sketch directly on one
    /// keeps its step, to open on that plane.
    fn placed_planes(&self, row: &Value) -> Value {
        let mut out = row.clone();
        for key in ["plane", "neutral"] {
            let Some(plane) = row.get(key).filter(|plane| plane.is_object()) else {
                continue;
            };
            let written = datum::resolved(plane, &self.datums, 0);
            if written == *plane {
                continue;
            }
            if let Some(out) = out.as_object_mut() {
                let step = plane
                    .get("feature")
                    .filter(|_| key == "plane" && text(row, "type") == Some("sketch"));
                if let Some(step) = step {
                    out.insert("_plane_step".to_owned(), step.clone());
                }
                out.insert(key.to_owned(), written);
            }
        }
        out
    }

    /// A fillet with a radius for each edge, and a chamfer of two sizes, take one feature for
    /// each edge.
    fn per_edge(&mut self, row: &Value, name: &str) -> Vec<Value> {
        let radii = row
            .get("edge_radii")
            .and_then(Value::as_array)
            .filter(|radii| !radii.is_empty());
        let list = row.get("edges").and_then(Value::as_array);
        // Both at once is refused whole: which radius each edge takes is not saved.
        let split = match text(row, "type") {
            Some("fillet") => radii.is_some() && !edges::varies(row),
            _ => edges::uneven(row),
        };
        let Some(list) = list.filter(|list| split && radii.is_none_or(|r| r.len() == list.len()))
        else {
            return vec![row.clone()];
        };
        if radii.is_none() && list.len() < 2 {
            return vec![row.clone()];
        }
        let mut out = Vec::new();
        for (number, edge) in list.iter().enumerate() {
            let mut made = row.clone();
            if let Some(made) = made.as_object_mut() {
                made.remove("edge_radii");
                made.remove("edge_refs");
                made.insert("edges".to_owned(), json!([edge]));
                if let Some(radius) = radii.and_then(|radii| radii.get(number)) {
                    made.insert("radius".to_owned(), radius.clone());
                }
                if number > 0 {
                    let label = self.unused(format!("{name} edge {}", number + 1));
                    made.insert("name".to_owned(), Value::String(label));
                    made.insert("_of".to_owned(), Value::String(name.to_owned()));
                }
            }
            out.push(made);
        }
        out
    }

    /// A coil about an upright axis, as its base circle, its section in the plane of the axis,
    /// and the sweep of one along a helix on the other.
    fn coil(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "coils with these settings";
        only(
            row,
            &[
                "base",
                "axis",
                "diameter",
                "pitch",
                "turns",
                "section",
                "section_size",
                "position",
                "operation",
                "profiles",
                "participants",
                "targets",
            ],
            "coils",
        )?;
        let upright = row
            .get("axis")
            .is_none_or(|axis| vector(Some(axis)) == Some([0.0, 0.0, 1.0]));
        let base = coordinates(row.get("base"), self.parameters);
        let (true, Some(base)) = (upright, base) else {
            return Err(unsupported("coils about an axis other than Z"));
        };
        let diameter = self.positive(row, "diameter", what)?;
        let pitch = self.positive(row, "pitch", what)?;
        let turns = self.positive(row, "turns", what)?;
        let size = self.positive(row, "section_size", what)?;
        let position = row.get("position").and_then(Value::as_f64).unwrap_or(0.0);
        let radius = diameter / 2.0 + position * size / 2.0;
        let half = size / 2.0;
        if radius <= half || turns < 0.25 {
            return Err(unsupported(what));
        }
        let flat = Frame {
            origin: base,
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
        };
        // Turned as the XZ plane is; both sections look the same either way up.
        let across = Frame {
            origin: base,
            x: [1.0, 0.0, 0.0],
            y: [0.0, 0.0, -1.0],
        };
        let circle = |drawing: &mut Drawing, u: f64, radius: f64| {
            let center = drawing.point(u, 0.0);
            drawing
                .curves
                .push(json!({"id": 0, "type": "circle", "c": center, "r": radius,
                    "construction": false}));
        };
        let mut path = Drawing {
            points: Vec::new(),
            curves: Vec::new(),
        };
        circle(&mut path, 0.0, radius);
        let mut wire = Drawing {
            points: Vec::new(),
            curves: Vec::new(),
        };
        match text(row, "section") {
            None | Some("circular") => circle(&mut wire, radius, half),
            Some("square") => {
                let corners = [
                    (radius - half, -half),
                    (radius + half, -half),
                    (radius + half, half),
                    (radius - half, half),
                ]
                .map(|(u, v)| wire.point(u, v));
                let [a, b, c, d] = corners;
                for (from, to) in [(a, b), (b, c), (c, d), (d, a)] {
                    wire.line(from, to, false);
                }
            }
            Some(_) => return Err(unsupported("coils with a triangular section")),
        }
        let (path, path_id) = self.drawn(name, 1, flat, path);
        let (wire, wire_id) = self.drawn(name, 2, across, wire);
        let mut feature = json!({"id": row.get("id"), "name": name, "type": "coil",
            "operation": row.get("operation"), "body_names": row.get("body_names"),
            "_base": path_id, "_section": wire_id, "_pitch": pitch, "_turns_made": turns,
            "_at": along(along(base, [0.0, 1.0, 0.0], radius + half), [0.0, 0.0, 1.0], pitch / 4.0),
            "_of": name});
        Self::keep_bodies(row, &mut feature);
        if let Some(feature) = feature.as_object_mut() {
            feature.retain(|_, value| !value.is_null());
        }
        Ok(vec![path, wire, feature])
    }

    /// A thin extrusion of circles, as an extrusion of the rings between two circles.
    fn thin_ring(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "thin extrusions of anything but whole circles or one line";
        let thin = row.get("thin").and_then(Value::as_object);
        let thin = thin
            .filter(|thin| {
                thin.keys().all(|key| {
                    matches!(
                        key.as_str(),
                        "curves" | "side" | "thickness" | "whole_curves"
                    )
                })
            })
            .ok_or_else(|| unsupported("thin extrusions with these settings"))?;
        let thickness = thin
            .get("thickness")
            .and_then(Value::as_str)
            .ok_or_else(|| unsupported(what))?;
        let thickness = quantity(thickness, self.parameters, 0)?;
        let (out, into) = match thin.get("side").and_then(Value::as_str) {
            Some("inside") => (0.0, thickness),
            Some("outside") => (thickness, 0.0),
            None | Some("center") => (thickness / 2.0, thickness / 2.0),
            Some(_) => return Err(unsupported("thin extrusions with two thicknesses")),
        };
        let source = row
            .get("sketch")
            .and_then(|id| self.sketches.get(&id.to_string()))
            .ok_or_else(|| unsupported(what))?;
        let plane = source.get("plane").cloned().unwrap_or(Value::Null);
        let geometry = source.get("sketch");
        let list = |key: &str| {
            geometry
                .and_then(|geometry| geometry.get(key))
                .and_then(Value::as_array)
        };
        let (Some(curves), Some(points)) = (list("curves"), list("points")) else {
            return Err(unsupported(what));
        };
        let wanted = thin
            .get("curves")
            .and_then(Value::as_array)
            .filter(|wanted| !wanted.is_empty() && wanted.len() <= 100)
            .ok_or_else(|| unsupported(what))?;
        let mut drawing = Drawing {
            points: Vec::new(),
            curves: Vec::new(),
        };
        // One line with its thickness about it is a block with square ends.
        let line = match wanted.as_slice() {
            [id] => curves
                .iter()
                .find(|curve| curve.get("id") == Some(id))
                .filter(|curve| text(curve, "type") == Some("line")),
            _ => None,
        };
        let wanted = if let Some(line) = line {
            let end = |key: &str| -> Option<(f64, f64)> {
                let index = usize::try_from(line.get(key)?.as_u64()?).ok()?;
                match points.get(index)?.get("pos")?.as_array()?.as_slice() {
                    [u, v] => Some((u.as_f64()?, v.as_f64()?)),
                    _ => None,
                }
            };
            let (Some(a), Some(b)) = (end("a"), end("b")) else {
                return Err(unsupported(what));
            };
            let (du, dv) = (b.0 - a.0, b.1 - a.1);
            let long = du.hypot(dv);
            if thickness <= 0.0 || (out - into).abs() > 0.0 || long <= 1e-6 {
                return Err(unsupported("thin extrusions to one side of a line"));
            }
            let (su, sv) = (out * dv / long, -out * du / long);
            drawing.outline(&[
                (a.0 + su, a.1 + sv),
                (b.0 + su, b.1 + sv),
                (b.0 - su, b.1 - sv),
                (a.0 - su, a.1 - sv),
            ]);
            &[]
        } else {
            wanted.as_slice()
        };
        for id in wanted {
            let curve = curves
                .iter()
                .find(|curve| curve.get("id") == Some(id))
                .filter(|curve| text(curve, "type") == Some("circle"))
                .ok_or_else(|| unsupported(what))?;
            let center = curve
                .get("c")
                .and_then(Value::as_u64)
                .and_then(|index| points.get(usize::try_from(index).ok()?));
            let center = center
                .and_then(|point| point.get("pos")?.as_array())
                .and_then(|at| match at.as_slice() {
                    [u, v] => Some((u.as_f64()?, v.as_f64()?)),
                    _ => None,
                });
            let radius = curve.get("r").and_then(Value::as_f64);
            let (Some((u, v)), Some(radius)) = (center, radius) else {
                return Err(unsupported(what));
            };
            if thickness <= 0.0 || radius - into <= 0.0 {
                return Err(unsupported("thin extrusions thicker than their circle"));
            }
            let center = drawing.point(u, v);
            for radius in [radius + out, radius - into] {
                let number = drawing.curves.len();
                drawing.curves.push(
                    json!({"id": number, "type": "circle", "c": center, "r": radius,
                        "construction": false}),
                );
            }
        }
        let geometry = json!({"points": drawing.points, "curves": drawing.curves,
            "constraints": []});
        let (sketch, id) = self.sketch(name, 1, plane, geometry);
        self.sketches.insert(id.to_string(), sketch.clone());
        let mut feature = row.clone();
        if let Some(feature) = feature.as_object_mut() {
            feature.remove("thin");
            // Every contour as drawn, so that each ring keeps its hole.
            feature.remove("profiles");
            feature.insert("sketch".to_owned(), id);
            feature.insert("_of".to_owned(), Value::String(name.to_owned()));
        }
        let mut out = vec![sketch];
        out.extend(self.profiled(&feature, name)?);
        Ok(out)
    }

    /// A body split by a plane: each piece is what a copy of the body shares with a block on
    /// one side of the plane.
    fn split(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        // Half the side of a block, in mm; larger than any part a macro is written for.
        const REACH: f64 = 10_000.0;
        only(row, &["body", "plane"], "splits")?;
        let body = text(row, "body").ok_or_else(|| unsupported("splits of unnamed bodies"))?;
        let plane = frame(row.get("plane"), self.parameters)?;
        // The name the design saved for the second piece, which later steps use.
        let other = row
            .get("body_names")
            .and_then(Value::as_array)
            .and_then(|names| names.first())
            .and_then(Value::as_str)
            .map_or_else(|| format!("{body} (1)"), str::to_owned);
        let label = self.unused(format!("{name} copy"));
        let mut out = vec![json!({"id": self.id(), "name": label, "type": "move",
            "bodies": [body], "translate": ["0", "0", "0"], "copy": true,
            "body_names": [other], "_of": name})];
        // The piece on the normal's side keeps the body's name.
        for (number, (piece, side)) in [(body, "positive"), (other.as_str(), "negative")]
            .into_iter()
            .enumerate()
        {
            let mut drawing = Drawing {
                points: Vec::new(),
                curves: Vec::new(),
            };
            let corners = [
                (-REACH, -REACH),
                (REACH, -REACH),
                (REACH, REACH),
                (-REACH, REACH),
            ]
            .map(|(u, v)| drawing.point(u, v));
            let [a, b, c, d] = corners;
            for (from, to) in [(a, b), (b, c), (c, d), (d, a)] {
                drawing.line(from, to, false);
            }
            let (sketch, id) = self.drawn(name, number + 1, plane, drawing);
            out.push(sketch);
            let block = self.unused(format!("{name} block {}", number + 1));
            out.push(
                json!({"id": self.id(), "name": block, "type": "extrude", "sketch": id,
                "operation": "new_body", "body_names": [block],
                "extent": {"direction": side, "distance": decimal(REACH)}, "_of": name}),
            );
            let trim = self.unused(format!("{name} piece {}", number + 1));
            out.push(json!({"id": self.id(), "name": trim, "type": "combine",
                "operation": "intersect", "target": piece, "tools": [block],
                "_keep_name": piece, "_of": name}));
        }
        Ok(out)
    }

    /// A pattern along one straight line is a linear pattern. A rectangular one that is not
    /// evenly spaced going one way, or that skips copies, is a pattern of two for each copy.
    fn pattern(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let row = self.straight_pattern(row)?.unwrap_or_else(|| row.clone());
        let pattern = row
            .get("pattern")
            .filter(|pattern| text(pattern, "type") == Some("rectangular"));
        let Some(pattern) = pattern.filter(|pattern| spacing::unusual(pattern)) else {
            return Ok(vec![row]);
        };
        let layouts: Vec<Value> = match spacing::placed(pattern, self.parameters)? {
            spacing::Written::Grid([one, two]) => {
                let mut made = json!({"type": "rectangular"});
                for (number, grid) in [(1, one), (2, two)] {
                    let (Some((count, step)), Some(made)) = (grid, made.as_object_mut()) else {
                        continue;
                    };
                    let key = |stem: &str| format!("{stem}{number}");
                    let direction = pattern.get(key("dir")).cloned().unwrap_or(Value::Null);
                    made.insert(key("dir"), direction);
                    made.insert(key("count"), Value::String(count.to_string()));
                    made.insert(key("spacing"), Value::String(decimal(step)));
                }
                vec![made]
            }
            spacing::Written::Copies(copies) => copies
                .into_iter()
                .map(|(direction, step)| {
                    json!({"type": "rectangular", "dir1": direction, "count1": "2",
                        "spacing1": decimal(step)})
                })
                .collect(),
        };
        let mut out = Vec::new();
        for (number, layout) in layouts.into_iter().enumerate() {
            let mut made = row.clone();
            if let Some(made) = made.as_object_mut() {
                made.insert("pattern".to_owned(), layout);
                if number > 0 {
                    let label = self.unused(format!("{name} copy {}", number + 1));
                    made.insert("name".to_owned(), Value::String(label));
                    made.insert("_of".to_owned(), Value::String(name.to_owned()));
                }
            }
            out.push(made);
        }
        Ok(out)
    }

    /// A pattern along one line of a sketch, as a linear pattern.
    fn straight_pattern(&self, row: &Value) -> Result<Option<Value>, String> {
        let Some(pattern) = row
            .get("pattern")
            .filter(|pattern| text(pattern, "type") == Some("path"))
        else {
            return Ok(None);
        };
        let what = "patterns along a path";
        // How copies turn makes no difference along a straight line, and neither does where
        // the original sits on it.
        let known = pattern.as_object().is_some_and(|pattern| {
            pattern.iter().all(|(key, value)| {
                value.is_null()
                    || matches!(
                        key.as_str(),
                        "type"
                            | "path_sketch"
                            | "path"
                            | "count"
                            | "spacing"
                            | "extent"
                            | "flip"
                            | "orient"
                            | "follow_frame"
                            | "from_seed"
                            | "start"
                            | "start_fraction"
                    )
            })
        });
        let sketch = pattern
            .get("path_sketch")
            .and_then(|id| self.sketches.get(&id.to_string()));
        let (true, Some(sketch)) = (known, sketch) else {
            return Err(unsupported(what));
        };
        let Some([line]) = pattern
            .get("path")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        else {
            return Err(unsupported("patterns along a path of several curves"));
        };
        let geometry = sketch.get("sketch");
        let list = |key: &str| {
            geometry
                .and_then(|geometry| geometry.get(key))
                .and_then(Value::as_array)
        };
        let curve = list("curves")
            .and_then(|curves| curves.iter().find(|curve| curve.get("id") == Some(line)))
            .filter(|curve| text(curve, "type") == Some("line"))
            .ok_or_else(|| unsupported("patterns along a curved path"))?;
        let point = |key: &str| {
            let index = curve.get(key)?.as_u64()?;
            let at = list("points")?.get(usize::try_from(index).ok()?)?;
            match at.get("pos")?.as_array()?.as_slice() {
                [u, v] => Some((u.as_f64()?, v.as_f64()?)),
                _ => None,
            }
        };
        let (Some((u0, v0)), Some((u1, v1))) = (point("a"), point("b")) else {
            return Err(unsupported(what));
        };
        let plane = frame(sketch.get("plane"), self.parameters)?;
        let direction = unit(along(plane.x.map(|x| x * (u1 - u0)), plane.y, v1 - v0))
            .ok_or_else(|| unsupported(what))?;
        let value = |key: &str| {
            pattern
                .get(key)
                .and_then(Value::as_str)
                .ok_or_else(|| unsupported(what))
                .and_then(|expression| quantity(expression, self.parameters, 0))
        };
        let count = value("count")?;
        let mut step = value("spacing")?;
        if pattern.get("extent").and_then(Value::as_bool) == Some(true) && count > 1.0 {
            step /= count - 1.0;
        }
        let flip = pattern.get("flip").and_then(Value::as_bool) == Some(true);
        let direction = if flip {
            direction.map(|v| -v)
        } else {
            direction
        };
        let mut made = row.clone();
        if let Some(made) = made.as_object_mut() {
            made.insert(
                "pattern".to_owned(),
                json!({"type": "rectangular", "dir1": direction, "count1": decimal(count),
                    "spacing1": decimal(step)}),
            );
        }
        Ok(Some(made))
    }

    /// Sweeps and lofts take whole sketches, so "all" must fill no inner loop.
    fn all_regions_stay(&self, takes: &Value) -> Result<(), String> {
        let geometry = takes
            .get("sketch")
            .and_then(|id| self.sketches.get(&id.to_string()))
            .and_then(|sketch| sketch.get("sketch"));
        match geometry {
            Some(geometry) if regions::boundary(takes.get("profiles"), geometry)?.is_some() => {
                Err(unsupported("sweeps and lofts of some of a sketch's loops"))
            }
            _ => Ok(()),
        }
    }

    /// A sweep along some of a sketch's curves takes a copy of the sketch with only those.
    fn path_cut_down(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        self.all_regions_stay(row)?;
        let same = vec![row.clone()];
        let Some(source) = row
            .get("path_sketch")
            .and_then(|id| self.sketches.get(&id.to_string()))
            .cloned()
        else {
            return Ok(same);
        };
        let Some(path) = row.get("path").and_then(Value::as_array) else {
            return Ok(same);
        };
        let mut geometry = source.get("sketch").cloned().unwrap_or(Value::Null);
        let Some(curves) = geometry.get_mut("curves").and_then(Value::as_array_mut) else {
            return Ok(same);
        };
        // An entry may name a curve of another sketch, which the copy would not hold.
        let elsewhere = path
            .iter()
            .any(|entry| !curves.iter().any(|curve| curve.get("id") == Some(entry)));
        if elsewhere {
            return Err(unsupported("sweeps along the curves of several sketches"));
        }
        if path.is_empty() {
            return Ok(same);
        }
        let wanted = |curve: &Value| curve.get("id").is_some_and(|id| path.contains(id));
        let extra = curves.iter().any(|curve| {
            !wanted(curve) && curve.get("construction").and_then(Value::as_bool) != Some(true)
        });
        if !extra {
            return Ok(same);
        }
        curves.retain(wanted);
        if let Some(geometry) = geometry.as_object_mut() {
            geometry.insert("constraints".to_owned(), Value::Array(Vec::new()));
        }
        let plane = source.get("plane").cloned().unwrap_or(Value::Null);
        let (sketch, id) = self.sketch(name, 1, plane, geometry);
        let mut feature = row.clone();
        if let Some(feature) = feature.as_object_mut() {
            feature.insert("path_sketch".to_owned(), id);
            feature.insert("_of".to_owned(), Value::String(name.to_owned()));
        }
        Ok(vec![sketch, feature])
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
        let from = row
            .get("extent")
            .and_then(|e| e.get("from"))
            .filter(|from| !from.is_null());
        let mut start = match row.get("extent").and_then(|e| e.get("start_offset")) {
            None | Some(Value::Null) => 0.0,
            Some(Value::String(expression)) => quantity(expression, self.parameters, 0)?,
            Some(other) => other
                .as_f64()
                .ok_or_else(|| unsupported("extrusions that start off the sketch plane"))?,
        };
        // A start on a face is a start as far off the sketch plane as that face.
        let mut face = None;
        if let Some(from) = from {
            let what = "extrusions that start on this face";
            let at = vector(Some(from)).ok_or_else(|| unsupported(what))?;
            let base = frame(source.get("plane"), self.parameters)?;
            start += dot(along(at, base.origin, -1.0), base.normal());
            face = Some(json!([at, base.normal()]));
        }
        if keep.is_none() && start == 0.0 && face.is_none() {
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
        let (mut sketch, id) = self.sketch(name, 1, plane, geometry);
        if let (Some(face), Some(sketch)) = (face, sketch.as_object_mut()) {
            sketch.insert("_start_face".to_owned(), face);
        }
        let mut feature = row.clone();
        if let Some(feature) = feature.as_object_mut() {
            feature.insert("sketch".to_owned(), id);
            feature.remove("profiles");
            feature.insert("_of".to_owned(), Value::String(name.to_owned()));
            if let Some(extent) = feature.get_mut("extent").and_then(Value::as_object_mut) {
                extent.remove("start_offset");
                extent.remove("from");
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
        Self::keep_bodies(row, &mut feature);
        Ok(feature)
    }

    /// The settings about bodies that a step written in place of `row` keeps.
    fn keep_bodies(row: &Value, feature: &mut Value) {
        for key in ["body_names", "participants", "targets"] {
            if let (Some(value), Some(feature)) = (row.get(key), feature.as_object_mut()) {
                feature.insert(key.to_owned(), value.clone());
            }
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
                "participants",
                "targets",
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
            &[
                "base",
                "axis",
                "radius",
                "height",
                "operation",
                "participants",
                "targets",
            ],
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
        let keys = ["center", "radius", "operation", "participants", "targets"];
        settings(row, &keys, "spheres")?;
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
        Self::keep_bodies(row, &mut feature);
        Ok(vec![sketch, feature])
    }

    fn torus(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "tori with these settings";
        let keys = [
            "center",
            "major",
            "minor",
            "operation",
            "participants",
            "targets",
        ];
        settings(row, &keys, "tori")?;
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
        Self::keep_bodies(row, &mut feature);
        Ok(vec![sketch, feature])
    }

    /// A cone, or a cone cut short, as its half section turned about its axis.
    fn cone(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "cones with these settings";
        settings(
            row,
            &[
                "base",
                "axis",
                "radius",
                "top_radius",
                "height",
                "operation",
                "participants",
                "targets",
            ],
            "cones",
        )?;
        let base =
            coordinates(row.get("base"), self.parameters).ok_or_else(|| unsupported(what))?;
        let axis = match row.get("axis") {
            None | Some(Value::Null) => [0.0, 0.0, 1.0],
            Some(axis) => vector(Some(axis)).ok_or_else(|| unsupported(what))?,
        };
        let normal = unit(axis).ok_or_else(|| unsupported(what))?;
        let radius = self.size(row, "radius", what)?;
        let top = self.size(row, "top_radius", what)?;
        let height = self.positive(row, "height", what)?;
        if radius < 0.0 || top < 0.0 || radius + top <= 0.0 {
            return Err(unsupported(what));
        }
        let (x, _) = axes_for(normal).ok_or_else(|| unsupported(what))?;
        // The sketch's second axis is the cone's.
        let plane = Frame {
            origin: base,
            x,
            y: normal,
        };
        let mut profile = vec![(0.0, 0.0)];
        if radius > 0.0 {
            profile.push((radius, 0.0));
        }
        if top > 0.0 {
            profile.push((top, height));
        }
        profile.push((0.0, height));
        let mut drawing = Drawing::default();
        drawing.outline(&profile);
        // The closing side runs along the axis.
        let line = profile.len().saturating_sub(1);
        let (mut sketch, id) = self.drawn(name, 1, plane, drawing);
        if let Some(sketch) = sketch.as_object_mut() {
            sketch.insert("_one_side".to_owned(), Value::Bool(true));
        }
        let axis = json!({"type": "sketch_line", "curve": line});
        let mut feature = self.revolution(name, name.to_owned(), id, axis, Self::operation(row));
        Self::keep_bodies(row, &mut feature);
        Ok(vec![sketch, feature])
    }

    /// A box whose face at its far Y side spans its own X and Z ranges. Where one of those
    /// ranges is the box's, it is one prism; otherwise it is what two prisms have in common.
    fn wedge(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "wedges with these settings";
        if row.get("turn").is_some_and(|turn| !turn.is_null()) {
            return Err(unsupported("turned wedges"));
        }
        settings(
            row,
            &[
                "corner",
                "length",
                "width",
                "height",
                "top_x_min",
                "top_x_max",
                "top_z_min",
                "top_z_max",
                "operation",
                "participants",
                "targets",
            ],
            "wedges",
        )?;
        let [x, y, z] =
            coordinates(row.get("corner"), self.parameters).ok_or_else(|| unsupported(what))?;
        let length = self.positive(row, "length", what)?;
        let width = self.positive(row, "width", what)?;
        let height = self.positive(row, "height", what)?;
        let x0 = self.size(row, "top_x_min", what)?;
        let x1 = self.size(row, "top_x_max", what)?;
        let z0 = self.size(row, "top_z_min", what)?;
        let z1 = self.size(row, "top_z_max", what)?;
        if x1 < x0 || z1 < z0 {
            return Err(unsupported(what));
        }
        let same = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let x_kept = same(x0, 0.0) && same(x1, length);
        let z_kept = same(z0, 0.0) && same(z1, height);
        // Corners of a trapezoid from (0, 0) to (side, 0) below and `low` to `high` on top,
        // as (along the side, along Y).
        let trapezoid = |side: f64, low: f64, high: f64| {
            let mut corners = vec![(0.0, 0.0), (side, 0.0), (high, width)];
            if !same(low, high) {
                corners.push((low, width));
            }
            corners
        };
        // The prism along Z, drawn in X and Y from height `from`.
        let along_z = |from: f64| {
            (
                Frame {
                    origin: [x, y, z + from],
                    x: [1.0, 0.0, 0.0],
                    y: [0.0, 1.0, 0.0],
                },
                trapezoid(length, x0, x1),
            )
        };
        // The prism along X, drawn in Y and Z from `from`.
        let along_x = |from: f64| {
            let corners: Vec<(f64, f64)> = trapezoid(height, z0, z1)
                .into_iter()
                .map(|(up, out)| (out, up))
                .collect();
            (
                Frame {
                    origin: [x + from, y, z],
                    x: [0.0, 1.0, 0.0],
                    y: [0.0, 0.0, 1.0],
                },
                corners,
            )
        };
        if z_kept || x_kept {
            let ((plane, corners), depth): ((Frame, Vec<(f64, f64)>), f64) = if z_kept {
                (along_z(0.0), height)
            } else {
                (along_x(0.0), length)
            };
            let mut drawing = Drawing::default();
            drawing.outline(&corners);
            let (sketch, id) = self.drawn(name, 1, plane, drawing);
            let depth = Value::String(format!("{} mm", decimal(depth)));
            let feature = self.extrusion(name, name.to_owned(), id, &depth, row)?;
            return Ok(vec![sketch, feature]);
        }
        if Self::operation(row).as_str() != Some("new_body") {
            return Err(unsupported(
                "wedges slanted both ways that join, cut, or intersect",
            ));
        }
        let body = row
            .get("body_names")
            .and_then(Value::as_array)
            .and_then(|names| names.first())
            .and_then(Value::as_str)
            .map_or_else(|| self.unused(format!("{name} body")), str::to_owned);
        let other = self.unused(format!("{name} block"));
        let (low_z, high_z) = (z0.min(0.0), z1.max(height));
        let (low_x, high_x) = (x0.min(0.0), x1.max(length));
        let prisms = [
            (
                along_z(low_z),
                high_z - low_z,
                body.clone(),
                name.to_owned(),
            ),
            (along_x(low_x), high_x - low_x, other.clone(), other.clone()),
        ];
        let mut out = Vec::new();
        for (number, ((plane, corners), depth, made, label)) in prisms.into_iter().enumerate() {
            let mut drawing = Drawing::default();
            drawing.outline(&corners);
            let (sketch, id) = self.drawn(name, number + 1, plane, drawing);
            out.push(sketch);
            let depth = Value::String(format!("{} mm", decimal(depth)));
            let named = json!({"body_names": [made]});
            out.push(self.extrusion(name, label, id, &depth, &named)?);
        }
        let trim = self.unused(format!("{name} common"));
        out.push(json!({"id": self.id(), "name": trim, "type": "combine",
            "operation": "intersect", "target": body, "tools": [other],
            "_keep_name": body, "_of": name}));
        Ok(out)
    }

    /// A pipe as a circle, or a ring, at one end of its path, swept along it.
    fn pipe(&mut self, row: &Value, name: &str) -> Result<Vec<Value>, String> {
        let what = "pipes with these settings";
        settings(
            row,
            &[
                "path_sketch",
                "path",
                "diameter",
                "wall",
                "operation",
                "participants",
                "targets",
            ],
            "pipes",
        )?;
        let radius = self.positive(row, "diameter", what)? / 2.0;
        let bore = match row.get("wall") {
            None | Some(Value::Null) => None,
            Some(_) => {
                let wall = self.positive(row, "wall", what)?;
                if wall >= radius {
                    return Err(unsupported("pipes with a wall as thick as their radius"));
                }
                Some(radius - wall)
            }
        };
        let source = row
            .get("path_sketch")
            .and_then(|id| self.sketches.get(&id.to_string()))
            .ok_or_else(|| unsupported("pipes along anything but a sketch"))?;
        let plane = frame(source.get("plane"), self.parameters)?;
        let path = row
            .get("path")
            .and_then(Value::as_array)
            .filter(|path| !path.is_empty() && path.len() <= 200)
            .ok_or_else(|| unsupported("pipes without a chosen path"))?;
        let geometry = source.get("sketch").ok_or_else(|| unsupported(what))?;
        let (start, heading) = path_start(geometry, path, radius).map_err(unsupported)?;
        let origin = plane.point(start);
        let normal = unit(along(plane.x.map(|v| v * heading.0), plane.y, heading.1))
            .ok_or_else(|| unsupported(what))?;
        let (x, y) = axes_for(normal).ok_or_else(|| unsupported(what))?;
        let mut drawing = Drawing::default();
        drawing.circle(0.0, 0.0, radius);
        if let Some(bore) = bore {
            drawing.circle(0.0, 0.0, bore);
        }
        let (sketch, id) = self.drawn(name, 1, Frame { origin, x, y }, drawing);
        let mut feature = json!({"id": row.get("id"), "name": name, "type": "sweep",
            "sketch": id, "path_sketch": row.get("path_sketch"), "path": path,
            "operation": Self::operation(row), "_of": name});
        Self::keep_bodies(row, &mut feature);
        let mut out = vec![sketch];
        out.extend(self.path_cut_down(&feature, name)?);
        Ok(out)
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
                "participants",
                "references",
                "thread",
                "thread_depth",
                "thread_class",
                "hand",
                "auto_thread_diameter",
                "saved_drill_for",
            ],
            "holes",
        )?;
        // A thread that is only listed leaves the hole's shape as its saved diameter gives it.
        let thread = text(row, "thread");
        if row.get("auto_thread_diameter").and_then(Value::as_bool) == Some(true)
            && thread != text(row, "saved_drill_for")
        {
            return Err(unsupported("holes whose drill size follows their thread"));
        }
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
        let mut cut = json!({"operation": "cut"});
        if let (Some(bodies), Some(cut)) = (row.get("participants"), cut.as_object_mut()) {
            cut.insert("participants".to_owned(), bodies.clone());
        }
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
        let references = self.hole_references(row, &centers, spots.is_some())?;
        if let Some(first) = out.first_mut().and_then(Value::as_object_mut) {
            if !references.is_empty() {
                first.insert("_distances".to_owned(), Value::Array(references));
            }
            if let Some(thread) = thread {
                let note = format!(
                    "the SolidWorks macro drills this hole at its saved diameter and does not add \
                     the thread {thread}"
                );
                first.insert("_note".to_owned(), Value::String(note));
            }
        }
        // Every cut takes the bodies the hole names, also the one through all.
        for made in &mut out {
            if matches!(text(made, "type"), Some("extrude" | "revolve")) {
                Self::keep_bodies(&cut, made);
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

    /// The distances a hole is placed at from straight edges, which the macro measures again on
    /// the model: the saved center has to keep every one.
    fn hole_references(
        &self,
        row: &Value,
        centers: &[[f64; 3]],
        at_points: bool,
    ) -> Result<Vec<Value>, String> {
        let what = "holes placed from these references";
        let Some(references) = row.get("references").and_then(Value::as_array) else {
            return Ok(Vec::new());
        };
        if references.is_empty() {
            return Ok(Vec::new());
        }
        let center = match centers {
            [center] if !at_points && references.len() <= 2 => *center,
            _ => return Err(unsupported(what)),
        };
        references
            .iter()
            .map(|reference| {
                if reference.get("circle").is_some_and(|c| !c.is_null()) {
                    return Err(unsupported(what));
                }
                let edge = vector(reference.get("edge")).ok_or_else(|| unsupported(what))?;
                let distance = self.size(reference, "distance", what)?.abs();
                Ok(json!({"edge": edge, "center": center, "distance": distance}))
            })
            .collect()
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
