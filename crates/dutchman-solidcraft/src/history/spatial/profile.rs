//! Exact planar loops selected from a spatial sketch, for an extrusion or a loft section.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::super::crossing;
use super::super::profile::whole_boundaries;
use super::super::sketch::{
    cross, distance, dot, number, synthesized, unit, v3, Mapped, COINCIDENT, PARALLEL, V3,
};
use super::Context;

fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a.get(i).copied().unwrap_or(0.0) - b.get(i).copied().unwrap_or(0.0))
}

struct Frame {
    origin: V3,
    normal: V3,
    x: V3,
    y: V3,
}

impl Frame {
    fn point(&self, value: Option<&Value>) -> Result<Value, String> {
        let point = v3(value).ok_or("its 3D profile has a missing point")?;
        let d = sub(point, self.origin);
        if dot(d, self.normal).abs() > COINCIDENT {
            return Err("its 3D sketch profile boundary is not planar".to_owned());
        }
        Ok(json!({"u":dot(d,self.x),"v":dot(d,self.y)}))
    }

    /// An exact 2D geometry and whether its stored traversal reverses the source curve.
    fn geometry(&self, geometry: &Value) -> Result<(Value, bool), String> {
        let kind = geometry
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let out = match kind {
            "line" => {
                json!({"kind":"line","start":self.point(geometry.get("start"))?,"end":self.point(geometry.get("end"))?})
            }
            "circle" | "arc" => {
                let normal = v3(geometry.get("normal"))
                    .and_then(unit)
                    .ok_or("its 3D profile curve has no normal")?;
                let sign = dot(normal, self.normal);
                if sign.abs() < 1.0 - PARALLEL {
                    return Err("its 3D sketch profile boundary is not planar".to_owned());
                }
                let center = self.point(geometry.get("center"))?;
                let radius =
                    number(geometry.get("radius")).ok_or("its 3D profile curve has no radius")?;
                if kind == "circle" {
                    return Ok((
                        json!({"kind":"circle","center":center,"radius":radius}),
                        false,
                    ));
                }
                let reference = v3(geometry.get("reference_direction"))
                    .and_then(unit)
                    .ok_or("its 3D profile arc has no reference direction")?;
                let zero = dot(reference, self.y).atan2(dot(reference, self.x));
                let a = number(geometry.get("start_angle"))
                    .ok_or("its 3D profile arc has no start angle")?;
                let b = number(geometry.get("end_angle"))
                    .ok_or("its 3D profile arc has no end angle")?;
                let turn = std::f64::consts::TAU;
                if a == b || ((b - a).abs() - turn).abs() <= PARALLEL {
                    return Ok((
                        json!({"kind":"circle","center":center,"radius":radius}),
                        false,
                    ));
                }
                if (b - a).abs() > turn + PARALLEL {
                    return Err("multi-turn 3D profile arcs are not supported yet".to_owned());
                }
                let (start, end) = if sign > 0.0 {
                    (zero + a, zero + b)
                } else {
                    (zero - b, zero - a)
                };
                return Ok((
                    json!({"kind":"arc","center":center,"radius":radius,"start_angle":start,"end_angle":end}),
                    sign < 0.0,
                ));
            }
            "nurbs" => {
                let mut curve = geometry
                    .get("curve")
                    .cloned()
                    .ok_or("its 3D profile spline has no curve")?;
                let rational =
                    curve.pointer("/poles/kind").and_then(Value::as_str) == Some("rational");
                let points = curve
                    .pointer_mut("/poles/points")
                    .and_then(Value::as_array_mut)
                    .ok_or("its 3D profile spline has no poles")?;
                for point in points {
                    if rational {
                        let at = self.point(point.get("point"))?;
                        point
                            .as_object_mut()
                            .ok_or("its 3D profile spline pole is missing")?
                            .insert("point".to_owned(), at);
                    } else {
                        *point = self.point(Some(point))?;
                    }
                }
                json!({"kind":"nurbs","curve":curve})
            }
            _ => return Err(unread(geometry)),
        };
        Ok((out, false))
    }
}

/// Why a profile cannot take this curve.
fn unread(geometry: &Value) -> String {
    let kind = geometry
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    // The 3D sketch is written without this curve.
    if matches!(kind, "not_carried" | "native") {
        let why = match geometry.get("why").and_then(Value::as_str) {
            Some(why) => why.to_owned(),
            None => {
                let native = geometry.get("native_kind").and_then(Value::as_str);
                format!(
                    "source geometry \"{}\" has no neutral form",
                    native.unwrap_or("unknown")
                )
            }
        };
        return format!("its 3D profile uses a curve the 3D sketch does not carry: {why}");
    }
    format!("a 3D sketch profile with {kind} geometry is not supported yet")
}

/// SolidCraft extrudes planar sketch curves, so keep the 3D source and make an exact planar
/// profile copy. Its body must pass the existing source comparison before it is retained.
pub(in crate::history) fn map(
    reference: &Value,
    ctx: &mut Context,
) -> Result<(String, Value), String> {
    map_limited(reference, ctx, super::constraints::MAX_CONSTRAINTS)
}

