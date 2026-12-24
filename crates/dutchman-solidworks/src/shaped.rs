//! Sweeps with a twist, a scale, or a rail, and lofts with guides, where the shape follows
//! from the sketches alone. Anything else about them is refused.
use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use crate::generate::{quantity, text, vector};
use crate::planes::{self, along, cross, dot, unit, Frame};

type Point = [f64; 3];

/// Lengths that differ by less than this, in mm, are the same.
const SAME: f64 = 1e-6;

/// The twist at which the macro looks for a corner, in degrees. It is small, so that the corner
/// of a profile turned the other way is somewhere else.
const LOOK: f64 = 7.0;

fn refused(what: &str) -> String {
    format!("{what} are not supported yet in SolidWorks output")
}

/// What the sketches and parameters of a history say.
pub(crate) struct Drawn<'a> {
    pub(crate) sketches: &'a HashMap<String, Value>,
    pub(crate) parameters: &'a BTreeMap<String, String>,
}

/// A circle of a sketch, in model space.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ring {
    pub(crate) frame: Frame,
    /// Its center, in the sketch's axes.
    pub(crate) at: (f64, f64),
    pub(crate) radius: f64,
}

impl Ring {
    fn center(&self) -> Point {
        self.frame.point(self.at)
    }
}

/// A sketch's plane, its curves other than construction, and its points.
struct Sheet<'a> {
    frame: Frame,
    curves: Vec<&'a Value>,
    points: Vec<&'a Value>,
}

impl Sheet<'_> {
    fn place(&self, index: Option<&Value>) -> Option<(f64, f64)> {
        let index = usize::try_from(index?.as_u64()?).ok()?;
        let pos = self.points.get(index)?.get("pos")?.as_array()?;
        Some((pos.first()?.as_f64()?, pos.get(1)?.as_f64()?))
    }

    /// The ends of a line in model space.
    fn line(&self, curve: &Value) -> Option<[Point; 2]> {
        (text(curve, "type") == Some("line")).then_some(())?;
        let a = self.frame.point(self.place(curve.get("a"))?);
        let b = self.frame.point(self.place(curve.get("b"))?);
        Some([a, b])
    }

    /// The one circle that is all of the sketch.
    fn ring(&self) -> Option<Ring> {
        let [curve] = self.curves.as_slice() else {
            return None;
        };
        (text(curve, "type") == Some("circle")).then_some(())?;
        Some(Ring {
            frame: self.frame,
            at: self.place(curve.get("c"))?,
            radius: curve.get("r")?.as_f64().filter(|r| *r > 0.0)?,
        })
    }
}

/// A sweep's straight path, from the profile's plane and square to it.
struct Run {
    start: Point,
    way: Point,
    length: f64,
}

fn minus(a: Point, b: Point) -> Point {
    along(a, b, -1.0)
}

fn length(a: Point) -> f64 {
    dot(a, a).sqrt()
}

/// What a tapered sweep is written as: a loft from its profile to this circle.
pub(crate) struct Taper {
    pub(crate) end: Ring,
}

