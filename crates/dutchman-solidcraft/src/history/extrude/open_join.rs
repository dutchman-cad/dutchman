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
    let depth = |side: &str| -> Option<f64> {
        let side = definition.get("extent")?.get(side)?;
        if side.pointer("/termination/kind")?.as_str()? != "blind"
            || side
                .get("draft")
                .is_some_and(|draft| !draft.is_null() && number(Some(draft)) != Some(0.0))
        {
            return None;
        }
        number(side.pointer("/termination/length")).filter(|length| *length > 0.0)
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

/// Close a join's open profile inside the material an earlier extrude put there: its profile
/// times its depth. Also says whether a step in between can have removed some of it again; the
/// comparison with the stored body decides that.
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
    let entities_of = |sketch: &str| -> Vec<Value> {
        ctx.arena("sketch_entities")
            .iter()
            .filter(|row| row.get("sketch").and_then(Value::as_str) == Some(sketch))
            .cloned()
            .collect()
    };
    let entities = entities_of(sketch_id);
    let earlier = |row: &&Value| {
        row.get("ordinal")
            .and_then(Value::as_u64)
            .is_some_and(|n| n < ordinal)
    };
    // A step that is not in the rebuilt history left no material to close against.
    let rebuilt = |row: &Value| {
        row.get("suppressed").and_then(Value::as_bool) != Some(true)
            && row
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| ctx.feature_ids.contains_key(id))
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
        let Some(region) = history::open_region::Region::read(&entities_of(source), map) else {
            continue;
        };
        match history::open_region::enclose_join(
            &entities,
            profiles.get("open_side").and_then(Value::as_str),
            &region,
        ) {
            Ok(_) if !rebuilt(base) => {
                reason = "the earlier extrude that holds the closing edge of this open profile join was left out, so the join has nothing to close against; not supported yet".to_owned();
            }
            Ok(rows) => {
                let at = base.get("ordinal").and_then(Value::as_u64);
                let removed = ctx.arena("features").iter().filter(earlier).any(|row| {
                    row.get("ordinal").and_then(Value::as_u64) > at
                        && row.get("suppressed").and_then(Value::as_bool) != Some(true)
                        && !matches!(
                            history::operation_kind(row),
                            Some(
                                "sketch"
                                    | "datum_plane"
                                    | "datum_principal_plane"
                                    | "datum_offset_plane"
                            )
                        )
                        && !matches!(
                            history::operation(row).get("op").and_then(Value::as_str),
                            Some("new_body" | "join")
                        )
                });
                let id = ctx.id();
                let (copy, _) =
                    history::sketch::synthesized(id, "Open join region", (origin, x, y), &rows)?;
                ctx.extra.push(copy);
                return Ok((id, removed));
            }
            Err(why) if rebuilt(base) => reason = why,
            Err(_) => (),
        }
    }
    Err(reason)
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
        let frame = json!({"origin":{"x":0.0,"y":0.0,"z":0.0},"normal":{"x":0.0,"y":0.0,"z":1.0},
            "u_axis":{"x":1.0,"y":0.0,"z":0.0}});
        let corners = [[-3.0, -3.0], [3.0, -3.0], [3.0, 0.0], [-3.0, 0.0]];
        let mut entities: Vec<Value> = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .take(4)
            .enumerate()
            .map(|(i, (a, b))| line("base", i, *a, *b))
            .collect();
        let open = [
            line("profile", 0, [-1.0, 0.0], [-1.0, 4.0]),
            line("profile", 1, [-1.0, 4.0], [1.0, 4.0]),
            line("profile", 2, [1.0, 4.0], [1.0, 0.0]),
        ];
        entities.extend(open.clone());
        let mut features = vec![step(
            "base",
            0,
            json!({"profile":{"kind":"sketch","value":"base"},"op":"new_body",
                "direction":{"kind":"profile_normal"},"extent":blind(6.0)}),
        )];
        for base in &mut features {
            change(base);
        }
        features.extend_from_slice(between);
        let model = json!({"sketch_entities":entities,"features":features.clone(),"sketches":[
            {"id":"base","placement":{"kind":"resolved","frame":frame}},
            {"id":"profile","placement":{"kind":"resolved","frame":frame}}
        ]});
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
