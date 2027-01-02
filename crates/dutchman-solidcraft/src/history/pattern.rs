//! Patterns of features or named bodies, as SolidCraft patterns.
//!
//! A linear pattern (in one or two directions) maps to a rectangular one. A circular pattern
//! uses the same total span and instance count: partial spans include both ends, while a
//! full turn spaces the instances around the circle without repeating the original.
//!
//! SolidCraft has no layout for picked points, so a point pattern becomes one two-instance
//! pattern per point. Each runs along a construction line of the points' own sketch, from the
//! seed's reference to the point, as far as a driven dimension measures the line, so moving a
//! point in the sketch moves its instance.

use std::f64::consts::TAU;

use serde_json::{json, Value};

use super::sketch::{cross, dot, number, unit, v3, Shape, V3};
use super::{name, Context};

/// How far from a full turn (radians) a circular pattern may be and still be one.
const FULL_TURN: f64 = 1e-9;

/// Bound the work a pattern asks SolidCraft to replay.
const MAX_INSTANCES: u64 = 10_000;
/// Bound feature/body seed lists, including blends expanded after replay.
pub(super) const MAX_SEEDS: usize = 10_000;
/// The most picked points a pattern may have: each one becomes a timeline feature.
const MAX_POINTS: usize = 256;
/// How far apart (mm) two places may be and still be one.
const SAME_PLACE: f64 = 1e-6;

/// A one-slot rectangular pattern makes no copies, regardless of compute mode.
pub(super) fn adjust_is_identity(definition: &Value) -> bool {
    definition.get("pattern").is_some_and(|pattern| {
        pattern.get("kind").and_then(Value::as_str) == Some("linear")
            && pattern.get("count").and_then(Value::as_u64) == Some(1)
            && pattern
                .get("second")
                .filter(|v| !v.is_null())
                .is_none_or(|second| second.get("count").and_then(Value::as_u64) == Some(1))
    })
}

/// A pattern written as an Import of its stored result ([`super::base::adjusted_pattern`]).
#[derive(Clone, Debug)]
pub(super) struct StoredPattern {
    /// The id of the Import.
    pub(super) import: u64,
    /// The bodies it replaced, each by its id in the source and the name it had until then.
    pub(super) replaced: Vec<(String, String)>,
}

/// Most patterns of patterns that [`repeats_a_stored_result`] follows.
const MAX_NESTED: usize = 32;

/// Whether the pattern `definition` repeats a step SolidCraft can't repeat: a pattern written as
/// its stored result ([`StoredPattern`]), a step all of whose bodies such a result replaced, or a
/// pattern of one of them. Other imported steps are left to [`map`], as before. SolidCraft copies a step on
/// the bodies that are still there, so one of them is enough for it. `preceding` holds the
/// features written before the pattern.
pub(super) fn repeats_a_stored_result(
    definition: &Value,
    ctx: &Context,
    preceding: &[Value],
) -> bool {
    let seeds = definition.get("seeds").and_then(Value::as_array);
    let mut ids = seeds.into_iter().flatten().filter_map(|seed| {
        let feature = seed.get("kind").and_then(Value::as_str) == Some("feature");
        feature.then(|| seed.get("value")?.as_str()).flatten()
    });
    ids.any(|id| match ctx.pattern_features.get(id) {
        Some(group) => group
            .iter()
            .any(|name| not_repeatable(name, ctx, preceding, MAX_NESTED)),
        None => ctx
            .feature_names
            .get(id)
            .is_some_and(|name| not_repeatable(name, ctx, preceding, MAX_NESTED)),
    })
}

/// Whether SolidCraft can't repeat the written feature `name`, as [`repeats_a_stored_result`]
/// says, following `nested` patterns at most.
fn not_repeatable(name: &str, ctx: &Context, preceding: &[Value], nested: usize) -> bool {
    let mut rows = preceding.iter();
    let Some(at) = rows.position(|row| row.get("name").and_then(Value::as_str) == Some(name))
    else {
        return false;
    };
    let Some((row, before)) = preceding.get(..=at).and_then(<[Value]>::split_last) else {
        return false;
    };
    let id = row.get("id").and_then(Value::as_u64);
    if ctx
        .stored_patterns
        .iter()
        .any(|stored| Some(stored.import) == id)
    {
        return true;
    }
    let listed = |key: &str| row.get(key).and_then(Value::as_array).into_iter().flatten();
    let bodies: Vec<&str> = ["targets", "participants", "bodies"]
        .into_iter()
        .flat_map(listed)
        .chain(row.get("body"))
        .filter_map(Value::as_str)
        .collect();
    if !bodies.is_empty() && bodies.iter().all(|body| was_replaced(body, id, ctx)) {
        return true;
    }
    nested.checked_sub(1).is_some_and(|nested| {
        listed("features")
            .filter_map(Value::as_str)
            .any(|name| not_repeatable(name, ctx, before, nested))
    })
}

/// Whether a stored result replaced the body `name` after the written feature with the id `row`
/// used it, and that same body does not have the name now. A name alone is no proof: another body
/// can have taken it.
fn was_replaced(name: &str, row: Option<u64>, ctx: &Context) -> bool {
    let lives = |id: &str| {
        let named = ctx.named_bodies.iter();
        let made = ctx.generated_bodies.iter();
        named
            .map(|(known, name)| (known, name))
            .chain(made.map(|((_, local), name)| (local, name)))
            .any(|(known, live)| known == id && live == name)
    };
    ctx.stored_patterns
        .iter()
        .filter(|stored| row.is_none_or(|row| row < stored.import))
        .flat_map(|stored| &stored.replaced)
        .any(|(id, gone)| gone == name && !lives(id))
}

/// Maps a pattern feature whose operation is `definition`.
pub(crate) fn map(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    preceding: &mut Vec<Value>,
) -> Result<Value, String> {
    let unresolved =
        definition.pointer("/pattern/kind").and_then(Value::as_str) == Some("unresolved");
    let seeds = definition
        .get("seeds")
        .and_then(Value::as_array)
        .filter(|seeds| !seeds.is_empty())
        .ok_or(if unresolved {
            "cadmpeg does not decode what it repeats or how yet"
        } else {
            "it patterns nothing: cadmpeg supplied no seed features or bodies; resolving the pattern operands is not supported yet"
        })?;
    if seeds.len() > MAX_SEEDS {
        return Err("patterns with more than 10000 seeds are not supported yet".to_owned());
    }
    let mut features = Vec::with_capacity(seeds.len());
    let mut bodies = Vec::new();
    for seed in seeds {
        match seed.get("kind").and_then(Value::as_str) {
            Some("feature") => {
                let id = seed
                    .get("value")
                    .and_then(Value::as_str)
                    .ok_or("its seed is malformed")?;
                let name = ctx
                    .feature_names
                    .get(id)
                    .ok_or("it patterns a feature that did not map")?;
                if ctx.hollow_coils.contains(id) {
                    return Err("patterns of a coil of hollow section are not supported yet: SolidCraft builds it from two features, and copies of the second one would not cut the copies of the first".to_owned());
                }
                if let Some(group) = ctx.pattern_features.get(id) {
                    if splits_a_new_body(group, preceding) {
                        return Err("patterns of a two-sided extrude that makes a new body, or of a new body from several sketches or overlapping regions, are not supported yet: the later sweeps would join the original body".to_owned());
                    }
                    features.extend(group.iter().cloned());
                } else {
                    features.push(name.clone());
                }
                if features.len() > MAX_SEEDS {
                    return Err("patterns with more than 10000 seeds are not supported yet".to_owned());
                }
            }
            Some("bodies") => {
                bodies.extend(body_seeds(feature, seed.get("value"), ctx)?);
                if bodies.len() > MAX_SEEDS {
                    return Err("patterns with more than 10000 body seeds are not supported yet".to_owned());
                }
            }
            Some("faces") => {
                return Err("patterns of faces are not supported yet: SolidCraft patterns repeat whole features or bodies".to_owned())
            }
            Some("occurrences") => {
                return Err("patterns of occurrences are not supported yet: occurrence selections do not identify SolidCraft component definitions".to_owned())
            }
            Some(other)
                if seed.pointer("/value/kind").and_then(Value::as_str) == Some("native") =>
            {
                return Err(format!(
                    "patterns of {other} are not mapped yet: cadmpeg does not resolve which"
                ))
            }
            Some(other) => return Err(format!("patterns of {other} are not mapped yet")),
            None => return Err("its seed is malformed".to_owned()),
        }
    }
    if !features.is_empty() && !bodies.is_empty() {
        return Err("patterns mixing feature and body seeds are not supported yet: SolidCraft requires one seed kind".to_owned());
    }
    // A repeated draft finds its faces by points on the seed's faces; the copies' faces are
    // only there when SolidCraft repeats their making features first, which is not proven yet.
    if preceding.iter().any(|mapped| {
        mapped.get("type").and_then(Value::as_str) == Some("draft")
            && mapped
                .get("name")
                .and_then(Value::as_str)
                .is_some_and(|name| features.iter().any(|seed| seed == name))
    }) {
        return Err("patterns and mirrors of a draft are not supported yet".to_owned());
    }
    // SolidCraft names the copies of a body pattern, or of a feature that makes a new body,
    // itself; the history does not know them.
    let copies_bodies = !bodies.is_empty()
        || preceding.iter().any(|mapped| {
            mapped.get("operation").and_then(Value::as_str) == Some("new_body")
                && mapped
                    .get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| features.iter().any(|seed| seed == name))
        });
    let unnamed_before = ctx.unnamed_bodies;
    if copies_bodies {
        ctx.unnamed_bodies = true;
    }
    // Older SolidCraft cannot use a pattern or mirror feature as a feature seed.
    if preceding.iter().any(|mapped| {
        matches!(
            mapped.get("type").and_then(Value::as_str),
            Some("pattern" | "mirror")
        ) && mapped
            .get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| features.iter().any(|seed| seed == name))
    }) {
        require_chain_version(ctx)?;
    }
    let pattern = definition.get("pattern");
    if pattern.and_then(|p| p.get("kind")).and_then(Value::as_str) == Some("composite")
        && pattern
            .and_then(|p| p.get("stages"))
            .and_then(Value::as_array)
            .is_some_and(|stages| {
                stages.iter().any(|stage| {
                    stage.pointer("/pattern/kind").and_then(Value::as_str) == Some("mirror")
                })
            })
    {
        if !bodies.is_empty() {
            return Err("composite mirror patterns of bodies are not supported yet: intermediate copies have no mapped body names".to_owned());
        }
        return chain(feature, pattern, features, ctx, preceding);
    }
    if pattern.and_then(|p| p.get("kind")).and_then(Value::as_str) == Some("mirror") {
        if !bodies.is_empty() {
            return Err("mirrors of bodies are not mapped yet".to_owned());
        }
        let plane = mirror_plane(pattern)?;
        let id = ctx.id();
        ctx.builds = true;
        return Ok(json!({
            "id": id,
            "name": name(feature).map(str::to_owned).unwrap_or_else(|| format!("Mirror{id}")),
            "type": "mirror",
            "suppressed": false,
            "features": features,
            "plane": plane,
        }));
    }
    if let Some(pattern) =
        pattern.filter(|p| p.get("kind").and_then(Value::as_str) == Some("points"))
    {
        return at_points(feature, pattern, &features, &bodies, ctx, preceding);
    }
    let layout = mapped_layout(pattern, ctx)?;
    if layout.get("skip").is_some()
        && !crate::VersionGate::SkippedInstances.supported(ctx.target_version)
    {
        return Err(format!(
            "patterns that skip instances need SolidCraft 0.69 or newer (target {})",
            ctx.target_version.minor()
        ));
    }
    // A replay has to show that the right copies are missing.
    if repeated_endpoint(pattern) || layout.get("skip").is_some() {
        ctx.pattern_replay_required = true;
    }
    let id = ctx.id();
    ctx.builds = true;
    let mut out = json!({
        "id": id,
        "name": name(feature).map(str::to_owned).unwrap_or_else(|| format!("Pattern{id}")),
        "type": "pattern",
        "suppressed": false,
        "features": features,
        "pattern": layout,
    });
    if !bodies.is_empty() {
        if let Some(fields) = out.as_object_mut() {
            fields.insert("bodies".to_owned(), json!(bodies));
        }
    }
    if copies_bodies {
        if let Some(names) = known_names(feature, &out, preceding, unnamed_before, ctx) {
            let names = placed_names(&out, &names);
            if let Some(fields) = out.as_object_mut() {
                fields.insert("body_names".to_owned(), json!(names));
            }
            ctx.unnamed_bodies = unnamed_before;
        }
    }
    Ok(out)
}