impl Drawn<'_> {
    fn sheet(&self, id: Option<&Value>, what: &str) -> Result<Sheet<'_>, String> {
        let row = id
            .and_then(|id| self.sketches.get(&id.to_string()))
            .ok_or_else(|| refused(what))?;
        let frame = planes::frame(row.get("plane"), self.parameters)?;
        let list = |key: &str| {
            row.get("sketch")
                .and_then(|sketch| sketch.get(key))
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
        };
        Ok(Sheet {
            frame,
            curves: list("curves")
                .iter()
                .filter(|curve| curve.get("construction").and_then(Value::as_bool) != Some(true))
                .collect(),
            points: list("points").iter().collect(),
        })
    }

    /// The straight line a `{curves, sketch}` reference or a sweep's path names.
    fn named_line(&self, sketch: Option<&Value>, curves: Option<&Value>) -> Option<[Point; 2]> {
        let [wanted] = curves?.as_array()?.as_slice() else {
            return None;
        };
        let sheet = self.sheet(sketch, "lines").ok()?;
        let row = self.sketches.get(&sketch?.to_string())?;
        let curve = row
            .get("sketch")?
            .get("curves")?
            .as_array()?
            .iter()
            .find(|curve| curve.get("id") == Some(wanted))?;
        sheet.line(curve)
    }

    fn run(&self, row: &Value, profile: Frame, what: &str) -> Result<Run, String> {
        let ends = self
            .named_line(row.get("path_sketch"), row.get("path"))
            .ok_or_else(|| refused(what))?;
        let normal = profile.normal();
        let on_plane = |p: &Point| dot(minus(*p, profile.origin), normal).abs() < SAME;
        let [start, end] = match ends {
            [a, b] if on_plane(&a) => [a, b],
            [a, b] if on_plane(&b) => [b, a],
            _ => return Err(refused(what)),
        };
        let way = unit(minus(end, start)).ok_or_else(|| refused(what))?;
        if length(cross(way, normal)) > 1e-9 {
            return Err(refused(what));
        }
        Ok(Run {
            start,
            way,
            length: length(minus(end, start)),
        })
    }

    fn number(&self, row: &Value, key: &str) -> Option<f64> {
        match row.get(key) {
            Some(Value::String(expression)) => quantity(expression, self.parameters, 0).ok(),
            other => other?.as_f64(),
        }
    }

    /// A sweep of a circle on its straight path that is scaled, or follows one straight rail:
    /// its radius changes in proportion along the path, so it is the loft to the end circle.
    pub(crate) fn taper(&self, row: &Value) -> Result<Taper, String> {
        let scaled = row.get("scale").is_some_and(|scale| !scale.is_null());
        let what = if scaled {
            "sweeps with this scale"
        } else {
            "sweeps with rails of this kind"
        };
        let ring = self
            .sheet(row.get("sketch"), what)?
            .ring()
            .ok_or_else(|| refused(what))?;
        let run = self.run(row, ring.frame, what)?;
        if length(minus(ring.center(), run.start)) > SAME {
            return Err(refused(what));
        }
        // The end circle's plane is the profile's, moved along the path.
        let frame = Frame {
            origin: along(ring.frame.origin, run.way, run.length),
            ..ring.frame
        };
        let radius = if scaled {
            let scale = self.number(row, "scale").filter(|scale| *scale > 0.0);
            ring.radius * scale.ok_or_else(|| refused(what))?
        } else {
            let Some([rail]) = row
                .get("rails")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
            else {
                return Err(refused(what));
            };
            let [a, b] = self
                .named_line(rail.get("sketch"), rail.get("curves"))
                .ok_or_else(|| refused(what))?;
            let height = |p: Point| dot(minus(p, run.start), run.way);
            let [low, high] = if height(a).abs() < SAME {
                [a, b]
            } else {
                [b, a]
            };
            let out = |p: Point| along(minus(p, run.start), run.way, -height(p));
            let (first, last) = (out(low), out(high));
            let in_line =
                length(cross(first, last)) < SAME * ring.radius.max(1.0) && dot(first, last) > 0.0;
            if height(low).abs() > SAME
                || (height(high) - run.length).abs() > SAME
                || (length(first) - ring.radius).abs() > SAME
                || !in_line
            {
                return Err(refused(what));
            }
            length(last)
        };
        Ok(Taper {
            end: Ring {
                frame,
                at: ring.at,
                radius,
            },
        })
    }

    /// A twisted sweep of a polygon along its straight path: the signed twist in degrees, by
    /// the right hand about the way of travel, and a point on the corner farthest from the path
    /// a little way along.
    pub(crate) fn twist(&self, row: &Value) -> Result<(f64, Point), String> {
        let what = "sweeps with this twist";
        let degrees = text(row, "twist")
            .and_then(|twist| crate::expr::angle(twist, self.parameters).ok())
            .or_else(|| row.get("twist").and_then(Value::as_f64))
            .filter(|degrees| degrees.abs() >= 0.1 && degrees.abs() <= 3600.0)
            .ok_or_else(|| refused(what))?;
        let sheet = self.sheet(row.get("sketch"), what)?;
        let run = self.run(row, sheet.frame, what)?;
        let mut corners = Vec::new();
        for curve in &sheet.curves {
            let ends = sheet.line(curve).ok_or_else(|| refused(what))?;
            corners.extend(ends.map(|p| minus(p, run.start)));
        }
        let far = corners
            .iter()
            .copied()
            .max_by(|a, b| length(*a).total_cmp(&length(*b)))
            .filter(|far| length(*far) > SAME)
            .ok_or_else(|| refused(what))?;
        let look = (degrees.abs() / 2.0).min(LOOK);
        let turned = |v: Point, by: f64| {
            let (sine, cosine) = by.to_radians().sin_cos();
            along(v.map(|c| c * cosine), cross(run.way, v), sine)
        };
        // A corner exactly twice the look away would hold the point for either hand.
        let either = [-2.0 * look, 2.0 * look].iter().any(|by| {
            let other = turned(far, *by);
            corners.iter().any(|c| length(minus(*c, other)) < 1e-3)
        });
        if either {
            return Err(refused(what));
        }
        let way = run.length * look / degrees.abs();
        let at = along(
            along(run.start, run.way, way),
            turned(far, look.copysign(degrees)),
            1.0,
        );
        Ok((degrees, at))
    }

    /// Whether the rails or the centerline of a loft leave it as the plain loft of its two
    /// sections.
    pub(crate) fn plain_loft(&self, row: &Value) -> Result<(), String> {
        let rails = row
            .get("rails")
            .and_then(Value::as_array)
            .filter(|rails| !rails.is_empty());
        let center = row.get("centerline").filter(|line| !line.is_null());
        let what = if rails.is_some() {
            "lofts with rails that shape them"
        } else {
            "lofts with a centerline that shapes them"
        };
        let Some([first, last]) = row
            .get("sections")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        else {
            return Err(refused(what));
        };
        let low = self.sheet(first.get("sketch"), what)?;
        let high = self.sheet(last.get("sketch"), what)?;
        let normal = low.frame.normal();
        let apart = dot(minus(high.frame.origin, low.frame.origin), normal);
        if length(cross(normal, high.frame.normal())) > 1e-9 || apart.abs() <= SAME {
            return Err(refused(what));
        }
        let height = |p: Point| dot(minus(p, low.frame.origin), normal);
        // A line's ends, the one on the first section's plane first.
        let across = |line: &Value| -> Option<[Point; 2]> {
            let [a, b] = self.named_line(line.get("sketch"), line.get("curves"))?;
            let [a, b] = if height(a).abs() < SAME {
                [a, b]
            } else {
                [b, a]
            };
            (height(a).abs() < SAME && (height(b) - apart).abs() < SAME).then_some([a, b])
        };
        match (rails, center) {
            (None, Some(line)) => {
                let [a, b] = across(line).ok_or_else(|| refused(what))?;
                if length(cross(minus(b, a), normal)) > SAME {
                    return Err(refused(what));
                }
            }
            // Straight rails that are lines of the cone between two coaxial circles.
            (Some(rails), None) => {
                let (Some(low), Some(high)) = (low.ring(), high.ring()) else {
                    return Err(refused(what));
                };
                if length(cross(minus(high.center(), low.center()), normal)) > SAME {
                    return Err(refused(what));
                }
                for rail in rails {
                    let [a, b] = across(rail).ok_or_else(|| refused(what))?;
                    let (out, end) = (minus(a, low.center()), minus(b, high.center()));
                    let in_line =
                        length(cross(out, end)) < SAME * low.radius.max(1.0) && dot(out, end) > 0.0;
                    if (length(out) - low.radius).abs() > SAME
                        || (length(end) - high.radius).abs() > SAME
                        || !in_line
                    {
                        return Err(refused(what));
                    }
                }
            }
            _ => return Err(refused(what)),
        }
        Ok(())
    }

    /// An emboss on the flat face its sketch lies on: points of the profile that all have to be
    /// on that face, and the sketch plane's normal.
    pub(crate) fn emboss(&self, row: &Value) -> Result<(Point, Point, Vec<Point>), String> {
        let what = "embosses of this kind";
        let sheet = self.sheet(row.get("sketch"), what)?;
        // A face named as a whole side is round, as a cylinder's wall is.
        let round = row
            .get("face_names")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|name| name.as_str().is_some_and(|name| name.ends_with(":side")));
        if round {
            return Err(refused("embosses on curved faces"));
        }
        let at = row
            .get("face")
            .and_then(|face| vector(face.get("at")))
            .ok_or_else(|| refused(what))?;
        let normal = sheet.frame.normal();
        if dot(minus(at, sheet.frame.origin), normal).abs() > SAME {
            return Err(refused("embosses from a sketch off their face"));
        }
        let mut points = Vec::new();
        for curve in &sheet.curves {
            if let Some(ends) = sheet.line(curve) {
                points.extend(ends);
                continue;
            }
            let circle = (text(curve, "type") == Some("circle"))
                .then(|| sheet.place(curve.get("c")))
                .flatten();
            let radius = curve.get("r").and_then(Value::as_f64);
            let (Some((u, v)), Some(r)) = (circle, radius) else {
                return Err(refused(what));
            };
            let around = [(u + r, v), (u, v + r), (u - r, v), (u, v - r)];
            points.extend(around.map(|p| sheet.frame.point(p)));
        }
        if points.is_empty() || points.len() > 200 {
            return Err(refused(what));
        }
        Ok((at, normal, points))
    }

    /// The rectangle a thickened extrusion of one line fills, seen along the extrusion: its
    /// plane and corners, and how the extrusion runs. SolidCraft thickens toward the line's
    /// direction crossed with the extrusion's.
    pub(crate) fn wall(
        &self,
        surface: &Value,
        thicken: &Value,
    ) -> Result<(Value, [(f64, f64); 4]), String> {
        let what = "thickened surfaces of this kind";
        let sheet = self.sheet(surface.get("sketch"), what)?;
        let row = surface
            .get("sketch")
            .and_then(|id| self.sketches.get(&id.to_string()))
            .ok_or_else(|| refused(what))?;
        let ends = surface
            .get("curves")
            .and_then(Value::as_array)
            .filter(|curves| curves.len() == 1)
            .and_then(|curves| curves.first())
            .and_then(|wanted| {
                let curve = sheet
                    .curves
                    .iter()
                    .find(|curve| curve.get("id") == Some(wanted))?;
                (text(curve, "type") == Some("line")).then_some(())?;
                Some((sheet.place(curve.get("a"))?, sheet.place(curve.get("b"))?))
            });
        let (a, b) = ends.ok_or_else(|| refused(what))?;
        let thickness = self
            .number(thicken, "thickness")
            .filter(|thickness| *thickness > 0.0 && thickness.is_finite())
            .ok_or_else(|| refused(what))?;
        if thicken.get("symmetric").and_then(Value::as_bool) == Some(true) {
            return Err(refused("surfaces thickened both ways"));
        }
        let way = surface
            .get("extent")
            .and_then(|extent| text(extent, "direction"));
        let sign = match way {
            None | Some("positive") => 1.0,
            Some("negative") => -1.0,
            Some(_) => return Err(refused(what)),
        };
        let (du, dv) = (b.0 - a.0, b.1 - a.1);
        let long = du.hypot(dv);
        if long <= SAME || !long.is_finite() {
            return Err(refused(what));
        }
        let (su, sv) = (sign * thickness * dv / long, -sign * thickness * du / long);
        let plane = row.get("plane").cloned().unwrap_or(Value::Null);
        Ok((plane, [a, b, (b.0 + su, b.1 + sv), (a.0 + su, a.1 + sv)]))
    }

    /// Where the point a loft section names is, with the plane of its sketch.
    pub(crate) fn section_point(&self, section: &Value) -> Result<(Value, (f64, f64)), String> {
        let what = "lofts with these sections";
        let wanted = section.get("point").ok_or_else(|| refused(what))?;
        let row = section
            .get("sketch")
            .and_then(|id| self.sketches.get(&id.to_string()))
            .ok_or_else(|| refused(what))?;
        let sheet = self.sheet(section.get("sketch"), what)?;
        let index = sheet
            .points
            .iter()
            .position(|point| point.get("id") == Some(wanted))
            .map(|index| Value::from(index as u64))
            .or_else(|| Some(wanted.clone()));
        let at = sheet.place(index.as_ref()).ok_or_else(|| refused(what))?;
        Ok((row.get("plane").cloned().unwrap_or(Value::Null), at))
    }
}
