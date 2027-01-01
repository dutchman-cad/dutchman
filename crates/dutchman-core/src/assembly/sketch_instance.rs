//! Resolve an assembly-context sketch against one unambiguous occurrence of its user.

use super::profile_frame::Evidence;
use super::*;

fn xyz(value: &Value) -> Option<[f64; 3]> {
    Some([
        value.get("x")?.as_f64()?,
        value.get("y")?.as_f64()?,
        value.get("z")?.as_f64()?,
    ])
}

fn moved(point: [f64; 3], by: &Placement3x4) -> [f64; 3] {
    by.map(|[a, b, c, t]| {
        let [x, y, z] = point;
        a * x + b * y + c * z + t
    })
}

// Walk only topology: curve supports and surface origins are not body vertices.
type BodyBox = ([f64; 3], [f64; 3]);

fn body_box(slices: &slicing::Index<'_>, bodies: &[&str]) -> Result<Option<BodyBox>, String> {
    let mut queue: Vec<String> = bodies.iter().map(|id| (*id).to_owned()).collect();
    let mut seen = BTreeSet::new();
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    let mut found = false;
    while let Some(id) = queue.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let Some(entry) = slices.rows.get(&id) else {
            continue;
        };
        let value = entry.row;
        if entry.arena == "vertices" {
            if let Some(point) = value
                .get("point")
                .and_then(Value::as_str)
                .and_then(|id| slices.rows.get(id))
            {
                let point = point.row;
                if let Some(position) = point.get("position").and_then(xyz) {
                    for ((lo, hi), p) in low.iter_mut().zip(&mut high).zip(position) {
                        *lo = lo.min(p);
                        *hi = hi.max(p);
                    }
                    found = true;
                }
            }
            continue;
        }
        queue.extend(slices.children.get(&id).into_iter().flatten().cloned());
        let mut refs = Vec::new();
        strings(value, &mut refs);
        queue.extend(
            refs.into_iter()
                .filter(|id| {
                    slices.rows.get(*id).is_some_and(|entry| {
                        matches!(
                            entry.arena,
                            "regions"
                                | "shells"
                                | "faces"
                                | "loops"
                                | "coedges"
                                | "edges"
                                | "vertices"
                        )
                    })
                })
                .map(str::to_owned),
        );
    }
    Ok(found.then_some((low, high)))
}

fn entities(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
            if let Some(id) = fields.get("entity").and_then(Value::as_str) {
                out.insert(id.to_owned());
            }
            for value in fields.values() {
                entities(value, out);
            }
        }
        Value::Array(values) => {
            for value in values {
                entities(value, out);
            }
        }
        _ => {}
    }
}

fn profile(sketch: &Value, index: &Value, out: &mut BTreeSet<String>) -> Option<()> {
    let index = usize::try_from(index.as_u64()?).ok()?;
    entities(sketch.get("profiles")?.get(index)?, out);
    Some(())
}

fn selections(
    value: &Value,
    sketch: &Value,
    all: &[String],
    out: &mut BTreeSet<String>,
) -> Option<()> {
    match value {
        Value::Object(fields) => {
            let selected = fields.get("value");
            let id = sketch.get("id")?.as_str()?;
            if fields.get("kind").and_then(Value::as_str) == Some("sketch")
                && selected?.as_str() == Some(id)
            {
                out.extend(all.iter().cloned());
                return Some(());
            }
            if selected
                .and_then(|v| v.get("sketch"))
                .and_then(Value::as_str)
                == Some(id)
            {
                let selected = selected?;
                match fields.get("kind")?.as_str()? {
                    "sketch_profiles" => {
                        for index in selected.get("profiles")?.as_array()? {
                            profile(sketch, index, out)?;
                        }
                    }
                    "sketch_regions" => {
                        for region in selected.get("regions")?.as_array()? {
                            match region.get("kind")?.as_str()? {
                                "loops" => {
                                    profile(sketch, region.get("outer")?, out)?;
                                    for index in region
                                        .get("holes")
                                        .and_then(Value::as_array)
                                        .into_iter()
                                        .flatten()
                                    {
                                        profile(sketch, index, out)?;
                                    }
                                }
                                "trimmed" => entities(region, out),
                                _ => return None,
                            }
                        }
                    }
                    "sketch_entities" => {
                        for id in selected.get("entities")?.as_array()? {
                            out.insert(id.as_str()?.to_owned());
                        }
                    }
                    // A native selection names no curves to test; the other features'
                    // profiles still have to fit, and the history stops at it anyway.
                    "sketch_selection" => {}
                    _ => return None,
                }
                return Some(());
            }
            for value in fields.values() {
                selections(value, sketch, all, out)?;
            }
        }
        Value::Array(values) => {
            for value in values {
                selections(value, sketch, all, out)?;
            }
        }
        _ => {}
    }
    Some(())
}

