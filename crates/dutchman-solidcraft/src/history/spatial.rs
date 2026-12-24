//! Spatial (3D) sketches, as SolidCraft sketch features with "3D Sketch" on.
//!
//! SolidCraft stores a 3D sketch as a sketch whose `view.three_d` is set and whose drawn
//! geometry is a list of wires: each has `fit` points, a dense `pts` polyline that carries the
//! geometry, its coordinate `space`, and, for an exact arc, its center, normal, radius and ends.
//! Lines, exact arcs, full circles (as two half arcs), ellipses, NURBS curves and points are
//! written at their solved positions. An arc of more than one turn becomes arcs of at most half a
//! turn, end to end. An ellipse and a NURBS curve have no exact wire: each becomes a dense
//! polyline of the exact curve with fit points along it, and the report states how far from the
//! curve it may lie. Relations to model edges and vertices, unsupported constraints, surfaces and
//! source-native geometry are not carried. Targets from 0.44 also carry the neutral relations
//! supported by the wire solver; older targets retain the solved-geometry representation.

mod constraints;
pub(super) mod profile;

use std::collections::BTreeMap;

use dutchman_core::{Report, Severity};
use serde_json::{json, Value};

use super::sketch::{cross, dot, minus, number, unit, v3, PARALLEL, V3};
use super::{name, Context};

/// Largest angle (degrees) one segment of a tessellated arc spans.
const ARC_STEP: f64 = 2.0;

/// The most fit points written on a curve.
const MAX_FIT: usize = 64;

/// How far (mm) the polyline of an ellipse may lie from the ellipse.
const ELLIPSE_CHORD: f64 = 1e-3;

/// The most polyline segments one piece of an ellipse gets. Only an ellipse larger than about
/// 300 m needs more to stay within [`ELLIPSE_CHORD`]; the report states what it got.
const MAX_ELLIPSE_SEGMENTS: usize = 20_000;

/// The most turns of one arc that are written as pieces.
const MAX_TURNS: f64 = 64.0;

/// How far apart (mm) the ends of two curves may be and still be one point of the source: the
/// linear tolerance a Fusion design states for itself.
const WELD: f64 = 1e-5;

/// A mapped 3D sketch, as later features refer to it.
#[derive(Clone)]
pub(crate) struct Mapped {
    /// The SolidCraft sketch feature's id.
    pub(crate) feature: u64,
    /// The SolidCraft wires each source entity became, in order, by its id.
    pub(crate) wires: BTreeMap<String, Vec<String>>,
}

/// SolidCraft wires as they are built.
#[derive(Default)]
struct Builder {
    wires: Vec<Value>,
    shapes: BTreeMap<String, Vec<String>>,
    /// Wire ID to vector position, shared by relation and endpoint lookups.
    wire_indices: BTreeMap<String, usize>,
    #[cfg(test)]
    indexed_lookups: std::cell::Cell<usize>,
    lines: u64,
    points: u64,
    /// Entities written as polylines of an exact curve, and construction entities written solid.
    splines: usize,
    construction: usize,
    /// Ellipses and elliptical arcs written as polylines.
    ellipses: usize,
    /// How far (mm) the polylines of splines and of ellipses lie from their curves, at most.
    spline_chord: f64,
    ellipse_chord: f64,
    /// Arcs of more than one turn.
    coiled: usize,
}

impl Builder {
    fn wire_by_id(&self, id: &str) -> Option<&Value> {
        #[cfg(test)]
        self.indexed_lookups.set(self.indexed_lookups.get() + 1);
        self.wires.get(*self.wire_indices.get(id)?)
    }

    fn wire(&mut self, entity: &str, fit: &[V3], pts: &[V3], arc: Option<Value>) {
        self.lines += 1;
        let id = format!("w{}", self.lines);
        let mut wire = json!({"id": id, "fit": fit, "pts": pts, "space": "component"});
        if let (Some(arc), Some(fields)) = (arc, wire.as_object_mut()) {
            fields.insert("arc".to_owned(), arc);
        }
        self.wire_indices.insert(id.clone(), self.wires.len());
        self.wires.push(wire);
        self.shapes.entry(entity.to_owned()).or_default().push(id);
    }

    /// Moves the ends of lines and polylines that lie within [`WELD`] of another curve's end
    /// onto it, and returns how many moved and the largest move. SolidCraft joins drawn ends
    /// only when they are within a much smaller distance. An exact arc keeps its ends, so the
    /// others move to it. Two arcs, and a line no longer than a few times the distance, stay.
    fn weld(&mut self) -> (usize, f64) {
        struct Tip {
            wire: usize,
            last: bool,
            at: V3,
            fixed: bool,
        }
        let read = |value: Option<&Value>| {
            value.and_then(|value| serde_json::from_value::<V3>(value.clone()).ok())
        };
        let mut tips = Vec::new();
        for (index, wire) in self.wires.iter().enumerate() {
            let Some(pts) = wire
                .get("pts")
                .and_then(Value::as_array)
                .filter(|pts| pts.len() > 1)
            else {
                continue;
            };
            let (Some(start), Some(end)) = (read(pts.first()), read(pts.last())) else {
                continue;
            };
            let short = pts.len() == 2 && apart(start, end) <= 10.0 * WELD;
            let fixed = short || wire.get("arc").is_some();
            for (last, at) in [(false, start), (true, end)] {
                tips.push(Tip {
                    wire: index,
                    last,
                    at,
                    fixed,
                });
            }
        }
        tips.sort_by_key(|tip| !tip.fixed);
        let cell = |at: V3| at.map(|v| (v / WELD).floor() as i64);
        let mut anchors: Vec<V3> = Vec::new();
        let mut cells: BTreeMap<[i64; 3], Vec<usize>> = BTreeMap::new();
        let (mut moved, mut farthest) = (0_usize, 0.0_f64);
        for tip in tips {
            let [x, y, z] = cell(tip.at);
            let mut nearest: Option<(f64, V3)> = None;
            for near in 0..27_i64 {
                let key = [
                    x.saturating_add(near % 3 - 1),
                    y.saturating_add(near / 3 % 3 - 1),
                    z.saturating_add(near / 9 - 1),
                ];
                for anchor in cells.get(&key).into_iter().flatten() {
                    let Some(at) = anchors.get(*anchor) else {
                        continue;
                    };
                    let gap = apart(tip.at, *at);
                    if gap <= WELD && nearest.is_none_or(|(best, _)| gap < best) {
                        nearest = Some((gap, *at));
                    }
                }
            }
            let Some((gap, at)) = nearest else {
                cells.entry([x, y, z]).or_default().push(anchors.len());
                anchors.push(tip.at);
                continue;
            };
            if tip.fixed || gap <= constraints::JOIN {
                continue;
            }
            let Some(wire) = self.wires.get_mut(tip.wire) else {
                continue;
            };
            for key in ["fit", "pts"] {
                let points = wire.get_mut(key).and_then(Value::as_array_mut);
                let point = points.and_then(|points| {
                    if tip.last {
                        points.last_mut()
                    } else {
                        points.first_mut()
                    }
                });
                if let Some(point) = point {
                    *point = json!(at);
                }
            }
            moved += 1;
            farthest = farthest.max(gap);
        }
        (moved, farthest)
    }

