//! Splits of one body by several planes and straight sketch lines in one step, as Fusion's Split
//! Body with more than one splitting tool states them.
//!
//! The source cuts with all its tools together, and SolidCraft's Split takes one plane, so the
//! step becomes one Split after another, in the stated order. A later plane has to cut every
//! piece it runs through and none that it misses. The stored result shows which those are: each
//! stored piece lies on one side of every plane, so the sides tell the pieces apart and give
//! the pieces each Split parts. Anything the stored pieces do not show is refused.

use dutchman_core::design_history::states::StoredPiece;
use serde_json::{json, Value};

use super::modify::{
    faces_on, feature, plane, plane_tool, side_of, source_name, stored_target, ON_PLANE,
};
use super::sketch::{cross, dot, unit, Mapped};
use super::Context;

type V3 = [f64; 3];
type P2 = [f64; 2];

/// A plane that cuts: a point on it and its unit normal.
type Cut = (V3, V3);

/// How far two unit normals may be from parallel and still be the same plane's.
const PARALLEL: f64 = 1e-9;

/// One Split to write. The body it cuts goes by the name of its piece `keeps`, which also names
/// what is left of it; what it splits off goes by the name of the piece `gives`.
#[derive(Debug, PartialEq)]
struct Step {
    /// The cutting plane, by its place among the cuts.
    cut: usize,
    /// Whether the plane is written facing the other way, so that `keeps` lies in front of it.
    turned: bool,
    keeps: usize,
    gives: usize,
}

pub(super) fn map(source: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    if !crate::VersionGate::StoredResultSplit.supported(ctx.target_version) {
        return Err(format!(
            "splitting a body by several tools or by sketch lines needs SolidCraft 0.69 or newer (target {})",
            ctx.target_version.minor()
        ));
    }
    let selection = definition.get("targets").unwrap_or(&Value::Null);
    let (body, target) = stored_target(source, selection, ctx)?;
    let tools = definition
        .pointer("/tool/value")
        .and_then(Value::as_array)
        .filter(|tools| !tools.is_empty())
        .ok_or("its splitting tools are not resolved")?;
    let cuts = cuts(tools, ctx)?;
    let pieces = source
        .get("id")
        .and_then(Value::as_str)
        .and_then(|id| ctx.states().map(|states| states.pieces_of(id, &body)))
        .ok_or_else(|| unproven("the source does not store the bodies before and after it"))?
        .map_err(|why| unproven(&why))?;
    write(source, &body, &target, &cuts, &pieces, ctx)
}

fn unproven(why: &str) -> String {
    format!("the stored result does not show which pieces its splitting tools make: {why}; this is not supported yet")
}

/// Writes the Splits that part the body `target`, stored as `body`, into `pieces`. All but the
/// last go to `ctx.extra`, which is written first. Each piece is bound to its stored id.
fn write(
    source: &Value,
    body: &str,
    target: &str,
    cuts: &[Cut],
    pieces: &[StoredPiece],
    ctx: &mut Context,
) -> Result<Value, String> {
    // The piece with the split body's own id is that body in the source, so it keeps the name.
    let original = pieces
        .iter()
        .position(|piece| piece.id == body)
        .unwrap_or(0);
    let steps = steps(pieces, cuts, original)?;
    let given = source_name(target, ctx);
    // The name the body is shown by, which an earlier split may have asked for.
    let shown = given
        .clone()
        .or_else(|| {
            ctx.split_names
                .iter()
                .find(|name| name.made == target)
                .map(|name| name.given.clone())
        })
        .unwrap_or_else(|| target.to_owned());
    let mut names: Vec<String> = Vec::new();
    for (at, piece) in pieces.iter().enumerate() {
        if at == original {
            names.push(target.to_owned());
            continue;
        }
        let stored = piece.name.as_deref().or_else(|| {
            ctx.row("bodies", &piece.id)
                .and_then(|row| row.get("name"))
                .and_then(Value::as_str)
        });
        let base = stored
            .filter(|name| !name.trim().is_empty() && *name != target && *name != shown)
            .map_or_else(|| format!("{shown} (split)"), str::to_owned);
        let mut free = base.clone();
        let mut n = 2;
        while ctx.body_name_taken(&free) || names.contains(&free) {
            free = format!("{base} ({n})");
            n += 1;
        }
        names.push(free);
    }
    let mut rows = Vec::new();
    for step in &steps {
        let (origin, normal) = cuts
            .get(step.cut)
            .copied()
            .ok_or("its splitting plane is not placed")?;
        let normal = if step.turned {
            normal.map(|v| 0.0 - v)
        } else {
            normal
        };
        let (Some(keeps), Some(gives)) = (names.get(step.keeps), names.get(step.gives)) else {
            return Err("its split pieces are not named".to_owned());
        };
        rows.push(json!({"body": keeps, "plane": plane(origin, normal)?, "body_names": [gives]}));
    }
    ctx.named_bodies.retain(|(_, name)| name != target);
    ctx.generated_bodies.retain(|(_, name)| name != target);
    for (piece, name) in pieces.iter().zip(names) {
        ctx.named_bodies.push((piece.id.clone(), name));
    }
    let mut last = None;
    for row in rows {
        ctx.extra.extend(last.take());
        last = Some(feature(source, ctx, "split", row));
    }
    let last = last.ok_or_else(|| unproven("none of its tools cuts the body"))?;
    if let (Some(given), Some(feature)) = (given, last.get("id").and_then(Value::as_u64)) {
        ctx.split_names.push(super::SplitName {
            feature,
            made: target.to_owned(),
            given,
        });
    }
    Ok(last)
}

