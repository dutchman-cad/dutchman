//! The closed region of an open profile join, from the material earlier steps left.
use serde_json::Value;

use super::planes::{self, Ends};
use super::{dot, forward, number, start_offset, unit, v3, Context, ALONG_NORMAL};
use crate::history;
use crate::history::open_evidence::{self, Evidence};

mod copies;
mod flange;

/// The sketch plane as the source states it: origin, x, y and normal, matching the stored
/// coordinates of the sketch's entities.
pub(in crate::history) fn stored_frame(sketch: &str, ctx: &Context) -> Option<[[f64; 3]; 4]> {
    let frame = ctx.row("sketches", sketch)?.pointer("/placement/frame")?;
    let origin = v3(frame.get("origin"))?;
    let normal = unit(v3(frame.get("normal"))?)?;
    let x = unit(v3(frame.get("u_axis"))?)?;
    let y = unit(history::sketch::cross(normal, x))?;
    Some([origin, x, y, normal])
}

/// The heights above its sketch plane that a straight extrude of fixed depth and no draft
/// fills, along `normal`.
pub(in crate::history) fn swept_heights(
    definition: &Value,
    normal: [f64; 3],
) -> Option<(f64, f64)> {
    heights(definition, normal, false)
}

/// [`swept_heights`], where `through` also takes a side that runs through everything.
fn heights(definition: &Value, normal: [f64; 3], through: bool) -> Option<(f64, f64)> {
    let depth = |side: &str| -> Option<f64> {
        let side = definition.get("extent")?.get(side)?;
        if side
            .get("draft")
            .is_some_and(|draft| !draft.is_null() && number(Some(draft)) != Some(0.0))
        {
            return None;
        }
        match side.pointer("/termination/kind")?.as_str()? {
            "blind" => number(side.pointer("/termination/length")).filter(|length| *length > 0.0),
            "through_all" if through => Some(f64::INFINITY),
            _ => None,
        }
    };
    let sign = if forward(definition.get("direction"), normal).ok()? {
        1.0
    } else {
        -1.0
    };
    let start = match definition.pointer("/start/kind").and_then(Value::as_str) {
        None | Some("profile_plane" | "offset_profile_plane") => {
            start_offset(definition.get("start")).ok()?.unwrap_or(0.0)
        }
        Some(_) => return None,
    };
    let (a, b) = match definition.pointer("/extent/kind")?.as_str()? {
        "one_sided" => (0.0, sign * depth("side")?),
        "symmetric" => {
            let half = depth("side")? * 0.5;
            (-half, half)
        }
        "two_sided" => (sign * depth("first")?, -sign * depth("second")?),
        _ => return None,
    };
    Some((start + a.min(b), start + a.max(b)))
}

/// Where a cut through everything is taken to end.
const FAR: f64 = 1e5;

fn rectangle(corners: [[f64; 2]; 4]) -> Option<history::open_region::Region> {
    let [a, b, c, d] = corners;
    let rows = [(a, b), (b, c), (c, d), (d, a)].map(|(p, q)| {
        serde_json::json!({"geometry":{"kind":"line",
            "start":{"u":p[0],"v":p[1]},"end":{"u":q[0],"v":q[1]}}})
    });
    history::open_region::Region::read(&rows, |p| p)
}

