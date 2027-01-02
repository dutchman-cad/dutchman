//! Onshape part splits: by a plane or by the curves of a surface extrude's sketch, keeping
//! every piece or the pieces on one side.
//!
//! SolidCraft always keeps both pieces. The body's name stays with the piece on the side its
//! plane's normal points to; a sketch splits with its curves swept along the sketch's normal,
//! and the name stays on the side of first curve's direction × sketch normal. A piece the
//! source discards, and a surface it uses up, is removed right after the split.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::modify::{body_names, feature, plane, side};
use super::sketch::{cross, dot, unit, v3, Mapped};
use super::{name, Context};
use crate::VersionGate;

type V3 = [f64; 3];

/// Distance (mm) within which two curve ends meet and a point counts as on the cut.
const NEAR: f64 = 1e-6;
/// The most curves a sketch tool may have.
const MAX_CURVES: usize = 1000;

/// The flat cut the pieces are told apart by: a point on it, and the direction to the side
/// where the body's name stays.
type Cut = (V3, V3);

pub(super) fn map(source: &Value, definition: &Value, ctx: &mut Context) -> Result<Value, String> {
    if !VersionGate::PartSplit.supported(ctx.target_version) {
        return Err(
            "splitting a part needs SolidCraft 0.69.0 or newer; choose a newer target to keep this feature editable".to_owned(),
        );
    }
    let targets = body_names(
        source,
        definition.get("targets").unwrap_or(&Value::Null),
        ctx,
    )?;
    let [target] = targets.as_slice() else {
        return Err("splitting several bodies at once is not supported yet".to_owned());
    };
    let kept = match definition.get("kept") {
        None => None,
        Some(toward) => Some(
            v3(Some(toward))
                .and_then(unit)
                .ok_or("which side it keeps is not resolved")?,
        ),
    };
    let used_up = match definition.get("consumed") {
        None => Vec::new(),
        Some(sheet) => body_names(source, sheet, ctx)?,
    };
    if used_up.contains(target) {
        return Err("its splitting tool is the body it splits".to_owned());
    }
    let tool = definition.get("tool").unwrap_or(&Value::Null);
    let value = tool.get("value").unwrap_or(&Value::Null);
    let (mut fields, cut) = match tool.get("kind").and_then(Value::as_str) {
        Some("plane") => {
            let frame = value
                .get("plane")
                .and_then(Value::as_str)
                .and_then(|id| ctx.planes.get(id))
                .map(super::datum::value)
                .ok_or("its splitting plane is not an earlier resolved datum plane")?;
            by_plane(&frame, kept)?
        }
        Some("frame") => by_plane(value, kept)?,
        Some("sketch") => by_sketch(value, ctx)?,
        _ => return Err("its splitting tool is not resolved".to_owned()),
    };
    // Whether the pieces that stay are on the side where the body's name does.
    let named_side =
        match (kept, cut) {
            (None, _) => None,
            (Some(toward), Some((_, normal))) => {
                let along = dot(toward, normal);
                if along.abs() < 0.5 {
                    return Err("which side it keeps does not match its splitting tool".to_owned());
                }
                Some(along > 0.0)
            }
            (Some(_), None) => return Err(
                "keeping one side of a split along several curves or an arc is not supported yet"
                    .to_owned(),
            ),
        };
    let pieces = pieces(source, definition, target, cut, ctx);
    if let Some(wanted) = named_side {
        let sides = || pieces.iter().map(|piece| piece.side);
        if sides().any(|side| side == Some(!wanted)) && !sides().any(|side| side == Some(wanted)) {
            return Err(
                "the stored result is on the other side than the one its split keeps, so which side to keep is not certain"
                    .to_owned(),
            );
        }
    }
    let piece = piece_name(target, &pieces, ctx);
    ctx.named_bodies.retain(|(_, name)| name != target);
    ctx.generated_bodies.retain(|(_, name)| name != target);
    for (on_named_side, body) in [(true, target), (false, &piece)] {
        if named_side.is_some_and(|wanted| wanted != on_named_side) {
            continue;
        }
        bind(source, body, on_named_side, &pieces, ctx);
    }
    if let Some(fields) = fields.as_object_mut() {
        fields.insert("body".to_owned(), json!(target));
        fields.insert("body_names".to_owned(), json!([piece]));
    }
    let split = feature(source, ctx, "split", fields);
    let mut removed = used_up;
    match named_side {
        Some(true) => removed.push(piece),
        Some(false) => removed.push(target.clone()),
        None => {}
    }
    if removed.is_empty() {
        return Ok(split);
    }
    ctx.named_bodies.retain(|(_, name)| !removed.contains(name));
    ctx.generated_bodies
        .retain(|(_, name)| !removed.contains(name));
    let label = format!("{} remove", name(source).unwrap_or("Split"));
    let mut remove = feature(source, ctx, "remove", json!({"bodies": removed}));
    if let Some(fields) = remove.as_object_mut() {
        fields.insert("name".to_owned(), json!(label));
    }
    ctx.extra.push(split);
    Ok(remove)
}

