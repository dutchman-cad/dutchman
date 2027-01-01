//! Coils, which wind a section given by size round a helix, and helical sweeps of a sketch.
//!
//! A helix that widens or narrows and a flat spiral have kinds of their own (`conical_coil`,
//! `spiral_coil`, `conical_helical_sweep`, `spiral_sweep`): a reader written for the plain ones
//! would ignore a field for the radius and wind the wrong shape.

use serde_json::{json, Map, Value};

use super::super::json::{kind, payload, text, vector};
use super::super::{helix, ops, parameters::Binder, sketch::Sketches};
use super::geometry::{field3, number, P3};
use super::loft::{solid_form, source_options};
use super::{faces, steps, Source};

/// A count of turns: a dimension without a unit.
fn turns(source: &Source<'_>, value: f64, stated: Option<&Value>) -> Value {
    let mut count = source.dimension(value, "mm", stated);
    if let Some(fields) = count.as_object_mut() {
        fields.remove("unit");
    }
    count
}

/// The winding of a helix. The design states two of pitch, height, and turns, and the third
/// follows: height is pitch times turns. `law` is the design's own statement of the two.
fn winding(
    source: &Source<'_>,
    values: (f64, f64, f64),
    stated: [&str; 2],
    law: &Value,
) -> Map<String, Value> {
    let (pitch, height, count) = values;
    let own = |key: &str| law.pointer(&format!("/value/{key}"));
    let mut out = Map::new();
    out.insert("pitch".into(), source.dimension(pitch, "mm", own("pitch")));
    out.insert(
        "height".into(),
        source.dimension(height, "mm", own("height")),
    );
    out.insert("turns".into(), turns(source, count, own("turns")));
    out.insert("stated".into(), json!(stated));
    out
}

fn positive(row: &Value, key: &str) -> Result<f64, String> {
    number(row, key)
        .filter(|n| *n > 0.0)
        .ok_or_else(|| format!("its {key} is not a positive number"))
}

/// The axis the helix winds round and advances along.
fn axis(origin: P3, direction: P3) -> Value {
    json!({"through": origin, "direction": direction})
}

/// How the radius of a helix runs.
enum Radius<'a, 'b> {
    /// It stays the same.
    Even,
    /// It changes along the advance, as the design's taper says.
    Cone {
        taper: &'a Value,
        binder: &'a Binder<'b>,
        /// The radius the helix starts at, when the design states it.
        from: Option<f64>,
    },
    /// The helix doesn't advance, and only its radius changes.
    Flat(Map<String, Value>),
}

/// The helix that a helical sweep defines, or that a sweep takes from an earlier step.
fn helix_of<'a>(source: &'a Source<'_>, raw: &'a Value) -> Option<&'a Value> {
    match kind(raw) {
        Some("helical_sweep") => payload(raw).get("helix"),
        Some("sweep") => {
            let (_, curve) = helix::sweep_path(payload(raw), source.plan)?;
            curve.pointer("/definition/value")
        }
        _ => None,
    }
}

/// Whether the helix of this step changes its radius. The projected row can't say how it does, so
/// such a step is read from the design.
pub(super) fn widens(source: &Source<'_>, raw: &Value) -> bool {
    let Some(shape) = helix_of(source, raw).and_then(|helix| helix.get("shape")) else {
        return false;
    };
    if kind(shape) == Some("spiral") {
        return true;
    }
    let Some(taper) = payload(shape).get("taper").filter(|t| !t.is_null()) else {
        return false;
    };
    let binder = Binder::new(source.design);
    match kind(taper) {
        Some("angle") => binder.angle(payload(taper)) != Ok(0.0),
        Some("growth") => binder.number(payload(taper)) != Ok(0.0),
        _ => true,
    }
}

/// A coil or a helical sweep whose radius changes.
pub(super) fn widening(source: &Source<'_>, id: &str, raw: &Value) -> Result<Value, String> {
    faces::whole(source, id)?;
    widened(source, id, raw)
}

fn widened(source: &Source<'_>, id: &str, raw: &Value) -> Result<Value, String> {
    let binder = Binder::new(source.design);
    let own = helix_of(source, raw).ok_or("its helix is not stated")?;
    let shape = own.get("shape").ok_or("its helix is not stated")?;
    let joined = match kind(raw) {
        Some("sweep") => {
            let mut joined = helix::joined(payload(raw), id, source.plan, &binder, true)
                .ok_or("its helix is not stated")??;
            faces::whole(source, &joined.path)?;
            // What the source says about the helix beside its shape belongs to the sweep now.
            if let Some((_, curve)) = helix::sweep_path(payload(raw), source.plan) {
                for settings in ["native_options", "source_settings"] {
                    if let Some((stated, own)) =
                        curve.get(settings).zip(joined.operation.get_mut(settings))
                    {
                        own.clone_from(stated);
                    }
                }
            }
            Some(joined)
        }
        _ => None,
    };
    let operation = match &joined {
        Some(joined) => &joined.operation,
        None => payload(raw),
    };
    let flat = kind(shape) == Some("spiral");
    let swept_profile = operation.get("section").and_then(kind) != Some("generated");
    let start = match &joined {
        Some(joined) => Some(vector(&joined.start).ok_or("where its helix starts is not known")?),
        // The projection has no spiral with a stated start, so the start is compared here.
        None if flat && swept_profile && own.get("start").is_some_and(ops::stated) => {
            Some(helix::start_point(own, &binder)?)
        }
        None => None,
    };
    // The projection reads the profile, the axis, the hand, and the result of the same step with
    // an even radius. How the radius runs is read here.
    let mut even = operation.clone();
    if flat && swept_profile {
        if let Some(helix) = even.get_mut("helix").and_then(Value::as_object_mut) {
            helix.remove("start");
        }
    }
    let radius = if flat {
        let law = payload(shape)
            .get("law")
            .ok_or("how far its spiral winds is not stated")?;
        let spiral = spiral(source, own, law, &binder)?;
        let shape = even
            .pointer_mut("/helix/shape")
            .ok_or("its helix is not stated")?;
        let literal = |value: f64| json!({"kind": "literal", "value": value});
        *shape = json!({"kind": "spiral", "value": {"law": {"kind": "pitch_turns",
            "pitch": literal(spiral.per_turn.abs()), "turns": literal(spiral.turns)}}});
        Radius::Flat(spiral.fields)
    } else {
        even.pointer_mut("/helix/shape/value")
            .and_then(Value::as_object_mut)
            .and_then(|shape| shape.remove("taper"))
            .ok_or("how its radius changes is not stated")?;
        Radius::Cone {
            taper: payload(shape)
                .get("taper")
                .ok_or("how its radius changes is not stated")?,
            binder: &binder,
            from: start_radius(own, &binder)?,
        }
    };
    let sketches = Sketches::new(source.design);
    let even = json!({"kind": "helical_sweep", "value": even});
    let (row, _) = ops::project(&even, id, source.plan, &sketches, &binder)?;
    match kind(&row) {
        Some("coil") => wound(source, id, payload(&row), operation, &radius),
        Some("helical_sweep") => {
            if let Some(start) = start {
                helix::starts_at_profile(start, operation, payload(&row), &sketches)?;
            }
            swept(source, id, payload(&row), operation, &radius)
        }
        _ => Err("its helix is not one that is known".to_owned()),
    }
}

