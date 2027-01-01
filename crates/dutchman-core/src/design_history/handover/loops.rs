//! Closed boundaries, walked piece by piece: outer ones counterclockwise, holes clockwise.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use super::super::json::{kind, literal, payload, rows, text};
use super::super::sketch::{Fate, Sketches};
use super::geometry::{self, number, P2};
use super::{steps, Source, Values};

/// How far (mm) the end of one piece may lie from the start of the next.
pub(super) const JOIN: f64 = 1e-4;
/// The most pieces one boundary may have.
const MAX_PIECES: usize = 4096;
/// Straight steps a curved piece is measured in, to find which way a boundary runs.
const STEPS: u32 = 64;

/// A piece of one sketch curve, from `from` to `to` along the curve, walked backward when
/// `reversed`.
struct Piece {
    id: String,
    curve: Value,
    from: f64,
    to: f64,
    reversed: bool,
}

impl Piece {
    fn at(&self, t: f64) -> Option<P2> {
        flat_point(&self.curve, t)
    }

    fn start(&self) -> Option<P2> {
        self.at(if self.reversed { self.to } else { self.from })
    }

    fn end(&self) -> Option<P2> {
        self.at(if self.reversed { self.from } else { self.to })
    }

    fn points(&self) -> Option<Vec<P2>> {
        let steps = if text(&self.curve, "kind") == Some("line") {
            1
        } else {
            STEPS
        };
        (0..=steps)
            .map(|step| {
                let part = f64::from(step) / f64::from(steps);
                let part = if self.reversed { 1.0 - part } else { part };
                self.at(self.from + (self.to - self.from) * part)
            })
            .collect()
    }
}

fn near(a: P2, b: P2) -> bool {
    let ([ax, ay], [bx, by]) = (a, b);
    (ax - bx).hypot(ay - by) <= JOIN
}

/// The whole parameter range of a sketch curve.
pub(super) fn range(curve: &Value) -> Option<(f64, f64)> {
    match text(curve, "kind")? {
        "line" => Some((0.0, 1.0)),
        "circle" => Some((0.0, std::f64::consts::TAU)),
        "ellipse" if curve.get("from").is_none() => Some((0.0, std::f64::consts::TAU)),
        "arc" | "ellipse" | "parabola" | "hyperbola" => {
            Some((number(curve, "from")?, number(curve, "to")?))
        }
        "spline" => geometry::spline_range(curve),
        _ => None,
    }
}

/// The point of a sketch curve at parameter `t`.
pub(super) fn flat_point(curve: &Value, t: f64) -> Option<P2> {
    let p = |key: &str| -> Option<P2> {
        let [x, y] = curve.get(key)?.as_array()?.as_slice() else {
            return None;
        };
        Some([x.as_f64()?, y.as_f64()?])
    };
    match text(curve, "kind")? {
        "line" => {
            let ([ax, ay], [bx, by]) = (p("start")?, p("end")?);
            Some([ax + (bx - ax) * t, ay + (by - ay) * t])
        }
        "circle" | "arc" => {
            let [x, y] = p("center")?;
            let radius = number(curve, "radius")?;
            Some([x + radius * t.cos(), y + radius * t.sin()])
        }
        "ellipse" => {
            let [x, y] = p("center")?;
            let (sin, cos) = number(curve, "major_angle")?.sin_cos();
            let along = number(curve, "major_radius")? * t.cos();
            let across = number(curve, "minor_radius")? * t.sin();
            Some([
                x + along * cos - across * sin,
                y + along * sin + across * cos,
            ])
        }
        "parabola" => {
            // `t` is the distance from the axis.
            let focal = number(curve, "focal_length").filter(|focal| *focal > 0.0)?;
            let (sin, cos) = number(curve, "axis_angle")?.sin_cos();
            let [x, y] = p("vertex")?;
            let along = t * t / (4.0 * focal);
            Some([x + along * cos - t * sin, y + along * sin + t * cos])
        }
        "hyperbola" => {
            let [x, y] = p("center")?;
            let (sin, cos) = number(curve, "major_angle")?.sin_cos();
            let along = number(curve, "major_radius")? * t.cosh();
            let across = number(curve, "minor_radius")? * t.sinh();
            Some([
                x + along * cos - across * sin,
                y + along * sin + across * cos,
            ])
        }
        "spline" => {
            let point = geometry::spline_point(curve, t)?;
            let [x, y] = point.as_slice() else {
                return None;
            };
            Some([*x, *y])
        }
        _ => None,
    }
}

