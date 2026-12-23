//! The closed region of an open profile join, from the material of one earlier extrude.
use serde_json::Value;

use super::{dot, forward, number, start_offset, unit, v3, Context, ALONG_NORMAL};
use crate::history;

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

/// The earlier straight extrudes and cuts along the join's direction, as profiles over heights
/// in the join sketch's frame, with their ordinals. A step it cannot read exactly is left out.
fn layers(
    ordinal: u64,
    [origin, x, y, normal]: [[f64; 3]; 4],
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
    for (at, base) in steps {
        let op = history::operation(base);
        let adds = match op.get("op").and_then(Value::as_str) {
            None | Some("new_body" | "join") => true,
            Some("cut") => false,
            Some(_) => continue,
        };
        if history::operation_kind(base) != Some("extrude")
            || !in_history(base, ctx)
            || op.get("solid") == Some(&Value::Bool(false))
            || op.get("open_side").is_some()
            || super::cuts_a_region(op)
            || !matches!(history::thin::map(base, ctx), Ok(None))
        {
            continue;
        }
        let Some(source) = op
            .get("profile")
            .map(history::profile::planar)
            .filter(|profile| profile.get("kind").and_then(Value::as_str) == Some("sketch"))
            .and_then(|profile| profile.get("value"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let Some([base_origin, u, v, up]) = stored_frame(source, ctx) else {
            continue;
        };
        let turn = dot(normal, up);
        let Some((bottom, top)) = heights(op, up, !adds).filter(|_| turn.abs() >= ALONG_NORMAL)
        else {
            continue;
        };
        let offset: [f64; 3] = std::array::from_fn(|i| {
            origin.get(i).copied().unwrap_or(0.0) - base_origin.get(i).copied().unwrap_or(0.0)
        });
        let height = dot(offset, up);
        let span = if turn > 0.0 {
            (bottom - height, top - height)
        } else {
            (height - top, height - bottom)
        };
        let entities = entities_of(source, ctx);
        let Some(region) = history::open_region::Region::read(&entities, |[a, b]| {
            let point: [f64; 3] = std::array::from_fn(|i| {
                a * u.get(i).copied().unwrap_or(0.0) + b * v.get(i).copied().unwrap_or(0.0)
                    - offset.get(i).copied().unwrap_or(0.0)
            });
            [dot(point, x), dot(point, y)]
        }) else {
            continue;
        };
        curves = curves.saturating_add(entities.len());
        if curves > 1024 {
            break;
        }
        layers.push(history::open_region::Layer { region, span, adds });
        used.push(at);
    }
    (layers, used)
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

/// Close a join's open profile on the material that earlier extrudes and cuts left there, or
/// else inside one earlier extrude as it was made: its profile times its depth. Also says
/// whether another step can have removed some of it; the comparison with the stored body
/// decides that, and whether the closed join is right.
pub(super) fn region(
    feature: &Value,
    definition: &Value,
    sketch_id: &str,
    profiles: &Value,
    ctx: &mut Context,
) -> Result<(u64, bool), String> {
    const HEIGHT: f64 = 1e-6;
    let refused = "an open profile join needs an earlier extrude of fixed depth that holds its closing edge over the whole depth; not supported yet for this input";
    let ordinal = feature
        .get("ordinal")
        .and_then(Value::as_u64)
        .ok_or(refused)?;
    if profiles.get("type").and_then(Value::as_str) != Some("all") {
        return Err("an open profile join of selected curves is not supported yet".to_owned());
    }
    let frame = stored_frame(sketch_id, ctx).ok_or(refused)?;
    let [origin, x, y, normal] = frame;
    let (low, high) = swept_heights(definition, normal).ok_or(
        "an open profile join needs a straight fixed depth without draft; not supported yet",
    )?;
    if ctx.arena("features").len() > 10_000 {
        return Err(refused.to_owned());
    }
    let entities = entities_of(sketch_id, ctx);
    let side = profiles.get("open_side").and_then(Value::as_str);
    let close = |ctx: &mut Context, rows: &[Value]| -> Result<u64, String> {
        let id = ctx.id();
        let (copy, _) = history::sketch::synthesized(id, "Open join region", (origin, x, y), rows)?;
        ctx.extra.push(copy);
        Ok(id)
    };
    // The body as it stands: faces of several steps, and walls that later cuts made.
    let (layers, used) = layers(ordinal, frame, ctx);
    let first = used.first().copied();
    let mut composed = None;
    if !layers.is_empty() {
        let stock = history::open_region::Material::new(layers, (low, high));
        match history::open_region::enclose_join(&entities, side, &stock) {
            Ok(rows) => {
                let removed = first.is_some_and(|at| removes_after(at, ordinal, &used, ctx));
                return Ok((close(ctx, &rows)?, removed));
            }
            Err(why) => composed = Some(why),
        }
    }
    let earlier = |row: &&Value| {
        row.get("ordinal")
            .and_then(Value::as_u64)
            .is_some_and(|n| n < ordinal)
    };
    let mut reason = refused.to_owned();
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
        match history::open_region::enclose_join(&entities, side, &region) {
            Ok(_) if !in_history(base, ctx) => {
                reason = "the earlier extrude that holds the closing edge of this open profile join was left out, so the join has nothing to close against; not supported yet".to_owned();
            }
            Ok(rows) => {
                let removed = base
                    .get("ordinal")
                    .and_then(Value::as_u64)
                    .is_some_and(|at| removes_after(at, ordinal, &[], ctx));
                return Ok((close(ctx, &rows)?, removed));
            }
            Err(why) if in_history(base, ctx) => reason = why,
            Err(_) => (),
        }
    }
    const NOWHERE: &str = "no closing edge inside";
    Err(match composed {
        // Every extrude alone fails the same way, so say what they fail to do together.
        Some(why)
            if why.contains(NOWHERE)
                && (reason == refused || used.len() > 1 && reason.contains(NOWHERE)) =>
        {
            "an open profile join has no closing edge on the material that earlier extrudes and cuts of fixed depth leave over the whole depth; not supported yet".to_owned()
        }
        Some(why) if reason == refused => why,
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
        for (output, row) in features.iter().enumerate() {
            if row["left_out"] != true {
                let id = row["id"].as_str().unwrap().to_owned();
                ctx.feature_ids.insert(id, output as u64 + 50);
            }
        }
        let definition = json!({"profile":{"kind":"sketch","value":"profile"},"op":"join",
            "open_side":"right","solid":true,"start":{"kind":"profile_plane"},
            "direction":{"kind":"profile_normal"},"extent":blind(length)});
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