/// The split by a plane, faced so that the body's name stays on the kept side.
fn by_plane(frame: &Value, kept: Option<V3>) -> Result<(Value, Option<Cut>), String> {
    const UNPLACED: &str = "its splitting plane is not placed";
    let origin = v3(frame.get("origin")).ok_or(UNPLACED)?;
    let mut normal = v3(frame.get("normal")).and_then(unit).ok_or(UNPLACED)?;
    if kept.is_some_and(|toward| dot(toward, normal) < 0.0) {
        normal = normal.map(|n| -n);
    }
    Ok((
        json!({"plane": plane(origin, normal)?}),
        Some((origin, normal)),
    ))
}

/// The split by sketch curves swept along the sketch's normal. The curves must join into one
/// open chain, so that they part the body in two.
fn by_sketch(value: &Value, ctx: &Context) -> Result<(Value, Option<Cut>), String> {
    let extend = value
        .get("extend")
        .and_then(Value::as_bool)
        .ok_or("whether its splitting surface extends is not resolved")?;
    let sketch = value
        .get("sketch")
        .and_then(Value::as_str)
        .ok_or("the sketch of its splitting surface is not resolved")?;
    let mapped = ctx
        .sketches
        .get(sketch)
        .ok_or("the sketch of its splitting surface is not an earlier mapped sketch")?;
    let picked: Vec<&str> = match value.get("curves") {
        Some(curves) => curves
            .as_array()
            .and_then(|curves| curves.iter().map(Value::as_str).collect())
            .ok_or("the curves of its splitting surface are not resolved")?,
        None => ctx
            .arena("sketch_entities")
            .iter()
            .filter(|entity| {
                entity.get("sketch").and_then(Value::as_str) == Some(sketch)
                    && entity.get("construction").and_then(Value::as_bool) != Some(true)
                    && entity.pointer("/geometry/kind").and_then(Value::as_str) != Some("point")
            })
            .filter_map(|entity| entity.get("id").and_then(Value::as_str))
            .collect(),
    };
    if picked.is_empty() {
        return Err("the sketch of its splitting surface has no curves".to_owned());
    }
    if picked.len() > MAX_CURVES {
        return Err(format!(
            "splitting by more than {MAX_CURVES} curves is not supported yet"
        ));
    }
    let mut ids = Vec::new();
    let mut ends = Vec::new();
    for entity in &picked {
        let curve = mapped
            .curve(entity)
            .ok_or("its splitting surface uses a curve the sketch does not carry")?;
        if !matches!(curve.kind, "line" | "arc") || !curve.pieces.is_empty() {
            return Err(
                "splitting by curves other than lines and arcs is not supported yet".to_owned(),
            );
        }
        let at = |index: Option<usize>| {
            index
                .and_then(|index| mapped.points.get(index))
                .map(|(_, at)| *at)
        };
        let (Some(start), Some(end)) = (at(curve.start), at(curve.end)) else {
            return Err("its splitting surface has a curve whose ends are not placed".to_owned());
        };
        ids.push(curve.id.clone());
        ends.push([(start, curve.kind == "line"), (end, curve.kind == "line")]);
    }
    one_open_chain(&ends, extend)?;
    let (line, rest) = ids.split_first().ok_or("its splitting tool has no curve")?;
    let mut fields = json!({
        "sketch": mapped.feature,
        "line": line,
        "plane": {"type": "custom", "plane": {
            "origin": mapped.origin, "x_dir": mapped.x_dir, "y_dir": mapped.y_dir,
        }},
        "whole_curves": true,
    });
    if let Some(fields) = fields.as_object_mut() {
        if !rest.is_empty() {
            fields.insert("curves".to_owned(), json!(rest));
        }
        if !extend {
            fields.insert("extend".to_owned(), json!(false));
        }
    }
    Ok((fields, flat_cut(mapped, &ends)))
}