/// Moves the range of a piece of a round curve by whole turns, so it begins within the first turn
/// from the curve's own start.
fn into_turn(curve: &Value, first: f64, from: f64, to: f64) -> (f64, f64) {
    if !matches!(text(curve, "kind"), Some("circle" | "arc" | "ellipse")) {
        return (from, to);
    }
    // A start a rounding error before the curve's own is that start, not a turn later.
    let turns = ((from - first + 1e-9) / std::f64::consts::TAU).floor();
    let shift = turns * std::f64::consts::TAU;
    (from - shift, to - shift)
}

fn pieces(source: &Source<'_>, ring: &Value) -> Result<Vec<Piece>, String> {
    let edges = ring
        .as_array()
        .filter(|edges| !edges.is_empty() && edges.len() <= MAX_PIECES)
        .ok_or("a boundary of its profile is not stated")?;
    edges
        .iter()
        .map(|edge| {
            let id = text(edge, "entity").ok_or("a boundary piece names no curve")?;
            let row = source
                .curves
                .get(id)
                .ok_or("a boundary piece names a curve the sketch does not hold")?;
            let curve = geometry::flat_curve(row.get("geometry").unwrap_or(&Value::Null));
            let whole =
                range(&curve).ok_or("a boundary runs along a curve that is not described")?;
            let (from, to) = match edge
                .get("parameter_range")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
            {
                Some([from, to]) => from
                    .as_f64()
                    .zip(to.as_f64())
                    .filter(|(from, to)| from < to)
                    .filter(|(from, to)| {
                        !matches!(text(&curve, "kind"), Some("circle" | "arc" | "ellipse"))
                            || to - from <= std::f64::consts::TAU + 1e-9
                    })
                    .map(|(from, to)| into_turn(&curve, whole.0, from, to))
                    .ok_or("the range of a boundary piece is not readable")?,
                Some(_) => return Err("the range of a boundary piece is not readable".to_owned()),
                None => whole,
            };
            Ok(Piece {
                id: id.to_owned(),
                curve,
                from,
                to,
                reversed: edge.get("reversed").and_then(Value::as_bool) == Some(true),
            })
        })
        .collect()
}

fn chained(pieces: &[Piece]) -> bool {
    pieces
        .iter()
        .zip(pieces.iter().cycle().skip(1))
        .all(|(a, b)| a.end().zip(b.start()).is_some_and(|(a, b)| near(a, b)))
}

/// Puts the pieces in walking order. The projection already does it for lines, arcs, circles,
/// and ellipses; a boundary with a spline can arrive in the source's order and without directions.
fn chain(mut left: Vec<Piece>) -> Result<Vec<Piece>, String> {
    if chained(&left) {
        return Ok(left);
    }
    let open = || "the pieces of a boundary do not join end to end".to_owned();
    if left.is_empty() {
        return Err(open());
    }
    let mut ordered = vec![left.remove(0)];
    while !left.is_empty() {
        let end = ordered.last().and_then(Piece::end).ok_or_else(open)?;
        let mut next = left.iter().enumerate().filter_map(|(at, piece)| {
            let (start, stop) = (piece.start()?, piece.end()?);
            if near(start, end) {
                Some((at, false))
            } else {
                near(stop, end).then_some((at, true))
            }
        });
        let (at, flip) = next.next().ok_or_else(open)?;
        if next.next().is_some() {
            return Err("the pieces of a boundary join in more than one way".to_owned());
        }
        let mut piece = left.remove(at);
        piece.reversed ^= flip;
        ordered.push(piece);
    }
    if chained(&ordered) {
        Ok(ordered)
    } else {
        Err(open())
    }
}