    fn point(&mut self, entity: &str, at: V3) {
        self.points += 1;
        let id = format!("q{}", self.points);
        self.wire_indices.insert(id.clone(), self.wires.len());
        self.wires
            .push(json!({"id": id, "fit": [at], "pts": [at], "space": "component"}));
        self.shapes.entry(entity.to_owned()).or_default().push(id);
    }
}

/// The distance between two points.
fn apart(a: V3, b: V3) -> f64 {
    let along = minus(a, b);
    dot(along, along).sqrt()
}

/// A length in mm for a report, rounded up to two figures so it is never understated.
fn within(length: f64) -> String {
    if !(length.is_finite() && length > 0.0) {
        return "0 mm".to_owned();
    }
    let decimals = (1.0 - length.log10().floor()).clamp(0.0, 9.0);
    let scale = 10_f64.powf(decimals);
    let text = format!("{:.*}", decimals as usize, (length * scale).ceil() / scale);
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text.as_str()
    };
    format!("{text} mm")
}

/// Maps a `spatial_sketch` feature whose operation is `definition`.
pub(crate) fn map(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    report: &mut Report,
) -> Result<Value, String> {
    let sketch_id = definition
        .get("sketch")
        .and_then(Value::as_str)
        .ok_or("the 3D sketch it binds is not resolved")?;
    let sketch = ctx
        .row("spatial_sketches", sketch_id)
        .ok_or("the 3D sketch it binds is missing")?;
    let id = ctx.id();
    let name = name(feature)
        .or_else(|| sketch.get("name").and_then(Value::as_str))
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Sketch{id}"));
    let subject = format!("3D sketch \"{name}\"");

    let mut builder = Builder::default();
    let mut dropped: BTreeMap<String, usize> = BTreeMap::new();
    // Curves and points written that no longer follow the model geometry they came from.
    let (mut frozen_curves, mut frozen_points) = (0_usize, 0_usize);
    for entity in ctx
        .arena("spatial_sketch_entities")
        .iter()
        .filter(|entity| entity.get("sketch").and_then(Value::as_str) == Some(sketch_id))
    {
        let Some(entity_id) = entity.get("id").and_then(Value::as_str) else {
            continue;
        };
        let geometry = entity.get("geometry").unwrap_or(&Value::Null);
        let before = builder.wires.len();
        match entity_geometry(entity_id, geometry, &mut builder) {
            Ok(()) => {}
            Err(why) => {
                *dropped.entry(why).or_default() += 1;
            }
        }
        if builder.wires.len() > before
            && entity.get("frozen").and_then(Value::as_bool) == Some(true)
        {
            if geometry.get("kind").and_then(Value::as_str) == Some("point") {
                frozen_points += 1;
            } else {
                frozen_curves += 1;
            }
        }
        if builder.wires.len() > before
            && entity.get("construction").and_then(Value::as_bool) == Some(true)
        {
            builder.construction += 1;
        }
    }
    let (welded, farthest) = builder.weld();
    if welded > 0 {
        report.push(
            Severity::Info,
            subject.clone(),
            format!(
                "{welded} curve {} moved by up to {} to meet the curve next to {}, as the source \
                 joins them",
                if welded == 1 { "end" } else { "ends" },
                within(farthest),
                if welded == 1 { "it" } else { "them" },
            ),
        );
    }
    for (why, count) in &dropped {
        report.push(
            Severity::Degraded,
            subject.clone(),
            format!(
                "{count} {} left out: {why}",
                if *count == 1 { "curve" } else { "curves" }
            ),
        );
    }
    let frozen = frozen_curves + frozen_points;
    if frozen > 0 {
        let what = match (frozen_curves, frozen_points) {
            (1, 0) => "curve",
            (_, 0) => "curves",
            (0, 1) => "point",
            (0, _) => "points",
            _ => "curves and points",
        };
        let after = if frozen == 1 {
            "it; it does"
        } else {
            "them; they do"
        };
        let note = format!(
            "{frozen} 3D sketch {what} made from model geometry kept where the source last \
             solved {after} not follow model changes"
        );
        report.push(Severity::Info, subject.clone(), note.clone());
        ctx.frozen_notes.insert(id, (subject.clone(), note));
    }
    if builder.splines > 0 {
        report.push(
            Severity::Info,
            subject.clone(),
            format!(
                "{} written as {}, within about {} of {}; moving a fit point redraws a curve as a \
                 SolidCraft spline",
                if builder.splines == 1 {
                    "1 spline".to_owned()
                } else {
                    format!("{} splines", builder.splines)
                },
                if builder.splines == 1 {
                    "a dense curve through the source curve"
                } else {
                    "dense curves through the source curves"
                },
                within(builder.spline_chord),
                if builder.splines == 1 { "it" } else { "them" },
            ),
        );
    }
    if builder.ellipses > 0 {
        report.push(
            Severity::Info,
            subject.clone(),
            format!(
                "{} written as {} within {} of {}, because a SolidCraft 3D sketch has no exact \
                 ellipse; moving a fit point redraws a curve as a SolidCraft spline",
                if builder.ellipses == 1 {
                    "1 ellipse or elliptical arc".to_owned()
                } else {
                    format!("{} ellipses or elliptical arcs", builder.ellipses)
                },
                if builder.ellipses == 1 {
                    "a dense curve"
                } else {
                    "dense curves"
                },
                within(builder.ellipse_chord),
                if builder.ellipses == 1 { "it" } else { "them" },
            ),
        );
    }
    if builder.coiled > 0 {
        report.push(
            Severity::Info,
            subject.clone(),
            format!(
                "{} of more than one turn written as arcs of up to half a turn, end to end",
                if builder.coiled == 1 {
                    "1 arc".to_owned()
                } else {
                    format!("{} arcs", builder.coiled)
                },
            ),
        );
    }
    if builder.construction > 0 {
        report.push(
            Severity::Info,
            subject.clone(),
            format!(
                "{} construction curve{} drawn as ordinary 3D geometry",
                builder.construction,
                if builder.construction == 1 { "" } else { "s" }
            ),
        );
    }
    let legacy_constraints = ctx
        .arena("spatial_sketch_constraints")
        .iter()
        .filter(|row| row.get("sketch").and_then(Value::as_str) == Some(sketch_id))
        .count();
    let modern = ctx.target_version >= crate::SolidCraftVersion::V0_44_0;
    if !modern && legacy_constraints > 0 {
        report.push(
            Severity::Info,
            subject.clone(),
            format!(
                "{legacy_constraints} constraint{} not carried: the geometry is written at its solved \
                 positions, and links to model edges and vertices are not kept",
                if legacy_constraints == 1 { "" } else { "s" }
            ),
        );
    }

    let constraints = modern.then(|| constraints::map(sketch_id, &subject, &builder, ctx, report));

    let mut out = sketch_feature(id, &name, &builder);
    ctx.spatial.insert(
        sketch_id.to_owned(),
        Mapped {
            feature: id,
            wires: builder.shapes,
        },
    );
    if let Some(constraints) = constraints {
        if let Some(sketch) = out.get_mut("sketch").and_then(Value::as_object_mut) {
            if let Some(counters) = sketch
                .get_mut("counters")
                .and_then(Value::as_object_mut)
                .filter(|_| !constraints.is_empty())
            {
                counters.insert("k".to_owned(), json!(constraints.len()));
            }
            sketch.insert("wire_constraints".to_owned(), json!(constraints));
            sketch.insert("wires_joined".to_owned(), json!(true));
        }
    }
    Ok(out)
}