/// Refuses curves that do not join, by their ends, into one open chain without branches.
fn one_open_chain(ends: &[[([f64; 2], bool); 2]], extend: bool) -> Result<(), String> {
    const OPEN: &str =
        "splitting by curves that do not join into one open line is not supported yet";
    let meets = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) <= NEAR;
    let mut open = 0_usize;
    for (point, line) in ends.iter().flatten() {
        let meeting = ends
            .iter()
            .flatten()
            .filter(|(other, _)| meets(*other, *point))
            .count();
        match meeting {
            1 if extend && !*line => {
                return Err(
                    "extending a splitting surface past an arc is not supported yet".to_owned(),
                )
            }
            1 => open += 1,
            2 => {}
            _ => return Err(OPEN.to_owned()),
        }
    }
    if open != 2 {
        return Err(OPEN.to_owned());
    }
    // Two open ends also fit a chain beside a separate closed loop: walk from the first curve.
    let mut reached = BTreeSet::from([0_usize]);
    let mut queue = vec![0_usize];
    while let Some(index) = queue.pop() {
        let Some(own) = ends.get(index) else { continue };
        for (other, theirs) in ends.iter().enumerate() {
            if own
                .iter()
                .any(|(a, _)| theirs.iter().any(|(b, _)| meets(*a, *b)))
                && reached.insert(other)
            {
                queue.push(other);
            }
        }
    }
    if reached.len() != ends.len() {
        return Err(OPEN.to_owned());
    }
    Ok(())
}

/// The flat cut of a single line swept along its sketch's normal.
fn flat_cut(mapped: &Mapped, ends: &[[([f64; 2], bool); 2]]) -> Option<Cut> {
    let [[(start, true), (end, true)]] = ends else {
        return None;
    };
    let (start, end) = (mapped.world(*start), mapped.world(*end));
    let along = unit([end[0] - start[0], end[1] - start[1], end[2] - start[2]])?;
    Some((start, unit(cross(along, mapped.normal))?))
}

/// A body the source has after the split that is part of the split one.
struct Piece {
    id: String,
    /// Whether it is on the side where the body's name stays; `None` when not known.
    side: Option<bool>,
    /// Whether the finished design still has it under this id.
    last: bool,
}