/// The earlier straight extrudes, cuts, flat base sheets and base contour flanges, and the
/// patterns and mirrors of them, that run along the join's direction or square to it, as profiles
/// over heights in the join sketch's frame, with the ordinals of the steps read whole. A step it
/// cannot read exactly is left out.
fn layers(
    ordinal: u64,
    [origin, x, y, normal]: [[f64; 3]; 4],
    (low, high): (f64, f64),
    ctx: &Context,
) -> (Vec<history::open_region::Layer>, Vec<u64>) {
    let mut steps: Vec<(u64, &Value)> = ctx
        .arena("features")
        .iter()
        .filter_map(|row| Some((row.get("ordinal")?.as_u64()?, row)))
        .filter(|(at, _)| *at < ordinal)
        .collect();
    steps.sort_by_key(|(at, _)| *at);
    let (mut layers, mut used, mut curves) = (Vec::new(), Vec::new(), 0usize);
    // Copies and flat sheets count from the version where new history starts.
    let newer = ctx.target_version >= crate::SolidCraftVersion::V0_69_0;
    'steps: for (at, base) in steps {
        let (sweeps, whole) = if newer && history::operation_kind(base) == Some("pattern") {
            copies::read(base, ctx)
        } else {
            (sweep(base, ctx).into_iter().collect(), true)
        };
        let (count, mut read) = (sweeps.len(), 0);
        for swept in sweeps {
            let [base_origin, u, v, up] = swept.frame;
            let turn = dot(normal, up);
            let along = turn.abs() >= ALONG_NORMAL;
            let square = turn.abs() <= 1.0 - ALONG_NORMAL;
            let Some((bottom, top)) = swept
                .width
                .heights(swept.stated)
                .filter(|_| along || square)
            else {
                continue;
            };
            curves = curves.saturating_add(swept.rows.len());
            if curves > 1024 {
                break 'steps;
            }
            let offset: [f64; 3] = std::array::from_fn(|i| {
                origin.get(i).copied().unwrap_or(0.0) - base_origin.get(i).copied().unwrap_or(0.0)
            });
            let height = dot(offset, up);
            // A point of the step's sketch, from the join sketch's origin.
            let point = |[a, b]: [f64; 2]| -> [f64; 3] {
                std::array::from_fn(|i| {
                    a * u.get(i).copied().unwrap_or(0.0) + b * v.get(i).copied().unwrap_or(0.0)
                        - offset.get(i).copied().unwrap_or(0.0)
                })
            };
            if along {
                let span = if turn > 0.0 {
                    (bottom - height, top - height)
                } else {
                    (height - top, height - bottom)
                };
                let Some(region) = history::open_region::Region::read(&swept.rows, |p| {
                    [dot(point(p), x), dot(point(p), y)]
                }) else {
                    continue;
                };
                layers.push(history::open_region::Layer {
                    region,
                    span,
                    adds: swept.adds,
                });
            } else {
                // The step's sketch holds the join's direction, so over the join's depth it is
                // a set of rectangles: across its profile by the length of its own sweep.
                let Some(side) = unit(history::sketch::cross(up, normal)) else {
                    continue;
                };
                let Some(section) = history::open_region::Region::read(&swept.rows, |p| {
                    [dot(point(p), side), dot(point(p), normal)]
                }) else {
                    continue;
                };
                let near = (bottom - height).clamp(-FAR, FAR);
                let far = (top - height).clamp(-FAR, FAR);
                for (from, to) in section.across((low, high), !swept.adds) {
                    let corners =
                        [(from, near), (to, near), (to, far), (from, far)].map(|(s, t)| {
                            let at: [f64; 3] = std::array::from_fn(|i| {
                                s * side.get(i).copied().unwrap_or(0.0)
                                    + t * up.get(i).copied().unwrap_or(0.0)
                            });
                            [dot(at, x), dot(at, y)]
                        });
                    let Some(region) = rectangle(corners) else {
                        continue;
                    };
                    layers.push(history::open_region::Layer {
                        region,
                        span: (low, high),
                        adds: swept.adds,
                    });
                }
            }
            read += 1;
        }
        if whole && count > 0 && read == count {
            used.push(at);
        }
    }
    (layers, used)
}

/// One earlier step as a profile swept along its sketch's normal.
struct Sweep<'a> {
    /// Of the sketch whose coordinates the rows use: origin, x, y and normal.
    frame: [[f64; 3]; 4],
    /// The normal the step's direction is stated against: a copy's frame turns away from it.
    stated: [f64; 3],
    rows: Vec<Value>,
    width: Width<'a>,
    adds: bool,
}

enum Width<'a> {
    Extrude {
        definition: &'a Value,
        adds: bool,
    },
    Flange((f64, f64), &'a Value),
    /// A flat sheet, from its sketch plane to its stated thickness.
    Sheet(f64),
}

impl Width<'_> {
    /// The heights the step fills above its sketch plane, along the sketch normal `up`.
    fn heights(&self, up: [f64; 3]) -> Option<(f64, f64)> {
        match self {
            Self::Extrude { definition, adds } => heights(definition, up, !adds),
            Self::Flange((low, high), direction) => {
                let along = dot(unit(v3(Some(direction))?)?, up);
                let (a, b) = (low * along, high * along);
                (along.abs() >= ALONG_NORMAL).then_some((a.min(b), a.max(b)))
            }
            Self::Sheet(thick) => Some((thick.min(0.0), thick.max(0.0))),
        }
    }
}

fn sweep<'a>(base: &'a Value, ctx: &Context) -> Option<Sweep<'a>> {
    if !in_history(base, ctx) {
        return None;
    }
    if flange::is_contour_flange(base) {
        let read = flange::read(base, &ctx.sketches)?;
        return Some(Sweep {
            stated: read.frame[3],
            frame: read.frame,
            rows: read.rows,
            width: Width::Flange(read.width, read.direction),
            adds: true,
        });
    }
    if history::operation_kind(base) == Some("sheet_metal_base_flange") {
        return sheet(base, ctx)
            .filter(|_| ctx.target_version >= crate::SolidCraftVersion::V0_69_0);
    }
    let op = history::operation(base);
    let adds = match op.get("op").and_then(Value::as_str) {
        None | Some("new_body" | "join") => true,
        Some("cut") => false,
        Some(_) => return None,
    };
    if history::operation_kind(base) != Some("extrude")
        || op.get("solid") == Some(&Value::Bool(false))
        || op.get("open_side").is_some()
        || super::cuts_a_region(op)
        || !matches!(history::thin::map(base, ctx), Ok(None))
    {
        return None;
    }
    let sketch = op
        .get("profile")
        .map(history::profile::planar)
        .filter(|profile| profile.get("kind").and_then(Value::as_str) == Some("sketch"))
        .and_then(|profile| profile.get("value"))
        .and_then(Value::as_str)?;
    let frame = stored_frame(sketch, ctx)?;
    Some(Sweep {
        stated: frame[3],
        frame,
        rows: entities_of(sketch, ctx),
        width: Width::Extrude {
            definition: op,
            adds,
        },
        adds,
    })
}