/// The two ends of an open curve, each with the direction the curve runs there when it states
/// it exactly, or `None` for a closed one. A line and an arc state it themselves. An ellipse
/// states it by its axes, and a spline by the first and last leg of its control polygon.
pub(super) fn ends(geometry: &Value) -> Result<Option<[super::circular_section::End; 2]>, String> {
    use super::circular_section::End;
    let mut builder = Builder::default();
    entity_geometry("path", geometry, &mut builder)?;
    let (Some(first), Some(last)) = (builder.wires.first(), builder.wires.last()) else {
        return Ok(None);
    };
    let points = |wire: &Value| wire.get("pts").and_then(Value::as_array).cloned();
    let (Some(first), Some(last)) = (points(first), points(last)) else {
        return Err("a path curve without points".to_owned());
    };
    let at = |point: Option<&Value>| {
        point.and_then(|point| serde_json::from_value::<V3>(point.clone()).ok())
    };
    let (Some(start), Some(end)) = (at(first.first()), at(last.last())) else {
        return Err("its path has a curve without ends".to_owned());
    };
    // A full turn is written in pieces that end where they start.
    if builder.wires.len() > 1 && apart(start, end) <= WELD {
        return Ok(None);
    }
    let kind = geometry.get("kind").and_then(Value::as_str);
    let curved = matches!(kind, Some("ellipse" | "nurbs"));
    let along = match kind {
        Some("line") => [Some(minus(end, start)); 2],
        Some("arc") => Circle::read(geometry).ok().map_or([None; 2], |circle| {
            [start, end].map(|p| Some(cross(circle.normal, minus(p, circle.center))))
        }),
        Some("ellipse") => Ellipse::read(geometry).ok().map_or([None; 2], |ellipse| {
            [start, end].map(|p| Some(ellipse.along(p)))
        }),
        Some("nurbs") if geometry.get("range").is_none_or(Value::is_null) => {
            Spline::read(geometry.get("curve")).map_or([None; 2], |spline| spline.legs())
        }
        _ => [None; 2],
    };
    let [from, to] = along;
    Ok(Some([
        End {
            at: start,
            along: from,
            curved,
        },
        End {
            at: end,
            along: to,
            curved,
        },
    ]))
}

/// The whole edge a line or an arc of less than one turn draws, or `None` for another curve.
pub(super) fn edge(geometry: &Value) -> Option<super::blend::DrawnEdge> {
    let about = match geometry.get("kind").and_then(Value::as_str)? {
        "line" => None,
        "arc" => {
            let circle = Circle::read(geometry).ok()?;
            let sweep =
                number(geometry.get("end_angle"))? - number(geometry.get("start_angle"))?;
            let normal = if sweep < 0.0 {
                circle.normal.map(|v| -v)
            } else {
                circle.normal
            };
            Some((circle.center, normal))
        }
        _ => return None,
    };
    let [start, end] = ends(geometry).ok().flatten()?;
    Some(super::blend::DrawnEdge {
        ends: (start.at, end.at),
        about,
    })
}

/// The SolidCraft 3D sketch feature holding the builder's wires.
fn sketch_feature(id: u64, name: &str, builder: &Builder) -> Value {
    json!({
        "id": id,
        "name": name,
        "type": "sketch",
        "suppressed": false,
        "plane": {"type": "origin", "name": "XY"},
        "sketch": {
            "points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true}],
            "curves": [],
            "constraints": [],
            "counters": {"q": builder.points, "w": builder.lines},
            "view": {"three_d": true},
            "wires": builder.wires,
        },
    })
}

/// A 3D sketch feature of `edges`, each in the geometry form of a spatial sketch entity, and
/// the wires it holds in their order. Every edge must be written.
pub(super) fn path_sketch(id: u64, edges: &[Value]) -> Result<(Value, Vec<String>), String> {
    let mut builder = Builder::default();
    for edge in edges {
        entity_geometry("path", edge, &mut builder)?;
    }
    builder.weld();
    let wires = builder
        .shapes
        .remove("path")
        .ok_or("its path has no curves")?;
    Ok((sketch_feature(id, &format!("Path{id}"), &builder), wires))
}

/// The wires one entity's `geometry` becomes, or why none.
fn entity_geometry(entity: &str, geometry: &Value, builder: &mut Builder) -> Result<(), String> {
    let kind = geometry
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("native");
    match kind {
        "point" => {
            let at = v3(geometry.get("position")).ok_or("a point without a position")?;
            builder.point(entity, at);
        }
        "line" => {
            let a = v3(geometry.get("start")).ok_or("a line without a start")?;
            let b = v3(geometry.get("end")).ok_or("a line without an end")?;
            builder.wire(entity, &[a, b], &[a, b], None);
        }
        "circle" => {
            let circle = Circle::read(geometry)?;
            let start = circle.angle0;
            // Two half arcs: SolidCraft's arc is a start, a through point and an end.
            for half in 0..2 {
                let from = start + f64::from(half) * std::f64::consts::PI;
                circle.arc(entity, from, from + std::f64::consts::PI, builder);
            }
        }
        "arc" => {
            let circle = Circle::read(geometry)?;
            let a = number(geometry.get("start_angle")).ok_or("an arc without a start angle")?;
            let b = number(geometry.get("end_angle")).ok_or("an arc without an end angle")?;
            let pieces = turns(a, b)?;
            builder.coiled += usize::from(pieces.len() > 2);
            for (from, to) in pieces {
                circle.arc(entity, from, to, builder);
            }
        }
        "ellipse" => {
            let ellipse = Ellipse::read(geometry)?;
            let angle = |key: &str| geometry.get(key).filter(|angle| !angle.is_null());
            let pieces = match (angle("start_angle"), angle("end_angle")) {
                (None, None) => turns(0.0, std::f64::consts::TAU)?,
                (a, b) => turns(
                    number(a).ok_or("an elliptical arc without a start angle")?,
                    number(b).ok_or("an elliptical arc without an end angle")?,
                )?,
            };
            builder.ellipses += 1;
            builder.coiled += usize::from(pieces.len() > 2);
            for (from, to) in pieces {
                ellipse.arc(entity, from, to, builder);
            }
        }
        "nurbs" => {
            let mut spline = Spline::read(geometry.get("curve"))?;
            if let Some(range) = geometry.get("range").filter(|range| !range.is_null()) {
                let bound = |index: usize| {
                    number(range.get(index)).ok_or("a trimmed spline without its interval")
                };
                spline.trim(bound(0)?, bound(1)?)?;
            }
            let (fit, pts) = spline.trace(None)?;
            if fit.len() > 2 || pts.len() > 2 {
                builder.splines += 1;
                builder.spline_chord = builder.spline_chord.max(spline.chord()?);
            }
            builder.wire(entity, &fit, &pts, None);
        }
        "nurbs_surface" => return Err("a surface drawn in the 3D sketch is not a curve".to_owned()),
        "native" => {
            let native = geometry
                .get("native_kind")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            return Err(format!("source geometry \"{native}\" has no neutral form"));
        }
        "not_carried" => {
            let why = geometry.get("why").and_then(Value::as_str);
            return Err(why
                .unwrap_or("its geometry is not supported yet")
                .to_owned());
        }
        other => {
            return Err(format!(
                "{} geometry is not mapped",
                other.replace('_', " ")
            ))
        }
    }
    Ok(())
}