/// Twice the signed area: positive when the boundary runs counterclockwise.
fn turning(pieces: &[Piece]) -> Option<f64> {
    let mut points = Vec::new();
    for piece in pieces {
        points.extend(piece.points()?);
    }
    // Measured from the first point, so a boundary far from the origin keeps its precision.
    let [ox, oy] = *points.first()?;
    let area: f64 = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|([ax, ay], [bx, by])| (ax - ox) * (by - oy) - (bx - ox) * (ay - oy))
        .sum();
    (area.is_finite() && area != 0.0).then_some(area)
}

/// The text a sketch curve outlines, when the source marks the curve as part of its letters: the
/// last part of its own form and of its role is then `text_outline`.
fn outlined(entity: &Value) -> Option<&str> {
    const OUTLINE: &str = "text_outline";
    let form = entity
        .pointer("/definition/value/form")
        .filter(|form| kind(form) == Some("native"))?;
    if payload(form).as_str()?.rsplit(':').next() != Some(OUTLINE) {
        return None;
    }
    rows(entity, "roles").find_map(|row| {
        let role = row
            .get("role")
            .filter(|role| kind(role) == Some("native"))?;
        // The loop and the place in it follow the name.
        (payload(role).as_str()?.rsplit(':').nth(2) == Some(OUTLINE)).then_some(())?;
        text(row, "of")
    })
}

/// What a sketch text says, when the file states it.
fn says<'a>(design: &'a Value, entity: &'a Value) -> Option<&'a str> {
    let form = entity.pointer("/definition/value/form")?;
    if kind(form) == Some("text") {
        return payload(form)
            .pointer("/text/content")
            .and_then(Value::as_str);
    }
    let content = entity
        .get("native_options")?
        .as_object()?
        .iter()
        .find(|(key, _)| {
            key.split_once(':')
                .is_some_and(|(_, own)| own == "text_content")
        })
        .map(|(_, value)| value)
        .filter(|value| kind(value) == Some("text"))
        .map(payload)?;
    let held = literal(content).or_else(|| {
        let id = payload(content)
            .as_str()
            .filter(|_| kind(content) == Some("parameter"))?;
        super::super::parameters::find(design, id)
            .ok()
            .and_then(|row| row.get("value"))
            .map(payload)
    })?;
    held.as_str()
}

/// What a drawn letter is part of: the text with the id `of`, and what it says.
fn letter_of(design: &Value, of: &str) -> Value {
    let says = rows(design, "sketch_entities")
        .find(|entity| text(entity, "id") == Some(of))
        .and_then(|entity| says(design, entity));
    json!({"id": of, "says": says})
}

/// The form a sketch entity is defined by, when it has one beside its curve.
fn form(entity: &Value) -> Option<&Value> {
    entity
        .get("definition")
        .filter(|definition| kind(definition) == Some("defined"))
        .and_then(|definition| payload(definition).get("form"))
}