fn points<'a>(
    slices: &slicing::Index<'_>,
    sketch: &Value,
    features: impl Iterator<Item = &'a Value>,
) -> Option<Vec<[f64; 3]>> {
    let mut all = Vec::new();
    for (id, entry) in &slices.rows {
        if entry.arena == "sketch_entities" {
            let row = entry.row;
            if row.get("sketch") == sketch.get("id") {
                all.push(id.clone());
            }
        }
    }
    let mut selected = BTreeSet::new();
    for feature in features {
        selections(feature.get("definition")?, sketch, &all, &mut selected)?;
    }
    let frame = sketch.pointer("/placement/frame")?;
    let origin = xyz(frame.get("origin")?)?;
    let u = xyz(frame.get("u_axis")?)?;
    let [nx, ny, nz] = xyz(frame.get("normal")?)?;
    let [ux, uy, uz] = u;
    let v = [ny * uz - nz * uy, nz * ux - nx * uz, nx * uy - ny * ux];
    let mut points = Vec::new();
    for id in selected {
        let entity = slices.rows.get(&id)?.row;
        let geometry = entity.get("geometry")?;
        let mut local = Vec::new();
        for key in ["start", "end", "center", "position"] {
            if let Some(point) = geometry.get(key) {
                local.push([point.get("u")?.as_f64()?, point.get("v")?.as_f64()?]);
            }
        }
        match geometry.get("kind")?.as_str()? {
            "circle" | "arc" => {
                let center = geometry.get("center")?;
                let a = center.get("u")?.as_f64()?;
                let b = center.get("v")?.as_f64()?;
                let radius = geometry.get("radius")?.as_f64()?;
                if geometry.get("kind")?.as_str()? == "circle" {
                    local.extend([
                        [a - radius, b],
                        [a + radius, b],
                        [a, b - radius],
                        [a, b + radius],
                    ]);
                } else {
                    for key in ["start_angle", "end_angle"] {
                        let angle = geometry.get(key)?.as_f64()?;
                        local.push([a + radius * angle.cos(), b + radius * angle.sin()]);
                    }
                }
            }
            _ => {}
        }
        if local.is_empty() {
            return None;
        }
        points.extend(local.into_iter().map(|[a, b]| {
            std::array::from_fn(|i| {
                origin.get(i).copied().unwrap_or(0.0)
                    + a * u.get(i).copied().unwrap_or(0.0)
                    + b * v.get(i).copied().unwrap_or(0.0)
            })
        }));
    }
    (!points.is_empty()).then_some(points)
}

/// Follow the stored occurrence path, including a root occurrence when one is present.
fn world<'a>(occurrences: &'a [Value], mut row: &'a Value) -> Option<Placement3x4> {
    let mut world = transform(row).ok()?;
    for _ in 0..MAX_DEPTH {
        let Some(parent) = row.pointer("/parent/occurrence").and_then(Value::as_str) else {
            return Some(world);
        };
        let Some(above) = occurrences
            .iter()
            .find(|row| row.get("id").and_then(Value::as_str) == Some(parent))
        else {
            return Some(world);
        };
        world = compose(&transform(above).ok()?, &world);
        row = above;
    }
    None
}