/// The pieces an arc from angle `a` to `b` is written in: itself, two half turns for one full
/// turn, and equal pieces of at most half a turn for more. An empty interval is a full turn.
fn turns(a: f64, b: f64) -> Result<Vec<(f64, f64)>, String> {
    use std::f64::consts::{PI, TAU};
    let sweep = b - a;
    if !sweep.is_finite() {
        return Err("a 3D sketch arc whose angles are not numbers".to_owned());
    }
    if sweep != 0.0 && sweep.abs() < TAU - 1e-9 {
        return Ok(vec![(a, b)]);
    }
    let (count, step) = if sweep.abs() <= TAU + 1e-9 {
        (2, if sweep < 0.0 { -PI } else { PI })
    } else if sweep.abs() <= MAX_TURNS * TAU + 1e-9 {
        let count = (sweep.abs() / PI - 1e-9).ceil();
        (count as u32, sweep / count)
    } else {
        return Err(format!(
            "3D sketch arcs of more than {MAX_TURNS} turns are not supported yet"
        ));
    };
    Ok((0..count)
        .map(|piece| {
            let from = a + f64::from(piece) * step;
            (from, from + step)
        })
        .collect())
}

/// An ellipse in model space: its center, unit axes and radii. Angle zero is on the major axis,
/// and a point is `center + major cos t + minor sin t`.
struct Ellipse {
    center: V3,
    major: V3,
    minor: V3,
    radii: [f64; 2],
}

impl Ellipse {
    fn read(geometry: &Value) -> Result<Self, String> {
        let center = v3(geometry.get("center")).ok_or("an ellipse without a center")?;
        let normal = v3(geometry.get("normal"))
            .and_then(unit)
            .ok_or("an ellipse without a normal")?;
        let major = v3(geometry.get("major_direction"))
            .and_then(unit)
            .ok_or("an ellipse without a major axis")?;
        if dot(normal, major).abs() > PARALLEL.sqrt() {
            return Err("an ellipse whose major axis is not in its plane".to_owned());
        }
        let minor = unit(cross(normal, major)).ok_or("an ellipse without a minor axis")?;
        let radius = |key: &str| number(geometry.get(key)).filter(|radius| *radius > 0.0);
        let radii = radius("major_radius")
            .zip(radius("minor_radius"))
            .ok_or("an ellipse without its two radii")?;
        Ok(Ellipse {
            center,
            major,
            minor,
            radii: radii.into(),
        })
    }

    fn at(&self, angle: f64) -> V3 {
        let (sin, cos) = angle.sin_cos();
        let [a, b] = self.radii;
        super::sketch::along(
            super::sketch::along(self.center, a * cos, self.major),
            b * sin,
            self.minor,
        )
    }

    /// The direction the ellipse runs at its point `p`, with its angle growing.
    fn along(&self, p: V3) -> V3 {
        let [a, b] = self.radii;
        let from = minus(p, self.center);
        let (cos, sin) = (dot(from, self.major) / a, dot(from, self.minor) / b);
        super::sketch::along(self.major.map(|v| -a * sin * v), b * cos, self.minor)
    }

    /// A polyline following the signed interval from `from` to `to`. Between two samples `step`
    /// apart, the chord lies within `r step² / 8` of the curve, with `r` the larger radius: the
    /// curve's second derivative is nowhere larger than that radius.
    fn arc(&self, entity: &str, from: f64, to: f64, builder: &mut Builder) {
        let sweep = to - from;
        let [a, b] = self.radii;
        let largest = a.max(b);
        let step = (8.0 * ELLIPSE_CHORD / largest)
            .sqrt()
            .min(ARC_STEP.to_radians());
        let segments = ((sweep.abs() / step).ceil() as usize).clamp(8, MAX_ELLIPSE_SEGMENTS);
        let along = |count: usize| -> Vec<V3> {
            (0..=count)
                .map(|i| self.at(from + sweep * i as f64 / count as f64))
                .collect()
        };
        let fits = ((sweep.abs() / (std::f64::consts::PI / 8.0)).ceil() as usize).clamp(4, 32);
        let chord = largest * (sweep / segments as f64).powi(2) / 8.0;
        builder.ellipse_chord = builder.ellipse_chord.max(chord);
        builder.wire(entity, &along(fits), &along(segments), None);
    }
}

/// A circle in model space: its center, unit normal and in-plane axes, and radius.
struct Circle {
    center: V3,
    normal: V3,
    x: V3,
    y: V3,
    radius: f64,
    /// The parameter zero of a full circle (its reference direction).
    angle0: f64,
}

impl Circle {
    fn read(geometry: &Value) -> Result<Self, String> {
        let center = v3(geometry.get("center")).ok_or("a circle without a center")?;
        let normal = v3(geometry.get("normal"))
            .and_then(unit)
            .ok_or("a circle without a normal")?;
        let x = v3(geometry.get("reference_direction"))
            .and_then(unit)
            .ok_or("a circle without a reference direction")?;
        let y = unit(cross(normal, x)).ok_or("a circle whose reference lies along its normal")?;
        let radius = number(geometry.get("radius"))
            .filter(|radius| *radius > 0.0)
            .ok_or("a circle without a radius")?;
        Ok(Circle {
            center,
            normal,
            x,
            y,
            radius,
            angle0: 0.0,
        })
    }