/// The Splits that part a body into `pieces`, one plane after another, each on every group of
/// pieces the plane runs through. `original` keeps the body's name throughout, and any other
/// group goes by its first piece, so every name is a final piece's from the start.
fn steps(pieces: &[StoredPiece], cuts: &[Cut], original: usize) -> Result<Vec<Step>, String> {
    let mut sides: Vec<Vec<bool>> = Vec::new();
    for piece in pieces {
        let own = cuts
            .iter()
            .map(|(origin, normal)| side_of(&piece.vertices, *origin, *normal))
            .collect::<Option<Vec<bool>>>()
            .ok_or_else(|| unproven("a piece does not lie on one side of every splitting plane"))?;
        if sides.contains(&own) {
            return Err(
                "a split by several tools that leaves separate pieces between the same planes is not supported yet; the final shape is kept"
                    .to_owned(),
            );
        }
        sides.push(own);
    }
    let front = |piece: usize, cut: usize| {
        sides
            .get(piece)
            .and_then(|own| own.get(cut))
            .copied()
            .unwrap_or_default()
    };
    // Stable partitions keep the piece that names a group first in it.
    let mut first: Vec<usize> = (0..pieces.len()).collect();
    first.sort_by_key(|at| *at != original);
    let mut groups = vec![first];
    let mut steps = Vec::new();
    for cut in 0..cuts.len() {
        let mut parted = Vec::new();
        let written = steps.len();
        for group in groups {
            let Some(keeps) = group.first().copied() else {
                continue;
            };
            let (same, other): (Vec<usize>, Vec<usize>) = group
                .iter()
                .copied()
                .partition(|piece| front(*piece, cut) == front(keeps, cut));
            let Some(gives) = other.first().copied() else {
                parted.push(group);
                continue;
            };
            // An earlier plane can leave what is on one side of it in separate bodies, and
            // SolidCraft then names each of them, not the group.
            if !joined(&group, pieces, &sides, cuts) {
                return Err(
                    "a split by several tools where one tool alone already leaves more than two pieces is not supported yet; the final shape is kept"
                        .to_owned(),
                );
            }
            steps.push(Step {
                cut,
                turned: !front(keeps, cut),
                keeps,
                gives,
            });
            parted.push(same);
            parted.push(other);
        }
        if steps.len() == written {
            return Err(unproven("one of its tools parts none of them"));
        }
        groups = parted;
    }
    Ok(steps)
}

/// Whether the pieces of `group` are one body before the planes that part them cut: they meet,
/// one to the next, at those planes.
fn joined(group: &[usize], pieces: &[StoredPiece], sides: &[Vec<bool>], cuts: &[Cut]) -> bool {
    let meet = |a: usize, b: usize| -> Option<bool> {
        let mut apart = sides
            .get(a)?
            .iter()
            .zip(sides.get(b)?)
            .zip(cuts)
            .filter(|((a, b), _)| a != b)
            .map(|(_, cut)| *cut);
        // Two pieces on the two sides of one plane, and on the same side of every other.
        let (cut, None) = (apart.next()?, apart.next()) else {
            return Some(false);
        };
        let (a, b) = (pieces.get(a)?, pieces.get(b)?);
        let (at, theirs) = (section(a, cut), section(b, cut));
        Some(
            faces_on(a, cut.0, cut.1)
                && faces_on(b, cut.0, cut.1)
                && at.iter().any(|p| theirs.iter().any(|q| near(*p, *q))),
        )
    };
    let mut reached: Vec<usize> = group.first().copied().into_iter().collect();
    let mut next = 0;
    while let Some(from) = reached.get(next).copied() {
        next += 1;
        for piece in group {
            if !reached.contains(piece) && meet(from, *piece) == Some(true) {
                reached.push(*piece);
            }
        }
    }
    reached.len() == group.len()
}