/// The box of a part's bodies, with how far a point on them may lie outside it.
struct Room {
    low: [f64; 3],
    high: [f64; 3],
    tolerance: f64,
}

impl Room {
    fn of(slices: &slicing::Index<'_>, bodies: &[&str]) -> Result<Option<Self>, String> {
        let Some((low, high)) = body_box(slices, bodies)? else {
            return Ok(None);
        };
        let tolerance = low
            .iter()
            .zip(high)
            .map(|(lo, hi)| hi - lo)
            .fold(1.0_f64, f64::max)
            * 1e-6;
        Ok(tolerance.is_finite().then_some(Self {
            low,
            high,
            tolerance,
        }))
    }

    /// Whether `movement` puts every one of `points` on the part.
    fn holds(&self, points: &[[f64; 3]], movement: &Placement3x4) -> bool {
        points.iter().all(|point| {
            moved(*point, movement)
                .into_iter()
                .zip(self.low)
                .zip(self.high)
                .all(|((p, lo), hi)| {
                    p.is_finite() && p >= lo - self.tolerance && p <= hi + self.tolerance
                })
        })
    }

    /// Whether the part, seen along the normal of the sketch with `axes`, may lie over
    /// `points` when `movement` places them: then an extrude of them can reach the part, however
    /// far off the sketch's plane lies.
    fn faces(&self, points: &[[f64; 3]], axes: &[[f64; 3]; 2], movement: &Placement3x4) -> bool {
        let ([x0, y0, z0], [x1, y1, z1]) = (self.low, self.high);
        let corners = [x0, x1].into_iter().flat_map(|x| {
            [y0, y1]
                .into_iter()
                .flat_map(move |y| [[x, y, z0], [x, y, z1]])
        });
        let corners: Vec<[f64; 3]> = corners.collect();
        let placed: Vec<[f64; 3]> = points.iter().map(|point| moved(*point, movement)).collect();
        let [ox, oy, oz] = moved([0.0; 3], movement);
        axes.iter().all(|axis| {
            let [x, y, z] = moved(*axis, movement);
            let way = [x - ox, y - oy, z - oz];
            let span = |points: &[[f64; 3]]| {
                points
                    .iter()
                    .map(|point| super::primitive_frame::dot(*point, way))
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), at| {
                        (low.min(at), high.max(at))
                    })
            };
            let ((low, high), (from, to)) = (span(&corners), span(&placed));
            from <= high + self.tolerance && low <= to + self.tolerance
        })
    }
}

/// The two axes of a sketch's plane, in the coordinates it is drawn in.
fn axes(sketch: &Value) -> Option<[[f64; 3]; 2]> {
    let frame = sketch.pointer("/placement/frame")?;
    let u = xyz(frame.get("u_axis")?)?;
    let normal = xyz(frame.get("normal")?)?;
    Some([u, super::primitive_frame::cross(normal, u)])
}

/// Whether the definition of `feature` names `sketch`.
fn uses(feature: &Value, sketch: Option<&Value>) -> bool {
    sketch
        .and_then(|sketch| sketch.get("id")?.as_str())
        .is_some_and(|id| names(feature, id))
}

/// Whether the definition of `feature` names the sketch `id`.
pub(super) fn names(feature: &Value, id: &str) -> bool {
    let mut refs = Vec::new();
    strings(feature.get("definition").unwrap_or(&Value::Null), &mut refs);
    refs.contains(&id)
}

/// Whether a step adds material, which starts at its profile: a part that shows none of it there
/// was not made from the profile at that place. A cut proves no such thing, as one that takes the
/// end off a part has its profile beside what is left.
fn adds_material(feature: &Value) -> bool {
    matches!(
        feature
            .pointer("/definition/value/value/op")
            .and_then(Value::as_str),
        Some("join" | "new_body")
    )
}

/// Where the stored results of the steps that used a sketch show it.
pub(super) enum Shown {
    /// Nowhere, or at more than one of the places it can have.
    Nothing,
    /// At one place, as this movement takes it into the part.
    At(Placement3x4),
    /// The same by the walls of holes alone, which don't show the whole place.
    Drilled(Placement3x4),
    /// One step at one place and another step at another.
    Apart,
}