    fn at(&self, angle: f64) -> V3 {
        let (sin, cos) = angle.sin_cos();
        [0, 1, 2].map(|i| {
            self.center.get(i).copied().unwrap_or(0.0)
                + self.radius
                    * (cos * self.x.get(i).copied().unwrap_or(0.0)
                        + sin * self.y.get(i).copied().unwrap_or(0.0))
        })
    }

    /// An exact arc following the signed parameter interval from `from` to `to`.
    fn arc(&self, entity: &str, from: f64, to: f64, builder: &mut Builder) {
        let segments = ((to - from).abs().to_degrees() / ARC_STEP)
            .ceil()
            .clamp(8.0, 720.0) as usize;
        let pts: Vec<V3> = (0..=segments)
            .map(|i| self.at(from + (to - from) * i as f64 / segments as f64))
            .collect();
        let (start, end) = (self.at(from), self.at(to));
        let arc = json!({
            "center": self.center,
            "normal": if to < from { self.normal.map(|v| -v) } else { self.normal },
            "radius": self.radius,
            "start": start,
            "end": end,
        });
        builder.wire(
            entity,
            &[start, self.at((from + to) / 2.0), end],
            &pts,
            Some(arc),
        );
    }
}

/// Fit points and a dense polyline of a NURBS curve given as CADIR JSON. `samples` sets the
/// polyline's steps in each polynomial piece, for a caller that measures along it.
pub(super) fn nurbs(
    curve: Option<&Value>,
    samples: Option<usize>,
) -> Result<(Vec<V3>, Vec<V3>), String> {
    Spline::read(curve)?.trace(samples)
}

const UNEVALUATED: &str = "a spline that cannot be evaluated";

/// A NURBS curve given as CADIR JSON, and the interval of it that is drawn.
struct Spline {
    degree: usize,
    knots: Vec<f64>,
    points: Vec<V3>,
    weights: Vec<f64>,
    rational: bool,
    periodic: bool,
    /// The curve's own parameter range.
    domain: [f64; 2],
    /// The drawn part. On a periodic curve it may run past the end of the domain, by less than
    /// one period.
    drawn: [f64; 2],
}

impl Spline {
    fn read(curve: Option<&Value>) -> Result<Self, String> {
        let curve = curve.ok_or("a spline without its NURBS data")?;
        let degree = curve
            .get("degree")
            .and_then(Value::as_u64)
            .and_then(|degree| usize::try_from(degree).ok())
            .filter(|degree| *degree >= 1)
            .ok_or("a spline whose degree is not valid")?;
        let poles = curve.get("poles").ok_or("a spline without poles")?;
        let rows = poles
            .get("points")
            .and_then(Value::as_array)
            .ok_or("a spline without poles")?;
        let rational = poles.get("kind").and_then(Value::as_str) == Some("rational");
        let mut points: Vec<V3> = Vec::with_capacity(rows.len());
        let mut weights: Vec<f64> = Vec::with_capacity(rows.len());
        for row in rows {
            points.push(
                v3(if rational {
                    row.get("point")
                } else {
                    Some(row)
                })
                .ok_or("a spline with a malformed pole")?,
            );
            weights.push(if rational {
                number(row.get("weight"))
                    .filter(|w| *w > 0.0)
                    .ok_or("a spline with a non-positive weight")?
            } else {
                1.0
            });
        }
        let knots: Vec<f64> = curve
            .get("knots")
            .and_then(Value::as_array)
            .ok_or("a spline without knots")?
            .iter()
            .map(Value::as_f64)
            .collect::<Option<_>>()
            .ok_or("a spline with malformed knots")?;
        let count = points.len();
        let fits = degree
            .checked_add(1)
            .and_then(|order| order.checked_add(count));
        if count <= degree || Some(knots.len()) != fits {
            return Err("a spline whose knots do not fit its poles".to_owned());
        }
        if knots.windows(2).any(|pair| pair.first() > pair.get(1)) {
            return Err("a spline whose knots decrease".to_owned());
        }
        let (Some(&lo), Some(&hi)) = (knots.get(degree), knots.get(count)) else {
            return Err("a spline whose knots do not fit its poles".to_owned());
        };
        if !lo.is_finite() || !hi.is_finite() || hi <= lo {
            return Err("a spline with an empty parameter range".to_owned());
        }
        Ok(Spline {
            degree,
            knots,
            points,
            weights,
            rational,
            periodic: curve.get("periodic").and_then(Value::as_bool) == Some(true),
            domain: [lo, hi],
            drawn: [lo, hi],
        })
    }

    /// Draws only the interval from `a` to `b`. A periodic curve may start anywhere and pass its
    /// seam, when it really closes there.
    fn trim(&mut self, a: f64, b: f64) -> Result<(), String> {
        let outside = || "a trimmed spline whose interval is outside the spline".to_owned();
        let [lo, hi] = self.domain;
        let period = hi - lo;
        let slack = 1e-9 * period;
        if !(a.is_finite() && b.is_finite() && b - a > slack) {
            return Err("a trimmed spline of no length".to_owned());
        }
        if a >= lo - slack && b <= hi + slack {
            self.drawn = [a.max(lo), b.min(hi)];
            return Ok(());
        }
        if !self.periodic || b - a > period + slack {
            return Err(outside());
        }
        let ends = self.at(lo).zip(self.at(hi)).ok_or(UNEVALUATED)?;
        if apart(ends.0, ends.1) > WELD {
            return Err(outside());
        }
        let shift = ((a - lo) / period).floor() * period;
        let start = (a - shift).clamp(lo, hi);
        self.drawn = [start, start + (b - a).min(period)];
        Ok(())
    }

    fn at(&self, t: f64) -> Option<V3> {
        let [lo, hi] = self.domain;
        let [_, last] = self.drawn;
        // Only a drawn part that passes the seam goes on from the start of the domain.
        let t = if last > hi && t > hi {
            t - (hi - lo)
        } else {
            t
        };
        spline_point(self.degree, &self.knots, &self.points, &self.weights, t)
    }

    /// The distinct knot values that bound the polynomial pieces of the drawn interval.
    fn breaks(&self) -> Vec<f64> {
        let [lo, hi] = self.domain;
        let [from, to] = self.drawn;
        let period = hi - lo;
        let inside = |knot: &&f64| **knot > lo && **knot < hi;
        let mut breaks = vec![from];
        let own = self.knots.iter().filter(inside).copied();
        let again = self.knots.iter().filter(inside).map(|knot| knot + period);
        for knot in own.chain([hi]).chain(again) {
            if knot > from
                && knot < to
                && breaks
                    .last()
                    .is_none_or(|last| knot - last > 1e-12 * period)
            {
                breaks.push(knot);
            }
        }
        breaks.push(to);
        breaks
    }

    fn is_polyline(&self) -> bool {
        self.degree == 1 && !self.rational
    }