/// What the design says about where its sketch curves come from, as fields by the curve's id: the
/// text a letter is part of, how the source made the curve from the model, and the curve it is
/// kept at a distance from.
pub(super) fn origins<'a>(
    design: &'a Value,
    values: &Values<'_>,
) -> BTreeMap<&'a str, Map<String, Value>> {
    let mut out: BTreeMap<&str, Map<String, Value>> = BTreeMap::new();
    let mut letters: BTreeMap<&str, Value> = BTreeMap::new();
    for entity in rows(design, "sketch_entities") {
        let Some(id) = text(entity, "id") else {
            continue;
        };
        if let Some(of) = outlined(entity) {
            let letter = letters
                .entry(of)
                .or_insert_with(|| letter_of(design, of))
                .clone();
            out.entry(id).or_default().insert("text".into(), letter);
        }
        let mode = form(entity)
            .filter(|form| kind(form) == Some("derived"))
            .and_then(|form| payload(form).get("mode"));
        let Some(mode) = mode else {
            continue;
        };
        let fields = out.entry(id).or_default();
        let derived = match kind(mode) {
            Some(
                name @ ("project" | "include" | "intersect" | "silhouette" | "offset"
                | "onto_faces"),
            ) => name,
            _ => "not_described",
        };
        fields.insert("derived".into(), json!(derived));
        if derived == "offset" {
            let distance = steps::stated_size(design, values, payload(mode).get("distance"), "mm")
                .ok()
                .and_then(|(distance, _)| distance);
            fields.insert("offset".into(), json!(distance));
        }
    }
    // A curve that two offsets hold has no one source. The constraints list them all.
    let mut sources: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for record in rows(design, "sketch_constraints") {
        let relation = record.get("relation").unwrap_or(&Value::Null);
        let active = record.get("active").filter(|active| !active.is_null());
        let on = active.is_none_or(|active| literal(active).and_then(Value::as_bool) == Some(true));
        if kind(relation) != Some("offset") || !on {
            continue;
        }
        for pair in rows(payload(relation), "pairs") {
            if let Some([source, result]) = pair.as_array().map(Vec::as_slice) {
                if let (Some(source), Some(result)) = (source.as_str(), result.as_str()) {
                    sources.entry(result).or_default().insert(source);
                }
            }
        }
    }
    for (result, sources) in sources {
        let mut sources = sources.into_iter();
        if let (Some(source), None) = (sources.next(), sources.next()) {
            out.entry(result)
                .or_default()
                .insert("offset_of".into(), json!(source));
        }
    }
    out
}

/// The entities of the sketches in `held` that have no curve in `present`, by their sketch: each
/// is `unread` with a reason. A text whose letters are drawn as curves isn't one of them, and
/// neither is a placed block, whose curves are in the sketch.
pub(super) fn without_curve<'a>(
    design: &'a Value,
    held: &BTreeSet<&str>,
    present: &BTreeSet<&str>,
) -> Vec<(&'a str, Value)> {
    let left: Vec<(&str, &str, &Value)> = rows(design, "sketch_entities")
        .filter_map(|entity| Some((text(entity, "sketch")?, text(entity, "id")?, entity)))
        .filter(|(sketch, id, entity)| {
            held.contains(sketch)
                && !present.contains(id)
                && form(entity).and_then(kind) != Some("block_instance")
        })
        .collect();
    if left.is_empty() {
        return Vec::new();
    }
    let index = Sketches::new(design);
    let fates: BTreeMap<String, Fate> = left
        .iter()
        .map(|(sketch, ..)| *sketch)
        .collect::<BTreeSet<&str>>()
        .into_iter()
        .flat_map(|sketch| index.texts(sketch))
        .collect();
    left.into_iter()
        .filter_map(|(sketch, id, entity)| {
            let (native, reason) = match fates.get(id) {
                Some(Fate::Drawn) => return None,
                Some(Fate::LeftOut(_))
                    if entity.get("construction").and_then(Value::as_bool) == Some(true) =>
                {
                    let reason = "this text is construction, which has no description here yet";
                    ("text", reason.to_owned())
                }
                Some(Fate::LeftOut(reason)) => ("text", format!("this text {reason}")),
                Some(Fate::Set { .. }) => {
                    ("text", "the letters of this text are left out".to_owned())
                }
                None => {
                    let stated = form(entity);
                    let native = match stated.and_then(kind) {
                        Some("native") => stated.and_then(|form| payload(form).as_str()),
                        named => named,
                    };
                    (
                        native.unwrap_or("unknown"),
                        "the file states no solved shape for it".to_owned(),
                    )
                }
            };
            let curve = json!({"kind": "unread", "source_kind": native, "reason": reason,
                "id": id, "construction": entity.get("construction").and_then(Value::as_bool)});
            Some((sketch, curve))
        })
        .collect()
}