/// Where `results`, what the part's own steps say of the sketch they used, show that sketch: as
/// it was drawn, or moved by `now`, for the place the design ends with. A step that fits both or
/// neither says nothing. A hole is asked only when no extrude or revolve says anything, and holes
/// that differ say nothing together.
pub(super) fn shown<'a>(results: impl Iterator<Item = &'a Evidence>, now: &Placement3x4) -> Shown {
    if poses::close(now, &IDENTITY) {
        return Shown::Nothing;
    }
    let (holes, others): (Vec<&Evidence>, Vec<&Evidence>) =
        results.partition(|result| result.is_hole());
    // Whether a step shows the sketch as drawn only, and whether one shows it moved only.
    let ask = |results: &[&Evidence], shows: fn(&Evidence, &Placement3x4) -> bool| {
        let (mut drawn, mut moved) = (false, false);
        for result in results {
            match (shows(result, &IDENTITY), shows(result, now)) {
                (true, false) => drawn = true,
                (false, true) => moved = true,
                _ => {}
            }
        }
        (drawn, moved)
    };
    match ask(&others, Evidence::fits) {
        (false, false) => {}
        (true, false) => return Shown::At(IDENTITY),
        (false, true) => return Shown::At(*now),
        (true, true) => return Shown::Apart,
    }
    // A hole that also shows how far along its axis it starts comes first.
    for shows in [Evidence::proves, Evidence::fits] {
        match ask(&holes, shows) {
            (false, false) => {}
            (true, false) => return Shown::Drilled(IDENTITY),
            (false, true) => return Shown::Drilled(*now),
            (true, true) => return Shown::Nothing,
        }
    }
    Shown::Nothing
}

/// How a sketch of the design's root moves into a component that stands in one place. `now` is
/// the movement for the place the design ends with. No stored state shows where the part was when
/// the sketch was used; one that does decides before this. A joint can have moved the component there
/// only after the sketch was used, as a new component starts at the root's own origin: then
/// `now` puts the used profile beside the part, where the material made from it is missing, and
/// the sketch as drawn puts all of it on the part. Only that pair of facts keeps the sketch as
/// drawn; everything else keeps `now`. A profile that only reaches over an edge of the part keeps
/// `now`, and so does one that is off the part only along its own normal, as a sketch on a plane
/// above the part is.
pub(super) fn before_it_moved<'a>(
    slices: &slicing::Index<'_>,
    bodies: &[&str],
    now: Placement3x4,
    sketch: Option<&Value>,
    features: impl Iterator<Item = &'a Value>,
) -> Result<Placement3x4, String> {
    let features: Vec<&Value> = features.collect();
    let Some(axes) = sketch.and_then(axes) else {
        return Ok(now);
    };
    if !features
        .iter()
        .filter(|feature| uses(feature, sketch))
        .all(|feature| adds_material(feature))
    {
        return Ok(now);
    }
    let Some(points) = sketch.and_then(|sketch| points(slices, sketch, features.into_iter()))
    else {
        return Ok(now);
    };
    let Some(room) = Room::of(slices, bodies)? else {
        return Ok(now);
    };
    let drawn = !room.faces(&points, &axes, &now) && room.holds(&points, &IDENTITY);
    Ok(if drawn { IDENTITY } else { now })
}

