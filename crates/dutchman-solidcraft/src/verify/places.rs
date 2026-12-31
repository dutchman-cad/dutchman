//! A third look at a body whose measures and surfaces match: whether its faces are where the
//! original's are. A raised and a recessed shape of one size that trade places can keep the
//! volume, the area, the center, and the area on every plane and cylinder.
//!
//! The lists of faces already say it for most bodies: each face of the original has one of the
//! same surface, area, and center in the replay. A face without such a partner may only be split
//! another way, so it is no difference yet. SolidCraft then says on which side of it each body has
//! material, and only the opposite of what the original has there counts.
use super::surfaces::Face;
use super::*;
use serde_json::json;

/// The most faces of one body to ask for. Unexamined faces stay undecided.
const MAX_ASKED: usize = 210;

/// The most points one command takes.
const POINTS: usize = 256;

/// The evaluator's command limit, including bodies imported as several pieces.
const MAX_COMMANDS: usize = 4096;

/// How far from a face its material is asked for, as a multiple of how far a matching body's
/// surface may lie from the original's.
const CLEAR: f64 = 3.0;

/// The points asked for on each side of a face: five at one depth, and one twice as deep.
const SIDE: usize = 6;

/// Why a face stays undecided on a SolidCraft without `inspect.classify_points` or
/// `inspect.distance_to_body`.
const NEEDS_NEWER: &str =
    "checking which side of some faces holds material needs SolidCraft 0.70 or newer";

type Point = [f64; 3];

/// A face of the original that has no partner in the replay.
#[derive(Clone, Debug)]
pub(super) struct Alone {
    name: String,
    /// A point on it, or right beside it when the face is curved.
    point: Point,
    area: f64,
}

/// A body whose faces are to be looked at.
#[derive(Debug)]
pub(super) struct Body {
    /// The body or its pieces, in the original and in the replay.
    pub names: (Vec<String>, Vec<String>),
    pub alone: Vec<Alone>,
    /// How far (mm) a matching surface may lie from the original's.
    pub allowed: f64,
}

/// What looking at a body's faces showed.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Places {
    Same,
    /// What the original has, and what the replay has there.
    Differ(String, String),
    /// How many faces without a partner nothing could be said of.
    Open(usize, &'static str),
    /// How many faces this SolidCraft is too old to be asked about. That says nothing of the
    /// design, so it stays as confirmed as it was without this look.
    TooOld(usize, &'static str),
}

/// `faces` nothing could be said of, for the reason `why`.
fn open(faces: usize, why: &'static str) -> Places {
    if why == NEEDS_NEWER {
        Places::TooOld(faces, why)
    } else {
        Places::Open(faces, why)
    }
}

fn add(a: Point, by: f64, b: Point) -> Point {
    let [x, y, z] = a;
    let [u, v, w] = b;
    [x + by * u, y + by * v, z + by * w]
}

fn cross(a: Point, b: Point) -> Point {
    let [x, y, z] = a;
    let [u, v, w] = b;
    [y * w - z * v, z * u - x * w, x * v - y * u]
}

fn unit(a: Point) -> Option<Point> {
    let length = a.iter().map(|v| v * v).sum::<f64>().sqrt();
    (length.is_finite() && length > 0.5).then(|| a.map(|v| v / length))
}

/// The faces of `source` without one in `written` of the same surface, area, and center, each
/// used once. An absent center leaves the comparison undecided.
pub(super) fn alone(
    source: &[Face],
    written: &[Face],
    relative: f64,
    least_area: f64,
    allowed: f64,
) -> Option<Vec<Alone>> {
    let centers =
        |faces: &[Face]| -> Option<Vec<Point>> { faces.iter().map(|face| face.centroid).collect() };
    let (from, to) = (centers(source)?, centers(written)?);
    let mut free: Vec<(Point, &Face, bool)> = to
        .into_iter()
        .zip(written)
        .map(|(center, face)| (center, face, true))
        .collect();
    free.sort_by(|([a, ..], ..), ([b, ..], ..)| a.total_cmp(b));
    let mut alone = Vec::new();
    for (center, face) in from.into_iter().zip(source) {
        let [x, ..] = center;
        let first = free.partition_point(|([other, ..], ..)| *other < x - allowed);
        let near = free
            .iter_mut()
            .skip(first)
            .take_while(|([other, ..], ..)| *other <= x + allowed)
            .filter(|(_, _, unused)| *unused)
            .filter(|(other, ..)| center_distance(&center, other) <= allowed)
            .filter(|(_, other, _)| {
                let limit = (relative * face.area.max(other.area)).max(least_area);
                (face.area - other.area).abs() <= limit && face.may_be(other)
            })
            .min_by(|(a, ..), (b, ..)| {
                center_distance(&center, a).total_cmp(&center_distance(&center, b))
            });
        match near {
            Some((_, _, unused)) => *unused = false,
            None => alone.push(Alone {
                name: face.name.clone(),
                point: face.point,
                area: face.area,
            }),
        }
    }
    Some(alone)
}

/// Where a point is, as SolidCraft says it of one body.
#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Inside,
    Outside,
    /// On a face, with the direction out of the material.
    On(Point),
}