/// The radius a helix starts at, when the design states it as a radius or a diameter.
fn start_radius(helix: &Value, binder: &Binder<'_>) -> Result<Option<f64>, String> {
    let Some(start) = helix
        .get("start")
        .filter(|start| kind(start) == Some("radius"))
    else {
        return Ok(None);
    };
    let radius = start
        .get("radius")
        .ok_or("the radius its helix starts at is not stated")?;
    let value = binder.number(payload(radius))?;
    match kind(radius) {
        Some("radius") => Ok(Some(value)),
        Some("diameter") => Ok(Some(value / 2.0)),
        _ => Err("the radius its helix starts at is not known".to_owned()),
    }
}

struct Spiral {
    per_turn: f64,
    turns: f64,
    fields: Map<String, Value>,
}

/// A flat spiral. The design states two of the radial growth per turn, the turns, and the end
/// radius (cadmpeg's `SpiralLaw`). The growth has a sign: a negative one winds inward.
fn spiral(
    source: &Source<'_>,
    helix: &Value,
    law: &Value,
    binder: &Binder<'_>,
) -> Result<Spiral, String> {
    let stated = |key: &str| {
        law.get(key)
            .ok_or("how far its spiral winds is not stated")
            .map_err(str::to_owned)
    };
    let length = |key: &str| binder.number(stated(key)?);
    let count = || binder.plain(stated("turns")?);
    let start = start_radius(helix, binder)?;
    let from = || start.ok_or("its spiral ends at a radius, but where it starts is not stated");
    let (per_turn, turns, names) = match kind(law) {
        Some("pitch_turns") => (length("pitch")?, count()?, ["radius_per_turn", "turns"]),
        Some("end_radius_turns") => {
            let turns = count()?;
            let per_turn = (length("end")? - from()?) / turns;
            (per_turn, turns, ["end_radius", "turns"])
        }
        Some("end_radius_pitch") => {
            let per_turn = length("pitch")?;
            let turns = (length("end")? - from()?) / per_turn;
            (per_turn, turns, ["end_radius", "radius_per_turn"])
        }
        _ => return Err("how far its spiral winds is stated in a form that is not known".into()),
    };
    if !per_turn.is_finite() || per_turn == 0.0 || !turns.is_finite() || turns <= 0.0 {
        return Err("the radius and the turns of its spiral do not fit together".to_owned());
    }
    let mut fields = Map::new();
    fields.insert(
        "radius_per_turn".into(),
        source.dimension(per_turn, "mm", law.get("pitch")),
    );
    fields.insert("turns".into(), self::turns(source, turns, law.get("turns")));
    if let Some(start) = start {
        let end = start + per_turn * turns;
        past_axis(start, end)?;
        fields.insert(
            "end_radius".into(),
            source.dimension(end, "mm", law.get("end")),
        );
    }
    fields.insert("stated".into(), json!(names));
    Ok(Spiral {
        per_turn,
        turns,
        fields,
    })
}

fn past_axis(start: f64, end: f64) -> Result<(), String> {
    if start > 0.0 && end > 0.0 {
        Ok(())
    } else {
        Err("its helix narrows until it reaches its own axis, which \
            dutchman.history/1 has no description for yet"
            .to_owned())
    }
}

/// Which way Solid Edge says a helix narrows or widens. Section 6.5 of cadmpeg's
/// page on the Solid Edge formats states what 4 and 5 mean, and nothing about another value.
enum Side {
    NotStated,
    Known,
    Unknown,
}

fn taper_side(operation: &Value) -> Side {
    let option = operation
        .pointer("/native_options/solidedge:taper_side")
        .filter(|option| ops::stated(option));
    match option.map(|option| option.pointer("/value/value").and_then(Value::as_f64)) {
        None => Side::NotStated,
        Some(Some(side)) if side == 4.0 || side == 5.0 => Side::Known,
        Some(_) => Side::Unknown,
    }
}

/// Whether the source of this step says which way its cone angle runs. The design layer only
/// calls it a cone angle. cadmpeg's page on the SLDPRT format states that it is positive where the
/// radius grows along the advance. Section 6.5 of its page on the Solid Edge formats states the
/// same for the value it reads with a taper side of 4 or 5.
fn angle_runs_outward(id: &str, operation: &Value) -> bool {
    id.starts_with("sldprt:")
        || (id.starts_with("solidedge:") && matches!(taper_side(operation), Side::Known))
}

/// How far (mm) two statements of the radius at the start of a helix may lie apart.
const RADIUS_TOLERANCE: f64 = 1e-6;