/// The pieces the source stores: right after the split, and at the end of the design when no
/// later step moves bodies.
fn pieces(
    source: &Value,
    definition: &Value,
    target: &str,
    cut: Option<Cut>,
    ctx: &Context,
) -> Vec<Piece> {
    let own = source.get("id").and_then(Value::as_str).unwrap_or_default();
    let mut pieces: Vec<Piece> = Vec::new();
    let before = ctx
        .arena("feature_input_topologies")
        .iter()
        .find(|row| row.get("input_of").and_then(Value::as_str) == Some(own))
        .and_then(|row| row.get("bodies"))
        .and_then(Value::as_array);
    let after = ctx.states().and_then(|states| states.bodies_after(own));
    if let (Some(before), Some(after)) = (before, &after) {
        let split = split_body(definition).map(|(_, body)| body);
        for id in after
            .get("bodies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|id| id.as_str() == split || !before.contains(id))
            .filter_map(Value::as_str)
        {
            pieces.push(Piece {
                id: id.to_owned(),
                side: cut.and_then(|cut| stored_side(after, id, cut)),
                last: false,
            });
        }
    }
    let moved = ctx.arena("features").iter().any(|row| {
        super::operation_kind(row) == Some("move_body")
            && super::move_body::goes_on_as(super::operation(row)).is_none()
            && row.get("ordinal").and_then(Value::as_u64)
                > source.get("ordinal").and_then(Value::as_u64)
    });
    if moved {
        return pieces;
    }
    let ends: BTreeSet<&str> = source
        .get("outputs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .chain(
            ctx.named_bodies
                .iter()
                .filter(|(_, name)| name == target)
                .map(|(id, _)| id.as_str()),
        )
        .collect();
    for id in ends {
        if ctx.row("bodies", id).is_none() {
            continue;
        }
        let known = cut.and_then(|(origin, normal)| side(ctx, id, origin, normal));
        pieces.push(Piece {
            id: id.to_owned(),
            side: known,
            last: true,
        });
    }
    pieces
}

/// The step that made the split body, and the body's id in it.
fn split_body(definition: &Value) -> Option<(&str, &str)> {
    let body = definition.pointer("/targets/value/bodies/0")?;
    Some((
        body.get("feature")?.as_str()?,
        body.get("local_id")?.as_str()?,
    ))
}

/// Which side of the cut a body of a stored state is on, by its edges.
fn stored_side(state: &Value, body: &str, (origin, normal): Cut) -> Option<bool> {
    let rows = |key: &str| state.get(key).and_then(Value::as_array);
    let faces: BTreeSet<&str> = rows("face_owners")?
        .iter()
        .filter(|row| row.get("body").and_then(Value::as_str) == Some(body))
        .filter_map(|row| row.get("face").and_then(Value::as_str))
        .collect();
    let (mut toward, mut away) = (false, false);
    for edge in rows("edge_geometry")? {
        let own = edge
            .get("faces")
            .and_then(Value::as_array)
            .is_some_and(|beside| {
                beside
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|face| faces.contains(face))
            });
        if !own {
            continue;
        }
        for at in ["start", "interior", "end"] {
            let p = v3(edge.get(at))?;
            let distance = dot(
                [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]],
                normal,
            );
            toward |= distance > NEAR;
            away |= distance < -NEAR;
        }
    }
    (toward != away).then_some(toward)
}

/// The name of the piece that loses the body's name: its own at the end of the design, or one
/// made from the body's.
fn piece_name(target: &str, pieces: &[Piece], ctx: &Context) -> String {
    let base = pieces
        .iter()
        .find(|piece| piece.last && piece.side == Some(false))
        .and_then(|piece| ctx.row("bodies", &piece.id))
        .and_then(|row| row.get("name"))
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty() && *name != target)
        .map_or_else(|| format!("{target} (split)"), str::to_owned);
    let mut piece = base.clone();
    let mut n = 2;
    while ctx.body_name_taken(&piece) {
        piece = format!("{base} ({n})");
        n += 1;
    }
    piece
}

/// Lets later steps find the piece called `body`. A side the source has several pieces on, or
/// none it can be matched to, stays unnamed: a later step selecting one is refused rather
/// than given the wrong piece.
fn bind(source: &Value, body: &str, on_named_side: bool, pieces: &[Piece], ctx: &mut Context) {
    let own = source.get("id").and_then(Value::as_str).unwrap_or_default();
    let mut found = false;
    for last in [false, true] {
        let mut there = pieces
            .iter()
            .filter(|piece| piece.last == last && piece.side == Some(on_named_side));
        let (Some(piece), None) = (there.next(), there.next()) else {
            continue;
        };
        found = true;
        if last {
            ctx.named_bodies.push((piece.id.clone(), body.to_owned()));
        } else {
            for producer in producers(own, &piece.id, ctx) {
                ctx.generated_bodies
                    .push(((producer, piece.id.clone()), body.to_owned()));
            }
        }
    }
    if !found {
        ctx.unnamed_bodies = true;
    }
}

/// The steps a later selection can name this body by: the split, and any step that stores the
/// same body as its result.
fn producers(own: &str, body: &str, ctx: &Context) -> BTreeSet<String> {
    ctx.arena("feature_result_topologies")
        .iter()
        .filter(|row| {
            row.get("members")
                .and_then(Value::as_array)
                .is_some_and(|members| {
                    members
                        .iter()
                        .any(|member| member.get("id").and_then(Value::as_str) == Some(body))
                })
        })
        .filter_map(|row| row.get("output_of").and_then(Value::as_str))
        .chain([own])
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests;