    /// The polyline's steps in each of `pieces` polynomial pieces.
    fn steps(&self, pieces: usize, samples: Option<usize>) -> usize {
        if self.is_polyline() {
            1
        } else {
            samples.unwrap_or_else(|| (512 / pieces.max(1)).clamp(4, 48))
        }
    }

    /// Fit points and a dense polyline of the drawn interval.
    fn trace(&self, samples: Option<usize>) -> Result<(Vec<V3>, Vec<V3>), String> {
        let breaks = self.breaks();
        let per_piece = self.steps(breaks.len().saturating_sub(1), samples);
        let [lo, hi] = self.drawn;
        let mut pts: Vec<V3> = Vec::new();
        for pair in breaks.windows(2) {
            let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
                continue;
            };
            for step in 0..per_piece {
                pts.push(
                    self.at(a + (b - a) * step as f64 / per_piece as f64)
                        .ok_or(UNEVALUATED)?,
                );
            }
        }
        pts.push(self.at(hi).ok_or(UNEVALUATED)?);
        pts.dedup_by(|a, b| a.iter().zip(b.iter()).all(|(x, y)| (x - y).abs() < 1e-9));
        if pts.len() < 2 {
            return Err("a spline of no length".to_owned());
        }
        let fit = if self.is_polyline() {
            pts.clone()
        } else {
            let n = self.points.len().clamp(3, MAX_FIT);
            (0..n)
                .map(|i| self.at(lo + (hi - lo) * i as f64 / (n - 1) as f64))
                .collect::<Option<Vec<_>>>()
                .ok_or(UNEVALUATED)?
        };
        Ok((fit, pts))
    }

    /// How far the curve lies from the polyline [`Self::trace`] draws by default, measured at
    /// three places between every two of its points.
    fn chord(&self) -> Result<f64, String> {
        if self.is_polyline() {
            return Ok(0.0);
        }
        let breaks = self.breaks();
        let per_piece = self.steps(breaks.len().saturating_sub(1), None);
        let mut farthest = 0.0_f64;
        for pair in breaks.windows(2) {
            let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
                continue;
            };
            let step = (b - a) / per_piece as f64;
            for index in 0..per_piece {
                let from = a + step * index as f64;
                let start = self.at(from).ok_or(UNEVALUATED)?;
                let end = self.at(from + step).ok_or(UNEVALUATED)?;
                for part in [0.25, 0.5, 0.75] {
                    let p = self.at(from + part * step).ok_or(UNEVALUATED)?;
                    farthest = farthest.max(off_segment(p, start, end));
                }
            }
        }
        Ok(farthest)
    }

    /// The directions the whole curve runs at its two ends: the first and the last leg of its
    /// control polygon, when that leg has a length. Only a curve clamped at that end runs along
    /// the leg.
    fn legs(&self) -> [Option<V3>; 2] {
        let [lo, hi] = self.domain;
        let clamped_start = self.knots.iter().take(self.degree + 1).all(|k| *k == lo);
        let clamped_end = self
            .knots
            .iter()
            .rev()
            .take(self.degree + 1)
            .all(|k| *k == hi);
        let leg = |a: Option<&V3>, b: Option<&V3>| {
            let along = minus(*b?, *a?);
            unit(along).map(|_| along)
        };
        let count = self.points.len();
        [
            leg(self.points.first(), self.points.get(1)).filter(|_| clamped_start),
            leg(
                count.checked_sub(2).and_then(|i| self.points.get(i)),
                self.points.last(),
            )
            .filter(|_| clamped_end),
        ]
    }
}