/// Share the spatial relation allocation budget with the separate planar copy.
fn map_limited(
    reference: &Value,
    ctx: &mut Context,
    constraint_limit: usize,
) -> Result<(String, Value), String> {
    if ctx.target_version < crate::SolidCraftVersion::V0_44_0 {
        return Err("its sketch is not an earlier mapped sketch".to_owned());
    }
    let value = reference
        .get("value")
        .ok_or("its 3D profile selection is missing")?;
    let sketch = value
        .get("sketch")
        .and_then(Value::as_str)
        .ok_or("its 3D profile sketch is missing")?;
    if !ctx.spatial.contains_key(sketch) {
        return Err("its sketch is not an earlier mapped 3D sketch".to_owned());
    }
    if value.get("curves").is_some() {
        return drawn(sketch, value, ctx, constraint_limit);
    }
    let profiles = ctx
        .row("spatial_sketches", sketch)
        .and_then(|s| s.get("profiles"))
        .and_then(Value::as_array)
        .ok_or("its 3D sketch has no resolved profiles")?;
    let selected = value
        .get("profiles")
        .and_then(Value::as_array)
        .filter(|p| !p.is_empty() && p.len() <= 256)
        .ok_or("its 3D profile selection is empty or exceeds the profile limit")?;
    let selected = selected
        .iter()
        .map(|index| {
            index
                .as_u64()
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| profiles.get(i))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or("its 3D profile is missing")?;
    copy(
        sketch,
        &selected,
        "3D sketch extrude profile",
        false,
        ctx,
        constraint_limit,
    )
}

/// A profile stated only as the curves picked in a 3D sketch. They must form closed outlines in
/// one plane. An extrude also states its travel, and the copy's plane is the one square to it, so
/// the side the extrude runs to never rests on the direction the curves were drawn in. Outlines
/// inside each other are holes as in a planar sketch.
fn drawn(
    sketch: &str,
    value: &Value,
    ctx: &mut Context,
    constraint_limit: usize,
) -> Result<(String, Value), String> {
    const FLAT: &str = "its 3D sketch profile encloses no area";
    if ctx.target_version < crate::SolidCraftVersion::V0_69_0 {
        return Err("a profile picked as curves of a 3D sketch needs SolidCraft 0.69 or newer; choose a newer target to keep this feature editable".to_owned());
    }
    let picked = value
        .get("curves")
        .and_then(Value::as_array)
        .filter(|curves| !curves.is_empty() && curves.len() <= MAX_EDGES)
        .ok_or("its 3D profile selection is empty or exceeds SolidCraft’s 2000-edge limit")?;
    let mut curves = Vec::with_capacity(picked.len());
    for id in picked {
        let id = id.as_str().ok_or("its 3D profile curve is missing")?;
        let geometry = ctx
            .row("spatial_sketch_entities", id)
            .filter(|row| row.get("sketch").and_then(Value::as_str) == Some(sketch))
            .and_then(|row| row.get("geometry"))
            .ok_or("its 3D profile uses a missing sketch curve")?;
        if !matches!(
            geometry.get("kind").and_then(Value::as_str),
            Some("line" | "arc" | "circle" | "nurbs")
        ) {
            return Err(unread(geometry));
        }
        curves.push((id, geometry));
    }
    let ends = curves
        .iter()
        .map(|(_, geometry)| {
            let ends = super::ends(geometry)?;
            Ok(ends.map(|[start, end]| [start.at, end.at]))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let loops = closed_loops(&ends).map_err(|fault| {
        match fault {
            Fault::Open => "its 3D sketch profile is not closed: a curve end meets no other picked curve; extruding or revolving open curves of a 3D sketch is not supported yet",
            Fault::Branched => "its 3D sketch profile branches: more than two picked curve ends meet at one point, which is not supported yet",
        }
        .to_owned()
    })?;
    let geometries: Vec<&Value> = curves.iter().map(|(_, geometry)| *geometry).collect();
    // Two straight lines between the same points enclose nothing.
    if loops.iter().any(|ring| {
        ring.len() == 2
            && ring.iter().all(|(index, _)| {
                geometries
                    .get(*index)
                    .and_then(|geometry| geometry.get("kind"))
                    .and_then(Value::as_str)
                    == Some("line")
            })
    }) {
        return Err(FLAT.to_owned());
    }
    let (origin, own, x) = plane_of(&geometries, &ends, FLAT)?;
    let lies_in = |normal: V3, x: V3| -> Result<(), String> {
        let y = unit(cross(normal, x)).ok_or("its 3D profile axes are parallel")?;
        let frame = Frame {
            origin,
            normal,
            x,
            y,
        };
        geometries
            .iter()
            .try_for_each(|geometry| frame.geometry(geometry).map(|_| ()))
    };
    let (normal, x) = match value.get("travel") {
        None => {
            lies_in(own, x)?;
            (own, x)
        }
        Some(travel) => {
            let travel = v3(Some(travel))
                .and_then(unit)
                .ok_or("its extrusion direction is malformed")?;
            let off = dot(x, travel);
            let square = unit(sub(x, travel.map(|part| part * off)))
                .filter(|square| lies_in(travel, *square).is_ok());
            match square {
                Some(square) => (travel, square),
                None => {
                    // Curves that do not lie in any one plane are named as such.
                    lies_in(own, x)?;
                    let angle = dot(own, travel).abs().min(1.0).acos().to_degrees();
                    return Err(format!(
                        "its extrusion direction is {angle:.9} degrees from the normal of its 3D sketch profile; oblique extrusion is not supported yet"
                    ));
                }
            }
        }
    };
    let rows: Vec<Value> = loops
        .iter()
        .map(|ring| {
            let boundary: Vec<Value> = ring
                .iter()
                .filter_map(|(index, reversed)| {
                    let (id, _) = curves.get(*index)?;
                    Some(json!({"entity": id, "reversed": reversed}))
                })
                .collect();
            json!({"origin": xyz(origin), "normal": xyz(normal), "u_axis": xyz(x),
                "boundary": boundary})
        })
        .collect();
    let title = if value.get("travel").is_some() {
        "3D sketch extrude profile"
    } else {
        "3D sketch revolve profile"
    };
    copy(
        sketch,
        &rows.iter().collect::<Vec<_>>(),
        title,
        true,
        ctx,
        constraint_limit,
    )
}

/// How far the picked lines, circles and arcs of `reference`, a profile stated as curves of a 3D
/// sketch, reach along `at`: an arc counts with its whole circle. `None` for any other profile,
/// and for one with a curve whose reach is not known.
pub(in crate::history) fn reach(
    reference: &Value,
    ctx: &Context,
    at: impl Fn(V3) -> f64,
) -> Option<(f64, f64)> {
    if reference.get("kind").and_then(Value::as_str) != Some("spatial_sketch_profiles") {
        return None;
    }
    let curves = reference.pointer("/value/curves")?.as_array()?;
    let mut reach: Option<(f64, f64)> = None;
    for id in curves {
        let geometry = ctx
            .row("spatial_sketch_entities", id.as_str()?)?
            .get("geometry")?;
        let (a, b) = match geometry.get("kind")?.as_str()? {
            "line" => (at(v3(geometry.get("start"))?), at(v3(geometry.get("end"))?)),
            "circle" | "arc" => {
                let center = at(v3(geometry.get("center"))?);
                let radius = number(geometry.get("radius"))?.abs();
                (center - radius, center + radius)
            }
            _ => return None,
        };
        if !a.is_finite() || !b.is_finite() {
            return None;
        }
        let (low, high) = reach.unwrap_or((a, a));
        reach = Some((low.min(a).min(b), high.max(a).max(b)));
    }
    reach
}

/// SolidCraft 0.44 profile detection admits at most 2,000 lifted edges.
const MAX_EDGES: usize = 2000;

/// The most curves one loft section takes from a 3D sketch.
const MAX_SECTION: usize = 1000;

/// A loft section of curves picked in a 3D sketch. SolidCraft lofts the profiles of planar
/// sketches, so the curves are copied exactly to one, as for an extrude. The picks state neither
/// a plane nor an order: both follow from the solved curves, which must form one closed loop
/// in one plane.
pub(in crate::history) fn section(
    value: Option<&Value>,
    ctx: &mut Context,
) -> Result<(String, Value), String> {
    let malformed = || "its loft section in a 3D sketch is malformed".to_owned();
    let value = value.ok_or_else(malformed)?;
    let sketch = value
        .get("sketch")
        .and_then(Value::as_str)
        .ok_or_else(malformed)?;
    let picked = value
        .get("curves")
        .and_then(Value::as_array)
        .filter(|curves| !curves.is_empty())
        .ok_or_else(malformed)?;
    if picked.len() > MAX_SECTION {
        return Err(format!(
            "a loft section of more than {MAX_SECTION} 3D sketch curves is not supported yet"
        ));
    }
    if ctx.target_version < crate::SolidCraftVersion::V0_69_0 {
        return Err("a loft section drawn in a 3D sketch needs SolidCraft 0.69 or newer; choose a newer target to keep this feature editable".to_owned());
    }
    let mapped = ctx
        .spatial
        .get(sketch)
        .ok_or("its loft section's sketch is not an earlier mapped 3D sketch")?;
    let mut curves = Vec::with_capacity(picked.len());
    for id in picked {
        let id = id.as_str().ok_or_else(malformed)?;
        let geometry = ctx
            .row("spatial_sketch_entities", id)
            .filter(|row| row.get("sketch").and_then(Value::as_str) == Some(sketch))
            .and_then(|row| row.get("geometry"))
            .filter(|_| mapped.wires.contains_key(id))
            .ok_or("its loft section uses a curve the 3D sketch does not carry")?;
        if !matches!(
            geometry.get("kind").and_then(Value::as_str),
            Some("line" | "arc" | "circle" | "nurbs")
        ) {
            return Err("its loft section picks a 3D sketch entity that is not a curve".to_owned());
        }
        curves.push((id, geometry));
    }
    let ends = curves
        .iter()
        .map(|(_, geometry)| {
            let ends = super::ends(geometry)?;
            Ok(ends.map(|[start, end]| [start.at, end.at]))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let boundary: Vec<Value> = closed_loop(&ends)?
        .into_iter()
        .filter_map(|(index, reversed)| {
            let (id, _) = curves.get(index)?;
            Some(json!({"entity": id, "reversed": reversed}))
        })
        .collect();
    let geometries: Vec<&Value> = curves.iter().map(|(_, geometry)| *geometry).collect();
    let (origin, normal, x) = plane_of(
        &geometries,
        &ends,
        "its loft section in a 3D sketch encloses no area",
    )?;
    let row = json!({"origin": xyz(origin), "normal": xyz(normal), "u_axis": xyz(x),
        "boundary": boundary});
    copy(
        sketch,
        &[&row],
        "3D sketch loft section",
        false,
        ctx,
        super::constraints::MAX_CONSTRAINTS,
    )
}

fn xyz([x, y, z]: V3) -> Value {
    json!({"x": x, "y": y, "z": z})
}

fn length(v: V3) -> f64 {
    dot(v, v).sqrt()
}

/// The order in which curves with these ends run around one closed loop, each with whether the
/// loop runs against it. `None` for ends is a curve that closes on itself.
fn closed_loop(ends: &[Option<[V3; 2]>]) -> Result<Vec<(usize, bool)>, String> {
    let meet = |a: V3, b: V3| length(sub(a, b)) <= COINCIDENT;
    if let [only] = ends {
        return match only {
            Some([start, end]) if !meet(*start, *end) => Err(OPEN.to_owned()),
            _ => Ok(vec![(0, false)]),
        };
    }
    let ends: Vec<[V3; 2]> = ends
        .iter()
        .map(|ends| ends.filter(|[start, end]| !meet(*start, *end)))
        .collect::<Option<_>>()
        .ok_or(BRANCHED)?;
    let loops = joined_loops(&ends).map_err(|fault| match fault {
        Fault::Open => OPEN,
        Fault::Branched => BRANCHED,
    })?;
    match <[_; 1]>::try_from(loops) {
        Ok([only]) => Ok(only),
        Err(_) => Err(BRANCHED.to_owned()),
    }
}

/// Why curves do not run around closed loops.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    /// A curve end meets no other curve.
    Open,
    /// More than two curve ends meet at one point.
    Branched,
}

/// The closed loops that curves with these ends run around, in the order of the first curve of
/// each. `None` for ends is a curve that closes on itself, which is a loop of its own.
fn closed_loops(ends: &[Option<[V3; 2]>]) -> Result<Vec<Vec<(usize, bool)>>, Fault> {
    let mut loops = Vec::new();
    let mut open = Vec::new();
    for (index, ends) in ends.iter().enumerate() {
        match ends.filter(|[start, end]| length(sub(*start, *end)) > COINCIDENT) {
            Some(ends) => open.push((index, ends)),
            None => loops.push(vec![(index, false)]),
        }
    }
    let joints: Vec<[V3; 2]> = open.iter().map(|(_, ends)| *ends).collect();
    for ring in joined_loops(&joints)? {
        loops.push(
            ring.into_iter()
                .filter_map(|(at, reversed)| Some((open.get(at)?.0, reversed)))
                .collect(),
        );
    }
    loops.sort_by_key(|ring| ring.first().map(|(index, _)| *index));
    Ok(loops)
}

/// The closed loops of open curves with these ends, each starting at its first curve.
fn joined_loops(ends: &[[V3; 2]]) -> Result<Vec<Vec<(usize, bool)>>, Fault> {
    let meet = |a: V3, b: V3| length(sub(a, b)) <= COINCIDENT;
    // The one other curve end that meets each curve end.
    let mut joined = Vec::with_capacity(ends.len());
    for (index, curve) in ends.iter().enumerate() {
        let mut both = [None, None];
        for (slot, point) in both.iter_mut().zip(curve) {
            for (other, points) in ends.iter().enumerate() {
                for (side, at) in points.iter().enumerate() {
                    if other != index && meet(*point, *at) && slot.replace((other, side)).is_some()
                    {
                        return Err(Fault::Branched);
                    }
                }
            }
        }
        let [Some(before), Some(after)] = both else {
            return Err(Fault::Open);
        };
        joined.push([before, after]);
    }
    let mut taken = BTreeSet::new();
    let mut loops = Vec::new();
    for (first, [_, after]) in joined.iter().enumerate() {
        if !taken.insert(first) {
            continue;
        }
        // Enter each curve at one end and leave it at the other, back to the first.
        let mut order = vec![(first, false)];
        let mut at = Some(*after);
        while let Some((curve, entered)) = at.filter(|(curve, _)| *curve != first) {
            if !taken.insert(curve) {
                return Err(Fault::Branched);
            }
            order.push((curve, entered == 1));
            at = joined
                .get(curve)
                .map(|[before, after]| if entered == 0 { *after } else { *before });
        }
        loops.push(order);
    }
    Ok(loops)
}

const OPEN: &str = "its loft section in a 3D sketch is not closed: a curve end meets no other \
picked curve; lofts through open curves are not supported yet";

const BRANCHED: &str = "its loft section in a 3D sketch is not one closed loop: the picked curves \
branch or form several loops, which is not supported yet";

/// The plane that a closed loop of solved curves lies in, as its origin, normal and an axis.
/// Whether every curve lies in it is checked where the curves are copied. `flat` says that they
/// enclose no area.
fn plane_of(
    curves: &[&Value],
    ends: &[Option<[V3; 2]>],
    flat: &str,
) -> Result<(V3, V3, V3), String> {
    let mut points: Vec<V3> = ends.iter().flatten().flatten().copied().collect();
    let mut normal = None;
    for curve in curves {
        match curve.get("kind").and_then(Value::as_str) {
            Some("circle" | "arc") => {
                normal = normal.or_else(|| v3(curve.get("normal")).and_then(unit));
                if let (Some(center), Some(reference)) = (
                    v3(curve.get("center")),
                    v3(curve.get("reference_direction")),
                ) {
                    points.push(center);
                    points.push(sub(center, reference));
                }
            }
            Some("nurbs") => points.extend(
                curve
                    .pointer("/curve/poles/points")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|pole| v3(pole.get("point").or(Some(pole)))),
            ),
            _ => {}
        }
    }
    let origin = *points.first().ok_or(flat)?;
    let longest = |vectors: &mut dyn Iterator<Item = V3>| {
        vectors.max_by(|a, b| length(*a).total_cmp(&length(*b)))
    };
    let span = longest(&mut points.iter().map(|point| sub(*point, origin)))
        .and_then(unit)
        .ok_or(flat)?;
    let normal = match normal {
        Some(normal) => normal,
        None => longest(&mut points.iter().map(|point| cross(span, sub(*point, origin))))
            .filter(|normal| length(*normal) > COINCIDENT)
            .and_then(unit)
            .ok_or(flat)?,
    };
    let off = dot(span, normal);
    let x = unit(sub(span, normal.map(|part| part * off)))
        .ok_or("its 3D sketch profile boundary is not planar")?;
    Ok((origin, normal, x))
}

/// A planar sketch named `title` that holds exact copies of the boundaries `selected` of the 3D
/// sketch `sketch`, each a row with its plane and the curves it runs along. `nested` takes the
/// boundaries as one selection of closed outlines, where one inside another is its hole.
fn copy(
    sketch: &str,
    selected: &[&Value],
    title: &str,
    nested: bool,
    ctx: &mut Context,
    constraint_limit: usize,
) -> Result<(String, Value), String> {
    let first_profile = selected.first().ok_or("its 3D profile is missing")?;
    let origin = v3(first_profile.get("origin")).ok_or("its 3D profile origin is missing")?;
    let normal = v3(first_profile.get("normal"))
        .and_then(unit)
        .ok_or("its 3D profile normal is missing")?;
    let x = v3(first_profile.get("u_axis"))
        .and_then(unit)
        .ok_or("its 3D profile axis is missing")?;
    let y = unit(cross(normal, x)).ok_or("its 3D profile axes are parallel")?;
    let mut rings = Vec::new();
    let mut ids = BTreeSet::new();
    let frame = Frame {
        origin,
        normal,
        x,
        y,
    };
    let mut entities = Vec::new();
    for profile in selected {
        let ring = profile
            .get("boundary")
            .and_then(Value::as_array)
            .filter(|r| !r.is_empty() && r.len() <= MAX_EDGES)
            .ok_or("its 3D profile is not a resolved bounded loop")?;
        if entities.len().saturating_add(ring.len()) > MAX_EDGES {
            return Err("its 3D profile selection exceeds SolidCraft’s 2000-edge limit".to_owned());
        }
        let mut boundary = Vec::new();
        for use_ in ring {
            let entity = use_
                .get("entity")
                .and_then(Value::as_str)
                .ok_or("its 3D profile boundary is missing")?;
            let row = ctx
                .row("spatial_sketch_entities", entity)
                .filter(|e| e.get("sketch").and_then(Value::as_str) == Some(sketch))
                .ok_or("its 3D profile uses a missing sketch curve")?;
            let geometry = row
                .get("geometry")
                .ok_or("its 3D profile curve has no geometry")?;
            let (geometry, flipped) = frame.geometry(geometry)?;
            boundary.push((
                entity.to_owned(),
                use_.get("reversed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    ^ flipped,
            ));
            if ids.insert(entity.to_owned()) {
                entities.push(json!({"id":entity,"construction":false,"geometry":geometry}));
            }
        }
        rings.push(boundary);
    }
    let id = ctx.id();
    let (mut feature, mapped) = synthesized(id, title, (origin, x, y), &entities)?;
    // Check the source traversal after exact curve conversion, including chains of spline pieces.
    for ring in &rings {
        let mut first = None;
        let mut previous = None;
        for (entity, reversed) in ring {
            let curve = mapped
                .curve(entity)
                .ok_or("its 3D profile curve cannot be expressed exactly")?;
            if curve.kind == "circle" && ring.len() == 1 {
                continue;
            }
            let (a, b) = curve
                .start
                .zip(curve.end)
                .and_then(|(a, b)| mapped.points.get(a).zip(mapped.points.get(b)))
                .ok_or("its 3D profile curve has no resolved ends")?;
            let (from, to) = if *reversed { (b.1, a.1) } else { (a.1, b.1) };
            if previous.is_some_and(|p| distance(from, p) > COINCIDENT) {
                return Err("its 3D profile boundary is not closed".to_owned());
            }
            first.get_or_insert(from);
            previous = Some(to);
        }
        if first
            .zip(previous)
            .is_some_and(|(a, b)| distance(a, b) > COINCIDENT)
        {
            return Err("its 3D profile boundary is not closed".to_owned());
        }
    }
    let whole = if nested {
        nesting(&rings, &entities, &mapped)?
    } else {
        None
    };
    let mut constraints = Vec::new();
    for row in ctx
        .arena("spatial_sketch_constraints")
        .iter()
        .filter(|r| r.get("sketch").and_then(Value::as_str) == Some(sketch))
    {
        let Some(definition) = row.get("definition") else {
            continue;
        };
        let kind = definition.get("kind").and_then(Value::as_str);
        // Borrow a slice: repeated relations may contain arbitrarily many occurrences.
        let entities = match kind {
            Some("line_length" | "parallel_to_direction") => definition
                .get("entity")
                .map(std::slice::from_ref)
                .unwrap_or_default(),
            Some("repeated_line_length") => definition
                .get("entities")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default(),
            _ => continue,
        };
        for entity in entities {
            let Some(curve) = entity.as_str().and_then(|e| mapped.curve(e)) else {
                continue;
            };
            if curve.kind != "line" {
                continue;
            }
            let constraint = if kind == Some("parallel_to_direction") {
                let Some(direction) = v3(definition.get("direction")).and_then(unit) else {
                    continue;
                };
                let kind = if dot(direction, x).abs() >= 1.0 - 1e-9 {
                    "horizontal"
                } else if dot(direction, y).abs() >= 1.0 - 1e-9 {
                    "vertical"
                } else {
                    continue;
                };
                json!({"type": kind, "l": curve.index})
            } else {
                let Some(param) = definition
                    .get("parameter")
                    .and_then(Value::as_str)
                    .and_then(|p| ctx.params.get(p))
                else {
                    continue;
                };
                let Some((a, b)) = curve
                    .start
                    .zip(curve.end)
                    .and_then(|(a, b)| mapped.points.get(a).zip(mapped.points.get(b)))
                else {
                    continue;
                };
                json!({"type": "length", "l": curve.index, "value": distance(a.1,b.1), "param": param})
            };
            if constraints.len() == constraint_limit {
                return Err(format!(
                    "its planar 3D sketch profile exceeds the {constraint_limit}-constraint copy limit; reduce repeated relations and convert again"
                ));
            }
            constraints.push(constraint);
        }
    }
    for (index, constraint) in constraints.iter_mut().enumerate() {
        if let Some(fields) = constraint.as_object_mut() {
            fields.insert("id".to_owned(), json!(format!("k{}", index + 1)));
        }
    }
    if let Some(sketch) = feature.get_mut("sketch").and_then(Value::as_object_mut) {
        sketch.insert("constraints".to_owned(), json!(constraints));
    }
    let selection = match whole {
        Some(whole) => whole,
        None => {
            let loops = mapped.boundaries(
                rings
                    .into_iter()
                    .map(|ring| ring.into_iter().map(|(entity, _)| entity).collect())
                    .collect(),
            )?;
            json!({"type": "curves", "loops": loops})
        }
    };
    let key = format!("spatial-profile-{id}");
    ctx.extra.push(feature);
    ctx.sketches.insert(key.clone(), mapped);
    Ok((key, selection))
}

/// Several closed outlines as whole boundaries with their holes, under the even-odd rule that
/// outlines of a planar sketch follow. `None` for one outline, which needs none.
fn nesting(
    rings: &[Vec<(String, bool)>],
    entities: &[Value],
    mapped: &Mapped,
) -> Result<Option<Value>, String> {
    let table: Vec<Vec<Value>> = rings
        .iter()
        .map(|ring| {
            ring.iter()
                .map(|(entity, reversed)| json!({"entity": entity, "reversed": reversed}))
                .collect()
        })
        .collect();
    let entities: Vec<&Value> = entities.iter().collect();
    if table
        .iter()
        .any(|members| crossing::crossed_loop(members, &entities))
    {
        return Err(
            "the outline of its 3D sketch profile crosses itself, which is not supported yet"
                .to_owned(),
        );
    }
    if table.len() < 2 {
        return Ok(None);
    }
    let every: Vec<usize> = (0..table.len()).collect();
    crossing::arrangement(&json!({"profiles": table}), &entities, &every)
        .and_then(|regions| whole_boundaries(&table, regions, mapped))
        .map(Some)
        .ok_or_else(|| {
            "the outlines of its 3D sketch profile touch, cross, or cannot be followed, so the \
             regions they bound are not known; this is not supported yet"
                .to_owned()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        Frame {
            origin: [2.0, 3.0, 4.0],
            normal: [0.0, 1.0, 0.0],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 0.0, -1.0],
        }
    }

    fn square(relations: Vec<Value>) -> Value {
        let corners = [
            [0.0, 0.0, 0.0],
            [5.0, 0.0, 0.0],
            [5.0, 5.0, 0.0],
            [0.0, 5.0, 0.0],
        ];
        let xyz = |[x, y, z]: V3| json!({"x":x,"y":y,"z":z});
        json!({
            "spatial_sketches":[{"id":"s","profiles":[{
                "origin":xyz(corners[0]),"normal":xyz([0.0,0.0,1.0]),"u_axis":xyz([1.0,0.0,0.0]),
                "boundary":(0..4).map(|i| json!({"entity":format!("e{i}"),"reversed":false})).collect::<Vec<_>>()
            }]}],
            "spatial_sketch_entities":(0..4).map(|i| json!({"id":format!("e{i}"),"sketch":"s","geometry":{
                "kind":"line","start":xyz(corners[i]),"end":xyz(corners[(i+1)%4])
            }})).collect::<Vec<_>>(),
            "spatial_sketch_constraints":relations
        })
    }

    #[test]
    fn a_profile_names_the_curve_its_3d_sketch_left_out() {
        let why = "ellipses and elliptical arcs in a 3D sketch are not supported yet";
        let reason = frame()
            .geometry(&json!({"kind":"not_carried","why":why}))
            .unwrap_err();
        assert_eq!(
            reason,
            format!("its 3D profile uses a curve the 3D sketch does not carry: {why}")
        );
    }

    #[test]
    fn profile_copy_bounds_repeated_entities_and_the_total_across_rows() {
        let repeated = |entities: Vec<Value>| {
            json!({"sketch":"s","definition":{
                "kind":"repeated_line_length","entities":entities,"parameter":"p"
            }})
        };
        let four: Vec<_> = (0..4).map(|i| json!(format!("e{i}"))).collect();
        let reference = json!({"value":{"sketch":"s","profiles":[0]}});
        for (rows, accepted) in [
            (vec![repeated(four.clone())], true),
            (vec![repeated(vec![json!("e0"); 100_000])], false),
            (vec![repeated(four.clone()), repeated(four.clone())], false),
            (
                vec![
                    repeated(four),
                    json!({"sketch":"s","definition":{
                        "kind":"parallel_to_direction","entity":"e0","direction":{"x":1.0,"y":0.0,"z":0.0}
                    }}),
                ],
                false,
            ),
        ] {
            let source = square(rows);
            let mut ctx = Context::testing(&source);
            ctx.target_version = crate::SolidCraftVersion::V0_44_0;
            ctx.spatial.insert(
                "s".to_owned(),
                super::super::Mapped {
                    feature: 1,
                    wires: Default::default(),
                },
            );
            ctx.params.insert("p".to_owned(), "length".to_owned());
            let result = map_limited(&reference, &mut ctx, 4);
            if accepted {
                assert!(result.is_ok(), "{result:?}");
                let constraints = ctx.extra[0]["sketch"]["constraints"].as_array().unwrap();
                assert_eq!(constraints.len(), 4);
                assert_eq!(constraints[3]["id"], "k4");
                assert_eq!(constraints[3]["param"], "length");
            } else {
                assert!(result.unwrap_err().contains("4-constraint copy limit"));
                assert!(ctx.extra.is_empty());
                assert!(ctx.sketches.is_empty());
            }
        }
    }

    #[test]
    fn tilted_profiles_preserve_positions_and_refuse_out_of_plane_points() {
        assert_eq!(
            frame()
                .point(Some(&json!({"x":7.0,"y":3.0,"z":-2.0})))
                .unwrap(),
            json!({"u":5.0,"v":6.0})
        );
        assert!(frame()
            .point(Some(&json!({"x":7.0,"y":4.0,"z":-2.0})))
            .unwrap_err()
            .contains("not planar"));
    }

    #[test]
    fn sketch_arc_projection_keeps_both_senses_with_opposite_normals() {
        for normal in [-1.0, 1.0] {
            for sweep in [-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2] {
                let (geometry, reversed) = frame()
                    .geometry(&json!({"kind":"arc",
                    "center":{"x":2.0,"y":3.0,"z":4.0},"normal":{"x":0.0,"y":normal,"z":0.0},
                    "reference_direction":{"x":1.0,"y":0.0,"z":0.0},"radius":5.0,
                    "start_angle":0.0,"end_angle":sweep}))
                    .unwrap();
                assert_eq!(reversed, normal < 0.0);
                let start = geometry["start_angle"].as_f64().unwrap();
                let end = geometry["end_angle"].as_f64().unwrap();
                assert!((end - start - sweep).abs() < 1e-9);
                let midpoint = (start + end) / 2.0;
                assert!((midpoint.cos() - (sweep / 2.0).cos()).abs() < 1e-9);
                assert!((midpoint.sin() - normal * (sweep / 2.0).sin()).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn opposite_arc_normals_reverse_the_boundary_use() {
        let (arc,reversed) = frame().geometry(&json!({"kind":"arc","center":{"x":2.0,"y":3.0,"z":4.0},"normal":{"x":0.0,"y":-1.0,"z":0.0},"reference_direction":{"x":1.0,"y":0.0,"z":0.0},"radius":5.0,"start_angle":0.0,"end_angle":std::f64::consts::FRAC_PI_2})).unwrap();
        assert!(reversed);
        assert_eq!(arc["center"], json!({"u":0.0,"v":0.0}));
        assert_eq!(arc["start_angle"], -std::f64::consts::FRAC_PI_2);
        assert_eq!(arc["end_angle"], 0.0);
    }

    #[test]
    fn projected_rational_splines_keep_weights_and_refuse_nonplanar_poles() {
        let mut source = json!({"kind":"nurbs","curve":{"degree":2,"knots":[0.0,0.0,0.0,1.0,1.0,1.0],"poles":{"kind":"rational","points":[{"point":{"x":2.0,"y":3.0,"z":4.0},"weight":1.0},{"point":{"x":5.0,"y":3.0,"z":0.0},"weight":0.5},{"point":{"x":8.0,"y":3.0,"z":4.0},"weight":1.0}]}}});
        let (curve, reversed) = frame().geometry(&source).unwrap();
        assert!(!reversed);
        assert_eq!(
            curve["curve"]["poles"]["points"][1],
            json!({"point":{"u":3.0,"v":4.0},"weight":0.5})
        );
        assert_eq!(curve["curve"]["knots"], source["curve"]["knots"]);
        source["curve"]["poles"]["points"][1]["point"]["y"] = json!(4.0);
        assert!(frame()
            .geometry(&source)
            .unwrap_err()
            .contains("not planar"));
    }

    /// A 3D sketch `s` of lines between `corners`, one for each pair of `edges`.
    fn wireframe(corners: &[V3], edges: &[[usize; 2]]) -> Value {
        json!({
            "spatial_sketches":[{"id":"s","profiles":[]}],
            "spatial_sketch_entities":edges.iter().enumerate().map(|(i, [a, b])| json!({
                "id":format!("e{i}"),"sketch":"s","geometry":{"kind":"line",
                    "start":xyz(corners[*a]),"end":xyz(corners[*b])}})).collect::<Vec<_>>(),
            "spatial_sketch_constraints":[]
        })
    }

    fn sectioned(source: &Value, picked: &[&str]) -> (Result<(String, Value), String>, Vec<Value>) {
        let mut ctx = Context::testing(source);
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        let wires = source["spatial_sketch_entities"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| (row["id"].as_str().unwrap().to_owned(), vec!["w".to_owned()]))
            .collect();
        ctx.spatial
            .insert("s".to_owned(), super::super::Mapped { feature: 1, wires });
        let result = section(Some(&json!({"sketch":"s","curves":picked})), &mut ctx);
        (result, ctx.extra)
    }

    const CORNERS: [V3; 6] = [
        [0.0, 0.0, 2.0],
        [6.0, 0.0, 2.0],
        [6.0, 0.0, 7.0],
        [0.0, 0.0, 7.0],
        [9.0, 0.0, 9.0],
        [6.0, 3.0, 7.0],
    ];

    #[test]
    fn a_loft_section_orders_the_curves_of_one_closed_loop() {
        // Drawn in either direction and picked out of order, in the plane y = 0.
        let source = wireframe(&CORNERS, &[[0, 1], [3, 2], [2, 1], [3, 0], [2, 4]]);
        let (result, extra) = sectioned(&source, &["e0", "e1", "e2", "e3"]);
        let (_, profiles) = result.unwrap();
        assert_eq!(profiles["type"], "curves");
        assert_eq!(profiles["loops"][0].as_array().unwrap().len(), 4);
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0]["name"], "3D sketch loft section");
        assert_eq!(extra[0]["sketch"]["curves"].as_array().unwrap().len(), 4);

        let mut circle = wireframe(&CORNERS, &[[0, 1]]);
        circle["spatial_sketch_entities"][0]["geometry"] = json!({"kind":"circle",
            "center":xyz([1.0, 2.0, 3.0]),"normal":xyz([0.0, 1.0, 0.0]),
            "reference_direction":xyz([1.0, 0.0, 0.0]),"radius":2.0});
        assert!(sectioned(&circle, &["e0"]).0.is_ok());
    }

    #[test]
    fn a_loft_section_that_is_no_closed_planar_loop_is_refused() {
        let ring = [[0, 1], [1, 2], [2, 3], [3, 0], [2, 4], [2, 5], [5, 3]];
        let mut source = wireframe(&CORNERS, &ring);
        for (picked, reason) in [
            (&["e0"][..], "not closed"),
            (&["e0", "e1", "e2"][..], "not closed"),
            (&["e0", "e1", "e2", "e3", "e4"][..], "branch"),
            (&["e0", "e1", "e5", "e6", "e3"][..], "not planar"),
            (&["e9"][..], "does not carry"),
        ] {
            let (result, extra) = sectioned(&source, picked);
            let refusal = result.unwrap_err();
            assert!(refusal.contains(reason), "{picked:?}: {refusal}");
            assert!(extra.is_empty());
        }
        source["spatial_sketch_entities"][3]["geometry"] =
            json!({"kind":"native","native_kind":"unread"});
        let refusal = sectioned(&source, &["e0", "e1", "e2", "e3"]).0.unwrap_err();
        assert!(refusal.contains("not a curve"), "{refusal}");
    }

    #[test]
    fn two_separate_loops_are_not_one_section() {
        let at = |x: f64, z: f64| [x, 0.0, z];
        let corners = [
            at(0.0, 0.0),
            at(1.0, 0.0),
            at(0.0, 1.0),
            at(5.0, 0.0),
            at(6.0, 0.0),
            at(5.0, 1.0),
        ];
        let source = wireframe(&corners, &[[0, 1], [1, 2], [2, 0], [3, 4], [4, 5], [5, 3]]);
        let refusal = sectioned(&source, &["e0", "e1", "e2", "e3", "e4", "e5"])
            .0
            .unwrap_err();
        assert!(refusal.contains("one closed loop"), "{refusal}");
    }

    /// The tilted plane the drawn profiles below lie in: a point of it at `u`, `v`, and its axes.
    const U: V3 = [0.6, 0.0, 0.8];
    const V: V3 = [0.0, 1.0, 0.0];
    const N: V3 = [-0.8, 0.0, 0.6];

    fn tilted(u: f64, v: f64) -> V3 {
        let [x, y, z] = U.map(|part| part * u);
        let [a, b, c] = V.map(|part| part * v);
        [1.0 + x + a, 2.0 + y + b, 3.0 + z + c]
    }

    fn tilted_line(a: [f64; 2], b: [f64; 2]) -> Value {
        json!({"kind":"line","start":xyz(tilted(a[0], a[1])),"end":xyz(tilted(b[0], b[1]))})
    }

    fn tilted_circle(center: [f64; 2], radius: f64) -> Value {
        json!({"kind":"circle","center":xyz(tilted(center[0], center[1])),"normal":xyz(N),
            "reference_direction":xyz(U),"radius":radius})
    }

    /// A line, an arc, a spline and a line around one closed outline.
    fn outline() -> Vec<Value> {
        vec![
            tilted_line([0.0, -5.0], [10.0, -5.0]),
            json!({"kind":"arc","center":xyz(tilted(10.0, 0.0)),"normal":xyz(N),
                "reference_direction":xyz(U),"radius":5.0,
                "start_angle":-std::f64::consts::FRAC_PI_2,"end_angle":std::f64::consts::FRAC_PI_2}),
            // Drawn against the way the outline runs.
            json!({"kind":"nurbs","curve":{"degree":2,"knots":[0.0,0.0,0.0,1.0,1.0,1.0],
                "periodic":false,"poles":{"kind":"polynomial","points":[
                    xyz(tilted(0.0, 5.0)), xyz(tilted(5.0, 8.0)), xyz(tilted(10.0, 5.0))]}}}),
            tilted_line([0.0, 5.0], [0.0, -5.0]),
        ]
    }

    /// The profile of every curve of `geometry`, moved along `travel` or revolved.
    fn drawn_profile(
        geometry: Vec<Value>,
        travel: Option<V3>,
    ) -> (Result<(String, Value), String>, Option<Value>) {
        let count = geometry.len();
        let source = json!({
            "spatial_sketches":[{"id":"s","profiles":[]}],
            "spatial_sketch_entities":geometry.into_iter().enumerate().map(|(i, geometry)|
                json!({"id":format!("e{i}"),"sketch":"s","geometry":geometry})).collect::<Vec<_>>(),
            "spatial_sketch_constraints":[]
        });
        let mut ctx = Context::testing(&source);
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        ctx.spatial.insert(
            "s".to_owned(),
            super::super::Mapped {
                feature: 1,
                wires: Default::default(),
            },
        );
        let mut value = json!({"sketch":"s",
            "curves":(0..count).map(|i| format!("e{i}")).collect::<Vec<_>>()});
        if let Some(travel) = travel {
            value["travel"] = xyz(travel);
        }
        let result = map(
            &json!({"kind":"spatial_sketch_profiles","value":value}),
            &mut ctx,
        );
        (result, ctx.extra.pop())
    }

    fn sketch_normal(feature: &Value) -> V3 {
        let axis = |name: &str| -> V3 {
            serde_json::from_value(feature["plane"]["plane"][name].clone()).unwrap()
        };
        cross(axis("x_dir"), axis("y_dir"))
    }

    #[test]
    fn a_drawn_profile_is_copied_to_the_plane_square_to_its_travel() {
        for sign in [1.0, -1.0] {
            let travel = N.map(|part| part * sign);
            let (result, feature) = drawn_profile(outline(), Some(travel));
            let (_, selection) = result.unwrap();
            assert_eq!(selection["type"], "curves");
            assert_eq!(selection["loops"].as_array().unwrap().len(), 1);
            assert_eq!(selection["loops"][0].as_array().unwrap().len(), 4);
            let feature = feature.unwrap();
            assert_eq!(feature["name"], "3D sketch extrude profile");
            let kinds: Vec<_> = feature["sketch"]["curves"]
                .as_array()
                .unwrap()
                .iter()
                .map(|curve| curve["type"].as_str().unwrap())
                .collect();
            assert_eq!(kinds, ["line", "arc", "spline", "line"]);
            // The side the extrude runs to follows the stated vector alone.
            let normal = sketch_normal(&feature);
            assert!(length(sub(normal, travel)) < 1e-9, "{normal:?}");
        }
    }

    #[test]
    fn a_drawn_outline_inside_another_is_its_hole() {
        let mut curves = outline();
        curves.push(tilted_circle([5.0, 0.0], 2.0));
        for travel in [Some(N), None] {
            let (result, feature) = drawn_profile(curves.clone(), travel);
            let (_, selection) = result.unwrap();
            assert_eq!(selection["type"], "whole_boundaries", "{selection}");
            let profiles = selection["profiles"].as_array().unwrap();
            assert_eq!(profiles.len(), 1);
            assert_eq!(profiles[0]["outer"].as_array().unwrap().len(), 4);
            assert_eq!(profiles[0]["holes"].as_array().unwrap().len(), 1);
            let title = match travel {
                Some(_) => "3D sketch extrude profile",
                None => "3D sketch revolve profile",
            };
            assert_eq!(feature.unwrap()["name"], title);
        }
        // Beside each other, each is a region of its own.
        let apart = vec![
            tilted_circle([0.0, 0.0], 2.0),
            tilted_circle([9.0, 0.0], 2.0),
        ];
        let (_, selection) = drawn_profile(apart, Some(N)).0.unwrap();
        assert_eq!(selection["profiles"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_drawn_profile_that_is_no_closed_flat_region_is_refused() {
        let mut open = outline();
        open.pop();
        let mut branched = outline();
        branched.push(tilted_line([0.0, 5.0], [10.0, 5.0]));
        let mut lifted = outline();
        lifted.push(
            json!({"kind":"circle","center":xyz([0.0; 3]),"normal":xyz(N),
            "reference_direction":xyz(U),"radius":1.0}),
        );
        let mut unread = outline();
        unread[2] = json!({"kind":"not_carried","why":"ellipses are not supported yet"});
        let mut point = outline();
        point.push(json!({"kind":"point","position":xyz(tilted(5.0, 0.0))}));
        let crossing = vec![
            tilted_circle([0.0, 0.0], 5.0),
            tilted_circle([4.0, 0.0], 5.0),
        ];
        let bow = vec![
            tilted_line([0.0, 0.0], [4.0, 4.0]),
            tilted_line([4.0, 4.0], [4.0, 0.0]),
            tilted_line([4.0, 0.0], [0.0, 4.0]),
            tilted_line([0.0, 4.0], [0.0, 0.0]),
        ];
        let back = vec![
            tilted_line([0.0, 0.0], [4.0, 4.0]),
            tilted_line([4.0, 4.0], [0.0, 0.0]),
        ];
        for (curves, travel, reason) in [
            (open, N, "not closed"),
            (branched, N, "branches"),
            (lifted, N, "not planar"),
            (unread, N, "ellipses are not supported yet"),
            (point, N, "point geometry is not supported yet"),
            (crossing, N, "touch, cross"),
            (bow, N, "crosses itself"),
            (back, N, "encloses no area"),
            (outline(), [0.0, 0.0, 1.0], "oblique extrusion"),
            // Within the plane.
            (outline(), V, "oblique extrusion"),
        ] {
            let (result, feature) = drawn_profile(curves, Some(travel));
            let refusal = result.unwrap_err();
            assert!(refusal.contains(reason), "{reason}: {refusal}");
            assert!(feature.is_none());
        }
    }

    #[test]
    fn a_drawn_profile_reaches_as_far_as_its_curves() {
        let source = json!({"spatial_sketch_entities":[
            {"id":"e0","sketch":"s","geometry":tilted_line([1.0, 0.0], [4.0, 0.0])},
            {"id":"e1","sketch":"s","geometry":tilted_circle([6.0, 0.0], 2.0)},
            {"id":"e2","sketch":"s","geometry":outline()[2].clone()}]});
        let ctx = Context::testing(&source);
        let along = |point: V3| dot(sub(point, tilted(0.0, 0.0)), U);
        let of = |curves: &[&str]| {
            reach(
                &json!({"kind":"spatial_sketch_profiles","value":{"sketch":"s","curves":curves}}),
                &ctx,
                along,
            )
        };
        let (low, high) = of(&["e0", "e1"]).unwrap();
        assert!((low - 1.0).abs() < 1e-9 && (high - 8.0).abs() < 1e-9);
        assert_eq!(of(&["e0", "e2"]), None);
        assert_eq!(of(&["e9"]), None);
    }
}