/// A base flange that states which side of its sketch the sheet lies on.
fn sheet<'a>(base: &'a Value, ctx: &Context) -> Option<Sweep<'a>> {
    let definition = history::operation(base);
    let thickness = number(definition.get("thickness")).filter(|t| *t > 0.0)?;
    let thick = match definition.get("side")?.as_str()? {
        "forward" => thickness,
        "reverse" => -thickness,
        _ => return None,
    };
    let sketch = definition
        .get("profile")
        .map(history::profile::planar)
        .filter(|profile| profile.get("kind").and_then(Value::as_str) == Some("sketch"))
        .and_then(|profile| profile.get("value"))
        .and_then(Value::as_str)?;
    let frame = stored_frame(sketch, ctx)?;
    Some(Sweep {
        stated: frame[3],
        frame,
        rows: entities_of(sketch, ctx),
        width: Width::Sheet(thick),
        adds: true,
    })
}

fn entities_of(sketch: &str, ctx: &Context) -> Vec<Value> {
    ctx.arena("sketch_entities")
        .iter()
        .filter(|row| row.get("sketch").and_then(Value::as_str) == Some(sketch))
        .cloned()
        .collect()
}

/// A step that is not in the rebuilt history left no material to close against.
fn in_history(row: &Value, ctx: &Context) -> bool {
    row.get("suppressed").and_then(Value::as_bool) != Some(true)
        && row
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| ctx.feature_ids.contains_key(id))
}

/// Whether a step other than the ones in `known` can have removed material after step `after`.
fn removes_after(after: u64, before: u64, known: &[u64], ctx: &Context) -> bool {
    ctx.arena("features").iter().any(|row| {
        row.get("ordinal")
            .and_then(Value::as_u64)
            .is_some_and(|n| n > after && n < before && !known.contains(&n))
            && row.get("suppressed").and_then(Value::as_bool) != Some(true)
            && !matches!(
                history::operation_kind(row),
                Some("sketch" | "datum_plane" | "datum_principal_plane" | "datum_offset_plane")
            )
            && !matches!(
                history::operation(row).get("op").and_then(Value::as_str),
                Some("new_body" | "join")
            )
    })
}

/// An open profile join, closed.
pub(super) struct Closed {
    /// The id of the sketch of the closed region.
    pub(super) sketch: u64,
    /// Whether another step can have removed some of the material it is closed on.
    pub(super) removed: bool,
    /// Points around the closed region, when the join ends at slanted planes.
    pub(super) outline: Option<Vec<[f64; 3]>>,
}

const REFUSED: &str = "an open profile join needs an earlier extrude of fixed depth that holds its closing edge over the whole depth; not supported yet for this input";

/// The most times the closed region may widen the heights its closing edge must be proven over.
const WIDENINGS: usize = 4;

/// Close a join's open profile on the material that earlier steps left there over every height
/// the join reaches. The comparison with the stored body decides whether the closed join is right.
///
/// With slanted `ends` the heights follow from the region, and the region from the heights: the
/// material must hold the added edges over the whole range the closed region reaches.
pub(super) fn region(
    feature: &Value,
    definition: &Value,
    sketch_id: &str,
    profiles: &Value,
    ends: Option<&Ends>,
    ctx: &mut Context,
) -> Result<Closed, String> {
    const UNMEASURED: &str = "an open profile join to a slanted plane needs curves that can be measured against it; not supported yet for this input";
    let ordinal = feature
        .get("ordinal")
        .and_then(Value::as_u64)
        .ok_or(REFUSED)?;
    if profiles.get("type").and_then(Value::as_str) != Some("all") {
        return Err("an open profile join of selected curves is not supported yet".to_owned());
    }
    let frame = stored_frame(sketch_id, ctx).ok_or(REFUSED)?;
    let [origin, x, y, normal] = frame;
    let entities = entities_of(sketch_id, ctx);
    let (mut low, mut high) = match ends {
        Some(ends) => ends.range(frame, &entities).ok_or(UNMEASURED)?,
        None => swept_heights(definition, normal).ok_or(
            "an open profile join needs a straight fixed depth without draft; not supported yet",
        )?,
    };
    if ctx.arena("features").len() > 10_000 {
        return Err(REFUSED.to_owned());
    }
    let side = profiles.get("open_side").and_then(Value::as_str);
    let evidence = Evidence::read(definition);
    for _ in 0..WIDENINGS {
        // The stored box only refuses, so it is asked about the heights at each point.
        let within = evidence.corners.map(|corners| {
            move |p: [f64; 2]| {
                let [u, v] = p;
                let span = ends.map_or((low, high), |ends| {
                    let at = std::array::from_fn(|i| {
                        origin.get(i).copied().unwrap_or(0.0)
                            + u * x.get(i).copied().unwrap_or(0.0)
                            + v * y.get(i).copied().unwrap_or(0.0)
                    });
                    ends.span(normal, &at)
                });
                open_evidence::extruded(frame, span, corners, p)
            }
        });
        let holds = within
            .as_ref()
            .map(|within| within as &dyn Fn([f64; 2]) -> bool);
        let (rows, removed) = closing(ordinal, frame, (low, high), holds, (&entities, side), ctx)?;
        let mut outline = None;
        if let Some(ends) = ends {
            let (bottom, top) = ends.range(frame, &rows).ok_or(UNMEASURED)?;
            if bottom < low - HEIGHT || top > high + HEIGHT {
                (low, high) = (low.min(bottom), high.max(top));
                continue;
            }
            outline = planes::outline([origin, x, y], &rows);
        }
        let id = ctx.id();
        let (copy, _) =
            history::sketch::synthesized(id, "Open join region", (origin, x, y), &rows)?;
        ctx.extra.push(copy);
        return Ok(Closed {
            sketch: id,
            removed,
            outline,
        });
    }
    Err("an open profile join to slanted planes reaches farther each time it is closed on the material; not supported yet".to_owned())
}