/// Names for the copies of bodies the pattern `made` makes after the features `before`, when a
/// later step picks its only copy, or a later Combine takes all of them together and so needs no
/// order. `None` leaves the copies unnamed. `unnamed` is whether a body made before them has no
/// name.
fn known_names(
    feature: &Value,
    made: &Value,
    before: &[Value],
    unnamed: bool,
    ctx: &mut Context,
) -> Option<Vec<String>> {
    if ctx.target_version < crate::SolidCraftVersion::V0_69_0 {
        return None;
    }
    let step = feature.get("id").and_then(Value::as_str)?;
    let ids = ctx.states()?.proven_new_bodies(step)?;
    if copies(made, before) != Some(ids.len()) {
        return None;
    }
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    if let [only] = ids.as_slice() {
        return super::made_together::name_sole(feature, only, unnamed, ctx).map(|name| vec![name]);
    }
    super::body_groups::form(feature, &ids, unnamed, ctx)
}

/// Whether the source pattern `definition` repeats bodies, or one step, in rows or on a circle,
/// the patterns whose copies can be told apart. [`copies`] says whether the step made a body.
pub(super) fn repeats_bodies(definition: &Value) -> bool {
    let kind = |value: &Value| value.get("kind").and_then(Value::as_str).map(str::to_owned);
    let layout = definition.get("pattern").and_then(kind);
    matches!(layout.as_deref(), Some("linear" | "circular"))
        && definition
            .get("seeds")
            .and_then(Value::as_array)
            .is_some_and(|seeds| {
                !seeds.is_empty()
                    && seeds
                        .iter()
                        .all(|seed| kind(seed).as_deref() == Some("bodies"))
                    || matches!(seeds.as_slice(),
                        [seed] if kind(seed).as_deref() == Some("feature"))
            })
}

/// Whether the source pattern `definition` repeats one step that did not make exactly one new body,
/// whose copies can't be told apart on any target.
pub(super) fn repeats_other_step(definition: &Value, ctx: &Context) -> bool {
    let seeds = definition.get("seeds").and_then(Value::as_array);
    let Some([seed]) = seeds.map(Vec::as_slice) else {
        return false;
    };
    seed.get("kind").and_then(Value::as_str) == Some("feature")
        && seed
            .get("value")
            .and_then(Value::as_str)
            .and_then(|step| ctx.states()?.proven_new_bodies(step))
            .is_none_or(|made| made.len() != 1)
}

/// How many bodies the written pattern `made` adds after the features `before`, when it repeats
/// bodies, or one step that made one new body, on a grid or a circle.
pub(super) fn copies(made: &Value, before: &[Value]) -> Option<usize> {
    let places = name_places(made).or_else(|| step_places(made, before))?;
    Some(places.iter().filter(|copied| **copied).count())
}

/// The places of the pattern `made` when all it repeats is one feature of `before` that made one
/// new body. SolidCraft names those copies in the order of their places too. A pattern that
/// leaves places out is not read: no replay has shown how its names count them.
fn step_places(made: &Value, before: &[Value]) -> Option<Vec<bool>> {
    let [seed] = made.get("features")?.as_array()?.as_slice() else {
        return None;
    };
    let layout = made.get("pattern")?;
    let bodies = made.get("bodies").and_then(Value::as_array);
    if layout.get("skip").is_some() || bodies.is_some_and(|bodies| !bodies.is_empty()) {
        return None;
    }
    let row = before
        .iter()
        .rev()
        .find(|row| row.get("name") == Some(seed))?;
    let names = row.get("body_names").and_then(Value::as_array)?;
    if row.get("operation").and_then(Value::as_str) != Some("new_body") || names.len() != 1 {
        return None;
    }
    name_places(&json!({"type": made.get("type"), "bodies": names, "pattern": layout}))
}

/// The names of the bodies the written feature `made` adds, in the order it makes them, as its
/// `body_names` state them: SolidCraft gives a place that a pattern of bodies skips an entry too,
/// which stays blank. A name past it would otherwise go to the copy before.
pub(super) fn placed_names(made: &Value, names: &[String]) -> Vec<String> {
    let count = |places: &Vec<bool>| places.iter().filter(|copied| **copied).count();
    let Some(places) = name_places(made).filter(|places| count(places) == names.len()) else {
        return names.to_vec();
    };
    let mut names = names.iter().cloned();
    let mut next = |copied: bool| if copied { names.next() } else { None };
    places
        .into_iter()
        .map(|copied| next(copied).unwrap_or_default())
        .collect()
}

/// For each entry SolidCraft reads in the `body_names` of the pattern of bodies `made`, whether
/// there is a copy: source by source, the places after the original in their order.
fn name_places(made: &Value) -> Option<Vec<bool>> {
    let length = |key: &str| made.get(key).and_then(Value::as_array).map_or(0, Vec::len);
    let bodies = length("bodies");
    if made.get("type").and_then(Value::as_str) != Some("pattern")
        || bodies == 0
        || length("features") != 0
    {
        return None;
    }
    let layout = made.get("pattern")?;
    let count = |key: &str| layout.get(key)?.as_str()?.parse::<usize>().ok();
    let kind = layout.get("type").and_then(Value::as_str)?;
    // The places in the first direction, or round the circle, and in the second one.
    let (along, across) = match kind {
        "rectangular" if layout.get("dir2").is_some() => (count("count1")?, count("count2")?),
        "rectangular" => (count("count1")?, 1),
        "circular" => (count("count")?, 1),
        _ => return None,
    };
    let copies = along.checked_mul(across)?.checked_sub(1)?;
    if copies.checked_mul(bodies)? > MAX_SEEDS {
        return None;
    }
    let mut copied = vec![true; copies];
    for place in layout
        .get("skip")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        // A skipped place, as `layout` writes it: its number of steps from the original in each
        // direction. SolidCraft goes through the second direction first.
        let [Value::Array(steps)] = place.as_array()?.as_slice() else {
            return None;
        };
        let steps: Option<Vec<usize>> = steps
            .iter()
            .map(|step| usize::try_from(step.as_u64()?).ok())
            .collect();
        let [0, first, second] = *steps?.as_slice() else {
            return None;
        };
        if first >= along || second >= across {
            return None;
        }
        let at = first.checked_mul(across)?.checked_add(second)?;
        *copied.get_mut(at.checked_sub(1)?)? = false;
    }
    Some(copied.repeat(bodies))
}

/// Whether `group` holds the sweeps of one source feature whose first makes a new body: the two
/// halves of a split extrude, or one extrude or revolve for each of several sketches.
fn splits_a_new_body(group: &[String], preceding: &[Value]) -> bool {
    let row = |name: Option<&String>| {
        preceding
            .iter()
            .find(|row| row.get("name").and_then(Value::as_str) == name.map(String::as_str))
    };
    let field = |row: Option<&Value>, key: &str, value: &str| {
        row.and_then(|row| row.get(key)).and_then(Value::as_str) == Some(value)
    };
    field(row(group.first()), "operation", "new_body")
        && ["extrude", "revolve"]
            .iter()
            .any(|kind| field(row(group.last()), "type", kind))
}

/// Each stage adds copies of the whole instance set produced so far. A pattern feature
/// selects only its added copies, so the next stage also needs the original seed names.
fn chain(
    feature: &Value,
    pattern: Option<&Value>,
    mut features: Vec<String>,
    ctx: &mut Context,
    preceding: &mut Vec<Value>,
) -> Result<Value, String> {
    let stages = pattern
        .and_then(|pattern| pattern.get("stages"))
        .and_then(Value::as_array)
        .ok_or("its pattern stages are malformed")?;
    if stages.is_empty() {
        return Err("its pattern stages are empty".to_owned());
    }
    if stages.len() > 32 {
        return Err("composite patterns with more than 32 stages are not supported yet".to_owned());
    }
    if stages.len() > 1 {
        require_chain_version(ctx)?;
    }
    let mut mapped = Vec::with_capacity(stages.len());
    let mut instances = 1_u64;
    for (index, stage) in stages.iter().enumerate() {
        let pattern = stage.get("pattern");
        let id = ctx.id();
        let base = name(feature).unwrap_or("Pattern");
        let (mut out, count) =
            if pattern.and_then(|p| p.get("kind")).and_then(Value::as_str) == Some("mirror") {
                (
                    json!({"id": id, "type": "mirror", "suppressed": false,
                "features": features, "plane": mirror_plane(pattern)?}),
                    2,
                )
            } else {
                let layout = mapped_layout(pattern, ctx)?;
                let count = |field: &str| {
                    layout
                        .get(field)
                        .and_then(Value::as_str)
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(1)
                };
                let count = count("count")
                    .saturating_mul(count("count1"))
                    .saturating_mul(count("count2"));
                (
                    json!({"id": id, "type": "pattern", "suppressed": false,
                "features": features, "pattern": layout}),
                    count,
                )
            };
        instances = instances.saturating_mul(count);
        if instances > MAX_INSTANCES || features.len() > MAX_SEEDS {
            return Err("patterns with more than 10000 instances are not supported yet".to_owned());
        }
        let stage_name = if index + 1 == stages.len() {
            base.to_owned()
        } else {
            format!("{base} stage {}", index + 1)
        };
        if let Some(fields) = out.as_object_mut() {
            fields.insert("name".to_owned(), json!(stage_name));
        }
        let unique = ctx.unique_name(&out, preceding.iter().chain(mapped.iter()));
        if let Some(fields) = out.as_object_mut() {
            fields.insert("name".to_owned(), json!(unique));
        }
        features.push(unique);
        mapped.push(out);
    }
    let last = mapped.pop().ok_or("its pattern stages are empty")?;
    if let Some(id) = feature.get("id").and_then(Value::as_str) {
        ctx.pattern_features.insert(id.to_owned(), features);
    }
    preceding.extend(mapped);
    ctx.builds = true;
    ctx.pattern_replay_required = true;
    Ok(last)
}