/// Asks where the points of each entry are in the bodies it names, in one SolidCraft run. A
/// point in one of several pieces is in the body; one on a piece's face is on it, unless another
/// piece holds it. An unanswered or unreadable query leaves the comparison undecided.
fn classes(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    allowance: Allowance,
    design: &[u8],
    asked: &[(&[String], Vec<Point>)],
    label: &str,
) -> Result<Vec<Vec<At>>, &'static str> {
    let script: Vec<Value> = asked
        .iter()
        .flat_map(|(names, points)| {
            names.iter().flat_map(move |name| {
                points.chunks(POINTS).map(move |points| {
                    json!({"command": "inspect.classify_points",
                        "params": {"body": name, "points": points}})
                })
            })
        })
        .take(MAX_COMMANDS + 1)
        .collect();
    if script.len() > MAX_COMMANDS {
        return Err("the point comparison needs more than 4,096 commands");
    }
    if script.is_empty() {
        return Ok(asked.iter().map(|_| Vec::new()).collect());
    }
    let failed = "SolidCraft could not classify points; the command may not be supported yet";
    let results = cli
        .run(
            design,
            &script,
            allowance.left().ok_or(surfaces::OUT_OF_TIME)?,
            label,
        )
        .map_err(|why| {
            if why.contains(UNKNOWN_COMMAND) {
                NEEDS_NEWER
            } else {
                failed
            }
        })?;
    if results.len() != script.len() {
        return Err(failed);
    }
    let mut results = results.iter().zip(&script);
    let one = |row: &Value| -> Option<At> {
        if row.get("error").is_some_and(|error| !error.is_null()) {
            return None;
        }
        match row.get("class")?.as_str()? {
            "inside" => Some(At::Inside),
            "outside" => Some(At::Outside),
            "on" => {
                let normal = row.get("normal")?.as_array()?;
                let [x, y, z] = normal.as_slice() else {
                    return None;
                };
                unit([x.as_f64()?, y.as_f64()?, z.as_f64()?]).map(At::On)
            }
            _ => None,
        }
    };
    asked
        .iter()
        .map(|(names, points)| {
            let mut whole = vec![At::Outside; points.len()];
            for _ in *names {
                for part in whole.chunks_mut(POINTS) {
                    let (result, command) = results.next()?;
                    if result.get("body") != command.pointer("/params/body")
                        || result.get("error").is_some_and(|error| !error.is_null())
                        || result.get("evaluation_failed").is_some()
                    {
                        return None;
                    }
                    let rows = result.get("results")?.as_array()?;
                    if rows.len() != part.len() {
                        return None;
                    }
                    for (at, row) in part.iter_mut().zip(rows) {
                        *at = match (*at, one(row)?) {
                            (At::Inside, _) | (_, At::Inside) => At::Inside,
                            (At::Outside, new) => new,
                            (on, _) => on,
                        };
                    }
                }
            }
            Some(whole)
        })
        .collect::<Option<Vec<_>>>()
        .ok_or(failed)
}

/// For each face with a point that isn't on it, the nearest point that is. SolidCraft lists a point
/// of its display triangles, which on a curved face can lie a little beside the face. One command
/// for each point, so that one without an answer costs no other. A point on another face doesn't
/// count. This takes at most half of the time that is left, and without an answer the faces stay
/// undecided. An error says that this SolidCraft doesn't have the command.
fn nearest(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    allowance: Allowance,
    design: &[u8],
    asked: &[(&[String], Alone)],
) -> Result<Vec<Option<Point>>, &'static str> {
    let none = || Ok(asked.iter().map(|_| None).collect());
    let script: Vec<Value> = asked
        .iter()
        .flat_map(|(names, face)| {
            names.iter().map(|name| {
                json!({"command": "inspect.distance_to_body",
                    "params": {"body": name, "points": [face.point]}})
            })
        })
        .take(MAX_COMMANDS + 1)
        .collect();
    let Some(left) = allowance.left() else {
        return none();
    };
    if script.is_empty() || script.len() > MAX_COMMANDS {
        return none();
    }
    let results = match cli.run(design, &script, left / 2, "original-nearest") {
        Ok(results) if results.len() == script.len() => results,
        Err(why) if why.contains(UNKNOWN_COMMAND) => return Err(NEEDS_NEWER),
        _ => return none(),
    };
    let mut results = results.iter().zip(&script);
    let points = asked
        .iter()
        .map(|(names, face)| {
            results
                .by_ref()
                .take(names.len())
                .filter_map(|(result, command)| {
                    if result.get("body") != command.pointer("/params/body")
                        || result.get("error").is_some_and(|error| !error.is_null())
                    {
                        return None;
                    }
                    let row = result.pointer("/results/0")?;
                    if row.get("face")?.as_str()? != face.name {
                        return None;
                    }
                    let [x, y, z] = row.get("closest")?.as_array()?.as_slice() else {
                        return None;
                    };
                    let point = [x.as_f64()?, y.as_f64()?, z.as_f64()?];
                    let far = center_distance(&point, &face.point);
                    far.is_finite().then_some((far, point))
                })
                .min_by(|(a, _), (b, _)| a.total_cmp(b))
                .map(|(_, point)| point)
        })
        .collect();
    Ok(points)
}

