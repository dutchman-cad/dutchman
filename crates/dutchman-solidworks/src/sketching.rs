//! A sketch step: its curves on the design's plane, then its relations and dimensions.
use serde_json::Value;

use crate::assemble::{parts, Settings, State};
use crate::generate::{
    crosses, decimal, meters, radius_mm, string_variable, text, vector, AxisSpec, Extent, Plane,
    Procedure, Side,
};
use crate::planes::{self, SketchPlane, Turns};
use crate::relations::{self, Drawn};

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
        head.extend(checks);
        head.push(match plane {
            SketchPlane::Origin(Plane::Front) => "    OpenSketch\n".to_owned(),
            SketchPlane::Origin(Plane::Top) => "    OpenSketchOn 2\n".to_owned(),
            SketchPlane::Origin(Plane::Right) => "    OpenSketchOn 3\n".to_owned(),
            SketchPlane::Made(frame) => planes::open_call(frame, turns)?,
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