/// One instance at each picked sketch point: the seed moved from its reference to the point,
/// keeping its orientation. A point the seed's reference lies on is the seed itself.
fn at_points(
    feature: &Value,
    pattern: &Value,
    features: &[String],
    bodies: &[String],
    ctx: &mut Context,
    preceding: &mut Vec<Value>,
) -> Result<Value, String> {
    if !crate::VersionGate::MeasuredDimension.supported(ctx.target_version) {
        return Err(format!(
            "patterns at picked points need SolidCraft 0.69 or newer (target {})",
            ctx.target_version.minor()
        ));
    }
    let reference = v3(pattern.get("reference"))
        .ok_or("its reference point on the seed has no stated position; not supported yet")?;
    let (sketch, locations) = super::hole::picked_locations(pattern, ctx)
        .map_err(|reason| reason.replace("hole locations", "points"))?;
    // The lookup leaves out a picked curve without a center; a pattern would lose an instance.
    let picks = pattern
        .pointer("/profile/value/entities")
        .and_then(Value::as_array);
    if picks.into_iter().flatten().any(|id| {
        !id.as_str()
            .and_then(|id| sketch.shapes.get(id))
            .is_some_and(|shape| match shape {
                Shape::Point(_) => true,
                Shape::Curve(curve) => curve.center.is_some(),
                Shape::Collapsed(_) | Shape::Center(_) => false,
            })
    }) {
        return Err(
            "one of its picked points is not a point of its sketch; not supported yet".to_owned(),
        );
    }
    let from =
        |to: V3| [0, 1, 2].map(|i| to.get(i).zip(reference.get(i)).map_or(0.0, |(a, b)| a - b));
    let mut seed_point = None;
    let mut places: Vec<(String, V3)> = Vec::new();
    for (id, at) in locations {
        let delta = from(sketch.world(at));
        let near = |other: V3| {
            let gap = [0, 1, 2].map(|i| delta.get(i).zip(other.get(i)).map_or(0.0, |(a, b)| a - b));
            dot(gap, gap).sqrt() <= SAME_PLACE
        };
        if !delta.iter().all(|c| c.is_finite()) {
            return Err("one of its picked points has no position; not supported yet".to_owned());
        }
        if near([0.0; 3]) {
            seed_point.get_or_insert(id);
        } else if !places.iter().any(|(_, other)| near(*other)) {
            places.push((id, delta));
        }
        if places.len() > MAX_POINTS {
            return Err(format!(
                "patterns at more than {MAX_POINTS} picked points are not supported yet"
            ));
        }
    }
    if places.is_empty() {
        return Err(
            "it adds no instance: every picked point is where the seed already is".to_owned(),
        );
    }
    let away = from(sketch.origin).map(|c| -c);
    let sketch_id = sketch.feature;
    let start = match seed_point {
        Some(id) => Some(Start::Point(id)),
        // Off the sketch plane there is no line of the sketch to follow.
        None if dot(away, sketch.normal).abs() > SAME_PLACE => None,
        None => Some(Start::At([
            dot(away, sketch.x_dir),
            dot(away, sketch.y_dir),
        ])),
    };
    let base = name(feature).map_or_else(|| "Pattern".to_owned(), str::to_owned);
    let layouts = match start {
        Some(start) => follow_points(sketch_id, &start, &places, &base, ctx, preceding)?,
        None => places
            .iter()
            .map(|(_, delta)| {
                let dir =
                    unit(*delta).ok_or("one of its picked points is too close to the seed")?;
                Ok(json!({"type": "rectangular", "dir1": dir, "count1": "2",
                    "spacing1": format!("{} mm", dot(*delta, *delta).sqrt())}))
            })
            .collect::<Result<Vec<_>, String>>()?,
    };
    let mut mapped: Vec<Value> = Vec::with_capacity(layouts.len());
    let mut names = Vec::with_capacity(layouts.len());
    let last = layouts.len();
    for (index, layout) in (1..).zip(layouts) {
        let mut out = json!({"id": ctx.id(), "type": "pattern", "suppressed": false,
            "name": if index == last { base.clone() } else { format!("{base} point {index}") },
            "features": features, "pattern": layout});
        let unique = ctx.unique_name(&out, preceding.iter().chain(mapped.iter()));
        if let Some(fields) = out.as_object_mut() {
            fields.insert("name".to_owned(), json!(unique));
            if !bodies.is_empty() {
                fields.insert("bodies".to_owned(), json!(bodies));
            }
        }
        names.push(unique);
        mapped.push(out);
    }
    let out = mapped.pop().ok_or("it adds no instance")?;
    if let Some(id) = feature.get("id").and_then(Value::as_str) {
        ctx.pattern_features.insert(id.to_owned(), names);
    }
    preceding.extend(mapped);
    ctx.builds = true;
    ctx.pattern_replay_required = true;
    Ok(out)
}

/// Where the lines to the picked points start.
enum Start {
    /// At the sketch point of this id, which the seed's reference lies on.
    Point(String),
    /// At these coordinates of the sketch, where it has no point.
    At([f64; 2]),
}