/// The points to ask for beside `point`, on the side `normal` leads to and then on the other.
fn beside(point: Point, normal: Point, clear: f64) -> Vec<Point> {
    // The axis the normal is least along gives a direction well across it.
    let least = (0..3)
        .min_by(|a, b| {
            let size = |at: &usize| normal.get(*at).copied().unwrap_or(0.0).abs();
            size(a).total_cmp(&size(b))
        })
        .unwrap_or(0);
    let axis: Point = std::array::from_fn(|at| if at == least { 1.0 } else { 0.0 });
    let across = cross(normal, axis);
    let across = {
        let length = across.iter().map(|v| v * v).sum::<f64>().sqrt();
        across.map(|v| v / length)
    };
    let other = cross(normal, across);
    [1.0, -1.0]
        .into_iter()
        .flat_map(|side| {
            let middle = add(point, side * clear, normal);
            [
                middle,
                add(middle, clear, across),
                add(middle, -clear, across),
                add(middle, clear, other),
                add(middle, -clear, other),
                add(point, 2.0 * side * clear, normal),
            ]
        })
        .collect()
}

/// What the replay has at a face of the original, from the classes of the points [`beside`] it
/// gives. `Some(None)` when the replay changes from outside to material there as the original does
/// and no point says otherwise: a shape raised instead of recessed there can't answer so, and the
/// face may be near an edge or thin. The opposite needs more: it counts only where the original is
/// clear on both sides as far as the points reach, because a small shift could else answer so.
fn told(source: &[At], written: &[At]) -> Option<Option<&'static str>> {
    let (out, within) = source.split_at_checked(SIDE)?;
    let (new_out, new_within) = written.split_at_checked(SIDE)?;
    let through = |out: &[At], within: &[At]| {
        out.first() == Some(&At::Outside) && within.first() == Some(&At::Inside)
    };
    let contradicts = source
        .iter()
        .zip(written)
        .any(|pair| matches!(pair, (At::Inside, At::Outside) | (At::Outside, At::Inside)));
    if through(out, within) && through(new_out, new_within) && !contradicts {
        return Some(None);
    }
    let all = |side: &[At], at: At| side.iter().all(|one| *one == at);
    if !(within.len() == SIDE && all(out, At::Outside) && all(within, At::Inside)) {
        return None;
    }
    let (new_out, new_within) = (new_out.get(..SIDE - 1)?, new_within.get(..SIDE - 1)?);
    if all(new_within, At::Outside) {
        Some(Some("no material there"))
    } else if all(new_out, At::Inside) {
        Some(Some("material on both sides of it"))
    } else {
        None
    }
}

/// Looks at the faces without a partner of every body, in three SolidCraft runs for all of them:
/// which way each face looks, and what each design has on its two sides. Two more runs come first
/// when a point isn't on its face.
pub(super) fn check(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    allowance: Allowance,
    designs: (&[u8], &[u8]),
    bodies: &[Body],
) -> Vec<Places> {
    bodies
        .chunks(BATCH)
        .flat_map(|bodies| batch(cli, allowance, designs, bodies))
        .collect()
}