pub(super) fn choose<'a>(
    slices: &slicing::Index<'_>,
    bodies: &[&str],
    owner: HistoryOwner<'_>,
    occurrences: &[Value],
    there: &Placement3x4,
    sketch: Option<&Value>,
    features: impl Iterator<Item = &'a Value>,
) -> Result<Option<Placement3x4>, String> {
    let HistoryOwner::Definition(definition) = owner else {
        return Ok(None);
    };
    let Some(points) = sketch.and_then(|sketch| points(slices, sketch, features)) else {
        return Ok(None);
    };
    let Some(room) = Room::of(slices, bodies)? else {
        return Ok(None);
    };
    let candidates: Vec<_> = occurrences
        .iter()
        .filter(|row| scope(row) == Some("local") && definition_key(row) == Some(definition))
        .collect();
    if candidates.len() > MAX_PLACEMENTS {
        return Ok(None);
    }
    let mut chosen = None;
    for row in candidates {
        let Some(here) = world(occurrences, row) else {
            return Ok(None);
        };
        let movement = compose(&inverse(&here), there);
        if room.holds(&points, &movement) {
            if chosen.is_some() {
                return Ok(None);
            }
            // The drawn-against instance puts the profile on the part; replay and the body check still expose a wrong pick as a body mismatch.
            chosen = Some(movement);
        }
    }
    Ok(chosen)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::hole_frame::Bores;
    use super::profile_frame::Face;
    use super::*;

    /// What `results` show of a sketch that stands 30 mm along x now.
    fn show(results: &[&Evidence]) -> &'static str {
        let now = [
            [1.0, 0.0, 0.0, 30.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        match shown(results.iter().copied(), &now) {
            Shown::Nothing => "nothing",
            Shown::At(by) if by == IDENTITY => "drawn",
            Shown::At(_) => "now",
            Shown::Drilled(by) if by == IDENTITY => "drilled as drawn",
            Shown::Drilled(_) => "drilled now",
            Shown::Apart => "apart",
        }
    }

    #[test]
    fn a_hole_places_a_sketch_only_where_no_extrude_does() {
        const UP: [f64; 3] = [0.0, 0.0, 1.0];
        let plane = |origin, normal| Face::Plane { origin, normal };
        // A block of 4 by 2 by 2, drawn in its middle at z = 0.
        let corners = [[0.0; 3], [4.0, 0.0, 0.0], [4.0, 2.0, 0.0], [0.0, 2.0, 0.0]];
        let sides = vec![
            plane([0.0, 0.0, 1.0], UP),
            plane([0.0, 0.0, -1.0], [0.0, 0.0, -1.0]),
            plane([0.0; 3], [0.0, -1.0, 0.0]),
            plane([0.0; 3], [-1.0, 0.0, 0.0]),
        ];
        let block = Evidence::symmetric(UP, &corners, 1.0, sides);
        // A hole at (1, 1) whose wall stands `x` further, and starts at `z`.
        let hole = |x: f64, z: f64| {
            let wall = ([1.0 + x, 1.0, 0.0], [z, z - 4.0]);
            let bores = Bores::down(&[[1.0, 1.0, 0.0]], &[wall]);
            Evidence::drilled("sketch", [0.0; 3], UP, bores)
        };
        assert_eq!(show(&[&block]), "drawn");
        assert_eq!(show(&[&hole(0.0, 0.0)]), "drilled as drawn");
        assert_eq!(show(&[&hole(30.0, 0.0)]), "drilled now");
        // The line of the wall is enough to choose between the two places.
        assert_eq!(show(&[&hole(30.0, 7.0)]), "drilled now");
        assert_eq!(show(&[&hole(8.0, 0.0)]), "nothing");
        // The extrude decides, whatever the hole fits.
        assert_eq!(show(&[&block, &hole(30.0, 0.0)]), "drawn");
        // Of two holes that differ, one that also starts at the sketch decides.
        let (drawn, now) = (hole(0.0, 0.0), hole(30.0, 0.0));
        assert_eq!(show(&[&drawn, &now]), "nothing");
        assert_eq!(show(&[&drawn, &hole(30.0, 7.0)]), "drilled as drawn");
    }

    #[test]
    fn only_a_step_that_adds_material_shows_where_its_profile_was() {
        for (op, expected) in [
            ("join", true),
            ("new_body", true),
            ("cut", false),
            ("intersect", false),
        ] {
            let feature =
                json!({"definition": {"value": {"kind": "extrude", "value": {"op": op}}}});
            assert_eq!(adds_material(&feature), expected, "{op}");
        }
        assert!(!adds_material(
            &json!({"definition": {"value": {"kind": "extrude"}}})
        ));
    }
}