/// Adds a construction line from `start` to each of `places` to their sketch, each measured by
/// a driven dimension, and returns the layout that follows each line.
fn follow_points(
    sketch_id: u64,
    start: &Start,
    places: &[(String, V3)],
    base: &str,
    ctx: &Context,
    preceding: &mut [Value],
) -> Result<Vec<Value>, String> {
    let mut taken: std::collections::BTreeSet<String> = ctx.params.values().cloned().collect();
    taken.extend(measured_names(preceding));
    let sketch = preceding
        .iter_mut()
        .find(|row| row.get("id").and_then(Value::as_u64) == Some(sketch_id))
        .and_then(|row| row.get_mut("sketch"))
        .ok_or("its sketch is not an earlier mapped sketch")?;
    let rows = |key: &str| {
        sketch
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let (mut points, mut curves, mut constraints) =
        (rows("points"), rows("curves"), rows("constraints"));
    let mut next = [("p", &points), ("l", &curves), ("k", &constraints)].map(|(prefix, rows)| {
        let counted = sketch
            .pointer(&format!("/counters/{prefix}"))
            .and_then(Value::as_u64);
        rows.iter()
            .filter_map(|row| {
                let id = row.get("id")?.as_str()?;
                id.strip_prefix(prefix)?.parse::<u64>().ok()
            })
            .chain(counted)
            .max()
            .unwrap_or(0)
    });
    let mut fresh = |kind: usize, prefix: &str| {
        let n = next.get_mut(kind).map_or(0, |n| {
            *n = n.saturating_add(1);
            *n
        });
        format!("{prefix}{n}")
    };
    let index = |points: &[Value], id: &str| {
        points
            .iter()
            .position(|point| point.get("id").and_then(Value::as_str) == Some(id))
            .ok_or("its sketch does not carry one of its picked points")
    };
    let a = match start {
        Start::Point(id) => index(&points, id)?,
        Start::At(at) => {
            points.push(json!({"id": fresh(0, "p"), "pos": at, "fixed": true}));
            points.len().saturating_sub(1)
        }
    };
    let mut layouts = Vec::with_capacity(places.len());
    for (id, delta) in places {
        let b = index(&points, id)?;
        let line = fresh(1, "l");
        let reach = super::params::usable_name(&format!("{base}_reach"), &taken);
        taken.insert(reach.clone());
        constraints.push(
            json!({"id": fresh(2, "k"), "type": "length", "l": curves.len(),
            "value": dot(*delta, *delta).sqrt(), "driven": true, "driven_param": reach}),
        );
        curves.push(json!({"id": line, "type": "line", "a": a, "b": b, "construction": true}));
        layouts.push(
            json!({"type": "path", "path_sketch": sketch_id, "path": [line],
            "count": "2", "spacing": reach}),
        );
    }
    let fields = sketch
        .as_object_mut()
        .ok_or("its sketch is not an earlier mapped sketch")?;
    if let Some(counters) = fields.get_mut("counters").and_then(Value::as_object_mut) {
        for (prefix, n) in ["p", "l", "k"].into_iter().zip(next) {
            if counters.contains_key(prefix) {
                counters.insert(prefix.to_owned(), json!(n));
            }
        }
    }
    fields.insert("points".to_owned(), Value::Array(points));
    fields.insert("curves".to_owned(), Value::Array(curves));
    fields.insert("constraints".to_owned(), Value::Array(constraints));
    Ok(layouts)
}

/// The names the driven dimensions of `features`' sketches publish their lengths under.
pub(super) fn measured_names(features: &[Value]) -> Vec<String> {
    features
        .iter()
        .filter_map(|feature| feature.pointer("/sketch/constraints"))
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|constraint| constraint.get("driven_param"))
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn require_chain_version(ctx: &Context) -> Result<(), String> {
    if !crate::VersionGate::MirrorChain.supported(ctx.target_version) {
        return Err(format!(
            "needs SolidCraft 0.25 patch 1 or newer (target {})",
            ctx.target_version.minor()
        ));
    }
    Ok(())
}

fn repeated_endpoint(pattern: Option<&Value>) -> bool {
    pattern.is_some_and(|pattern| {
        pattern.get("kind").and_then(Value::as_str) == Some("circular_angles")
            && pattern
                .get("angles")
                .and_then(Value::as_array)
                .and_then(|angles| number(angles.last()))
                .is_some_and(|last| (last - TAU).abs() <= FULL_TURN)
    })
}

/// Resolve path references as well as the layout's numeric fields.
fn mapped_layout(pattern: Option<&Value>, ctx: &Context) -> Result<Value, String> {
    let pattern = pattern.ok_or("it has no layout")?;
    match pattern.get("kind").and_then(Value::as_str) {
        Some("curve_driven") => path_layout(Some(pattern), ctx),
        Some("composite") => {
            let stages = pattern
                .get("stages")
                .and_then(Value::as_array)
                .ok_or("its pattern stages are malformed")?;
            if stages.len() == 1 {
                let stage = stages.first().and_then(|stage| stage.get("pattern"));
                if stage
                    .and_then(|stage| stage.get("kind"))
                    .and_then(Value::as_str)
                    == Some("curve_driven")
                {
                    return path_layout(stage, ctx);
                }
            }
            composite_layout(pattern)
        }
        _ => layout(Some(pattern)),
    }
}

/// Resolve only bodies whose earlier history actually assigned a SolidCraft name. A body
/// generated by an earlier feature, or the one body of the pattern's own input state,
/// resolves as it does for a Combine operand.
fn body_seeds(
    feature: &Value,
    selection: Option<&Value>,
    ctx: &Context,
) -> Result<Vec<String>, String> {
    let selection = selection.ok_or("its body selection is malformed")?;
    let value = selection.get("value").unwrap_or(&Value::Null);
    if matches!(
        selection.get("kind").and_then(Value::as_str),
        Some("generated" | "historical")
    ) {
        return super::modify::body_names(feature, selection, ctx);
    }
    let ids: Vec<&Value> = match selection.get("kind").and_then(Value::as_str) {
        Some("bodies") => value.as_array().map(|rows| rows.iter().collect()),
        Some("resolved") => value
            .get("bodies")
            .and_then(Value::as_array)
            .map(|rows| rows.iter().collect()),
        Some("resolved_set") => value
            .get("members")
            .and_then(Value::as_array)
            .map(|rows| rows.iter().filter_map(|row| row.get("body")).collect()),
        Some("historical_set") => {
            return Err("patterns of historical bodies are not supported yet: their input topology has no mapped body names".to_owned())
        }
        Some("local") => {
            return Err("patterns of feature-local bodies are not supported yet: their persistent identities have no mapped body names".to_owned())
        }
        Some("native" | "native_set" | "unresolved") => {
            return Err("patterns of bodies are not supported yet: cadmpeg does not resolve which bodies".to_owned())
        }
        _ => return Err("its body selection is malformed".to_owned()),
    }
    .filter(|ids: &Vec<&Value>| !ids.is_empty())
    .ok_or("its body selection is empty")?;
    if ids.len() > 10_000 {
        return Err("patterns with more than 10000 body seeds are not supported yet".to_owned());
    }
    ids.into_iter()
        .map(|id| {
            let id = id.as_str().ok_or("its body selection is malformed")?;
            let (_, name) = ctx
                .named_bodies
                .iter()
                .find(|(known, _)| known == id)
                .ok_or("it patterns a body without an earlier mapped name")?;
            if ctx.body_name_shared(id, name) {
                return Err("it patterns a body whose name is ambiguous".to_owned());
            }
            Ok(name.clone())
        })
        .collect()
}

/// Fixed arc-length copies keep their seed orientation; CADIR carries no orientation law.
fn path_layout(pattern: Option<&Value>, ctx: &Context) -> Result<Value, String> {
    let pattern = pattern.ok_or("it has no layout")?;
    let path = pattern
        .get("path")
        .ok_or("its pattern path is not resolved")?;
    let kind = path
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("unresolved");
    let (sketch, curves) = if kind == "sketch" {
        let id = path
            .get("value")
            .and_then(Value::as_str)
            .ok_or("its pattern path sketch is malformed")?;
        // A whole sketch supplies its neutral entity order, without construction geometry.
        let curves: Vec<Value> = ctx
            .arena("sketch_entities")
            .iter()
            .filter(|row| row.get("sketch").and_then(Value::as_str) == Some(id))
            .filter(|row| row.get("construction").and_then(Value::as_bool) != Some(true))
            .filter_map(|row| {
                let entity = row.get("id")?.as_str()?;
                ctx.sketches.get(id)?.curve(entity)?;
                Some(json!(entity))
            })
            .collect();
        let selection = json!({"kind": "sketch_curves", "value": {"sketch": id, "curves": curves}});
        super::sweep::curves(Some(&selection), ctx, "pattern path")?
    } else if kind == "sketch_curves" {
        super::sweep::curves(Some(path), ctx, "pattern path")?
    } else {
        return Err(format!("pattern paths from {} are not supported yet: SolidCraft requires curves of an earlier mapped planar sketch", kind.replace('_', " ")));
    };
    let spacing = number(pattern.get("spacing"))
        .filter(|spacing| *spacing > 0.0)
        .ok_or("its spacing is malformed")?;
    Ok(
        json!({"type": "path", "path_sketch": sketch, "path": curves,
        "count": instance_count(pattern.get("count"))?.to_string(),
        "spacing": format!("{spacing} mm")}),
    )
}

fn instance_count(value: Option<&Value>) -> Result<u64, String> {
    let count = value
        .and_then(Value::as_u64)
        .filter(|count| *count >= 1)
        .ok_or("its count is malformed")?;
    if count > MAX_INSTANCES {
        return Err("patterns with more than 10000 instances are not supported yet".to_owned());
    }
    Ok(count)
}

/// The SolidCraft plane of a CADIR mirror: through its point, square to its normal. Which two
/// directions span it does not matter to a reflection, so any pair square to the normal does.
fn mirror_plane(pattern: Option<&Value>) -> Result<Value, String> {
    let pattern = pattern.ok_or("it has no layout")?;
    let origin = v3(pattern.get("plane_origin")).ok_or("its mirror plane is malformed")?;
    let normal = v3(pattern.get("plane_normal"))
        .and_then(unit)
        .ok_or("its mirror plane is malformed")?;
    let away = if normal[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let along = dot(away, normal);
    let x = unit([
        away[0] - along * normal[0],
        away[1] - along * normal[1],
        away[2] - along * normal[2],
    ])
    .ok_or("its mirror plane is malformed")?;
    let y = cross(normal, x);
    Ok(json!({"type": "custom", "plane": {"origin": origin, "x_dir": x, "y_dir": y}}))
}

/// Whether a linear direction places its instances on both sides of the original.
fn symmetric(direction: &Value) -> bool {
    direction.get("symmetric").and_then(Value::as_bool) == Some(true)
}

/// The SolidCraft pattern layout for a CADIR pattern transform.
fn layout(pattern: Option<&Value>) -> Result<Value, String> {
    let pattern = pattern.ok_or("it has no layout")?;
    match pattern.get("kind").and_then(Value::as_str) {
        Some("unresolved") => {
            let form = pattern.get("form").and_then(Value::as_str).unwrap_or("unknown");
            Err(format!("cadmpeg does not decode its {} pattern layout yet", form.replace('_', " ")))
        }
        Some("linear") => {
            let dir = v3(pattern.get("direction"))
                .and_then(unit)
                .ok_or("its direction is not resolved")?;
            let spacing = number(pattern.get("spacing"))
                .filter(|s| *s > 0.0)
                .ok_or("its spacing is malformed")?;
            let mut out = json!({
                "type": "rectangular",
                "dir1": dir,
                "count1": instance_count(pattern.get("count"))?.to_string(),
                "spacing1": format!("{spacing} mm"),
            });
            // A symmetric direction alternates sides from the original; SolidCraft's
            // center alignment places its slots the same way.
            if symmetric(pattern) {
                if let Some(fields) = out.as_object_mut() {
                    fields.insert("alignment".to_owned(), json!("center"));
                }
            }
            if let Some(second) = pattern.get("second").filter(|s| !s.is_null()) {
                let dir2 = v3(second.get("direction"))
                    .and_then(unit)
                    .ok_or("its second direction is malformed")?;
                let spacing2 = number(second.get("spacing"))
                    .filter(|s| *s > 0.0)
                    .ok_or("its second spacing is malformed")?;
                if let Some(fields) = out.as_object_mut() {
                    fields.insert("dir2".to_owned(), json!(dir2));
                    fields.insert(
                        "count2".to_owned(),
                        json!(instance_count(second.get("count"))?.to_string()),
                    );
                    fields.insert("spacing2".to_owned(), json!(format!("{spacing2} mm")));
                    if symmetric(second) {
                        fields.insert("alignment2".to_owned(), json!("center"));
                    }
                }
            }
            let count1 = instance_count(pattern.get("count"))?;
            let second = pattern.get("second").filter(|second| !second.is_null());
            let count2 = second
                .map(|second| instance_count(second.get("count")))
                .transpose()?;
            if count1.saturating_mul(count2.unwrap_or(1)) > MAX_INSTANCES {
                return Err("patterns with more than 10000 instances are not supported yet".to_owned());
            }
            let skipped = skipped(pattern, count1, count2)?;
            if !skipped.is_empty() {
                if symmetric(pattern) || second.is_some_and(symmetric) {
                    return Err("patterns to both sides that skip instances are not supported yet".to_owned());
                }
                if let Some(fields) = out.as_object_mut() {
                    fields.insert("skip".to_owned(), Value::Array(skipped));
                }
            }
            Ok(out)
        }
        Some("linear_offsets") => {
            let (count, spacing) = regular_locations(pattern.get("offsets"), "linear offsets")?;
            layout(Some(&json!({"kind": "linear", "direction": pattern.get("direction"),
                "spacing": spacing, "count": count,
                "omitted_instances": pattern.get("omitted_instances")})))
        }
        Some("circular_angles") => {
            let (mut count, spacing) = regular_locations(pattern.get("angles"), "circular angles")?;
            let span = spacing * (count.saturating_sub(1) as f64);
            let mut omitted = pattern.get("omitted_instances").cloned();
            if count > 1 && (span - TAU).abs() <= FULL_TURN {
                // The endpoint coincides with the seed. SolidCraft's full-turn layout
                // already omits it, so retain just the distinct angular locations.
                count -= 1;
                if let Some(omitted) = omitted.as_mut().and_then(Value::as_array_mut) {
                    omitted.retain(|index| index != &json!([count]));
                }
            }
            let angle = if count == 1 || (spacing * count as f64 - TAU).abs() <= FULL_TURN {
                TAU
            } else {
                span
            };
            layout(Some(&json!({"kind": "circular", "axis_origin": pattern.get("axis_origin"),
                "axis_dir": pattern.get("axis_dir"), "angle": angle, "count": count,
                "omitted_instances": omitted})))
        }
        Some("circular") => {
            let origin = v3(pattern.get("axis_origin")).ok_or("its axis is malformed")?;
            let axis = v3(pattern.get("axis_dir"))
                .and_then(unit)
                .ok_or("its axis is malformed")?;
            let angle = number(pattern.get("angle"))
                .filter(|angle| *angle > 0.0)
                .ok_or("its angle is malformed")?;
            // CADIR 0.6.3 PatternTransform::Circular defines angle as the angular span,
            // and count includes the original. SolidCraft 0.19 uses the same convention
            // (three instances over 90 degrees land at 0, 45 and 90 degrees).
            let degrees = if (TAU - angle).abs() <= FULL_TURN {
                360.0
            } else {
                angle.to_degrees()
            };
            if !degrees.is_finite() {
                return Err("its angle is malformed".to_owned());
            }
            let count = instance_count(pattern.get("count"))?;
            let mut out = json!({
                "type": "circular",
                "origin": origin,
                "axis": axis,
                "count": count.to_string(),
                "angle": format!("{degrees} deg"),
            });
            let skipped = skipped(pattern, count, None)?;
            if let Some(fields) = out.as_object_mut().filter(|_| !skipped.is_empty()) {
                fields.insert("skip".to_owned(), Value::Array(skipped));
            }
            Ok(out)
        }
        Some("composite") => composite_layout(pattern),
        Some("scale") => Err("progressively scaled patterns are not supported yet: SolidCraft pattern commands have no scale option".to_owned()),
        Some("mirror") => Err("composite patterns containing a mirror are not supported yet: SolidCraft has no ordered composite pattern command".to_owned()),
        Some("curve_driven") => Err("composite patterns combining a path with other stages are not supported yet: SolidCraft has no ordered composite pattern command".to_owned()),
        Some("mirror_reference") => Err("mirrors using a referenced plane are not mapped yet: its plane frame is not resolved".to_owned()),
        Some(other) => Err(format!("{other} patterns are not mapped yet")),
        None => Err("its layout is malformed".to_owned()),
    }
}

/// The places of the instances the source leaves out, as SolidCraft names them: each by its steps
/// from the original in the first and the second direction. `second` is `None` for one direction.
fn skipped(pattern: &Value, first: u64, second: Option<u64>) -> Result<Vec<Value>, String> {
    let Some(omitted) = pattern.get("omitted_instances").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let omitted = omitted
        .as_array()
        .ok_or("its skipped instances are malformed")?;
    let mut places = std::collections::BTreeSet::new();
    for index in omitted {
        let steps: Option<Vec<i64>> = index
            .as_array()
            .and_then(|steps| steps.iter().map(Value::as_i64).collect());
        let (along, across) = match (steps.as_deref(), second) {
            (Some([along]), None) => (*along, 0),
            (Some([along, across]), Some(_)) => (*along, *across),
            _ => return Err("its skipped instances are malformed".to_owned()),
        };
        if (along, across) == (0, 0) {
            return Err(
                "patterns that skip their original are not supported yet: SolidCraft always keeps it"
                    .to_owned(),
            );
        }
        let within = |step: i64, count: u64| u64::try_from(step).is_ok_and(|step| step < count);
        if !within(along, first) || !within(across, second.unwrap_or(1)) {
            return Err("it skips an instance outside its own layout".to_owned());
        }
        places.insert((along, across));
    }
    Ok(places
        .into_iter()
        .map(|(along, across)| json!([[0, along, across]]))
        .collect())
}

/// Explicit locations fit a regular pattern only when every interval is equal.
fn regular_locations(value: Option<&Value>, what: &str) -> Result<(u64, f64), String> {
    let locations = value
        .and_then(Value::as_array)
        .filter(|rows| !rows.is_empty())
        .ok_or_else(|| format!("its {what} are malformed"))?;
    let count = u64::try_from(locations.len()).map_err(|_| "its count is too large")?;
    instance_count(Some(&json!(count)))?;
    if number(locations.first()) != Some(0.0) {
        return Err(format!("its {what} do not start at zero"));
    }
    let spacing = if count == 1 {
        1.0
    } else {
        number(locations.get(1))
            .filter(|value| *value > 0.0)
            .ok_or_else(|| format!("its {what} are malformed"))?
    };
    for (index, location) in locations.iter().enumerate() {
        let expected = spacing * index as f64;
        let actual = number(Some(location)).ok_or_else(|| format!("its {what} are malformed"))?;
        if (actual - expected).abs() > 1e-9 * expected.abs().max(1.0) {
            return Err(format!("nonuniform {what} are not supported yet: SolidCraft patterns have no per-instance locations or skipped instances"));
        }
    }
    Ok((count, spacing))
}

/// A pair of independent linear stages is exactly a two-direction rectangular pattern.
fn composite_layout(pattern: &Value) -> Result<Value, String> {
    let stages = pattern
        .get("stages")
        .and_then(Value::as_array)
        .ok_or("its pattern stages are malformed")?;
    if stages.len() == 1 {
        return layout(stages.first().and_then(|stage| stage.get("pattern")));
    }
    if stages.len() == 2 {
        let mut layouts = stages.iter().map(|stage| layout(stage.get("pattern")));
        let first = layouts.next().transpose()?;
        let second = layouts.next().transpose()?;
        if let (Some(first), Some(second)) = (first, second) {
            if first.get("type").and_then(Value::as_str) == Some("rectangular")
                && second.get("type").and_then(Value::as_str) == Some("rectangular")
                && first.get("dir2").is_none()
                && second.get("dir2").is_none()
            {
                let count1 = first
                    .get("count1")
                    .and_then(Value::as_str)
                    .and_then(|value| value.parse::<u64>().ok())
                    .ok_or("its count is malformed")?;
                let count2 = second
                    .get("count1")
                    .and_then(Value::as_str)
                    .and_then(|value| value.parse::<u64>().ok())
                    .ok_or("its count is malformed")?;
                if count1.saturating_mul(count2) > MAX_INSTANCES {
                    return Err(
                        "patterns with more than 10000 instances are not supported yet".to_owned(),
                    );
                }
                let mut out = first;
                if let Some(fields) = out.as_object_mut() {
                    for (from, to) in [
                        ("dir1", "dir2"),
                        ("count1", "count2"),
                        ("spacing1", "spacing2"),
                        ("alignment", "alignment2"),
                    ] {
                        if let Some(value) = second.get(from) {
                            fields.insert(to.to_owned(), value.clone());
                        }
                    }
                }
                return Ok(out);
            }
        }
    }
    let kinds = stages
        .iter()
        .take(8)
        .map(|stage| {
            stage
                .get("layout_kind")
                .and_then(Value::as_str)
                .or_else(|| stage.pointer("/pattern/kind").and_then(Value::as_str))
                .unwrap_or("unknown")
        })
        .collect::<Vec<_>>()
        .join(" then ");
    Err(format!("composite patterns with {} stages ({kinds}) are not supported yet: SolidCraft has no ordered composite pattern command", stages.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_the_design_does_not_end_with_takes_the_name_its_maker_gave_it() {
        let model = json!({"feature_input_topologies": [
            {"id": "input", "input_of": "ring", "bodies": ["shaft", "sleeve", "rib"]}]});
        let mut ctx = Context::testing(&model);
        ctx.named_bodies.push(("shaft".into(), "Shaft".into()));
        ctx.generated_bodies
            .push((("post".into(), "rib".into()), "Rib".into()));
        let ring = json!({"id": "ring"});
        let seed = |body: &str| json!({"kind": "historical", "value": {"state": "input", "bodies": [body]}});
        let names = |body: &str| body_seeds(&ring, Some(&seed(body)), &ctx);
        assert_eq!(names("rib").unwrap(), ["Rib"]);
        assert_eq!(names("shaft").unwrap(), ["Shaft"]);
        // No step before the pattern names this one.
        assert!(names("sleeve").is_err());
    }

    #[test]
    fn steps_with_nothing_left_to_repeat_are_found() {
        let model = json!({});
        let mut ctx = Context::testing(&model);
        let names = ["Cut", "Both", "Slot", "Row", "Rows", "Grid", "Seven"];
        for name in names {
            ctx.feature_names.insert(name.into(), name.into());
        }
        let written = [
            json!({"id": 1, "name": "Cut", "type": "extrude", "targets": ["Base"]}),
            json!({"id": 2, "name": "Both", "type": "extrude", "targets": ["Base", "Lid"]}),
            json!({"id": 3, "name": "Row", "type": "pattern", "features": ["Cut"]}),
            json!({"id": 4, "name": "Rows", "type": "mirror", "features": ["Row"]}),
            json!({"id": 5, "name": "Grid", "type": "import", "body_names": ["Body"]}),
            json!({"id": 6, "name": "Slot", "type": "extrude", "targets": ["Body"]}),
            json!({"id": 7, "name": "Seven", "type": "pattern", "features": ["Seven"]}),
        ];
        let found = |ctx: &Context| -> Vec<&str> {
            let of = |id: &str| json!({"seeds": [{"kind": "feature", "value": id}]});
            names
                .into_iter()
                .filter(|name| repeats_a_stored_result(&of(name), ctx, &written))
                .collect()
        };
        let stored = |import: u64, bodies: &[(&str, &str)]| StoredPattern {
            import,
            replaced: bodies
                .iter()
                .map(|(id, name)| ((*id).to_owned(), (*name).to_owned()))
                .collect(),
        };
        // An imported step that is no stored pattern, such as a base feature, is no reason.
        assert!(found(&ctx).is_empty());
        ctx.stored_patterns.push(stored(5, &[("body", "Base")]));
        assert_eq!(found(&ctx), ["Cut", "Row", "Rows", "Grid"]);
        // Several features written for one step count together.
        ctx.pattern_features
            .insert("Slot".into(), vec!["Slot".into(), "Cut".into()]);
        assert_eq!(found(&ctx), ["Cut", "Slot", "Row", "Rows", "Grid"]);
        ctx.pattern_features.clear();
        // Another body has the name now.
        ctx.named_bodies.push(("other".into(), "Base".into()));
        assert_eq!(found(&ctx), ["Cut", "Row", "Rows", "Grid"]);
        // The body the result brought back has the name again.
        ctx.named_bodies = vec![("body".into(), "Base".into())];
        assert_eq!(found(&ctx), ["Grid"]);
        // So do both of two bodies, or they changed places.
        ctx.stored_patterns = vec![stored(5, &[("body", "Base"), ("lid", "Lid")])];
        ctx.named_bodies.push(("lid".into(), "Lid".into()));
        assert_eq!(found(&ctx), ["Grid"]);
        ctx.named_bodies = vec![("lid".into(), "Base".into()), ("body".into(), "Lid".into())];
        assert_eq!(found(&ctx), ["Cut", "Both", "Row", "Rows", "Grid"]);
        // A step after the import used the body that had the name by then.
        ctx.stored_patterns = vec![stored(5, &[("old", "Body")])];
        ctx.named_bodies = vec![("new".into(), "Body".into())];
        assert_eq!(found(&ctx), ["Grid"]);
        let bodies = json!({"seeds": [{"kind": "bodies", "value": {"bodies": ["Cut"]}}]});
        assert!(!repeats_a_stored_result(&bodies, &ctx, &written));
    }

    #[test]
    fn adjust_pattern_keeps_native_output_only_without_copies() {
        let model = json!({});
        let mut ctx = Context::testing(&model);
        ctx.feature_names.insert("seed".into(), "Seed".into());
        let mut definition = json!({"compute":"adjust", "seeds":[{"kind":"feature","value":"seed"}],
            "pattern":{"kind":"linear","direction":{"x":1.0,"y":0.0,"z":0.0},"count":1,"spacing":7.0}});
        assert!(adjust_is_identity(&definition));
        let adjusted = map(
            &json!({"name":"Grid"}),
            &definition,
            &mut ctx,
            &mut Vec::new(),
        )
        .unwrap();
        definition.as_object_mut().unwrap().remove("compute");
        let mut ctx = Context::testing(&model);
        ctx.feature_names.insert("seed".into(), "Seed".into());
        assert_eq!(
            adjusted,
            map(
                &json!({"name":"Grid"}),
                &definition,
                &mut ctx,
                &mut Vec::new()
            )
            .unwrap()
        );
        definition["pattern"]["count"] = json!(3);
        assert!(!adjust_is_identity(&definition));
        definition["pattern"]["count"] = json!(1);
        definition["pattern"]["second"] = json!({"count":2});
        assert!(!adjust_is_identity(&definition));
    }

    #[test]
    fn malformed_or_oversized_chains_do_not_emit_partial_features() {
        let mirror = json!({"pattern": {"kind": "mirror",
            "plane_origin": {"x": 20.0, "y": 0.0, "z": 0.0},
            "plane_normal": {"x": 1.0, "y": 0.0, "z": 0.0}}});
        for (stages, reason) in [
            (json!([]), "stages are empty"),
            (json!(vec![mirror.clone(); 33]), "more than 32 stages"),
            (
                json!([mirror, {"pattern": {"kind": "scale", "center": {"kind": "first_seed_centroid"},
                "final_factor": 2.0, "count": 3}}]),
                "progressively scaled patterns",
            ),
            (
                json!([mirror, {"pattern": {"kind": "mirror",
                "plane_origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                "plane_normal": {"x": 0.0, "y": 0.0, "z": 0.0}}}]),
                "mirror plane is malformed",
            ),
        ] {
            let wire = Value::Null;
            let mut ctx = Context::testing(&wire);
            ctx.target_version = crate::SolidCraftVersion::V0_25_1;
            let mut preceding = vec![json!({"name": "Earlier"})];
            let result = chain(
                &json!({"id": "composite", "name": "Copies"}),
                Some(&json!({"stages": stages})),
                vec!["Block".to_owned()],
                &mut ctx,
                &mut preceding,
            );
            assert!(result.unwrap_err().contains(reason));
            assert_eq!(preceding, vec![json!({"name": "Earlier"})]);
            assert!(ctx.pattern_features.is_empty());
            assert!(!ctx.builds);
        }
    }

    /// A sketch turned about Y (its x axis is (0.8, 0, 0.6)) and 20 mm up, holding `points` and
    /// a line `edge` between its first two, as the context knows it and as the history holds it.
    fn picked_sketch(points: &[[f64; 2]]) -> (super::super::sketch::Mapped, Value) {
        use super::super::sketch::{Curve, Mapped};
        let ids = || (1..=points.len()).map(|n| format!("p{n}"));
        let mut shapes: std::collections::BTreeMap<String, Shape> = (1..=points.len())
            .map(|n| (format!("point{n}"), Shape::Point(n)))
            .collect();
        shapes.insert(
            "edge".to_owned(),
            Shape::Curve(Curve {
                pieces: Vec::new(),
                index: 0,
                id: "l1".to_owned(),
                kind: "line",
                start: Some(1),
                end: Some(2),
                center: None,
            }),
        );
        let origin = || std::iter::once(("origin".to_owned(), [0.0, 0.0]));
        let mapped = Mapped {
            feature: 7,
            normal: [-0.6, 0.0, 0.8],
            origin: [0.0, 0.0, 20.0],
            x_dir: [0.8, 0.0, 0.6],
            y_dir: [0.0, 1.0, 0.0],
            points: origin().chain(ids().zip(points.iter().copied())).collect(),
            point_displacement: 0.0,
            shapes,
        };
        let rows: Vec<Value> = mapped
            .points
            .iter()
            .map(|(id, at)| json!({"id": id, "pos": at, "fixed": id == "origin"}))
            .collect();
        let feature = json!({"id": 7, "name": "Places", "type": "sketch", "sketch": {
            "points": rows, "constraints": [],
            "curves": [{"id": "l1", "type": "line", "a": 1, "b": 2, "construction": false}]}});
        (mapped, feature)
    }

    fn picking(entities: &[&str], reference: [f64; 3]) -> Value {
        json!({"kind": "points", "profile_filter": "all",
            "reference": {"x": reference[0], "y": reference[1], "z": reference[2]},
            "profile": {"kind": "sketch_entities",
                "value": {"sketch": "places", "entities": entities}}})
    }

    /// The features a pattern of `Block` laid out by `pattern` becomes, and its sketch after.
    fn at_picked(points: &[[f64; 2]], pattern: &Value) -> Result<(Vec<Value>, Value), String> {
        let model = json!({});
        let mut ctx = Context::testing(&model);
        ctx.next_id = 20;
        ctx.feature_names
            .insert("block".to_owned(), "Block".to_owned());
        let (mapped, feature) = picked_sketch(points);
        ctx.sketches.insert("places".to_owned(), mapped);
        let mut preceding = vec![feature.clone()];
        let made = map(
            &json!({"id": "copies", "name": "Copies"}),
            &json!({"seeds": [{"kind": "feature", "value": "block"}], "pattern": pattern}),
            &mut ctx,
            &mut preceding,
        );
        let last = match made {
            Ok(last) => last,
            Err(reason) => {
                assert_eq!(preceding, vec![feature], "a refusal changes nothing");
                return Err(reason);
            }
        };
        let sketch = preceding.remove(0);
        preceding.push(last);
        Ok((preceding, sketch["sketch"].clone()))
    }

    const FOUR: [[f64; 2]; 4] = [[5.0, 5.0], [90.0, 0.0], [90.0, 70.0], [-20.0, 80.0]];
    /// The first of `FOUR` in model space.
    const FIRST: [f64; 3] = [4.0, 5.0, 23.0];

    #[test]
    fn two_points_follow_one_measured_line_of_their_sketch() {
        let pattern = picking(&["point1", "point2"], FIRST);
        let (made, sketch) = at_picked(&FOUR[..2], &pattern).unwrap();
        assert_eq!(made.len(), 1, "the place on the seed is the seed");
        assert_eq!(made[0]["name"], "Copies");
        assert_eq!(made[0]["features"], json!(["Block"]));
        assert_eq!(
            made[0]["pattern"],
            json!({"type": "path", "path_sketch": 7, "path": ["l2"], "count": "2",
                "spacing": "Copies_reach"})
        );
        assert_eq!(
            sketch["curves"][1],
            json!({"id": "l2", "type": "line", "a": 1, "b": 2, "construction": true})
        );
        let measure = &sketch["constraints"][0];
        assert_eq!(measure["driven_param"], "Copies_reach");
        assert_eq!(
            (&measure["driven"], &measure["l"]),
            (&json!(true), &json!(1))
        );
        let length = measure["value"].as_f64().unwrap();
        assert!((length - 85.0_f64.hypot(5.0)).abs() < 1e-9, "{length}");
        assert_eq!(
            sketch["points"].as_array().unwrap().len(),
            3,
            "no point is added"
        );
    }

    #[test]
    fn four_points_make_a_copy_each_apart_from_the_one_on_the_seed() {
        let picks = ["point1", "point2", "point3", "point4"];
        let (made, sketch) = at_picked(&FOUR, &picking(&picks, FIRST)).unwrap();
        let names: Vec<_> = made.iter().map(|row| row["name"].clone()).collect();
        assert_eq!(names, ["Copies point 1", "Copies point 2", "Copies"]);
        let spacings: Vec<_> = made
            .iter()
            .map(|row| row["pattern"]["spacing"].clone())
            .collect();
        assert_eq!(
            spacings,
            ["Copies_reach", "Copies_reach_2", "Copies_reach_3"]
        );
        let ends: Vec<_> = sketch["curves"].as_array().unwrap()[1..]
            .iter()
            .map(|line| (line["a"].clone(), line["b"].clone()))
            .collect();
        assert_eq!(ends, [2, 3, 4].map(|end| (json!(1), json!(end))));
    }

    #[test]
    fn a_reference_off_every_point_starts_the_lines_at_a_fixed_point() {
        // (-15, 0) in the sketch.
        let pattern = picking(&["point1", "point2"], [-12.0, 0.0, 11.0]);
        let (made, sketch) = at_picked(&FOUR[..2], &pattern).unwrap();
        assert_eq!(made.len(), 2, "the seed stays and every point gets a copy");
        let start = &sketch["points"][3];
        assert_eq!(
            (&start["id"], &start["fixed"]),
            (&json!("p3"), &json!(true))
        );
        assert!((start["pos"][0].as_f64().unwrap() + 15.0).abs() < 1e-9);
        assert!(start["pos"][1].as_f64().unwrap().abs() < 1e-9);
        assert!(sketch["curves"].as_array().unwrap()[1..]
            .iter()
            .all(|line| line["a"] == 3));
    }

    #[test]
    fn a_reference_off_the_sketch_plane_keeps_fixed_offsets() {
        let pattern = picking(&["point1"], [4.0, 5.0, 20.0]);
        let (made, sketch) = at_picked(&FOUR[..1], &pattern).unwrap();
        assert_eq!(
            made[0]["pattern"],
            json!({"type": "rectangular", "dir1": [0.0, 0.0, 1.0], "count1": "2",
                "spacing1": "3 mm"})
        );
        assert_eq!(sketch["constraints"], json!([]));
    }

    #[test]
    fn places_that_coincide_count_once() {
        let points = [[5.0, 5.0], [90.0, 0.0], [90.0, 0.0]];
        let pattern = picking(&["point1", "point2", "point3"], FIRST);
        assert_eq!(at_picked(&points, &pattern).unwrap().0.len(), 1);
    }

    #[test]
    fn point_patterns_that_cannot_be_placed_say_why() {
        let mut unplaced = picking(&["point1", "point2"], FIRST);
        unplaced["reference"] = Value::Null;
        for (pattern, reason) in [
            (unplaced, "no stated position"),
            (
                picking(&["point1", "edge"], FIRST),
                "not a point of its sketch",
            ),
            (
                picking(&["point1", "absent"], FIRST),
                "are not in its sketch",
            ),
            (picking(&["point1"], FIRST), "adds no instance"),
        ] {
            let refused = at_picked(&FOUR, &pattern).unwrap_err();
            assert!(refused.contains(reason), "{reason}: {refused}");
            assert!(!refused.contains("hole"), "{refused}");
        }
        let many: Vec<[f64; 2]> = (0..300).map(|n| [f64::from(n), 0.0]).collect();
        let ids: Vec<String> = (1..=many.len()).map(|n| format!("point{n}")).collect();
        let picks: Vec<&str> = ids.iter().map(String::as_str).collect();
        assert!(at_picked(&many, &picking(&picks, FIRST))
            .unwrap_err()
            .contains("more than 256 picked points"));

        let model = json!({});
        let mut ctx = Context::testing(&model);
        ctx.target_version = crate::SolidCraftVersion::V0_54_0;
        ctx.feature_names
            .insert("block".to_owned(), "Block".to_owned());
        let refused = map(
            &json!({"id": "copies"}),
            &json!({"seeds": [{"kind": "feature", "value": "block"}],
                "pattern": picking(&["point1"], FIRST)}),
            &mut ctx,
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(
            refused.contains("need SolidCraft 0.69 or newer"),
            "{refused}"
        );
    }

    #[test]
    fn a_pattern_of_a_split_extrude_repeats_both_halves() {
        let wire = Value::Null;
        let definition = json!({"seeds": [{"kind": "feature", "value": "slot"}],
            "pattern": {"kind": "linear", "direction": {"x": 1.0, "y": 0.0, "z": 0.0},
                "spacing": 20.0, "count": 3, "omitted_instances": [], "symmetric": false}});
        let halves = ["Slot (first side)".to_owned(), "Slot".to_owned()];
        for (operations, accepted) in [(["cut", "cut"], true), (["new_body", "join"], false)] {
            let mut ctx = Context::testing(&wire);
            ctx.feature_names.insert("slot".into(), "Slot".into());
            ctx.pattern_features.insert("slot".into(), halves.to_vec());
            let mut preceding: Vec<Value> = halves
                .iter()
                .zip(operations)
                .map(|(name, operation)| {
                    json!({"type": "extrude", "name": name, "operation": operation})
                })
                .collect();
            let feature = json!({"id": "copies", "name": "Copies"});
            let mapped = map(&feature, &definition, &mut ctx, &mut preceding);
            if accepted {
                assert_eq!(mapped.unwrap()["features"], json!(halves));
            } else {
                let why = mapped.unwrap_err();
                assert!(
                    why.contains("two-sided extrude that makes a new body"),
                    "{why}"
                );
            }
        }
    }

    #[test]
    fn a_pattern_of_a_revolve_over_several_sketches_repeats_cuts_but_no_new_body() {
        let wire = Value::Null;
        let definition = json!({"seeds": [{"kind": "feature", "value": "ring"}],
            "pattern": {"kind": "linear", "direction": {"x": 1.0, "y": 0.0, "z": 0.0},
                "spacing": 20.0, "count": 3, "omitted_instances": [], "symmetric": false}});
        let sweeps = ["Ring (sketch 1)".to_owned(), "Ring".to_owned()];
        for (operations, accepted) in [(["cut", "cut"], true), (["new_body", "join"], false)] {
            let mut ctx = Context::testing(&wire);
            ctx.feature_names.insert("ring".into(), "Ring".into());
            ctx.pattern_features.insert("ring".into(), sweeps.to_vec());
            let mut preceding: Vec<Value> = sweeps
                .iter()
                .zip(operations)
                .map(|(name, operation)| {
                    json!({"type": "revolve", "name": name, "operation": operation})
                })
                .collect();
            let feature = json!({"id": "copies", "name": "Copies"});
            let mapped = map(&feature, &definition, &mut ctx, &mut preceding);
            if accepted {
                assert_eq!(mapped.unwrap()["features"], json!(sweeps));
            } else {
                let why = mapped.unwrap_err();
                assert!(why.contains("a new body from several sketches"), "{why}");
            }
        }
    }

    #[test]
    fn a_whole_grid_or_circle_of_bodies_has_a_known_number_of_copies() {
        let made = |bodies: &[&str], layout: Value| {
            let made = json!({"type": "pattern", "features": [], "bodies": bodies,
                "pattern": layout});
            copies(&made, &[])
        };
        let row = json!({"type": "rectangular", "dir1": [1, 0, 0], "count1": "6"});
        let grid = json!({"type": "rectangular", "count1": "3", "dir2": [0, 1, 0], "count2": "2"});
        let mut circle = json!({"type": "circular", "count": "4", "angle": "360 deg"});
        assert_eq!(made(&["A"], row.clone()), Some(5));
        assert_eq!(made(&["A", "B"], grid.clone()), Some(10));
        assert_eq!(made(&["A"], circle.clone()), Some(3));
        circle["skip"] = json!([[[0, 2, 0]]]);
        assert_eq!(made(&["A"], circle.clone()), Some(2));
        assert_eq!(made(&["A", "B"], circle.clone()), Some(4));
        // Each skipped place keeps its entry among the names, for each of the bodies.
        let pattern = json!({"type": "pattern", "features": [], "bodies": ["A", "B"],
            "pattern": circle});
        let names = ["P", "Q", "R", "S"].map(str::to_owned);
        assert_eq!(placed_names(&pattern, &names), ["P", "", "Q", "R", "", "S"]);
        assert_eq!(placed_names(&pattern, &names[..3]), names[..3]);
        for skip in [
            json!([[[0, 4, 0]]]),
            json!([[[0, 0, 0]]]),
            json!([[[1, 2, 0]]]),
        ] {
            circle["skip"] = skip;
            assert_eq!(made(&["A"], circle.clone()), None);
        }
        // A grid goes through its second direction first: here (0,1), (1,0), (1,1), (2,0), (2,1).
        let mut holed = grid;
        holed["skip"] = json!([[[0, 1, 0]], [[0, 2, 1]]]);
        assert_eq!(made(&["A"], holed.clone()), Some(3));
        let pattern =
            json!({"type": "pattern", "features": [], "bodies": ["A"], "pattern": holed.clone()});
        assert_eq!(placed_names(&pattern, &names[..3]), ["P", "", "Q", "R", ""]);
        holed["skip"] = json!([[[0, 0, 2]]]);
        assert_eq!(made(&["A"], holed), None);
        assert_eq!(made(&["A"], json!({"type": "path", "count": "4"})), None);
        assert_eq!(made(&[], row.clone()), None);
        let steps = json!({"type": "pattern", "features": ["Step"], "pattern": row});
        assert_eq!(copies(&steps, &[]), None);
    }

    #[test]
    fn a_pattern_of_one_step_has_a_known_number_of_copies_when_the_step_made_one_body() {
        let made = |steps: &[&str], layout: Value| json!({"type": "pattern", "features": steps, "pattern": layout});
        let circle = json!({"type": "circular", "count": "6", "angle": "360 deg"});
        let step = |name: &str, operation: &str, bodies: &[&str]| {
            json!({"type": "extrude", "name": name, "operation": operation,
                "body_names": bodies})
        };
        let before = [
            step("One", "new_body", &["A"]),
            step("Two", "new_body", &["B", "C"]),
            step("Cut", "cut", &["D"]),
        ];
        let pattern = made(&["One"], circle.clone());
        assert_eq!(copies(&pattern, &before), Some(5));
        let names = ["P", "Q", "R", "S", "T"].map(str::to_owned);
        assert_eq!(placed_names(&pattern, &names), names);
        for steps in [&["Two"][..], &["Cut"], &["One", "Two"], &["Other"], &[]] {
            assert_eq!(copies(&made(steps, circle.clone()), &before), None);
        }
        let mut holed = circle;
        holed["skip"] = json!([[[0, 2, 0]]]);
        assert_eq!(copies(&made(&["One"], holed), &before), None);
    }

    #[test]
    fn copies_a_later_combine_takes_together_get_names_without_a_replay() {
        use crate::history::made_together::tests::{step, stored, LEFT, RIGHT};
        let source = stored(&[(1, &[("left", -50.0), ("right", 50.0)])]);
        let model = |tools: &[&str]| {
            let row = |n: usize, kind: &str, value: Value| {
                json!({"id": step(n), "ordinal": n, "outputs": [], "definition": {
                    "kind": "operation", "value": {"kind": kind, "value": value}}})
            };
            let held = |bodies: Value| json!({"kind": "bodies", "value": {"bodies": bodies}});
            json!({"bodies": [], "features": [row(1, "pattern", json!({})),
                row(2, "combine", json!({"op": "join", "keep_tools": false, "operands": {
                    "target": held(json!(["o"])), "tools": held(json!(tools))}}))]})
        };
        let made = |count: &str| {
            json!({"type": "pattern", "features": [], "bodies": ["Seed"],
                "pattern": {"type": "rectangular", "count1": count}})
        };
        let names = |tools: &[&str], count: &str, version| {
            let model = model(tools);
            let mut ctx = Context::testing(&model);
            ctx.set_source(&source);
            ctx.target_version = version;
            let names = known_names(&model["features"][0], &made(count), &[], false, &mut ctx);
            assert_eq!(ctx.body_groups.len(), usize::from(names.is_some()));
            names
        };
        let new = crate::SolidCraftVersion::V0_69_0;
        assert_eq!(
            names(&[LEFT, RIGHT], "3", new).unwrap(),
            ["Body 1", "Body 2"]
        );
        // One of them alone, another number of copies, or a target without the names.
        assert_eq!(names(&[LEFT], "3", new), None);
        assert_eq!(names(&[LEFT, RIGHT], "4", new), None);
        let old = crate::SolidCraftVersion::V0_68_0;
        assert_eq!(names(&[LEFT, RIGHT], "3", old), None);
    }

    #[test]
    fn a_mapped_body_pattern_names_only_the_copies_it_knows() {
        use crate::history::made_together::tests::{step, stored, LEFT, RIGHT};
        let run = |made: &[(&str, f64)], tools: &[&str], keep: bool, unnamed: bool| {
            let source = stored(&[(1, made)]);
            let row = |n: usize, kind: &str, value: Value| {
                json!({"id": step(n), "ordinal": n, "outputs": [], "definition": {
                    "kind": "operation", "value": {"kind": kind, "value": value}}})
            };
            let held = |bodies: Value| json!({"kind": "bodies", "value": {"bodies": bodies}});
            let definition = json!({"seeds": [{"kind": "bodies",
                    "value": {"kind": "bodies", "value": ["seed"]}}],
                "pattern": {"kind": "linear", "direction": {"x": 1.0, "y": 0.0, "z": 0.0},
                    "spacing": 20.0, "count": made.len() + 1, "omitted_instances": [],
                    "symmetric": false}});
            let model = json!({
                "bodies": [{"id": LEFT, "name": "Left"}, {"id": RIGHT, "name": "Body 1"}],
                "features": [row(1, "pattern", definition.clone()),
                    row(2, "combine", json!({"op": "cut", "keep_tools": keep, "operands": {
                        "target": held(json!(["o"])), "tools": held(json!(tools))}}))]});
            let mut ctx = Context::testing(&model);
            ctx.set_source(&source);
            ctx.target_version = crate::SolidCraftVersion::V0_69_0;
            ctx.named_bodies
                .push(("seed".to_owned(), "Seed".to_owned()));
            ctx.unnamed_bodies = unnamed;
            let out = map(
                &model["features"][0],
                &definition,
                &mut ctx,
                &mut Vec::new(),
            )
            .unwrap();
            let bound = ctx.named_bodies.iter().skip(1).cloned().collect::<Vec<_>>();
            (out["body_names"].clone(), bound, ctx.unnamed_bodies)
        };
        let two = [("left", -50.0), ("right", 50.0)];
        // The source's names could go to the wrong copy, so neither is used, nor taken by another.
        let (names, bound, open) = run(&two, &[LEFT, RIGHT], true, false);
        assert_eq!((names, open), (json!(["Body 2", "Body 3"]), false));
        assert!(bound.is_empty());
        // One of two copies, which only a replay could show.
        let (names, _, open) = run(&two, &[LEFT], true, false);
        assert_eq!((names, open), (Value::Null, true));
        // The only copy is certain, and so is its name, unless SolidCraft named a body before it.
        for (unnamed, name) in [(false, "Left"), (true, "Body 2")] {
            let (names, bound, open) = run(&two[..1], &[LEFT], true, unnamed);
            assert_eq!((names, open), (json!([name]), unnamed));
            assert_eq!(bound, [(LEFT.to_owned(), name.to_owned())]);
        }
        // SolidCraft would cut off a space at the end, and no later step would find the name.
        assert!(!crate::history::made_together::kept_by_pattern("Left "));
        // Nothing picks it.
        let (names, _, open) = run(&two[..1], &["o"], true, false);
        assert_eq!((names, open), (Value::Null, true));
    }

    #[test]
    fn a_mapped_pattern_of_a_step_names_its_copies_as_one_of_the_body_does() {
        use crate::history::made_together::tests::{step, stored, LEFT, RIGHT};
        let seed = ("seed", -150.0);
        let run = |copies: &[(&str, f64)], tools: &[&str], operation: &str| {
            let after: Vec<(&str, f64)> = std::iter::once(seed).chain(copies.to_vec()).collect();
            let source = stored(&[(1, &[seed]), (2, &after)]);
            let row = |n: usize, kind: &str, value: Value| {
                json!({"id": step(n), "ordinal": n, "outputs": [], "definition": {
                    "kind": "operation", "value": {"kind": kind, "value": value}}})
            };
            let held = |bodies: Value| json!({"kind": "bodies", "value": {"bodies": bodies}});
            let definition = json!({"seeds": [{"kind": "feature", "value": step(1)}],
                "pattern": {"kind": "linear", "direction": {"x": 1.0, "y": 0.0, "z": 0.0},
                    "spacing": 20.0, "count": copies.len() + 1, "omitted_instances": [],
                    "symmetric": false}});
            let model = json!({
                "bodies": [{"id": LEFT, "name": "Left"}, {"id": RIGHT, "name": "Right"}],
                "features": [row(1, "extrude", json!({})), row(2, "pattern", definition.clone()),
                    row(3, "combine", json!({"op": "cut", "keep_tools": true, "operands": {
                        "target": held(json!(["o"])), "tools": held(json!(tools))}}))]});
            let mut ctx = Context::testing(&model);
            ctx.set_source(&source);
            ctx.target_version = crate::SolidCraftVersion::V0_69_0;
            ctx.feature_names.insert(step(1), "Block".to_owned());
            let mut before = vec![json!({"id": 1, "type": "extrude", "name": "Block",
                "operation": operation, "body_names": ["Seed"]})];
            let out = map(&model["features"][1], &definition, &mut ctx, &mut before).unwrap();
            assert_eq!(out["features"], json!(["Block"]));
            (out["body_names"].clone(), ctx.unnamed_bodies)
        };
        let two = [("left", -50.0), ("right", 50.0)];
        // All copies together, the only copy, and one of two, which only a replay could show.
        let all = run(&two, &[LEFT, RIGHT], "new_body");
        assert_eq!(all, (json!(["Body 1", "Body 2"]), false));
        let only = run(&two[..1], &[LEFT], "new_body");
        assert_eq!(only, (json!(["Left"]), false));
        let one = run(&two, &[LEFT], "new_body");
        assert_eq!(one, (Value::Null, true));
        // A repeated cut makes no bodies to name.
        assert_eq!(run(&two, &[LEFT, RIGHT], "cut").0, Value::Null);
    }

    #[test]
    fn linear_patterns_become_rectangular() {
        let linear = json!({"kind": "linear", "direction": {"x": 2.0, "y": 0.0, "z": 0.0}, "spacing": 20.0, "count": 3, "second": {"direction": {"x": 0.0, "y": 1.0, "z": 0.0}, "spacing": 15.0, "count": 2, "symmetric": false}, "omitted_instances": [], "symmetric": false});
        assert_eq!(
            layout(Some(&linear)).unwrap(),
            json!({"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "3",
                   "spacing1": "20 mm", "dir2": [0.0, 1.0, 0.0], "count2": "2",
                   "spacing2": "15 mm"})
        );
        let mut skipping = linear.clone();
        skipping["omitted_instances"] = json!([[2, 0], [1, 1]]);
        assert_eq!(
            layout(Some(&skipping)).unwrap()["skip"],
            json!([[[0, 1, 1]], [[0, 2, 0]]])
        );
        for (index, why) in [
            (json!([0, 0]), "skip their original"),
            (json!([3, 0]), "outside its own layout"),
            (json!([1, 2]), "outside its own layout"),
            (json!([-1, 0]), "outside its own layout"),
            (json!([1]), "malformed"),
        ] {
            skipping["omitted_instances"] = json!([index]);
            let refused = layout(Some(&skipping)).unwrap_err();
            assert!(refused.contains(why), "{refused}");
        }
        skipping["omitted_instances"] = json!([[1, 1]]);
        skipping["second"]["symmetric"] = json!(true);
        let refused = layout(Some(&skipping)).unwrap_err();
        assert!(refused.contains("both sides"), "{refused}");
        skipping["second"]["symmetric"] = json!(false);
        skipping["omitted_instances"] = json!([]);
        assert_eq!(layout(Some(&skipping)), layout(Some(&linear)));
    }

    #[test]
    fn symmetric_directions_are_centered_on_the_original() {
        let mut symmetric = json!({"kind": "linear", "direction": {"x": -1.0, "y": 0.0, "z": 0.0},
            "spacing": 2.0, "count": 4, "symmetric": true,
            "second": {"direction": {"x": 0.0, "y": 1.0, "z": 0.0}, "spacing": 3.0, "count": 3,
                "symmetric": true}});
        assert_eq!(
            layout(Some(&symmetric)).unwrap(),
            json!({"type": "rectangular", "dir1": [-1.0, 0.0, 0.0], "count1": "4",
                   "spacing1": "2 mm", "alignment": "center", "dir2": [0.0, 1.0, 0.0],
                   "count2": "3", "spacing2": "3 mm", "alignment2": "center"})
        );
        symmetric["symmetric"] = json!(false);
        symmetric["second"]["symmetric"] = json!(false);
        let one_sided = layout(Some(&symmetric)).unwrap();
        assert!(one_sided.get("alignment").is_none() && one_sided.get("alignment2").is_none());

        let stage = |x: f64, y: f64, symmetric: bool| {
            json!({"pattern": {"kind": "linear", "direction": {"x": x, "y": y, "z": 0.0},
                "spacing": 2.0, "count": 3, "symmetric": symmetric}})
        };
        let composite = json!({"kind": "composite",
            "stages": [stage(1.0, 0.0, false), stage(0.0, 1.0, true)]});
        assert_eq!(
            layout(Some(&composite)).unwrap(),
            json!({"type": "rectangular", "dir1": [1.0, 0.0, 0.0], "count1": "3",
                   "spacing1": "2 mm", "dir2": [0.0, 1.0, 0.0], "count2": "3",
                   "spacing2": "2 mm", "alignment2": "center"})
        );
    }

    #[test]
    fn circular_patterns_keep_their_span_and_total_count() {
        let circular = |angle: f64, count: u32| {
            json!({"kind": "circular",
            "axis_origin": {"x": 0.0, "y": 0.0, "z": 0.0},
            "axis_dir": {"x": 0.0, "y": 0.0, "z": 2.0}, "angle": angle, "count": count})
        };
        for (angle, expected) in [
            (TAU / 4.0, "90 deg"),
            (TAU / 2.0, "180 deg"),
            (TAU, "360 deg"),
            (TAU + FULL_TURN / 2.0, "360 deg"),
            (TAU * 1.25, "450 deg"),
        ] {
            for count in [1, 2, 3, 6] {
                assert_eq!(
                    layout(Some(&circular(angle, count))).unwrap(),
                    json!({"type": "circular", "origin": [0.0, 0.0, 0.0],
                        "axis": [0.0, 0.0, 1.0], "count": count.to_string(), "angle": expected})
                );
            }
        }
        for angle in [0.0, -1.0, f64::MAX] {
            assert_eq!(
                layout(Some(&circular(angle, 3))).unwrap_err(),
                "its angle is malformed"
            );
        }
        assert!(layout(Some(&circular(TAU / 4.0, 0))).is_err());
        assert!(layout(Some(&json!({"kind": "linear", "spacing": 1.0, "count": 2, "omitted_instances": [], "symmetric": false}))).is_err());
    }
    #[test]
    fn a_whole_turn_keeps_every_instance_and_a_first_to_last_turn_repeats_the_seed() {
        let axis = json!({"x": 0.0, "y": 0.0, "z": 1.0});
        let origin = json!({"x": 0.0, "y": 0.0, "z": 0.0});
        // Six instances spread over the whole turn are 60 degrees apart.
        let spread = json!({"kind": "circular", "axis_origin": origin, "axis_dir": axis,
            "angle": TAU, "count": 6});
        assert!(!repeated_endpoint(Some(&spread)));
        let mapped = layout(Some(&spread)).unwrap();
        assert_eq!(mapped["count"], "6");
        assert_eq!(mapped["angle"], "360 deg");
        // Six from the first to the last over a turn are 72 degrees apart, and the sixth is
        // on the seed. A source that means the spread above must not state this.
        let angles: Vec<f64> = (0..6_u32).map(|i| TAU / 5.0 * f64::from(i)).collect();
        let ends = json!({"kind": "circular_angles", "axis_origin": origin, "axis_dir": axis,
            "angles": angles});
        assert!(repeated_endpoint(Some(&ends)));
        let mapped = layout(Some(&ends)).unwrap();
        assert_eq!(mapped["count"], "5");
        assert_eq!(mapped["angle"], "360 deg");
    }

    #[test]
    fn a_circular_pattern_leaves_out_what_its_source_skips() {
        let around = |kind: &str, extra: Value| {
            let mut pattern = json!({"kind": kind, "axis_origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                "axis_dir": {"x": 0.0, "y": 0.0, "z": 1.0}, "omitted_instances": [[1], [3]]});
            for (key, value) in extra.as_object().unwrap() {
                pattern[key] = value.clone();
            }
            pattern
        };
        let skip = json!([[[0, 1, 0]], [[0, 3, 0]]]);
        let whole = layout(Some(&around("circular", json!({"angle": TAU, "count": 4})))).unwrap();
        assert_eq!(whole["skip"], skip);
        assert_eq!(whole["count"], "4");
        // The fourth place of this turn is the original's own, which SolidCraft's turn leaves out.
        let third = TAU / 3.0;
        let closing = around(
            "circular_angles",
            json!({"angles": [0.0, third, 2.0 * third, TAU]}),
        );
        let closing = layout(Some(&closing)).unwrap();
        assert_eq!(closing["count"], "3");
        assert_eq!(closing["skip"], json!([[[0, 1, 0]]]));
        let part = around("circular_angles", json!({"angles": [0.0, 0.5, 1.0, 1.5]}));
        assert_eq!(layout(Some(&part)).unwrap()["skip"], skip);
        let short = around("circular", json!({"angle": TAU, "count": 3}));
        assert!(layout(Some(&short)).unwrap_err().contains("outside"));
    }

    #[test]
    fn patterns_cadmpeg_does_not_decode_say_so() {
        let model = json!({});
        let reason = |definition: Value| {
            let mut ctx = Context::testing(&model);
            map(
                &json!({"name": "Pattern"}),
                &definition,
                &mut ctx,
                &mut Vec::new(),
            )
            .unwrap_err()
        };
        assert_eq!(
            reason(json!({"seeds": [], "pattern": {"kind": "unresolved", "form": "linear"}})),
            "cadmpeg does not decode what it repeats or how yet"
        );
        assert_eq!(
            reason(json!({"seeds": [], "pattern": {"kind": "linear"}})),
            "it patterns nothing: cadmpeg supplied no seed features or bodies; resolving the pattern operands is not supported yet"
        );
        // A resolved mirror plane does not identify the geometry to repeat.
        assert_eq!(
            reason(json!({"seeds": [], "pattern": {"kind": "mirror",
                "plane": {"kind": "datum", "value": "plane:1"}}})),
            "it patterns nothing: cadmpeg supplied no seed features or bodies; resolving the pattern operands is not supported yet"
        );
        assert_eq!(
            reason(
                json!({"seeds": [{"kind": "faces", "value": {"kind": "native", "value": "n"}}],
                "pattern": {"kind": "circular"}})
            ),
            "patterns of faces are not supported yet: SolidCraft patterns repeat whole features or bodies"
        );
        assert_eq!(
            layout(Some(&json!({"kind": "unresolved", "form": "mirror"}))).unwrap_err(),
            "cadmpeg does not decode its mirror pattern layout yet"
        );
    }
}

#[cfg(test)]
mod multiple_sweep_tests {
    use super::*;

    #[test]
    fn patterns_and_mirrors_expand_the_complete_source_feature() {
        for pattern in [
            json!({"kind":"linear","direction":{"x":1.0,"y":0.0,"z":0.0},"spacing":4.0,"count":3,"symmetric":false,"omitted_instances":[]}),
            json!({"kind":"mirror","plane_origin":{"x":0.0,"y":0.0,"z":0.0},"plane_normal":{"x":1.0,"y":0.0,"z":0.0}}),
        ] {
            let wire = Value::Null;
            let mut ctx = Context::testing(&wire);
            ctx.feature_names.insert("source".into(), "Sweep".into());
            ctx.pattern_features
                .insert("source".into(), vec!["First sweep".into(), "Sweep".into()]);
            let result = map(
                &json!({"id":"copies","name":"Copies"}),
                &json!({"seeds":[{"kind":"feature","value":"source"}],"pattern":pattern}),
                &mut ctx,
                &mut Vec::new(),
            )
            .unwrap();
            assert_eq!(
                result.get("features"),
                Some(&json!(["First sweep", "Sweep"]))
            );
        }
    }
}