/// Replaces each point that isn't on its face by the nearest one that is, with the direction
/// there. Points without an answer stay as they are; an error says why none can have one.
fn move_onto_faces(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    allowance: Allowance,
    original: &[u8],
    bodies: &[Body],
    looked: &mut [Vec<Alone>],
    sides: &mut [Vec<At>],
) -> Result<(), &'static str> {
    let mut beside: Vec<(&[String], &mut Alone, &mut At)> = bodies
        .iter()
        .zip(looked.iter_mut().zip(sides))
        .flat_map(|(body, (faces, sides))| {
            faces
                .iter_mut()
                .zip(sides)
                .map(move |(face, at)| (body.names.0.as_slice(), face, at))
        })
        .filter(|(_, _, at)| !matches!(at, At::On(_)))
        .collect();
    if beside.is_empty() {
        return Ok(());
    }
    let asked: Vec<(&[String], Alone)> = beside
        .iter()
        .map(|(names, face, _)| (*names, (**face).clone()))
        .collect();
    let points = nearest(cli, allowance, original, &asked)?;
    let mut found: Vec<_> = beside
        .iter_mut()
        .zip(points)
        .filter_map(|(face, point)| Some((face, point?)))
        .collect();
    let on: Vec<(&[String], Vec<Point>)> = found
        .iter()
        .map(|((names, ..), point)| (*names, vec![*point]))
        .collect();
    let Ok(now) = classes(cli, allowance, original, &on, "original-sides") else {
        return Ok(());
    };
    for (((_, face, at), point), now) in found.iter_mut().zip(now) {
        if let Some(now @ At::On(_)) = now.first() {
            face.point = *point;
            **at = *now;
        }
    }
    Ok(())
}

fn batch(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    allowance: Allowance,
    (history, original): (&[u8], &[u8]),
    bodies: &[Body],
) -> Vec<Places> {
    let undecided = |why| {
        bodies
            .iter()
            .map(|body| {
                if body.alone.is_empty() {
                    Places::Same
                } else {
                    open(body.alone.len(), why)
                }
            })
            .collect()
    };
    if bodies.iter().all(|body| body.alone.is_empty()) {
        return undecided("");
    }
    if allowance.left().is_none() {
        return undecided(surfaces::OUT_OF_TIME);
    }
    let looked = |body: &Body| {
        body.alone
            .iter()
            .take(MAX_ASKED)
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut looked: Vec<Vec<Alone>> = bodies.iter().map(looked).collect();
    let on: Vec<(&[String], Vec<Point>)> = bodies
        .iter()
        .zip(&looked)
        .map(|(body, faces)| {
            let points = faces.iter().map(|face| face.point).collect();
            (body.names.0.as_slice(), points)
        })
        .collect();
    let mut sides = match classes(cli, allowance, original, &on, "original-sides") {
        Ok(sides) => sides,
        Err(why) => return undecided(why),
    };
    let moved = move_onto_faces(cli, allowance, original, bodies, &mut looked, &mut sides);
    // Each body's faces that SolidCraft finds the direction of, with the points beside them.
    let faces: Vec<(Vec<Alone>, Vec<Point>)> = bodies
        .iter()
        .zip(looked.into_iter().zip(sides))
        .map(|(body, (faces, sides))| {
            let faces = faces.into_iter().zip(sides);
            let (faces, points): (Vec<_>, Vec<_>) = faces
                .filter_map(|(face, at)| match at {
                    At::On(normal) => {
                        let points = beside(face.point, normal, CLEAR * body.allowed);
                        Some((face, points))
                    }
                    At::Inside | At::Outside => None,
                })
                .unzip();
            (faces, points.into_iter().flatten().collect())
        })
        .collect();
    let ask = |design: &[u8], written: bool, label: &str| {
        let asked: Vec<(&[String], Vec<Point>)> = bodies
            .iter()
            .zip(&faces)
            .map(|(body, (_, points))| {
                let names = if written {
                    &body.names.1
                } else {
                    &body.names.0
                };
                (names.as_slice(), points.clone())
            })
            .collect();
        classes(cli, allowance, design, &asked, label)
    };
    let source = match ask(original, false, "original-material") {
        Ok(source) => source,
        Err(why) => return undecided(why),
    };
    let written = match ask(history, true, "history-material") {
        Ok(written) => written,
        Err(why) => return undecided(why),
    };
    bodies
        .iter()
        .zip(&faces)
        .zip(source.iter().zip(&written))
        .map(|((body, (faces, _)), (source, written))| {
            let mut decided = 0;
            for ((face, source), written) in faces
                .iter()
                .zip(source.chunks(2 * SIDE))
                .zip(written.chunks(2 * SIDE))
            {
                match told(source, written) {
                    None => {}
                    Some(None) => decided += 1,
                    Some(Some(has)) => {
                        let [x, y, z] = face.point;
                        return Places::Differ(
                            format!("a face of {:.3} mm² at ({x:.3}, {y:.3}, {z:.3})", face.area),
                            format!("has {has}"),
                        );
                    }
                }
            }
            let remaining = body.alone.len().saturating_sub(decided);
            if remaining == 0 {
                return Places::Same;
            }
            let why = match moved {
                _ if body.alone.len() > MAX_ASKED => {
                    "only the first 210 faces without partners were sampled"
                }
                // Only faces whose point isn't on them are left.
                Err(why) if remaining == body.alone.len().saturating_sub(faces.len()) => why,
                _ => "material on both sides of every face could not be confirmed",
            };
            open(remaining, why)
        })
        .collect()
}

#[cfg(test)]
mod tests;