/// For each piece that is part of a letter, the text it comes from and what that says.
fn lettering(design: &Value, pieces: &[Piece]) -> BTreeMap<String, Value> {
    let texts: BTreeMap<&str, &str> = rows(design, "sketch_entities")
        .filter_map(|entity| Some((text(entity, "id")?, outlined(entity)?)))
        .collect();
    if texts.is_empty() {
        return BTreeMap::new();
    }
    let mut rows_: BTreeMap<&str, Value> = BTreeMap::new();
    pieces
        .iter()
        .filter_map(|piece| {
            let of = *texts.get(piece.id.as_str())?;
            let row = rows_.entry(of).or_insert_with(|| letter_of(design, of));
            Some((piece.id.clone(), row.clone()))
        })
        .collect()
}

/// One boundary as this schema states it.
pub(super) fn boundary(source: &Source<'_>, ring: &Value, hole: bool) -> Result<Value, String> {
    let mut pieces = chain(pieces(source, ring)?)?;
    let area = turning(&pieces).ok_or("a boundary of its profile encloses no area")?;
    if (area < 0.0) != hole {
        pieces.reverse();
        for piece in &mut pieces {
            piece.reversed = !piece.reversed;
        }
    }
    let letters = lettering(source.design, &pieces);
    Ok(json!(pieces
        .iter()
        .map(|piece| {
            let mut row = json!({"curve": piece.id, "from": piece.from, "to": piece.to,
                "reversed": piece.reversed, "start": piece.start(), "end": piece.end()});
            if let (Some(letter), Some(fields)) = (letters.get(&piece.id), row.as_object_mut()) {
                fields.insert("text".into(), letter.clone());
            }
            row
        })
        .collect::<Vec<_>>()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// A boundary of the projected curves in `geometries`, by id, walked in the order given.
    fn walked(design: &Value, geometries: &[(&str, Value)]) -> Result<Value, String> {
        let curves: Vec<Value> = geometries
            .iter()
            .map(|(id, geometry)| json!({"id": id, "geometry": geometry}))
            .collect();
        let ring: Vec<Value> = geometries
            .iter()
            .map(|(id, _)| json!({"entity": id, "reversed": false}))
            .collect();
        let plan = super::super::bare_plan();
        let unmoved = |_: &str, _: &str| true;
        let values = BTreeMap::new();
        let source = Source {
            space: super::super::Space::default(),
            design,
            plan: &plan,
            unmoved: &unmoved,
            sketches: BTreeMap::new(),
            curves: curves
                .iter()
                .filter_map(|row| Some((text(row, "id")?, row)))
                .collect(),
            values: &values,
        };
        boundary(&source, &json!(ring), false)
    }

    fn uv(u: f64, v: f64) -> Value {
        json!({"u": u, "v": v})
    }

    fn line(from: (f64, f64), to: (f64, f64)) -> Value {
        json!({"kind": "line", "start": uv(from.0, from.1), "end": uv(to.0, to.1)})
    }

    fn close(value: &Value, wanted: P2) {
        for (at, wanted) in wanted.iter().enumerate() {
            assert!(
                (value[at].as_f64().unwrap() - wanted).abs() < 1e-9,
                "{value}"
            );
        }
    }

    #[test]
    fn a_boundary_runs_along_a_parabola() {
        // y² = 4x between y = -2 and y = 2, closed by the line x = 1.
        let bow = json!({"kind": "parabola", "vertex": uv(0.0, 0.0), "axis_angle": 0.0,
            "focal_length": 1.0, "bounds": [-2.0, 2.0]});
        let out = walked(
            &json!({}),
            &[("bow", bow), ("chord", line((1.0, 2.0), (1.0, -2.0)))],
        )
        .unwrap();
        // The parabola was walked clockwise, so the whole boundary is turned around.
        assert_eq!(out[0]["curve"], "chord");
        assert_eq!(out[0]["reversed"], true);
        assert_eq!(out[1]["curve"], "bow");
        assert_eq!(out[1]["from"], -2.0);
        assert_eq!(out[1]["to"], 2.0);
        assert_eq!(out[1]["reversed"], true);
        close(&out[1]["start"], [1.0, 2.0]);
        close(&out[1]["end"], [1.0, -2.0]);
    }

    #[test]
    fn a_boundary_runs_along_a_hyperbola() {
        let t = 1.0_f64;
        let (x, y) = (3.0 * t.cosh(), 2.0 * t.sinh());
        let bow = json!({"kind": "hyperbola", "center": uv(10.0, 0.0), "major_angle": 0.0,
            "major_radius": 3.0, "minor_radius": 2.0, "bounds": [-t, t]});
        let chord = line((10.0 + x, y), (10.0 + x, -y));
        let out = walked(&json!({}), &[("bow", bow), ("chord", chord)]).unwrap();
        close(&out[1]["start"], [10.0 + x, y]);
        close(&out[1]["end"], [10.0 + x, -y]);
    }

    #[test]
    fn a_boundary_along_a_curve_without_a_shape_is_refused() {
        let why = walked(&json!({}), &[("odd", json!({"kind": "spiral"}))]).unwrap_err();
        assert_eq!(why, "a boundary runs along a curve that is not described");
    }

    fn triangle() -> Vec<(&'static str, Value)> {
        vec![
            ("a", line((0.0, 0.0), (1.0, 0.0))),
            ("b", line((1.0, 0.0), (0.0, 1.0))),
            ("c", line((0.0, 1.0), (0.0, 0.0))),
        ]
    }

    /// The text `t` and its outline, all but the last side of the triangle.
    fn design(stated: Value) -> Value {
        let mut entities = vec![stated];
        for (step, id) in ["a", "b"].iter().enumerate() {
            entities.push(
                json!({"id": id, "definition": {"kind": "defined", "value": {
                    "form": {"kind": "native", "value": "test:text_outline"}}},
                "roles": [{"of": "t", "role": {"kind": "native",
                    "value": format!("test:text_outline:0:{step}")}}]}),
            );
        }
        json!({"sketch_entities": entities,
            "parameters": [{"id": "words", "value": {"kind": "text", "value": "Held"}}]})
    }

    fn native(content: Value) -> Value {
        json!({"id": "t", "definition": {"kind": "defined", "value": {
                "form": {"kind": "native", "value": "test:text"}}},
            "native_options": {"test:text_content": {"kind": "text", "value": content}}})
    }

    #[test]
    fn a_piece_of_a_letter_names_its_text_and_what_that_says() {
        let modeled = json!({"id": "t", "definition": {"kind": "defined", "value": {
            "form": {"kind": "text", "value": {"text": {"content": "Ab"}}}}}});
        for (stated, says) in [
            (modeled, json!("Ab")),
            (
                native(json!({"kind": "literal", "value": "Cd"})),
                json!("Cd"),
            ),
            (
                native(json!({"kind": "parameter", "value": "words"})),
                json!("Held"),
            ),
            (
                native(json!({"kind": "parameter", "value": "gone"})),
                Value::Null,
            ),
            (json!({"id": "t"}), Value::Null),
        ] {
            let out = walked(&design(stated), &triangle()).unwrap();
            assert_eq!(out[0]["text"], json!({"id": "t", "says": says}));
            assert_eq!(out[1]["text"], out[0]["text"]);
            assert!(out[2].get("text").is_none(), "{out}");
        }
    }

    fn derived(id: &str, mode: Value) -> Value {
        json!({"id": id, "definition": {"kind": "defined", "value": {
            "form": {"kind": "derived", "value": {"mode": mode}}}}})
    }

    #[test]
    fn a_curve_says_which_text_it_is_a_letter_of() {
        let design = design(native(json!({"kind": "literal", "value": "Cd"})));
        let out = origins(&design, &BTreeMap::new());
        let letter = json!({"id": "t", "says": "Cd"});
        assert_eq!(out["a"].get("text"), Some(&letter));
        assert_eq!(out["b"].get("text"), Some(&letter));
        assert!(!out.contains_key("t"));
    }

    #[test]
    fn a_curve_says_how_it_was_made_from_the_model() {
        let far = |value: Value| json!({"kind": "offset", "value": {"distance": value}});
        let design = json!({"sketch_entities": [
            derived("cut", json!({"kind": "intersect"})),
            derived("odd", json!({"kind": "native", "value": "test:other"})),
            derived("far", far(json!({"kind": "literal", "value": -2.5}))),
            derived("lost", far(json!({"kind": "parameter", "value": "gone"}))),
            {"id": "own", "definition": {"kind": "free", "value": {}}}]});
        let out = origins(&design, &BTreeMap::new());
        let of = |id: &str| Value::Object(out[id].clone());
        assert_eq!(of("cut"), json!({"derived": "intersect"}));
        assert_eq!(of("odd"), json!({"derived": "not_described"}));
        assert_eq!(
            of("far"),
            json!({"derived": "offset", "offset": {"value": -2.5, "unit": "mm"}})
        );
        assert_eq!(of("lost"), json!({"derived": "offset", "offset": null}));
        assert!(!out.contains_key("own"));
    }

    #[test]
    fn a_curve_names_the_one_curve_it_is_an_offset_of() {
        let offset = |pairs: Value, active: Value| {
            json!({"active": active,
                "relation": {"kind": "offset", "value": {"pairs": pairs}}})
        };
        let on = |on: bool| json!({"kind": "literal", "value": on});
        let design = json!({"sketch_constraints": [
            offset(json!([["a", "a2"], ["b", "b2"]]), Value::Null),
            offset(json!([["a", "a2"], ["c", "b2"]]), on(true)),
            offset(json!([["d", "d2"]]), on(false))]});
        let out = origins(&design, &BTreeMap::new());
        assert_eq!(out["a2"].get("offset_of"), Some(&json!("a")));
        // Two sources, and a constraint that is switched off.
        assert!(!out.contains_key("b2"));
        assert!(!out.contains_key("d2"));
    }

    #[test]
    fn an_entity_without_a_curve_is_listed_with_its_reason() {
        let mut entities = vec![
            json!({"id": "t", "construction": false, "definition": {"kind": "defined", "value": {
                "form": {"kind": "text", "value": {"text": {"content": "Ab"}}}}}}),
            json!({"id": "helper", "construction": true, "definition": {"kind": "defined",
                "value": {"form": {"kind": "native", "value": "test:datum"}}}}),
            json!({"id": "block", "definition": {"kind": "defined", "value": {
                "form": {"kind": "block_instance", "value": {}}}}}),
            json!({"id": "there", "definition": {"kind": "free", "value": {}}}),
        ];
        for entity in &mut entities {
            entity["sketch"] = json!("s");
        }
        let design = json!({"sketches": [{"id": "s"}], "sketch_entities": entities});
        let held = BTreeSet::from(["s"]);
        let out = without_curve(&design, &held, &BTreeSet::from(["there"]));
        assert_eq!(out.len(), 2, "{out:?}");
        let (sketch, words) = &out[0];
        assert_eq!(*sketch, "s");
        assert_eq!(words["kind"], "unread");
        assert_eq!(words["source_kind"], "text");
        assert_eq!(words["id"], "t");
        assert_eq!(words["construction"], false);
        assert_eq!(words["reason"], "this text states no position");
        assert_eq!(out[1].1["source_kind"], "test:datum");
        assert_eq!(out[1].1["construction"], true);
        assert!(without_curve(&design, &BTreeSet::new(), &BTreeSet::new()).is_empty());
    }

    #[test]
    fn a_text_whose_letters_are_drawn_is_not_a_missing_curve() {
        let mut design = design(native(json!({"kind": "literal", "value": "Cd"})));
        for entity in design["sketch_entities"].as_array_mut().unwrap() {
            entity["sketch"] = json!("s");
        }
        // The native form of the only source that names a text by one.
        design["sketch_entities"][0]["definition"]["value"]["form"]["value"] = json!("sldprt:text");
        let held = BTreeSet::from(["s"]);
        let out = without_curve(&design, &held, &BTreeSet::from(["a", "b"]));
        assert!(out.is_empty(), "{out:?}");
    }
}