/// The vertices of `piece` on the plane `cut`.
fn section(piece: &StoredPiece, (origin, normal): Cut) -> Vec<V3> {
    piece
        .vertices
        .iter()
        .copied()
        .filter(|at| dot(less(*at, origin), normal).abs() <= ON_PLANE)
        .collect()
}

fn less(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn near(a: V3, b: V3) -> bool {
    let off = less(a, b);
    dot(off, off).sqrt() <= ON_PLANE
}

/// A straight sketch line that cuts, with its plane.
struct Line {
    ends: [P2; 2],
    cut: Cut,
}

/// The planes of `tools` in the stated order, each once.
fn cuts(tools: &[Value], ctx: &Context) -> Result<Vec<Cut>, String> {
    let mut found: Vec<Cut> = Vec::new();
    let mut lines: Vec<Line> = Vec::new();
    let mut drawn_on = None;
    for tool in tools {
        let cut = if tool.get("kind").and_then(Value::as_str) == Some("sketch_curve") {
            let stated = |key: &str| tool.get("value")?.get(key)?.as_str();
            let (Some(sketch), Some(curve)) = (stated("sketch"), stated("curve")) else {
                return Err("its splitting sketch line is not resolved".to_owned());
            };
            if *drawn_on.get_or_insert(sketch) != sketch {
                return Err(
                    "splitting a body by lines of several sketches is not supported yet; the final shape is kept"
                        .to_owned(),
                );
            }
            let mapped = ctx
                .sketches
                .get(sketch)
                .ok_or("its splitting sketch is not an earlier mapped sketch")?;
            let line = line(mapped, curve)?;
            // Lines that meet cut as one bent surface, which stops where they do.
            if lines
                .iter()
                .any(|other| !same_plane(other.cut, line.cut) && touch(other.ends, line.ends))
            {
                return Err(
                    "splitting a body by sketch lines that meet at an angle is not supported yet; the final shape is kept"
                        .to_owned(),
                );
            }
            let cut = line.cut;
            lines.push(line);
            cut
        } else {
            plane_tool(tool, ctx, "splitting plane")?
        };
        if !found.iter().any(|known| same_plane(*known, cut)) {
            found.push(cut);
        }
    }
    Ok(found)
}

/// The plane the straight line `curve` sweeps along its sketch's normal.
fn line(mapped: &Mapped, curve: &str) -> Result<Line, String> {
    let row = mapped
        .curve(curve)
        .ok_or("its splitting sketch line is not carried by the sketch")?;
    if row.kind != "line" || !row.pieces.is_empty() {
        return Err(
            "splitting a body by sketch curves that are not straight lines is not supported yet; the final shape is kept"
                .to_owned(),
        );
    }
    let end = |index: Option<usize>| {
        index
            .and_then(|index| mapped.points.get(index))
            .map(|(_, at)| *at)
    };
    let (start, end) = end(row.start)
        .zip(end(row.end))
        .ok_or("its splitting line is not placed")?;
    let origin = mapped.world(start);
    let along = less(mapped.world(end), origin);
    let normal = unit(cross(along, mapped.normal)).ok_or("its splitting line has no length")?;
    Ok(Line {
        ends: [start, end],
        cut: (origin, normal),
    })
}

fn same_plane((origin, normal): Cut, (at, facing): Cut) -> bool {
    dot(normal, facing).abs() >= 1.0 - PARALLEL && dot(less(at, origin), normal).abs() <= ON_PLANE
}

/// Whether two line segments of a sketch meet or cross.
fn touch(a: [P2; 2], b: [P2; 2]) -> bool {
    let turn =
        |[p, q]: [P2; 2], r: P2| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let parts = |line: [P2; 2], [p, q]: [P2; 2]| (turn(line, p) > 0.0) != (turn(line, q) > 0.0);
    let on = |[p, q]: [P2; 2], r: P2| {
        let (along, from) = ([q[0] - p[0], q[1] - p[1]], [r[0] - p[0], r[1] - p[1]]);
        let length = along[0] * along[0] + along[1] * along[1];
        let t = ((from[0] * along[0] + from[1] * along[1]) / length).clamp(0.0, 1.0);
        (from[0] - t * along[0]).hypot(from[1] - t * along[1]) <= ON_PLANE
    };
    (parts(a, b) && parts(b, a))
        || b.iter().any(|end| on(a, *end))
        || a.iter().any(|end| on(b, *end))
}

#[cfg(test)]
mod tests;