/// How far `p` is from the segment from `a` to `b`.
fn off_segment(p: V3, a: V3, b: V3) -> f64 {
    let along = minus(b, a);
    let length = dot(along, along);
    let part = if length > 0.0 {
        (dot(minus(p, a), along) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    apart(p, super::sketch::along(a, part, along))
}

/// The point of a NURBS curve at parameter `t` of its domain.
fn spline_point(
    degree: usize,
    knots: &[f64],
    points: &[V3],
    weights: &[f64],
    t: f64,
) -> Option<V3> {
    let count = points.len();
    // The span [knots[i], knots[i + 1]) holding t, the last one for the end of the domain.
    let mut span = degree;
    while span + 1 < count && *knots.get(span + 1)? <= t {
        span += 1;
    }
    let mut basis = vec![0.0_f64; degree + 1];
    let mut left = vec![0.0_f64; degree + 1];
    let mut right = vec![0.0_f64; degree + 1];
    *basis.first_mut()? = 1.0;
    for j in 1..=degree {
        *left.get_mut(j)? = t - knots.get(span + 1 - j)?;
        *right.get_mut(j)? = knots.get(span + j)? - t;
        let mut saved = 0.0;
        for r in 0..j {
            let denominator = right.get(r + 1)? + left.get(j - r)?;
            let term = if denominator == 0.0 {
                0.0
            } else {
                basis.get(r)? / denominator
            };
            *basis.get_mut(r)? = saved + right.get(r + 1)? * term;
            saved = left.get(j - r)? * term;
        }
        *basis.get_mut(j)? = saved;
    }
    let mut sum = [0.0_f64; 3];
    let mut total = 0.0;
    for (j, b) in basis.iter().enumerate() {
        let index = span - degree + j;
        let weighted = b * weights.get(index)?;
        let pole = points.get(index)?;
        for (s, p) in sum.iter_mut().zip(pole) {
            *s += weighted * p;
        }
        total += weighted;
    }
    (total > 0.0 && total.is_finite()).then(|| sum.map(|s| s / total))
}

#[cfg(test)]
mod sketch_arc_tests {
    use super::*;

    #[test]
    fn signed_arcs_keep_fit_midpoints_polylines_and_oriented_normals() {
        for normal in [-1.0, 1.0] {
            for sweep in [
                -std::f64::consts::FRAC_PI_2,
                std::f64::consts::FRAC_PI_2,
                -std::f64::consts::PI,
                -std::f64::consts::TAU,
            ] {
                let geometry = json!({"kind":"arc","center":{"x":0.0,"y":0.0,"z":0.0},
                    "normal":{"x":0.0,"y":0.0,"z":normal},
                    "reference_direction":{"x":1.0,"y":0.0,"z":0.0},
                    "radius":3.0,"start_angle":0.0,"end_angle":sweep});
                let circle = Circle::read(&geometry).unwrap();
                let mut builder = Builder::default();
                entity_geometry("arc", &geometry, &mut builder).unwrap();
                let count = builder.wires.len();
                assert_eq!(
                    count,
                    if sweep.abs() == std::f64::consts::TAU {
                        2
                    } else {
                        1
                    }
                );
                for (i, wire) in builder.wires.iter().enumerate() {
                    let a = sweep * i as f64 / count as f64;
                    let b = sweep * (i + 1) as f64 / count as f64;
                    for (j, angle) in [a, (a + b) / 2.0, b].into_iter().enumerate() {
                        let expected = circle.at(angle);
                        for (axis, value) in expected.into_iter().enumerate() {
                            assert!((wire["fit"][j][axis].as_f64().unwrap() - value).abs() < 1e-9);
                        }
                    }
                    assert_eq!(wire["arc"]["normal"][2], normal * sweep.signum());
                    assert!(wire["pts"].as_array().unwrap().len() > 40);
                }
            }
        }
    }
}

// Test helpers outside `#[test]` functions are not covered by clippy.toml's test allowances.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod curve_tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    fn xyz([x, y, z]: V3) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    fn drawn(geometry: &Value) -> Builder {
        let mut builder = Builder::default();
        entity_geometry("e", geometry, &mut builder).unwrap();
        builder
    }

    fn points(wire: &Value) -> Vec<V3> {
        serde_json::from_value(wire["pts"].clone()).unwrap()
    }

    /// An ellipse about (1, 2, 3) in the plane X = 1, its major axis along Z.
    fn ellipse(major: f64, minor: f64, angles: Option<[f64; 2]>) -> Value {
        let mut out = json!({"kind": "ellipse", "center": xyz([1.0, 2.0, 3.0]),
            "normal": xyz([1.0, 0.0, 0.0]), "major_direction": xyz([0.0, 0.0, 1.0]),
            "major_radius": major, "minor_radius": minor});
        if let Some([a, b]) = angles {
            out["start_angle"] = json!(a);
            out["end_angle"] = json!(b);
        }
        out
    }

    #[test]
    fn an_ellipse_is_drawn_within_its_stated_distance() {
        for (major, minor) in [(8.0, 5.0), (400.0, 3.0)] {
            let builder = drawn(&ellipse(major, minor, None));
            assert_eq!(builder.wires.len(), 2);
            assert_eq!(builder.ellipses, 1);
            assert!(builder.ellipse_chord <= ELLIPSE_CHORD * (1.0 + 1e-9));
            for wire in &builder.wires {
                assert!(wire.get("arc").is_none());
                let pts = points(wire);
                for [x, y, z] in &pts {
                    assert!((x - 1.0).abs() < 1e-9);
                    let on = ((z - 3.0) / major).powi(2) + ((y - 2.0) / minor).powi(2);
                    assert!((on - 1.0).abs() < 1e-9, "{on}");
                }
                // The middle of each chord: no farther from the ellipse than reported.
                let source = Ellipse::read(&ellipse(major, minor, None)).unwrap();
                let from = if apart(pts[0], source.at(0.0)) < 1e-9 { 0.0 } else { PI };
                let step = PI / (pts.len() - 1) as f64;
                for (i, pair) in pts.windows(2).enumerate() {
                    let at = source.at(from + step * (i as f64 + 0.5));
                    assert!(off_segment(at, pair[0], pair[1]) <= builder.ellipse_chord);
                }
            }
            let (first, second) = (points(&builder.wires[0]), points(&builder.wires[1]));
            assert!(apart(*first.last().unwrap(), second[0]) < 1e-9);
            assert!(ends(&ellipse(major, minor, None)).unwrap().is_none());
        }
    }

    #[test]
    fn an_elliptical_arc_keeps_its_ends_and_directions() {
        // The minor axis is normal x major = X x Z = -Y.
        let geometry = ellipse(8.0, 5.0, Some([0.0, FRAC_PI_2]));
        assert_eq!(drawn(&geometry).wires.len(), 1);
        let [start, end] = ends(&geometry).unwrap().unwrap();
        assert!(apart(start.at, [1.0, 2.0, 11.0]) < 1e-9, "{start:?}");
        assert!(apart(end.at, [1.0, -3.0, 3.0]) < 1e-9, "{end:?}");
        assert!(start.curved && end.curved);
        let along = |end: super::super::circular_section::End| unit(end.along.unwrap()).unwrap();
        assert!(apart(along(start), [0.0, -1.0, 0.0]) < 1e-9);
        assert!(apart(along(end), [0.0, 0.0, -1.0]) < 1e-9);
    }

    #[test]
    fn a_malformed_ellipse_is_refused() {
        for (key, value) in [
            ("major_direction", xyz([1.0, 0.0, 0.0])),
            ("minor_radius", json!(0.0)),
            ("normal", xyz([0.0; 3])),
        ] {
            let mut geometry = ellipse(8.0, 5.0, None);
            geometry[key] = value;
            let mut builder = Builder::default();
            assert!(
                entity_geometry("e", &geometry, &mut builder).is_err(),
                "{key}"
            );
            assert!(builder.wires.is_empty());
        }
        // One angle alone does not say which part is drawn.
        let mut half = ellipse(8.0, 5.0, None);
        half["start_angle"] = json!(1.0);
        assert!(entity_geometry("e", &half, &mut Builder::default()).is_err());
    }

    fn arc(a: f64, b: f64) -> Value {
        json!({"kind": "arc", "center": xyz([0.0; 3]), "normal": xyz([0.0, 0.0, 1.0]),
            "reference_direction": xyz([1.0, 0.0, 0.0]), "radius": 4.0,
            "start_angle": a, "end_angle": b})
    }

    #[test]
    fn an_arc_of_more_than_one_turn_becomes_exact_pieces_end_to_end() {
        for sweep in [2.25 * TAU, -2.25 * TAU] {
            let builder = drawn(&arc(0.5, 0.5 + sweep));
            assert_eq!(builder.wires.len(), 5);
            assert_eq!(builder.coiled, 1);
            for pair in builder.wires.windows(2) {
                let (from, to) = (points(&pair[0]), points(&pair[1]));
                assert!(apart(*from.last().unwrap(), to[0]) < 1e-9);
            }
            for wire in &builder.wires {
                assert_eq!(wire["arc"]["radius"], 4.0);
                assert_eq!(wire["arc"]["normal"][2], sweep.signum());
            }
            let [start, end] = ends(&arc(0.5, 0.5 + sweep)).unwrap().unwrap();
            let at = |angle: f64| [4.0 * angle.cos(), 4.0 * angle.sin(), 0.0];
            assert!(apart(start.at, at(0.5)) < 1e-9);
            assert!(apart(end.at, at(0.5 + sweep)) < 1e-9);
        }
        // Whole turns end where they start.
        assert!(ends(&arc(0.0, 2.0 * TAU)).unwrap().is_none());
    }

    #[test]
    fn arcs_of_too_many_turns_stay_refused() {
        let mut builder = Builder::default();
        for end in [65.0 * TAU, 1e300] {
            assert!(entity_geometry("e", &arc(0.0, end), &mut builder)
                .unwrap_err()
                .contains("more than 64 turns"));
        }
        assert!(builder.wires.is_empty());
        assert_eq!(turns(0.0, 64.0 * TAU).unwrap().len(), 128);
    }

    /// The parabola (t, t², 0) for t from 0 to 1, as a clamped quadratic.
    fn parabola() -> Value {
        json!({"kind": "nurbs", "curve": {"degree": 2, "knots": [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            "poles": {"kind": "polynomial",
                "points": [xyz([0.0; 3]), xyz([0.5, 0.0, 0.0]), xyz([1.0, 1.0, 0.0])]},
            "periodic": false}})
    }

    /// A closed uniform quadratic over [0, 4] through four poles of a square.
    fn closed_spline() -> Value {
        let square = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 4.0, 2.0],
            [0.0, 4.0, 2.0],
        ];
        let poles: Vec<Value> = (0..6).map(|i| xyz(square[i % 4])).collect();
        json!({"kind": "nurbs", "curve": {"degree": 2,
            "knots": [-2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            "poles": {"kind": "polynomial", "points": poles}, "periodic": true}})
    }

    #[test]
    fn a_trimmed_spline_is_drawn_between_its_bounds() {
        let mut geometry = parabola();
        geometry["range"] = json!([0.25, 0.75]);
        let builder = drawn(&geometry);
        let pts = points(&builder.wires[0]);
        assert!(apart(pts[0], [0.25, 0.0625, 0.0]) < 1e-12);
        assert!(apart(*pts.last().unwrap(), [0.75, 0.5625, 0.0]) < 1e-12);
        assert!(pts.iter().all(|[x, y, _]| (y - x * x).abs() < 1e-12));
        assert!(builder.spline_chord > 0.0 && builder.spline_chord < 1e-3);
        // The polygon's legs are the curve's directions only at the curve's own ends.
        assert!(ends(&geometry).unwrap().unwrap()[0].along.is_none());
        let [start, end] = ends(&parabola()).unwrap().unwrap();
        assert_eq!(start.along, Some([0.5, 0.0, 0.0]));
        assert_eq!(end.along, Some([0.5, 1.0, 0.0]));

        for range in [
            json!([0.5, 0.5]),
            json!([0.5, 1.5]),
            json!([-0.5, 0.5]),
            json!([0.5]),
        ] {
            geometry["range"] = range.clone();
            assert!(
                entity_geometry("e", &geometry, &mut Builder::default()).is_err(),
                "{range}"
            );
        }
    }

    #[test]
    fn a_periodic_spline_closes_and_can_pass_its_seam() {
        let whole = drawn(&closed_spline());
        let pts = points(&whole.wires[0]);
        assert!(apart(pts[0], *pts.last().unwrap()) < 1e-9);
        let spline = Spline::read(closed_spline().get("curve")).unwrap();
        for range in [[3.5, 4.5], [-0.5, 0.5], [7.5, 8.5]] {
            let mut geometry = closed_spline();
            geometry["range"] = json!(range);
            let builder = drawn(&geometry);
            let pts = points(&builder.wires[0]);
            assert!(apart(pts[0], spline.at(3.5).unwrap()) < 1e-9, "{range:?}");
            assert!(apart(*pts.last().unwrap(), spline.at(0.5).unwrap()) < 1e-9);
            let seam = spline.at(0.0).unwrap();
            assert!(pts.iter().any(|p| apart(*p, seam) < 1e-9), "{range:?}");
        }
        // More than one period, and a curve only called periodic, are refused.
        let mut long = closed_spline();
        long["range"] = json!([0.0, 4.5]);
        let mut open = parabola();
        open["curve"]["periodic"] = json!(true);
        open["range"] = json!([0.5, 1.25]);
        for geometry in [long, open] {
            assert!(entity_geometry("e", &geometry, &mut Builder::default())
                .unwrap_err()
                .contains("outside the spline"));
        }
    }

    #[test]
    fn a_rational_spline_follows_its_weights() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let quarter = json!({"kind": "nurbs", "curve": {"degree": 2,
            "knots": [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            "poles": {"kind": "rational", "points": [
                {"point": xyz([5.0, 0.0, 1.0]), "weight": 1.0},
                {"point": xyz([5.0, 5.0, 1.0]), "weight": half},
                {"point": xyz([0.0, 5.0, 1.0]), "weight": 1.0}]}, "periodic": false}});
        for [x, y, _] in points(&drawn(&quarter).wires[0]) {
            assert!((x.hypot(y) - 5.0).abs() < 1e-9);
        }
    }

    #[test]
    fn ends_the_source_joins_share_one_point() {
        let line = |a: V3, b: V3| json!({"kind": "line", "start": xyz(a), "end": xyz(b)});
        let corner = [4.0, 0.0, 0.0];
        let mut builder = drawn(&arc(-FRAC_PI_2, 0.0));
        for geometry in [
            line([4.0 + 4e-6, 0.0, 0.0], [9.0, 0.0, 0.0]),
            line([9.0, 5.0, 0.0], [9.0, 3e-6, 0.0]),
            // Too far to be the same point.
            line([9.0, 5.0 + 1e-3, 0.0], [9.0, 9.0, 0.0]),
        ] {
            entity_geometry("l", &geometry, &mut builder).unwrap();
        }
        let before = builder.wires[0].clone();
        let (moved, farthest) = builder.weld();
        assert_eq!(moved, 2);
        assert!((farthest - 4e-6).abs() < 1e-9);
        // The exact arc keeps its ends; the lines come to it and to each other.
        assert_eq!(builder.wires[0], before);
        assert!(apart(points(&builder.wires[1])[0], corner) < 1e-12);
        assert_eq!(builder.wires[1]["fit"], builder.wires[1]["pts"]);
        assert_eq!(builder.wires[2]["pts"][1], builder.wires[1]["pts"][1]);
        assert_eq!(builder.wires[3]["pts"][0], json!([9.0, 5.0 + 1e-3, 0.0]));
        assert_eq!(builder.weld().0, 0);
    }

    #[test]
    fn a_very_short_line_is_not_collapsed() {
        let mut builder = Builder::default();
        let (a, b) = ([0.0; 3], [5e-6, 0.0, 0.0]);
        builder.wire("e", &[a, b], &[a, b], None);
        let before = builder.wires.clone();
        assert_eq!(builder.weld().0, 0);
        assert_eq!(builder.wires, before);
    }

    #[test]
    fn reported_distances_are_never_understated() {
        assert_eq!(within(0.0), "0 mm");
        assert_eq!(within(0.000_812_3), "0.00082 mm");
        assert_eq!(within(0.5), "0.5 mm");
        assert_eq!(within(12.3), "13 mm");
    }

    #[test]
    fn only_a_line_or_a_plain_arc_is_one_edge() {
        let quarter = edge(&arc(0.0, -FRAC_PI_2)).unwrap();
        // A clockwise arc runs counter-clockwise about the opposite normal.
        assert_eq!(quarter.about.unwrap().1[2], -1.0);
        for geometry in [arc(0.0, TAU), parabola(), ellipse(8.0, 5.0, None)] {
            assert!(edge(&geometry).is_none());
        }
    }
}