/// Heights closer than this are the same.
const HEIGHT: f64 = 1e-6;

/// The curves of the closed region, proven over the heights `low` to `high`, on the material that
/// earlier extrudes and cuts left there, or else inside one earlier extrude as it was made: its
/// profile times its depth. Also says whether another step can have removed some of it.
fn closing(
    ordinal: u64,
    frame: [[f64; 3]; 4],
    (low, high): (f64, f64),
    holds: Option<&dyn Fn([f64; 2]) -> bool>,
    (entities, side): (&[Value], Option<&str>),
    ctx: &Context,
) -> Result<(Vec<Value>, bool), String> {
    let [origin, x, y, normal] = frame;
    // The body as it stands: faces of several steps, and walls that later cuts made.
    let (layers, used) = layers(ordinal, frame, (low, high), ctx);
    let first = used.first().copied();
    let mut composed = None;
    if !layers.is_empty() {
        let stock = history::open_region::Material::new(layers, (low, high));
        match open_evidence::enclose_join(entities, side, &stock, holds) {
            Ok(rows) => {
                let removed = first.is_some_and(|at| removes_after(at, ordinal, &used, ctx));
                return Ok((rows, removed));
            }
            Err(why) => composed = Some(why),
        }
    }
    let earlier = |row: &&Value| {
        row.get("ordinal")
            .and_then(Value::as_u64)
            .is_some_and(|n| n < ordinal)
    };
    let mut reason = REFUSED.to_owned();
    // With a stored box every closing that fits is read, to refuse two that differ.
    let mut fitting: Vec<(Vec<Value>, bool)> = Vec::new();
    for base in ctx.arena("features").iter().filter(earlier) {
        let op = history::operation(base);
        if history::operation_kind(base) != Some("extrude")
            || !matches!(
                op.get("op").and_then(Value::as_str),
                None | Some("new_body" | "join")
            )
            || op.get("solid") == Some(&Value::Bool(false))
            || op.get("open_side").is_some()
            // A thin extrude fills only its walls, not the region inside its profile.
            || !matches!(history::thin::map(base, ctx), Ok(None))
        {
            continue;
        }
        let Some(profile) = op.get("profile").map(history::profile::planar) else {
            continue;
        };
        if profile.get("kind").and_then(Value::as_str) != Some("sketch") {
            continue;
        }
        let Some(source) = profile.get("value").and_then(Value::as_str) else {
            continue;
        };
        let Some([base_origin, u, v, up]) = stored_frame(source, ctx) else {
            continue;
        };
        // The closing edges sweep inside the prism only as a whole, so both extrudes must run
        // along one direction.
        let turn = dot(normal, up);
        let Some((bottom, top)) = swept_heights(op, up).filter(|_| turn.abs() >= ALONG_NORMAL)
        else {
            continue;
        };
        let offset: [f64; 3] = std::array::from_fn(|i| {
            origin.get(i).copied().unwrap_or(0.0) - base_origin.get(i).copied().unwrap_or(0.0)
        });
        let height = dot(offset, up);
        let (from, to) = (height + turn * low, height + turn * high);
        if from.min(to) < bottom - HEIGHT || from.max(to) > top + HEIGHT {
            continue;
        }
        // The base profile in the join sketch's own coordinates.
        let map = |p: [f64; 2]| -> [f64; 2] {
            let [a, b] = p;
            let at: [f64; 3] = std::array::from_fn(|i| {
                a * u.get(i).copied().unwrap_or(0.0) + b * v.get(i).copied().unwrap_or(0.0)
                    - offset.get(i).copied().unwrap_or(0.0)
            });
            [dot(at, x), dot(at, y)]
        };
        let Some(region) = history::open_region::Region::read(&entities_of(source, ctx), map)
        else {
            continue;
        };
        match open_evidence::enclose_join(entities, side, &region, holds) {
            Ok(_) if !in_history(base, ctx) => {
                reason = "the earlier extrude that holds the closing edge of this open profile join was left out, so the join has nothing to close against; not supported yet".to_owned();
            }
            Ok(rows) => {
                let removed = base
                    .get("ordinal")
                    .and_then(Value::as_u64)
                    .is_some_and(|at| removes_after(at, ordinal, &[], ctx));
                if holds.is_none() {
                    return Ok((rows, removed));
                }
                fitting.push((rows, removed));
            }
            Err(why) if in_history(base, ctx) => reason = why,
            Err(_) => (),
        }
    }
    if let Some((rows, removed)) = fitting.first() {
        if fitting
            .iter()
            .any(|(other, _)| !open_evidence::same_region(rows, other))
        {
            return Err(open_evidence::TWO_CLOSINGS.to_owned());
        }
        // One of equal closings that no later step touched is enough.
        let removed = *removed && fitting.iter().all(|(_, removed)| *removed);
        return Ok((rows.clone(), removed));
    }
    const NOWHERE: &str = "no closing edge inside";
    let unread_flange = ctx
        .arena("features")
        .iter()
        .any(|row| flange::is_contour_flange(row) && earlier(&row) && in_history(row, ctx));
    Err(match composed {
        // Every extrude alone fails the same way, so say what they fail to do together.
        Some(why)
            if why.contains(NOWHERE)
                && (reason == REFUSED || used.len() > 1 && reason.contains(NOWHERE)) =>
        {
            "an open profile join has no closing edge on the material that earlier extrudes and cuts of fixed depth leave over the whole depth; not supported yet".to_owned()
        }
        Some(why) if reason == REFUSED => why,
        None if reason == REFUSED && unread_flange => {
            "an open profile join can close only on a contour flange here, whose section is read only from lines without attached edges, along or square to its sweep; this one is not supported yet".to_owned()
        }
        _ => reason,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{map, EARLIER_REMOVAL, OUTSIDE_BOUNDS, OUTSIDE_RESULT, SHAPE_RESULT};
    use super::*;
    use serde_json::json;

    fn line(sketch: &str, id: usize, a: [f64; 2], b: [f64; 2]) -> Value {
        json!({"id":format!("{sketch}{id}"),"sketch":sketch,"geometry":{"kind":"line",
            "start":{"u":a[0],"v":a[1]},"end":{"u":b[0],"v":b[1]}}})
    }

    fn blind(length: f64) -> Value {
        json!({"kind":"one_sided","side":{"termination":{"kind":"blind","length":length},"draft":0.0}})
    }

    fn step(id: &str, ordinal: u64, value: Value) -> Value {
        json!({"id":id,"ordinal":ordinal,"definition":{"kind":"operation","value":{"kind":"extrude","value":value}}})
    }

    fn join(length: f64, between: &[Value]) -> (Result<Value, String>, bool) {
        join_after(length, between, |_| ())
    }

    /// A join of `length` on a rectangle extruded by 6, after `between` other steps. `change`
    /// edits the extrude before it.
    fn join_after(
        length: f64,
        between: &[Value],
        change: impl Fn(&mut Value),
    ) -> (Result<Value, String>, bool) {
        let mut base = block("base", 0);
        change(&mut base);
        let mut features = vec![base];
        features.extend_from_slice(between);
        join_on(
            length,
            &[("base", rect([-3.0, -3.0], [3.0, 0.0]))],
            features,
        )
    }

    fn rect([a, b]: [f64; 2], [c, d]: [f64; 2]) -> [[f64; 2]; 4] {
        [[a, b], [c, b], [c, d], [a, d]]
    }

    /// The sketch `name` extruded by 6 as a body.
    fn block(name: &str, ordinal: u64) -> Value {
        step(
            name,
            ordinal,
            json!({"profile":{"kind":"sketch","value":name},"op":"new_body",
                "direction":{"kind":"profile_normal"},"extent":blind(6.0)}),
        )
    }

    /// The sketch `name` cut through everything.
    fn through(name: &str, ordinal: u64) -> Value {
        step(
            name,
            ordinal,
            json!({"profile":{"kind":"sketch","value":name},"op":"cut",
                "direction":{"kind":"profile_normal"},
                "extent":{"kind":"one_sided","side":{"termination":{"kind":"through_all"}}}}),
        )
    }

    /// A join of `length` with the open profile above the line y = 0, after `features` over the
    /// rectangles `sketches`, all on one plane.
    fn join_on(
        length: f64,
        sketches: &[(&str, [[f64; 2]; 4])],
        features: Vec<Value>,
    ) -> (Result<Value, String>, bool) {
        join_to(blind(length), sketches, features)
    }

    /// [`join_on`] with its own extent.
    fn join_to(
        extent: Value,
        sketches: &[(&str, [[f64; 2]; 4])],
        features: Vec<Value>,
    ) -> (Result<Value, String>, bool) {
        let frame = json!({"origin":{"x":0.0,"y":0.0,"z":0.0},"normal":{"x":0.0,"y":0.0,"z":1.0},
            "u_axis":{"x":1.0,"y":0.0,"z":0.0}});
        let mut entities = Vec::new();
        for (name, corners) in sketches {
            entities.extend(
                corners
                    .iter()
                    .zip(corners.iter().cycle().skip(1))
                    .take(4)
                    .enumerate()
                    .map(|(i, (a, b))| line(name, i, *a, *b)),
            );
        }
        let open = [
            line("profile", 0, [-1.0, 0.0], [-1.0, 4.0]),
            line("profile", 1, [-1.0, 4.0], [1.0, 4.0]),
            line("profile", 2, [1.0, 4.0], [1.0, 0.0]),
        ];
        entities.extend(open.clone());
        let rows: Vec<Value> = sketches
            .iter()
            .map(|(name, _)| *name)
            .chain(["profile"])
            .map(|name| json!({"id":name,"placement":{"kind":"resolved","frame":frame}}))
            .collect();
        let model = json!({"sketch_entities":entities,"features":features.clone(),"sketches":rows});
        let mut ctx = Context::testing(&model);
        let (_, sketch) = history::sketch::synthesized(
            1,
            "Profile",
            ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            &open,
        )
        .unwrap();
        ctx.sketches.insert("profile".into(), sketch);
        for (name, _) in sketches {
            let rows: Vec<Value> = model["sketch_entities"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["sketch"] == *name)
                .cloned()
                .collect();
            let (_, written) = history::sketch::synthesized(
                2,
                name,
                ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                &rows,
            )
            .unwrap();
            ctx.sketches.insert((*name).to_owned(), written);
        }
        for (output, row) in features.iter().enumerate() {
            if row["left_out"] != true {
                let id = row["id"].as_str().unwrap().to_owned();
                ctx.feature_ids.insert(id, output as u64 + 50);
            }
        }
        let definition = json!({"profile":{"kind":"sketch","value":"profile"},"op":"join",
            "open_side":"right","solid":true,"start":{"kind":"profile_plane"},
            "direction":{"kind":"profile_normal"},"extent":extent});
        let result = map(
            &json!({"id":"join","ordinal":9}),
            &definition,
            &mut ctx,
            &[],
        );
        let removal = result
            .as_ref()
            .is_ok_and(|mapped| mapped.get(EARLIER_REMOVAL).is_some());
        (result, removal)
    }

    /// The end of a side at the plane `z = height + slope * y`.
    fn at_plane(height: f64, slope: f64) -> Value {
        let length = slope.hypot(1.0);
        json!({"termination":{"kind":"to_plane","plane":{
            "origin":{"x":0.0,"y":0.0,"z":height},
            "normal":{"x":0.0,"y":-slope / length,"z":1.0 / length},
            "u_axis":{"x":1.0,"y":0.0,"z":0.0}}}})
    }

    /// A join with `extent` on the rectangle extruded by 6.
    fn slanted_join(extent: Value) -> Result<Value, String> {
        let sketches = [("base", rect([-3.0, -3.0], [3.0, 0.0]))];
        join_to(extent, &sketches, vec![block("base", 0)]).0
    }

    #[test]
    fn a_join_to_slanted_planes_closes_on_material_that_holds_every_height() {
        // From the sketch to z = 4 + y / 4: heights up to 5 over the region.
        let mapped = slanted_join(json!({"kind":"one_sided","side":at_plane(4.0, 0.25)})).unwrap();
        assert_eq!(mapped["extent"]["to_ref"]["type"], "plane");
        assert_eq!(mapped[OUTSIDE_RESULT], true);
        // Between z = 1 - y / 4 and z = 4 + y / 4.
        let between = json!({"kind":"two_sided","first":at_plane(4.0, 0.25),
            "second":at_plane(1.0, -0.25)});
        assert_eq!(
            slanted_join(between).unwrap()["extent"]["from_ref"]["type"],
            "plane"
        );
    }

    #[test]
    fn a_join_whose_slanted_end_leaves_the_material_is_refused() {
        // z = 5 + y / 2 reaches 7 over the drawn profile, above the 6 of the body.
        let why = slanted_join(json!({"kind":"one_sided","side":at_plane(5.0, 0.5)})).unwrap_err();
        assert!(why.contains("no closing edge"), "{why}");
    }

    #[test]
    fn a_join_between_planes_that_cross_over_its_region_is_refused() {
        // The planes cross at y = 2.
        let extent = json!({"kind":"two_sided","first":at_plane(2.0, 0.5),
            "second":at_plane(4.0, -0.5)});
        let why = slanted_join(extent).unwrap_err();
        assert!(why.contains("cross over the profile"), "{why}");
    }

    #[test]
    fn a_join_closes_on_two_earlier_extrudes_that_hold_it_only_together() {
        let sketches = [
            ("left", rect([-3.0, -3.0], [0.0, 0.0])),
            ("right", rect([0.0, -3.0], [3.0, 0.0])),
        ];
        let (result, removal) = join_on(2.0, &sketches, vec![block("left", 0), block("right", 1)]);
        assert_eq!(result.unwrap()[SHAPE_RESULT], true);
        assert!(!removal);
    }

    #[test]
    fn a_join_closes_on_the_wall_a_later_cut_made() {
        let sketches = [
            ("base", rect([-3.0, -3.0], [3.0, 0.0])),
            ("notch", rect([-2.0, -1.0], [2.0, 1.0])),
        ];
        let features = vec![block("base", 0), through("notch", 1)];
        let (result, removal) = join_on(2.0, &sketches, features);
        assert_eq!(result.unwrap()[SHAPE_RESULT], true);
        // The cut is part of the material, so nothing is left unaccounted.
        assert!(!removal);
    }

    /// A contour flange from (-3, 3) down to (-3, 0) and right to (3, 0), its sheet below the
    /// floor line, swept `width` to both sides of the sketch plane.
    fn flange(width: f64) -> Value {
        json!({"id":"base","ordinal":0,"definition":{"kind":"operation","value":{
        "kind":"sheet_metal_contour_flange","value":{"construction":{
            "profile":{"kind":"sketch_entities","value":{"sketch":"base",
                "entities":["base0","base1"]}},
            "side":"right","thickness":1.0,"inside_radius":0.5,
            "direction":{"x":0.0,"y":0.0,"z":1.0},
            "extent":{"kind":"symmetric","side":{"termination":{"kind":"blind","length":width}}}
        }}}}})
    }

    #[test]
    fn a_join_closes_on_the_floor_of_a_contour_flange() {
        let sketches = [("base", rect([-3.0, 0.0], [3.0, 3.0]))];
        let symmetric = |width| {
            // Lines 3 and 0 of the rectangle are the flange's two legs.
            let mut step = flange(width);
            step["definition"]["value"]["value"]["construction"]["profile"]["value"]["entities"] =
                json!(["base3", "base0"]);
            step
        };
        let (result, removal) = join_on(2.0, &sketches, vec![symmetric(8.0)]);
        assert_eq!(result.unwrap()[SHAPE_RESULT], true);
        assert!(!removal);
        // A flange narrower than the join holds no closing edge over the whole depth.
        let (result, _) = join_on(2.0, &sketches, vec![symmetric(2.0)]);
        assert!(result
            .unwrap_err()
            .contains("no closing edge on the material"));
    }

    #[test]
    fn a_join_closes_on_a_flange_web_that_runs_across_it() {
        let frame = |normal: [f64; 3], u: [f64; 3]| {
            json!({"kind":"resolved","frame":{"origin":{"x":0.0,"y":0.0,"z":0.0},
                "normal":{"x":normal[0],"y":normal[1],"z":normal[2]},
                "u_axis":{"x":u[0],"y":u[1],"z":u[2]}}})
        };
        // A channel along z: its web 20 wide on y 0..1, then a through cut that trims the
        // web above z = 6.
        let web = [
            line("web", 0, [-10.0, -5.0], [-10.0, 0.0]),
            line("web", 1, [-10.0, 0.0], [10.0, 0.0]),
            line("web", 2, [10.0, 0.0], [10.0, -5.0]),
        ];
        let notch: Vec<Value> = {
            let corners = rect([-9.0, 6.0], [9.0, 9.0]);
            corners
                .iter()
                .zip(corners.iter().cycle().skip(1))
                .take(4)
                .enumerate()
                .map(|(i, (a, b))| line("notch", i, *a, *b))
                .collect()
        };
        let base = json!({"id":"web","ordinal":0,"definition":{"kind":"operation","value":{
        "kind":"sheet_metal_contour_flange","value":{"construction":{
            "profile":{"kind":"sketch_entities","value":{"sketch":"web",
                "entities":["web0","web1","web2"]}},
            "side":"left","thickness":1.0,"inside_radius":0.5,
            "direction":{"x":0.0,"y":0.0,"z":1.0},
            "extent":{"kind":"symmetric","side":{"termination":{"kind":"blind","length":16.0}}}
        }}}}});
        let cut = step(
            "notch",
            1,
            json!({"profile":{"kind":"sketch","value":"notch"},"op":"cut",
                "direction":{"kind":"profile_normal"},
                "extent":{"kind":"symmetric","side":{"termination":{"kind":"through_all"}}}}),
        );
        let mut entities = web.to_vec();
        entities.extend(notch);
        let model = json!({"sketch_entities":entities,"features":[base,cut],"sketches":[
            {"id":"web","placement":frame([0.0, 0.0, 1.0], [1.0, 0.0, 0.0])},
            {"id":"notch","placement":frame([0.0, -1.0, 0.0], [1.0, 0.0, 0.0])}]});
        let mut ctx = Context::testing(&model);
        let (_, written) = history::sketch::synthesized(
            2,
            "Web",
            ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            &web,
        )
        .unwrap();
        ctx.sketches.insert("web".into(), written);
        ctx.feature_ids.insert("web".into(), 50);
        ctx.feature_ids.insert("notch".into(), 51);
        // The join sketch is the plane x = 0: a tab off the web at the trimmed edge.
        let tab = [
            line("tab", 0, [1.0, 6.0], [-4.0, 6.0]),
            line("tab", 1, [-4.0, 6.0], [-4.0, 5.0]),
            line("tab", 2, [-4.0, 5.0], [0.0, 5.0]),
        ];
        let join = [[0.0; 3], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]];
        let (layers, used) = layers(9, join, (-2.0, 2.0), &ctx);
        assert_eq!(used, [0, 1]);
        let stock = history::open_region::Material::new(layers, (-2.0, 2.0));
        let rows = history::open_region::enclose_join(&tab, Some("left"), &stock).unwrap();
        assert_eq!(rows.len(), 4);
    }

    #[test]
    fn a_join_over_a_gap_between_two_extrudes_is_refused() {
        let sketches = [
            ("left", rect([-3.0, -3.0], [-0.5, 0.0])),
            ("right", rect([0.5, -3.0], [3.0, 0.0])),
        ];
        let (result, _) = join_on(2.0, &sketches, vec![block("left", 0), block("right", 1)]);
        assert!(result
            .unwrap_err()
            .contains("no closing edge on the material"));
    }

    #[test]
    fn a_join_closes_inside_an_earlier_extrude_that_is_as_deep() {
        let (result, removal) = join(2.0, &[]);
        let mapped = result.unwrap();
        assert_eq!(mapped[SHAPE_RESULT], true);
        assert_eq!(mapped[OUTSIDE_RESULT], true);
        assert!(mapped.get(OUTSIDE_BOUNDS).is_none());
        assert!(!removal);
    }

    /// The sketch `seed` extruded by 6, then `pattern` of it.
    fn repeated(seed: [[f64; 2]; 4], pattern: Value) -> (Result<Value, String>, bool) {
        let copy = json!({"id":"copies","ordinal":1,"definition":{"kind":"operation","value":{
            "kind":"pattern","value":{"seeds":[{"kind":"feature","value":"seed"}],
            "pattern":pattern}}}});
        join_on(2.0, &[("seed", seed)], vec![block("seed", 0), copy])
    }

    #[test]
    fn a_join_closes_on_a_patterned_extrude() {
        let pattern = json!({"kind":"linear","direction":{"x":1.0,"y":0.0,"z":0.0},
            "spacing":3.0,"count":2});
        let (result, removal) = repeated(rect([-3.0, -3.0], [0.0, 0.0]), pattern);
        assert_eq!(result.unwrap()[SHAPE_RESULT], true);
        assert!(!removal);
    }

    #[test]
    fn a_join_closes_on_a_mirrored_extrude() {
        let pattern = json!({"kind":"mirror","plane_origin":{"x":0.0,"y":0.0,"z":0.0},
            "plane_normal":{"x":1.0,"y":0.0,"z":0.0}});
        let (result, removal) = repeated(rect([-3.0, -3.0], [0.0, 0.0]), pattern);
        assert_eq!(result.unwrap()[SHAPE_RESULT], true);
        assert!(!removal);
    }

    #[test]
    fn a_join_closes_on_a_full_turn_of_an_extrude() {
        let pattern = json!({"kind":"circular","axis_origin":{"x":0.0,"y":-1.5,"z":0.0},
            "axis_dir":{"x":0.0,"y":0.0,"z":1.0},"angle":std::f64::consts::TAU,"count":2});
        let (result, _) = repeated(rect([-3.0, -3.0], [0.0, 0.0]), pattern);
        assert_eq!(result.unwrap()[SHAPE_RESULT], true);
    }

    #[test]
    fn a_pattern_that_skips_a_copy_is_not_closed_against() {
        let pattern = json!({"kind":"linear","direction":{"x":1.0,"y":0.0,"z":0.0},
            "spacing":3.0,"count":3,"omitted_instances":[[1]]});
        let (result, _) = repeated(rect([-3.0, -3.0], [0.0, 0.0]), pattern);
        assert!(result.is_err());
    }

    #[test]
    fn a_join_closes_on_a_flat_base_sheet_that_states_its_side() {
        let sheet = |side: Option<&str>| {
            let mut value = json!({"profile":{"kind":"sketch","value":"base"},"thickness":6.0});
            if let Some(side) = side {
                value["side"] = json!(side);
            }
            json!({"id":"base","ordinal":0,"definition":{"kind":"operation","value":{
                "kind":"sheet_metal_base_flange","value":value}}})
        };
        let sketches = [("base", rect([-3.0, -3.0], [3.0, 0.0]))];
        let (result, removal) = join_on(2.0, &sketches, vec![sheet(Some("forward"))]);
        assert_eq!(result.unwrap()[SHAPE_RESULT], true);
        assert!(!removal);
        for side in [Some("reverse"), None] {
            let (result, _) = join_on(2.0, &sketches, vec![sheet(side)]);
            assert!(result.is_err(), "{side:?}");
        }
    }

    #[test]
    fn a_join_deeper_than_the_earlier_extrude_is_refused() {
        let (result, _) = join(8.0, &[]);
        assert!(result.unwrap_err().contains("over the whole depth"));
    }

    #[test]
    fn a_cut_between_the_extrude_and_the_join_is_reported() {
        let cut = step("cut", 1, json!({"op":"cut"}));
        let (result, removal) = join(2.0, &[cut]);
        assert!(result.is_ok() && removal);
    }

    #[test]
    fn a_join_whose_earlier_extrude_was_left_out_is_refused() {
        for key in ["left_out", "suppressed"] {
            let (result, _) = join_after(2.0, &[], |base| base[key] = json!(true));
            let why = result.unwrap_err();
            assert!(why.contains("was left out"), "{key}: {why}");
        }
    }

    #[test]
    fn a_suppressed_cut_between_removes_nothing() {
        let mut cut = step("cut", 1, json!({"op":"cut"}));
        cut["suppressed"] = json!(true);
        let (result, removal) = join(2.0, &[cut]);
        assert!(result.is_ok() && !removal);
    }

    #[test]
    fn an_earlier_extrude_with_draft_is_not_closed_against() {
        let (result, _) = join_after(2.0, &[], |base| {
            base["definition"]["value"]["value"]["extent"]["side"]["draft"] = json!(0.1);
        });
        assert!(result.unwrap_err().contains("fixed depth"));
    }
}
