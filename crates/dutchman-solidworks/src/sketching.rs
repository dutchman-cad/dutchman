//! A sketch step: its curves on the design's plane, then its relations and dimensions.
use serde_json::Value;

use crate::assemble::{parts, Settings, State};
use crate::curves;
use crate::generate::{
    crosses, decimal, meters, radius_mm, string_variable, text, vector, AxisSpec, Extent, Plane,
    Procedure, Side,
};
use crate::planes::{self, SketchPlane, Turns};
use crate::relations::{self, Drawn};
use crate::splines;

/// A circle around a span's control points, which hold the whole span.
fn around(span: &[splines::Pole]) -> Extent {
    let count = span.len().max(1) as f64;
    let (x, y) = span
        .iter()
        .fold((0.0, 0.0), |(x, y), pole| (x + pole.0, y + pole.1));
    let middle = (x / count, y / count);
    let reach = span
        .iter()
        .map(|pole| (pole.0 - middle.0).hypot(pole.1 - middle.1))
        .fold(0.0, f64::max);
    Extent::Round(middle, reach)
}

impl State {
    pub(crate) fn sketch(
        &mut self,
        row: &Value,
        name: &str,
        slot: usize,
        axes: &[(usize, AxisSpec)],
        settings: &Settings<'_>,
    ) -> Result<Procedure, String> {
        let plane = SketchPlane::read(row.get("plane"), settings.parameters)?;
        let geometry = row.get("sketch").ok_or("the sketch has no geometry")?;
        let points: Vec<(f64, f64)> = geometry
            .get("points")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|point| {
                let pos = point.get("pos").and_then(Value::as_array);
                let coordinate =
                    |index: usize| pos.and_then(|pos| pos.get(index)).and_then(Value::as_f64);
                match (coordinate(0), coordinate(1)) {
                    (Some(u), Some(v)) => Ok(plane.sketch_point(u, v)),
                    _ => Err("a sketch point has no position".to_owned()),
                }
            })
            .collect::<Result<_, _>>()?;
        let at = |curve: &Value, key: &str| -> Result<(f64, f64), String> {
            curve
                .get(key)
                .and_then(Value::as_u64)
                .and_then(|index| usize::try_from(index).ok())
                .and_then(|index| points.get(index))
                .copied()
                .ok_or_else(|| {
                    "a sketch curve refers to a point the sketch does not have".to_owned()
                })
        };
        let turns = row.get("_turns").and_then(|turns| {
            Some(Turns {
                at: vector(turns.get("at"))?,
                along: vector(turns.get("along"))?,
            })
        });
        let point = |curve: &Value, key: &str| -> Result<String, String> {
            plane.turned_arguments(at(curve, key)?, turns)
        };
        let suffix = plane.suffix();
        let constraints = geometry
            .get("constraints")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let related = !constraints.is_empty();
        let mut lines = Vec::new();
        let mut entities = Vec::new();
        // The closed regions' curves, and the axes drawn so far (sketch coordinates, mm).
        let mut profile = Vec::new();
        let mut drawn = Vec::new();
        for curve in geometry
            .get("curves")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let construction = if curve.get("construction").and_then(Value::as_bool) == Some(true) {
                "True"
            } else {
                "False"
            };
            let axis = curve.get("id").and_then(|id| {
                axes.iter().find_map(|(slot, spec)| {
                    matches!(spec, AxisSpec::Curve(curve) if curve == id).then_some(*slot)
                })
            });
            let index = entities.len();
            let end = |key: &str| {
                curve
                    .get(key)
                    .and_then(Value::as_u64)
                    .and_then(|point| usize::try_from(point).ok())
            };
            // A curve that relations name is kept in `Segs`.
            let draw = |call: &str, seg: &str, arguments: String| {
                if related {
                    format!("    Set Segs({index}) = {seg}{suffix}({arguments})\n")
                } else {
                    format!("    {call}{suffix} {arguments}\n")
                }
            };
            let mut entity = Drawn {
                start: None,
                end: None,
                center: None,
            };
            let line = match text(curve, "type").unwrap_or("unknown") {
                "line" => {
                    let arguments = format!(
                        "{}, {}, {construction}",
                        point(curve, "a")?,
                        point(curve, "b")?
                    );
                    let ends = (at(curve, "a")?, at(curve, "b")?);
                    (entity.start, entity.end) = (end("a"), end("b"));
                    if let Some(axis) = axis {
                        drawn.push((axis, ends.0, ends.1));
                        let kept = if related {
                            format!("    Set Segs({index}) = Axes({axis})\n")
                        } else {
                            String::new()
                        };
                        format!("    Set Axes({axis}) = AxisLine{suffix}({arguments})\n{kept}")
                    } else {
                        if construction == "False" {
                            profile.push(Extent::Line(ends.0, ends.1));
                        }
                        draw("AddLine", "LineSeg", arguments)
                    }
                }
                "circle" => {
                    let center = point(curve, "c")?;
                    let radius = curve
                        .get("r")
                        .and_then(Value::as_f64)
                        .ok_or("a sketch circle has no radius")?;
                    if construction == "False" {
                        profile.push(Extent::Round(at(curve, "c")?, radius));
                    }
                    entity.center = end("c");
                    let arguments = format!("{center}, {}, {construction}", meters(radius)?);
                    draw("AddCircle", "CircleSeg", arguments)
                }
                "arc" => {
                    let (center, start, last) =
                        (point(curve, "c")?, point(curve, "a")?, point(curve, "b")?);
                    if construction == "False" {
                        profile.push(Extent::Round(at(curve, "c")?, radius_mm(curve, &points)?));
                    }
                    entity.center = end("c");
                    if start == last {
                        // A closed arc is the whole circle through its start point.
                        let radius = radius_mm(curve, &points)?;
                        let arguments = format!("{center}, {}, {construction}", meters(radius)?);
                        draw("AddCircle", "CircleSeg", arguments)
                    } else {
                        (entity.start, entity.end) = (end("a"), end("b"));
                        let arguments = format!("{center}, {start}, {last}, {construction}");
                        draw("AddArc", "ArcSeg", arguments)
                    }
                }
                "ellipse" => {
                    let (center, major) = (at(curve, "c")?, at(curve, "m")?);
                    let radius = curves::radius(curve)?;
                    let minor = curves::minor_end(center, major, radius)?;
                    if construction == "False" {
                        let reach = radius.max((major.0 - center.0).hypot(major.1 - center.1));
                        profile.push(Extent::Round(center, reach));
                    }
                    entity.center = end("c");
                    self.helpers.ellipse = true;
                    self.helpers.ellipse_at |= matches!(plane, SketchPlane::Made(_));
                    let arguments = format!(
                        "{}, {}, {}, {construction}",
                        point(curve, "c")?,
                        point(curve, "m")?,
                        plane.turned_arguments(minor, turns)?
                    );
                    draw("AddEllipse", "EllipseSeg", arguments)
                }
                "spline" | "conic" => {
                    let spans = splines::spans(curve, &points)?;
                    self.helpers.spline = true;
                    self.helpers.spline_at |= matches!(plane, SketchPlane::Made(_));
                    for span in &spans {
                        if construction == "False" {
                            profile.push(around(span));
                        }
                        lines.push(splines::draw_lines(plane, span, turns, construction)?);
                    }
                    // A spline is drawn as one curve for each span, which no relation names;
                    // the equations hold them where they are.
                    entities.push(None);
                    continue;
                }
                other => {
                    return Err(format!(
                        "{other} sketch curves are not supported yet in SolidWorks output"
                    ));
                }
            };
            entities.push(Some(entity));
            lines.push(line);
        }
        // Axes given as model lines are drawn as construction lines, when they lie in the plane.
        for (axis, spec) in axes {
            let AxisSpec::Line { origin, dir } = spec else {
                continue;
            };
            let Some((a, b)) = plane.axis_points(*origin, *dir) else {
                continue;
            };
            lines.push(format!(
                "    Set Axes({axis}) = AxisLine{suffix}({}, {}, True)\n",
                plane.turned_arguments(a, turns)?,
                plane.turned_arguments(b, turns)?
            ));
            drawn.push((*axis, a, b));
        }
        // A lowered sketch may state that it lies on one side, where its arcs' whole circles do not.
        let one_side = row.get("_one_side").and_then(Value::as_bool) == Some(true);
        for (axis, a, b) in drawn {
            let side = if one_side {
                Side::Positive
            } else {
                crosses(&profile, a, b)
            };
            self.placed.insert(axis, side);
        }
        // A loft's end point is drawn by itself.
        if let Some([u, v]) = row.get("_dot").and_then(Value::as_array).map(Vec::as_slice) {
            let (Some(u), Some(v)) = (u.as_f64(), v.as_f64()) else {
                return Err("a loft's end point has no position".to_owned());
            };
            let at = plane.turned_arguments(plane.sketch_point(u, v), turns)?;
            lines.push(format!("    AddDot{suffix} {at}\n"));
            self.helpers.dot = true;
            self.helpers.dot_at |= matches!(plane, SketchPlane::Made(_));
        }
        let mut head = Vec::new();
        let into = vector(row.get("_into"));
        let sides = vector(row.get("_sides"));
        let mut checks = Vec::new();
        if sides.is_some() {
            checks.push("    DrillSide = 0\n".to_owned());
        }
        for start in row
            .get("_on_faces")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let start = vector(Some(start)).ok_or("a hole has no start")?;
            let at = planes::model_point(start)?;
            checks.push(match (sides, into) {
                (Some([x, y, z]), _) => {
                    self.helpers.side = true;
                    format!(
                        "    TakeSide {at}, {}, {}, {}\n",
                        decimal(x),
                        decimal(y),
                        decimal(z)
                    )
                }
                (None, Some([x, y, z])) => {
                    self.helpers.entry = true;
                    format!(
                        "    RequireEntry {at}, {}, {}, {}\n",
                        decimal(x),
                        decimal(y),
                        decimal(z)
                    )
                }
                (None, None) => {
                    self.helpers.on_face = true;
                    format!("    RequireFace {at}\n")
                }
            });
            self.helpers.pick = true;
        }
        for reference in row
            .get("_distances")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let point = |key: &str| {
                vector(reference.get(key)).ok_or_else(|| "a hole has no reference".to_owned())
            };
            let distance = reference.get("distance").and_then(Value::as_f64);
            checks.push(format!(
                "    RequireDistance {}, {}, {}\n",
                planes::model_point(point("edge")?)?,
                planes::model_point(point("center")?)?,
                meters(distance.ok_or("a hole has no reference distance")?)?
            ));
            (self.helpers.pick, self.helpers.distance) = (true, true);
        }
        // A hole up to a point reaches it on one side only.
        if let Some(side) = row.get("_to_side").and_then(Value::as_i64) {
            checks.push(format!(
                "    If DrillSide <> {side} Then Fail \"a hole would drill away from where it ends\"\n"
            ));
        }
        // Many holes are checked in procedures of their own, ahead of the sketch.
        for (chunk, body) in parts(&mut checks).into_iter().enumerate() {
            let check = format!("HoleStarts{slot}Part{}", chunk + 1);
            head.push(format!("    {check}\n"));
            self.checks
                .push(format!("\nPrivate Sub {check}()\n{body}End Sub\n"));
        }
        if let Some(start) = row.get("_start_face").and_then(Value::as_array) {
            let (Some(at), Some(normal)) = (vector(start.first()), vector(start.get(1))) else {
                return Err("an extrusion has no face to start on".to_owned());
            };
            let [x, y, z] = normal;
            checks.push(format!(
                "    RequireStart {}, {}, {}, {}\n",
                planes::model_point(at)?,
                decimal(x),
                decimal(y),
                decimal(z)
            ));
            self.helpers.pick = true;
            self.helpers.start_face = true;
        }
        head.extend(checks);
        // A sketch on a construction plane that was made opens on that plane itself.
        let on_step = row
            .get("_plane_step")
            .and_then(|id| self.made.get(&id.to_string()))
            .copied();
        head.push(match plane {
            SketchPlane::Origin(Plane::Front) => "    OpenSketch\n".to_owned(),
            SketchPlane::Origin(Plane::Top) => "    OpenSketchOn 2\n".to_owned(),
            SketchPlane::Origin(Plane::Right) => "    OpenSketchOn 3\n".to_owned(),
            SketchPlane::Made(frame) => match on_step {
                Some(step) => planes::open_call(frame, turns)?.replacen(
                    "OpenSketchAt ",
                    &format!("OpenSketchOnPlane Made({step}), "),
                    1,
                ),
                None => planes::open_call(frame, turns)?,
            },
        });
        match plane {
            SketchPlane::Origin(plane) => self.helpers.planes |= plane != Plane::Front,
            SketchPlane::Made(_) => {
                self.helpers.made_planes = true;
                self.flips.insert(slot);
            }
        }
        if related {
            let fixed: Vec<bool> = geometry
                .get("points")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .map(|point| point.get("fixed").and_then(Value::as_bool) == Some(true))
                .collect();
            let made = relations::write(
                constraints,
                &entities,
                &points,
                &fixed,
                plane,
                settings.parameters,
                settings.equations,
            )?;
            head.extend(made.head);
            lines.extend(made.lines);
            self.helpers.relations = true;
            self.skipped += made.skipped;
            if made.skipped > 0 {
                self.notes.push((
                    name.to_owned(),
                    format!(
                        "the SolidWorks macro leaves out {} of this sketch's constraints",
                        made.skipped
                    ),
                ));
            }
        }
        let split = parts(&mut lines);
        head.extend(lines);
        let mut tail = vec![
            string_variable("Title", name),
            format!("    Set Made({slot}) = CloseSketch(Title)\n"),
        ];
        if matches!(plane, SketchPlane::Made(_)) {
            tail.push(format!("    Flips({slot}) = Turned\n"));
        }
        Ok(Procedure {
            head,
            helpers: split,
            tail,
        })
    }
}