/// What a taper adds to a helix of this pitch and these turns that starts at the radius `from`.
fn cone(
    source: &Source<'_>,
    id: &str,
    operation: &Value,
    (taper, binder): (&Value, &Binder<'_>),
    (pitch, turns, from): (f64, f64, Option<f64>),
) -> Result<Map<String, Value>, String> {
    let value = payload(taper);
    let (per_turn, stated, own) = match kind(taper) {
        Some("growth") => (
            binder.number(value)?,
            json!({"kind": "per_turn"}),
            Some(value),
        ),
        Some("angle") => {
            let angle = binder.angle(value)?;
            if !angle_runs_outward(id, operation) {
                return Err(
                    "its helix is conical, but the file does not say whether its cone angle \
                    widens or narrows it"
                        .to_owned(),
                );
            }
            if angle.abs() >= std::f64::consts::FRAC_PI_2 {
                return Err("its cone angle is a right angle or more".to_owned());
            }
            (
                pitch * angle.tan(),
                json!({"kind": "angle", "angle": source.dimension(angle, "rad", Some(value))}),
                None,
            )
        }
        // The design's ramp runs along the path. Only Solid Edge's format document says that it
        // is even along the advance, and not along the length of the curve.
        Some("radius") if kind(value) == Some("linear") && id.starts_with("solidedge:") => {
            let radius = |key: &str| {
                let stated = payload(value)
                    .get(key)
                    .ok_or("one of the two radii of its helix is not stated")?;
                Ok::<_, String>((binder.number(stated)?, stated))
            };
            let ((start, first), (end, last)) = (radius("start")?, radius("end")?);
            past_axis(start, end)?;
            if matches!(taper_side(operation), Side::Unknown) {
                return Err(
                    "its helix changes its radius toward a side whose meaning is not known"
                        .to_owned(),
                );
            }
            if from.is_some_and(|from| (from - start).abs() > RADIUS_TOLERANCE) {
                return Err("its helix states two different radii where it starts".to_owned());
            }
            (
                (end - start) / turns,
                json!({"kind": "radii", "start": source.dimension(start, "mm", Some(first)),
                    "end": source.dimension(end, "mm", Some(last))}),
                None,
            )
        }
        Some("radius") => {
            return Err(
                "its radius follows a law that dutchman.history/1 has no description for yet"
                    .to_owned(),
            )
        }
        _ => return Err("how its radius changes is stated in a form that is not known".to_owned()),
    };
    if !per_turn.is_finite() {
        return Err("how its radius changes is not a number".to_owned());
    }
    if let Some(from) = from {
        past_axis(from, from + per_turn * turns)?;
    }
    let mut fields = Map::new();
    fields.insert(
        "radius_per_turn".into(),
        source.dimension(per_turn, "mm", own),
    );
    fields.insert("taper".into(), stated);
    Ok(fields)
}

pub(super) fn coil(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    wound(source, id, row, payload(raw), &Radius::Even)
}

/// A coil from its row and `raw`, the operation the design states.
fn wound(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
    radius: &Radius<'_, '_>,
) -> Result<Value, String> {
    let built = row
        .get("construction")
        .ok_or("its construction is not stated")?;
    if number(built, "taper") != Some(0.0) {
        return Err("how a coil that widens or narrows does so is not read".to_owned());
    }
    let place = built
        .get("placement")
        .ok_or("its placement is not stated")?;
    let (origin, direction, radial) = field3(place, "origin")
        .zip(field3(place, "axis"))
        .zip(field3(place, "radial"))
        .map(|((origin, direction), radial)| (origin, direction, radial))
        .ok_or("its placement is not resolved")?;
    let helix = raw.get("helix").unwrap_or(&Value::Null);
    let diameter = number(built, "diameter").ok_or("its diameter is not a number")?;
    let extent = built
        .get("extent")
        .ok_or("how far it winds is not stated")?;
    let advance = || match kind(extent) {
        Some("height_pitch") => {
            let (height, pitch) = (positive(extent, "height")?, positive(extent, "pitch")?);
            Ok(((pitch, height, height / pitch), ["pitch", "height"]))
        }
        Some("revolutions_pitch") => {
            let (count, pitch) = (positive(extent, "revolutions")?, positive(extent, "pitch")?);
            Ok(((pitch, pitch * count, count), ["pitch", "turns"]))
        }
        Some("revolutions_height") => {
            let (count, height) = (
                positive(extent, "revolutions")?,
                positive(extent, "height")?,
            );
            Ok(((height / count, height, count), ["height", "turns"]))
        }
        Some("spiral") => Err("how far its flat spiral winds is not read".to_owned()),
        _ => Err("how far it winds is not known".to_owned()),
    };
    let law = helix.pointer("/shape/value/law").unwrap_or(&Value::Null);
    let (name, winding) = match radius {
        Radius::Even => {
            let (values, stated) = advance()?;
            ("coil", winding(source, values, stated, law))
        }
        Radius::Cone { taper, binder, .. } => {
            let (values, stated) = advance()?;
            let ((pitch, _, count), from) = (values, Some(diameter / 2.0));
            let mut fields = winding(source, values, stated, law);
            fields.extend(cone(
                source,
                id,
                raw,
                (*taper, *binder),
                (pitch, count, from),
            )?);
            ("conical_coil", fields)
        }
        Radius::Flat(fields) => ("spiral_coil", fields.clone()),
    };
    let shape = raw.pointer("/section/shape/value").unwrap_or(&Value::Null);
    let built_section = built.get("section").unwrap_or(&Value::Null);
    let size = |key: &str| -> Result<Value, String> {
        let value = number(built_section, key).ok_or("a size of its section is not a number")?;
        Ok(source.dimension(value, "mm", shape.get(key)))
    };
    let placed = built
        .get("section_placement")
        .and_then(Value::as_str)
        .filter(|placed| matches!(*placed, "inside" | "center" | "outside"))
        .ok_or("where its section lies is not stated")?;
    // The design states that a triangle lies in the plane of the helix axis (cadmpeg's
    // `SectionShape::Triangle`), but not for a circle. It also says no file settles which point
    // of a triangle lies on the helix when it is inside or outside (section 6.3 of its cadir-v11
    // document), so only a centered triangle can be rebuilt.
    let (section, plane) = match kind(built_section) {
        // A hollow section is its own kind: a reader of the plain circle would fill it.
        Some("circular") if built_section.get("inner_diameter").is_some() => (
            json!({"kind": "hollow_circle", "diameter": size("diameter")?,
                "inner_diameter": size("inner_diameter")?}),
            "not_stated",
        ),
        Some("circular") => (
            json!({"kind": "circle", "diameter": size("diameter")?}),
            "not_stated",
        ),
        Some("square") => {
            return Err("how a square section is turned about the helix is not stated".to_owned())
        }
        Some("internal_triangle" | "external_triangle") => {
            // The row names a missing apex like an outward one.
            let apex = match shape.get("apex").and_then(Value::as_str) {
                Some(apex @ ("inward" | "outward")) => apex,
                _ => {
                    return Err("which way the apex of its triangle points is not stated".to_owned())
                }
            };
            if placed != "center" {
                return Err(
                    "which point of its triangle lies on the helix is not stated when \
                    the triangle lies inside or outside it"
                        .to_owned(),
                );
            }
            (
                json!({"kind": "triangle", "altitude": size("size")?, "apex": apex}),
                "through_axis",
            )
        }
        _ => return Err("its section is of a form that is not known".to_owned()),
    };
    let hand = match built.get("clockwise").and_then(Value::as_bool) {
        Some(true) => "right",
        Some(false) => "left",
        None => return Err("its turning sense is not stated".to_owned()),
    };
    let result = row.get("result").ok_or("its result is not stated")?;
    let op = match kind(result) {
        Some("new_body") => "new_body",
        Some("boolean") => text(result, "operation").ok_or("its result is not stated")?,
        _ => return Err("its result is not stated".to_owned()),
    };
    let mut out = Map::new();
    out.insert("kind".into(), json!(name));
    out.insert("axis".into(), axis(origin, direction));
    out.insert("start_direction".into(), json!(radial));
    out.insert(
        "diameter".into(),
        source.dimension(diameter, "mm", helix.pointer("/start/radius/value")),
    );
    out.extend(winding);
    out.insert("hand".into(), json!(hand));
    out.insert("section".into(), section);
    out.insert("section_plane".into(), json!(plane));
    out.insert("section_placement".into(), json!(placed));
    if let Some(solid) = solid_form(raw) {
        out.insert("solid".into(), json!(solid));
    }
    if let Some(names) = source_options(raw) {
        out.insert("source_options".into(), json!(names));
    }
    out.insert(
        "effect".into(),
        steps::effect(
            source,
            id,
            Some(&json!(op)),
            raw.pointer("/output/boolean/targets"),
        ),
    );
    Ok(Value::Object(out))
}

pub(super) fn helical_sweep(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
) -> Result<Value, String> {
    swept(source, id, row, payload(raw), &Radius::Even)
}

/// A helical sweep of a profile from its row and `raw`, the operation the design states.
fn swept(
    source: &Source<'_>,
    id: &str,
    row: &Value,
    raw: &Value,
    radius: &Radius<'_, '_>,
) -> Result<Value, String> {
    let built = row
        .get("construction")
        .ok_or("its construction is not stated")?;
    if number(built, "cone_angle") != Some(0.0) || built.get("reversed") != Some(&json!(false)) {
        return Err("how its conical or reversed helix runs is not read".to_owned());
    }
    let (origin, direction) = field3(built, "axis_origin")
        .zip(field3(built, "axis_direction"))
        .ok_or("its axis is not resolved")?;
    let advance = || {
        let travel = built.get("travel").unwrap_or(&Value::Null);
        if kind(travel) != Some("axial") {
            return Err("how far it advances is not known".to_owned());
        }
        let values = (
            positive(built, "pitch")?,
            positive(travel, "height")?,
            positive(built, "turns")?,
        );
        let stated = match text(built, "law") {
            Some("pitch_height_angle") => ["pitch", "height"],
            Some("pitch_turns_angle") => ["pitch", "turns"],
            Some("height_turns_angle") => ["height", "turns"],
            _ => return Err("its helix parameter law is not known".to_owned()),
        };
        Ok((values, stated))
    };
    let law = raw
        .pointer("/helix/shape/value/law")
        .unwrap_or(&Value::Null);
    let (name, winding) = match radius {
        Radius::Even => {
            let (values, stated) = advance()?;
            ("helical_sweep", winding(source, values, stated, law))
        }
        Radius::Cone {
            taper,
            binder,
            from,
        } => {
            let (values, stated) = advance()?;
            let (pitch, _, count) = values;
            let mut fields = winding(source, values, stated, law);
            fields.extend(cone(
                source,
                id,
                raw,
                (*taper, *binder),
                (pitch, count, *from),
            )?);
            ("conical_helical_sweep", fields)
        }
        Radius::Flat(fields) => ("spiral_sweep", fields.clone()),
    };
    let hand = match built.get("left_handed").and_then(Value::as_bool) {
        Some(true) => "left",
        Some(false) => "right",
        None => return Err("its turning sense is not stated".to_owned()),
    };
    let op = text(row, "op").ok_or("its result is not stated")?;
    let mut out = Map::new();
    out.insert("kind".into(), json!(name));
    out.insert(
        "profile".into(),
        steps::profile(
            source,
            id,
            built.get("profile").ok_or("its profile is not stated")?,
        )?,
    );
    out.insert("axis".into(), axis(origin, direction));
    out.extend(winding);
    if !matches!(radius, Radius::Even) {
        // Turned about the axis or held to the helix, the profile makes two different shapes once
        // the radius changes. The design states neither.
        out.insert("orientation".into(), json!("not_stated"));
    }
    out.insert("hand".into(), json!(hand));
    if let Some(solid) = solid_form(raw) {
        out.insert("solid".into(), json!(solid));
    }
    if let Some(names) = source_options(raw) {
        out.insert("source_options".into(), json!(names));
    }
    out.insert(
        "effect".into(),
        steps::effect(
            source,
            id,
            Some(&json!(op)),
            raw.pointer("/output/boolean/targets"),
        ),
    );
    Ok(Value::Object(out))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::super::loft::tests::with_source;
    use super::*;

    fn literal(value: f64) -> Value {
        json!({"kind": "literal", "value": value})
    }

    fn w() -> Value {
        json!({"kind": "parameter", "value": "w"})
    }

    fn at(x: f64, y: f64, z: f64) -> Value {
        json!({"x": x, "y": y, "z": z})
    }

    fn coil_raw() -> Value {
        json!({"kind": "helical_sweep", "value": {
            "section": {"kind": "generated", "placement": "center",
                "shape": {"kind": "circle", "value": {"diameter": literal(1.0)}}},
            "helix": {"start": {"kind": "radius", "radius": {"kind": "diameter", "value": w()}},
                "shape": {"kind": "helix", "value": {"law": {"kind": "pitch_height",
                    "value": {"pitch": literal(5.0), "height": w()}}}}},
            "output": {"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}},
            "native_options": {}}})
    }

    fn coil_row() -> Value {
        json!({"construction": {
            "placement": {"kind": "explicit", "origin": at(0.0, 0.0, 1.0),
                "axis": at(0.0, 0.0, 1.0), "radial": at(1.0, 0.0, 0.0)},
            "diameter": 2.0,
            "extent": {"kind": "height_pitch", "height": 20.0, "pitch": 5.0},
            "section": {"kind": "circular", "diameter": 1.0},
            "section_placement": "center", "clockwise": true, "taper": 0.0},
            "result": {"kind": "new_body"}})
    }

    fn run_coil(row: &Value, raw: &Value) -> Result<Value, String> {
        with_source(|source| coil(source, "f1", row, raw))
    }

    #[test]
    fn a_coil_states_its_axis_start_winding_hand_and_section() {
        let out = run_coil(&coil_row(), &coil_raw()).unwrap();
        assert_eq!(out["kind"], "coil");
        assert_eq!(
            out["axis"],
            json!({"through": [0.0, 0.0, 1.0], "direction": [0.0, 0.0, 1.0]})
        );
        assert_eq!(out["start_direction"], json!([1.0, 0.0, 0.0]));
        assert_eq!(
            out["diameter"],
            json!({"value": 2.0, "unit": "mm", "parameter": "w"})
        );
        assert_eq!(out["pitch"], json!({"value": 5.0, "unit": "mm"}));
        assert_eq!(out["height"]["value"], 20.0);
        assert_eq!(out["turns"], json!({"value": 4.0}));
        assert_eq!(out["stated"], json!(["pitch", "height"]));
        assert_eq!(out["hand"], "right");
        assert_eq!(
            out["section"],
            json!({"kind": "circle", "diameter": {"value": 1.0, "unit": "mm"}})
        );
        assert_eq!(out["section_placement"], "center");
        assert_eq!(out["section_plane"], "not_stated");
        assert_eq!(out["solid"], true);
        assert_eq!(out["effect"], json!({"result": "new_body"}));
    }

    #[test]
    fn the_other_laws_derive_the_third_value_and_a_cut_names_its_effect() {
        let mut row = coil_row();
        row["construction"]["extent"] =
            json!({"kind": "revolutions_pitch", "revolutions": 3.0, "pitch": 4.0});
        row["construction"]["clockwise"] = json!(false);
        row["result"] = json!({"kind": "boolean", "operation": "cut"});
        let out = run_coil(&row, &coil_raw()).unwrap();
        assert_eq!(out["height"]["value"], 12.0);
        assert_eq!(out["turns"]["value"], 3.0);
        assert_eq!(out["stated"], json!(["pitch", "turns"]));
        assert_eq!(out["hand"], "left");
        assert_eq!(out["effect"]["result"], "cut");
        row["construction"]["extent"] =
            json!({"kind": "revolutions_height", "revolutions": 4.0, "height": 10.0});
        let out = run_coil(&row, &coil_raw()).unwrap();
        assert_eq!(out["pitch"]["value"], 2.5);
    }

    #[test]
    fn a_triangle_section_states_its_size_and_apex_and_a_square_is_refused() {
        let mut row = coil_row();
        row["construction"]["section"] = json!({"kind": "square", "size": 2.0});
        assert!(run_coil(&row, &coil_raw()).unwrap_err().contains("square"));
        row["construction"]["section"] = json!({"kind": "internal_triangle", "size": 3.0});
        row["construction"]["section_placement"] = json!("center");
        let mut raw = coil_raw();
        raw["value"]["section"]["shape"] =
            json!({"kind": "triangle", "value": {"size": literal(3.0), "apex": "inward"}});
        let out = run_coil(&row, &raw).unwrap();
        assert_eq!(
            out["section"],
            json!({"kind": "triangle", "altitude": {"value": 3.0, "unit": "mm"},
                "apex": "inward"})
        );
        assert_eq!(out["section_plane"], "through_axis");
        // Where a triangle off center lies on the helix is not stated.
        for placed in ["inside", "outside"] {
            row["construction"]["section_placement"] = json!(placed);
            assert!(run_coil(&row, &raw).unwrap_err().contains("which point"));
        }
        row["construction"]["section_placement"] = json!("center");
        // The row would call a missing apex an outward one.
        raw["value"]["section"]["shape"]["value"]
            .as_object_mut()
            .unwrap()
            .remove("apex");
        assert!(run_coil(&row, &raw).unwrap_err().contains("apex"));
    }

    #[test]
    fn a_coil_that_cannot_be_described_is_refused() {
        let refused = |change: &dyn Fn(&mut Value)| {
            let mut row = coil_row();
            change(&mut row);
            run_coil(&row, &coil_raw()).unwrap_err()
        };
        assert!(refused(&|row| row["construction"]["taper"] = json!(0.1)).contains("widens"));
        assert!(
            refused(&|row| row["construction"]["extent"] = json!({"kind": "spiral"}))
                .contains("spiral")
        );
        assert!(
            refused(&|row| row["construction"]["section"] = json!({"kind": "weird"}))
                .contains("section")
        );
        assert!(refused(&|row| row["construction"]["clockwise"] = Value::Null).contains("turning"));
        assert!(refused(&|row| row["construction"]["placement"] = json!({})).contains("placement"));
        assert!(refused(&|row| row["construction"]["extent"] =
            json!({"kind": "height_pitch", "height": 0.0, "pitch": 5.0}))
        .contains("positive"));
        assert!(refused(&|row| row["result"] = json!({})).contains("result"));
    }

    fn helix_row() -> Value {
        json!({"op": "join", "construction": {
            "profile": {"kind": "sketch", "value": "s1"},
            "axis_origin": at(0.0, 0.0, 0.0), "axis_direction": at(0.0, 0.0, 1.0),
            "law": "pitch_turns_angle", "pitch": 5.0,
            "travel": {"kind": "axial", "height": 10.0}, "turns": 2.0,
            "cone_angle": 0.0, "left_handed": true, "reversed": false}})
    }

    fn helix_raw() -> Value {
        json!({"kind": "helical_sweep", "value": {
            "helix": {"shape": {"kind": "helix", "value": {"law": {"kind": "pitch_turns",
                "value": {"pitch": literal(5.0), "turns": w()}}}}},
            "output": {"body": {"kind": "solid"},
                "boolean": {"kind": "apply", "op": {"kind": "join"}}},
            "native_options": {}, "source_settings": {"fcstd:Tolerance": literal(0.01)}}})
    }

    fn run_helix(row: &Value, raw: &Value) -> Result<Value, String> {
        with_source(|source| helical_sweep(source, "f1", row, raw))
    }

    #[test]
    fn a_helical_sweep_states_its_profile_axis_winding_and_hand() {
        let out = run_helix(&helix_row(), &helix_raw()).unwrap();
        assert_eq!(out["kind"], "helical_sweep");
        assert_eq!(out.get("orientation"), None);
        assert_eq!(out["profile"]["kind"], "boundaries");
        assert_eq!(out["profile"]["sketch"], "s1");
        assert_eq!(
            out["axis"],
            json!({"through": [0.0, 0.0, 0.0], "direction": [0.0, 0.0, 1.0]})
        );
        assert_eq!(out["pitch"], json!({"value": 5.0, "unit": "mm"}));
        assert_eq!(out["height"], json!({"value": 10.0, "unit": "mm"}));
        assert_eq!(out["turns"], json!({"value": 2.0, "parameter": "w"}));
        assert_eq!(out["stated"], json!(["pitch", "turns"]));
        assert_eq!(out["hand"], "left");
        assert_eq!(out["solid"], true);
        assert_eq!(out["source_options"], json!(["fcstd:Tolerance"]));
        assert_eq!(out["effect"]["result"], "join");
    }

    #[test]
    fn a_conical_or_unknown_helical_sweep_is_refused() {
        let mut row = helix_row();
        row["construction"]["cone_angle"] = json!(0.2);
        assert!(run_helix(&row, &helix_raw())
            .unwrap_err()
            .contains("conical"));
        let mut row = helix_row();
        row["construction"]["law"] = json!("other");
        assert!(run_helix(&row, &helix_raw()).is_err());
        let mut row = helix_row();
        row["construction"]["profile"] = json!({"kind": "sketch", "value": "missing"});
        assert!(run_helix(&row, &helix_raw()).is_err());
    }

    #[test]
    fn a_hollow_round_section_is_not_handed_over_as_a_full_one() {
        let mut row = coil_row();
        row["construction"]["section"]["inner_diameter"] = json!(0.5);
        let out = run_coil(&row, &coil_raw()).unwrap();
        assert_eq!(out["section"]["kind"], "hollow_circle");
        assert_eq!(out["section"]["inner_diameter"]["value"], 0.5);
    }

    /// A coil of diameter 20 that winds three turns of pitch 5, with the given helix shape.
    fn wide_coil(shape: &Value) -> Value {
        json!({"kind": "helical_sweep", "value": {
            "section": {"kind": "generated", "placement": "center",
                "shape": {"kind": "circle", "value": {"diameter": literal(2.0)}}},
            "helix": {
                "placement": {"inputs": [], "after": [], "resolved_in": {}, "resolved": {
                    "origin": at(0.0, 0.0, 0.0), "x_axis": at(1.0, 0.0, 0.0),
                    "y_axis": at(0.0, 1.0, 0.0), "z_axis": at(0.0, 0.0, 1.0)}},
                "start": {"kind": "radius",
                    "radius": {"kind": "diameter", "value": literal(20.0)}},
                "shape": shape, "hand": {"kind": "literal", "value": "right"}},
            "output": {"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}},
            "native_options": {}, "source_settings": {}}})
    }

    fn tapered(taper: &Value) -> Value {
        wide_coil(
            &json!({"kind": "helix", "value": {"law": {"kind": "pitch_turns",
            "value": {"pitch": literal(5.0), "turns": literal(3.0)}}, "taper": taper}}),
        )
    }

    fn flat(law: &Value) -> Value {
        wide_coil(&json!({"kind": "spiral", "value": {"law": law}}))
    }

    fn run_wide(id: &str, raw: &Value) -> Result<Value, String> {
        with_source(|source| widened(source, id, raw))
    }

    #[test]
    fn a_coil_that_grows_per_turn_is_a_conical_coil() {
        let raw = tapered(&json!({"kind": "growth", "value": literal(2.0)}));
        assert!(with_source(|source| widens(source, &raw)));
        let out = run_wide("fcstd:design:feature#1", &raw).unwrap();
        assert_eq!(out["kind"], "conical_coil");
        assert_eq!(out["diameter"]["value"], 20.0);
        assert_eq!(out["pitch"]["value"], 5.0);
        assert_eq!(out["height"]["value"], 15.0);
        assert_eq!(out["turns"], json!({"value": 3.0}));
        assert_eq!(out["radius_per_turn"], json!({"value": 2.0, "unit": "mm"}));
        assert_eq!(out["taper"], json!({"kind": "per_turn"}));
        assert_eq!(out["stated"], json!(["pitch", "turns"]));
        // It narrows by 4 a turn from a radius of 10, and is past its axis after three turns.
        let raw = tapered(&json!({"kind": "growth", "value": literal(-4.0)}));
        assert!(run_wide("f1", &raw).unwrap_err().contains("its own axis"));
        let even = tapered(&json!({"kind": "growth", "value": literal(0.0)}));
        assert!(!with_source(|source| widens(source, &even)));
    }

    #[test]
    fn a_cone_angle_is_read_only_where_its_sign_is_stated() {
        let angle = 0.4_f64.atan();
        let mut raw = tapered(&json!({"kind": "angle", "value": literal(angle)}));
        for id in [
            "f3d:design:feature#1",
            "inventor:design:feature#1",
            "solidedge:f1",
        ] {
            let reason = run_wide(id, &raw).unwrap_err();
            assert!(reason.contains("widens or narrows"), "{id}: {reason}");
        }
        raw["value"]["native_options"]["solidedge:taper_side"] =
            json!({"kind": "real", "value": literal(5.0)});
        let out = run_wide("solidedge:f1", &raw).unwrap();
        let per_turn = out["radius_per_turn"]["value"].as_f64().unwrap();
        assert!((per_turn - 2.0).abs() < 1e-12);
        assert_eq!(out["taper"]["kind"], "angle");
        assert_eq!(out["taper"]["angle"]["value"], angle);
        raw["value"]["native_options"]["solidedge:taper_side"] =
            json!({"kind": "real", "value": literal(6.0)});
        assert!(run_wide("solidedge:f1", &raw).is_err());
    }

    #[test]
    fn a_radius_law_is_read_only_as_an_even_ramp() {
        let ramp = |end: f64| {
            tapered(&json!({"kind": "radius", "value": {"kind": "linear",
                "value": {"start": literal(10.0), "end": literal(end)}}}))
        };
        let out = run_wide("solidedge:f1", &ramp(4.0)).unwrap();
        assert_eq!(out["radius_per_turn"]["value"], -2.0);
        assert_eq!(out["taper"]["kind"], "radii");
        assert_eq!(out["taper"]["start"]["value"], 10.0);
        assert_eq!(out["taper"]["end"]["value"], 4.0);
        assert!(run_wide("catia:f1", &ramp(4.0))
            .unwrap_err()
            .contains("law"));
        let open = tapered(&json!({"kind": "radius", "value": {"kind": "linear",
            "value": {"start": literal(10.0)}}}));
        assert!(run_wide("solidedge:f1", &open)
            .unwrap_err()
            .contains("not stated"));
    }

    #[test]
    fn a_flat_spiral_states_its_growth_turns_and_end() {
        let raw = flat(&json!({"kind": "pitch_turns", "pitch": literal(-1.5),
            "turns": literal(4.0)}));
        let out = run_wide("f1", &raw).unwrap();
        assert_eq!(out["kind"], "spiral_coil");
        assert_eq!(out["radius_per_turn"], json!({"value": -1.5, "unit": "mm"}));
        assert_eq!(out["turns"], json!({"value": 4.0}));
        assert_eq!(out["end_radius"]["value"], 4.0);
        assert_eq!(out["stated"], json!(["radius_per_turn", "turns"]));
        assert_eq!(out.get("pitch"), None);
        assert_eq!(out.get("height"), None);
        let raw = flat(&json!({"kind": "end_radius_turns", "end": literal(16.0),
            "turns": literal(3.0)}));
        let out = run_wide("f1", &raw).unwrap();
        assert_eq!(out["radius_per_turn"]["value"], 2.0);
        assert_eq!(out["stated"], json!(["end_radius", "turns"]));
        let raw = flat(&json!({"kind": "end_radius_pitch", "end": literal(16.0),
            "pitch": literal(2.0)}));
        assert_eq!(run_wide("f1", &raw).unwrap()["turns"]["value"], 3.0);
    }

    #[test]
    fn a_flat_spiral_whose_values_do_not_fit_is_refused() {
        // It grows, but ends nearer to the axis than it starts.
        let raw = flat(&json!({"kind": "end_radius_pitch", "end": literal(4.0),
            "pitch": literal(2.0)}));
        assert!(run_wide("f1", &raw).unwrap_err().contains("fit together"));
        let raw = flat(&json!({"kind": "pitch_turns", "pitch": literal(-5.0),
            "turns": literal(4.0)}));
        assert!(run_wide("f1", &raw).unwrap_err().contains("its own axis"));
        let raw = flat(&json!({"kind": "pitch_turns", "pitch": literal(-5.0)}));
        assert!(run_wide("f1", &raw).unwrap_err().contains("not stated"));
        let mut raw = flat(&json!({"kind": "end_radius_turns", "end": literal(16.0),
            "turns": literal(3.0)}));
        raw["value"]["helix"]
            .as_object_mut()
            .unwrap()
            .remove("start");
        assert!(run_wide("f1", &raw)
            .unwrap_err()
            .contains("where it starts"));
    }

    #[test]
    fn a_helical_sweep_that_changes_its_radius_has_a_kind_of_its_own() {
        with_source(|source| {
            let binder = Binder::new(source.design);
            let raw = helix_raw();
            let taper = json!({"kind": "growth", "value": literal(-0.5)});
            let cone = Radius::Cone {
                taper: &taper,
                binder: &binder,
                from: None,
            };
            let out = swept(source, "f1", &helix_row(), payload(&raw), &cone).unwrap();
            assert_eq!(out["kind"], "conical_helical_sweep");
            assert_eq!(out["profile"]["sketch"], "s1");
            assert_eq!(out["radius_per_turn"]["value"], -0.5);
            assert_eq!(out["orientation"], "not_stated");
            assert_eq!(out["height"]["value"], 10.0);
            let law = json!({"kind": "pitch_turns", "pitch": literal(3.0),
                "turns": literal(2.0)});
            let fields = spiral(source, &json!({}), &law, &binder).unwrap().fields;
            let mut row = helix_row();
            row["construction"]["travel"]["kind"] = json!("radial");
            let out = swept(source, "f1", &row, payload(&raw), &Radius::Flat(fields)).unwrap();
            assert_eq!(out["kind"], "spiral_sweep");
            assert_eq!(out["orientation"], "not_stated");
            assert_eq!(out["radius_per_turn"]["value"], 3.0);
            assert_eq!(out["turns"]["value"], 2.0);
            assert_eq!(out.get("end_radius"), None);
            assert_eq!(out.get("pitch"), None);
        });
    }

    #[test]
    fn two_statements_of_the_first_radius_have_to_agree() {
        let ramp = tapered(&json!({"kind": "radius", "value": {"kind": "linear",
            "value": {"start": literal(9.0), "end": literal(4.0)}}}));
        // The coil's own diameter is 20.
        assert!(run_wide("solidedge:f1", &ramp)
            .unwrap_err()
            .contains("two different radii"));
    }

    #[test]
    fn a_radius_ramp_toward_an_unknown_side_is_refused() {
        let mut ramp = tapered(&json!({"kind": "radius", "value": {"kind": "linear",
            "value": {"start": literal(10.0), "end": literal(4.0)}}}));
        for (side, known) in [(4.0, true), (5.0, true), (6.0, false)] {
            ramp["value"]["native_options"]["solidedge:taper_side"] =
                json!({"kind": "real", "value": literal(side)});
            let out = run_wide("solidedge:f1", &ramp);
            assert_eq!(out.is_ok(), known, "{side}: {out:?}");
        }
        assert!(run_wide("solidedge:f1", &ramp)
            .unwrap_err()
            .contains("side whose meaning"));
    }

    // Sweeps of a circle of radius 1 along a helix about the z axis, as whole histories. The
    // circle lies in the plane y = 0, `out` mm from the axis.

    fn turned(shape: Value, start: Option<f64>) -> Value {
        let mut helix = json!({
            "placement": {"inputs": [], "after": [], "resolved_in": {}, "resolved": {
                "origin": at(0.0, 0.0, 0.0), "x_axis": at(1.0, 0.0, 0.0),
                "y_axis": at(0.0, 1.0, 0.0), "z_axis": at(0.0, 0.0, 1.0)}},
            "shape": shape, "hand": {"kind": "literal", "value": "right"}});
        if let Some(radius) = start {
            helix["start"] = json!({"kind": "radius", "angle": literal(0.0),
                "radius": {"kind": "radius", "value": literal(radius)}});
        }
        helix
    }

    fn spiral_shape(per_turn: f64, turns: f64) -> Value {
        json!({"kind": "spiral", "value": {"law": {"kind": "pitch_turns",
            "pitch": literal(per_turn), "turns": literal(turns)}}})
    }

    fn cone_shape(per_turn: f64) -> Value {
        json!({"kind": "helix", "value": {"law": {"kind": "pitch_turns",
            "value": {"pitch": literal(5.0), "turns": literal(3.0)}},
            "taper": {"kind": "growth", "value": literal(per_turn)}}})
    }

    fn whole(helix: &Value, out: f64, joined: bool, change: impl Fn(&mut Vec<Value>)) -> Value {
        use super::super::super::tests::{
            design_only, feature, feature_id, output, sketch_id, typed_region_carrier, whole_sketch,
        };
        let mut section = whole_sketch(1);
        section["kind"] = json!("profile");
        let circle = "test:design:sketch-entity#10";
        let sketch = json!({"id": sketch_id(1), "owner": feature_id(1), "name": "Profile",
            "plane": {"kind": "placed", "inputs": [], "after": [], "resolved_in": {}, "resolved": {
                "origin": at(0.0, 0.0, 0.0), "x_axis": at(1.0, 0.0, 0.0),
                "y_axis": at(0.0, 0.0, 1.0), "z_axis": at(0.0, -1.0, 0.0)}},
            "solve": {"status": "current"},
            "loops": [{"kind": "boundary", "value": [{"entity": circle, "reversed": false}]}],
            "native_options": {}, "source_settings": {}});
        let entity = typed_region_carrier(
            &sketch_id(1),
            circle,
            "circle",
            json!({"center": {"u": out, "v": 0.0}, "radius": 1.0}),
        );
        let made = output(json!({"kind": "new_body"}));
        let sweep = if joined {
            json!({"kind": "sweep", "value": {"section": section,
                "path": {"at": {"kind": "input"}, "picks": {"kind": "named",
                    "value": [{"target": {"kind": "feature_result", "value": feature_id(2)}}]}},
                "controls": {}, "guides": [], "limits": {}, "output": made,
                "native_options": {}, "source_settings": {}}})
        } else {
            json!({"kind": "helical_sweep", "value": {"section": section, "helix": helix,
                "output": made, "native_options": {}, "source_settings": {}}})
        };
        let mut path = helix.clone();
        if path.get("start").is_none() {
            path["start"] = turned(Value::Null, Some(6.0))["start"].take();
        }
        let mut features = vec![
            feature(
                1,
                "Profile",
                json!({"kind": "sketch", "value": sketch_id(1)}),
            ),
            feature(
                2,
                "Path",
                json!({"kind": "curve", "value": {
                    "definition": {"kind": "helix", "value": path},
                    "native_options": {}, "source_settings": {}}}),
            ),
            feature(3, "Sweep", sweep),
        ];
        change(&mut features);
        let ir = design_only(features, vec![(sketch, vec![entity])], None);
        let document = super::super::history(&ir, "test", "design", &crate::Report::default());
        document["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|step| step["id"] == feature_id(3))
            .unwrap()["operation"]
            .clone()
    }

    fn reason(step: &Value) -> &str {
        assert_eq!(step["kind"], "unread", "{step}");
        step["reason"].as_str().unwrap()
    }

    #[test]
    fn a_sweep_along_an_earlier_flat_spiral_is_a_spiral_sweep() {
        for joined in [true, false] {
            let helix = turned(spiral_shape(3.0, 2.0), Some(6.0));
            let step = whole(&helix, 6.0, joined, |_| {});
            assert_eq!(step["kind"], "spiral_sweep", "{joined}: {step}");
            assert_eq!(step["radius_per_turn"]["value"], 3.0);
            assert_eq!(step["turns"]["value"], 2.0);
            assert_eq!(step["end_radius"]["value"], 12.0);
            assert_eq!(step["orientation"], "not_stated");
            assert_eq!(step["axis"]["direction"], json!([0.0, 0.0, 1.0]));
            assert_eq!(step["hand"], "right");
        }
        // It winds inward from 6 to 2.
        let helix = turned(spiral_shape(-2.0, 2.0), Some(6.0));
        let step = whole(&helix, 6.0, true, |_| {});
        assert_eq!(step["radius_per_turn"]["value"], -2.0, "{step}");
        assert_eq!(step["end_radius"]["value"], 2.0);
    }

    #[test]
    fn a_spiral_that_starts_away_from_its_profile_is_unread() {
        // One turn out, across the axis, and off the profile's plane.
        for (out, angle) in [(9.0, 0.0), (-6.0, 0.0), (6.0, std::f64::consts::FRAC_PI_2)] {
            for joined in [true, false] {
                let mut helix = turned(spiral_shape(3.0, 2.0), Some(6.0));
                helix["start"]["angle"] = literal(angle);
                let step = whole(&helix, out, joined, |_| {});
                assert!(reason(&step).contains("start point"), "{step}");
            }
        }
    }

    #[test]
    fn a_sweep_along_an_earlier_conical_helix_starts_at_its_profile() {
        let helix = turned(cone_shape(-1.0), Some(6.0));
        let step = whole(&helix, 6.0, true, |_| {});
        assert_eq!(step["kind"], "conical_helical_sweep", "{step}");
        assert_eq!(step["radius_per_turn"]["value"], -1.0);
        assert_eq!(step["height"]["value"], 15.0);
        assert_eq!(step["orientation"], "not_stated");
        let step = whole(&helix, -6.0, true, |_| {});
        assert!(reason(&step).contains("start point"), "{step}");
        // The helix itself reaches the axis before its third turn.
        let step = whole(&turned(cone_shape(-2.5), Some(6.0)), 6.0, true, |_| {});
        assert!(reason(&step).contains("its own axis"), "{step}");
    }

    #[test]
    fn a_conical_sweep_whose_step_or_helix_is_partly_read_is_unread() {
        let helix = turned(cone_shape(1.0), Some(6.0));
        for n in [1, 2] {
            let step = whole(&helix, 6.0, true, |features| {
                features[n]["unstated"] = json!("members");
            });
            assert!(
                reason(&step).contains("more about this step"),
                "{n}: {step}"
            );
        }
    }

    #[test]
    fn a_sweep_along_a_helix_names_the_settings_the_helix_states() {
        let helix = turned(cone_shape(1.0), Some(6.0));
        let step = whole(&helix, 6.0, true, |features| {
            features[1]["definition"]["operation"]["value"]["native_options"] = json!({
                "synthetic:side": {"kind": "bool", "value": {"kind": "literal", "value": true}}});
        });
        assert_eq!(step["kind"], "conical_helical_sweep", "{step}");
        assert_eq!(step["source_options"], json!(["synthetic:side"]));
    }

    #[test]
    fn a_solidworks_cone_angle_widens_the_helix() {
        let angle = 0.4_f64.atan();
        let raw = tapered(&json!({"kind": "angle", "value": literal(-angle)}));
        let out = run_wide("sldprt:design:feature#1", &raw).unwrap();
        let per_turn = out["radius_per_turn"]["value"].as_f64().unwrap();
        assert!((per_turn + 2.0).abs() < 1e-12);
        assert_eq!(out["kind"], "conical_coil");
        assert_eq!(out["taper"]["angle"]["value"], -angle);
    }
}
