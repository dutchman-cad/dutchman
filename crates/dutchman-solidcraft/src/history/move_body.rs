//! Rigid motions and copies of whole bodies, by CADIR's resolved transform and earlier body
//! identities.
//!
//! SolidCraft rotates about the world origin, then translates. Fold an explicit
//! CADIR pivot into the translation as t + p - R p.
//!
//! A motion the source leaves open is read from the bodies stored right before and right after
//! the step, and a step that makes several copies pairs each stored new body with the source it
//! is a copy of. Each copy is a feature of its own, so its name is never a guess.

use std::collections::{BTreeMap, BTreeSet};

use dutchman_core::design_history::motion::Motion;
use dutchman_core::{Report, Severity};
use serde_json::{json, Value};

use super::sketch::{cross, dot, number, v3};
use super::{describe, modify, name, Context};

/// Why a move without a stated motion is refused when the stored bodies do not show it.
const UNRESOLVED: &str = "its body translation is not resolved; unresolved point-to-point motion is not supported yet";

/// A motion as SolidCraft takes it: a turn about an axis through the world origin, by an angle
/// in radians, and then a translation.
struct Moved {
    turn: Option<([f64; 3], f64)>,
    translation: [f64; 3],
}

impl Moved {
    /// The motion `definition` states; `None` when the source leaves it open.
    fn stated(definition: &Value) -> Result<Option<Self>, String> {
        let Some(mut translation) = v3(definition.get("translation")) else {
            return Ok(None);
        };
        let mut turn = None;
        if let Some(rotation) = definition.get("rotation").filter(|v| !v.is_null()) {
            let pivot = v3(rotation.get("origin")).ok_or("its rotation pivot is not resolved")?;
            let axis = v3(rotation.get("direction")).ok_or("its rotation axis is not resolved")?;
            let [x, y, z] = axis;
            let norm = x.hypot(y).hypot(z);
            if !norm.is_finite() || norm == 0.0 {
                return Err("its rotation axis has no finite direction".into());
            }
            let axis = axis.map(|v| v / norm);
            let angle =
                number(rotation.get("angle")).ok_or("its rotation angle is not resolved")?;
            let (sin, cos) = angle.sin_cos();
            let perpendicular = cross(axis, pivot);
            let parallel = dot(axis, pivot) * (1.0 - cos);
            for (((t, p), k), c) in translation
                .iter_mut()
                .zip(pivot)
                .zip(axis)
                .zip(perpendicular)
            {
                *t += p - (p * cos + c * sin + k * parallel);
            }
            turn = Some((axis, angle));
        }
        if translation.iter().any(|v| !v.is_finite()) {
            return Err("its body transform exceeds finite coordinates".into());
        }
        Ok(Some(Self { turn, translation }))
    }

    fn of(motion: &Motion) -> Result<Self, String> {
        Ok(Self {
            turn: motion.turn()?,
            // Adding zero drops the sign of a negative one.
            translation: motion.translation().map(|v| v + 0.0),
        })
    }

    fn motion(&self) -> Result<Motion, String> {
        Motion::new(self.turn, self.translation)
            .ok_or_else(|| "its body transform exceeds finite coordinates".into())
    }

    /// This motion `times` over. The angle is multiplied and not read back from the turned
    /// axes, so that several copies keep the stated angle and may go round more than once.
    fn repeated(&self, times: u32) -> Result<Self, String> {
        let once = self.motion()?;
        let mut all = once.clone();
        for _ in 1..times {
            all = all.then(&once);
        }
        Ok(Self {
            turn: self.turn.map(|(axis, angle)| (axis, angle * f64::from(times))),
            translation: if times == 1 {
                self.translation
            } else {
                all.translation().map(|v| v + 0.0)
            },
        })
    }

    /// The feature that moves `bodies` this way, or copies them.
    fn written(&self, title: Option<&str>, bodies: &[String], copy: bool, id: u64) -> Value {
        let mut out = json!({
            "id": id, "name": title.map(str::to_owned).unwrap_or_else(|| format!("Move{id}")),
            "type": "move", "suppressed": false, "bodies": bodies,
            "translate": self.translation.map(|v| format!("{v} mm")), "copy": copy,
        });
        if let (Some((axis, angle)), Some(fields)) = (self.turn, out.as_object_mut()) {
            fields.insert("rotate_axis".into(), json!(axis));
            fields.insert("angle".into(), json!(format!("{angle} rad")));
        }
        out
    }
}

/// The motion a move's `definition` states, or `None` when it states none that can be used.
pub(super) fn stated(definition: &Value) -> Option<Motion> {
    Moved::stated(definition).ok()??.motion().ok()
}

/// How many copies of each body a move makes; none for one that moves the bodies themselves.
pub(super) fn copies(definition: &Value) -> u64 {
    definition
        .get("copies")
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

/// The body ids a move selects, however the selection states them.
pub(super) fn selected(definition: &Value) -> Option<&Vec<Value>> {
    match definition.pointer("/bodies/kind").and_then(Value::as_str)? {
        "resolved" | "historical" => definition.pointer("/bodies/value/bodies"),
        "bodies" => definition.pointer("/bodies/value"),
        _ => None,
    }?
    .as_array()
}

pub(super) fn map(
    feature: &Value,
    definition: &Value,
    ctx: &mut Context,
    preceding: &[Value],
    report: &mut Report,
) -> Result<Value, String> {
    if !crate::VersionGate::MoveBody.supported(ctx.target_version) {
        return Err("body moves require SolidCraft 0.45 or newer; choose a newer target to keep this feature editable".into());
    }
    let copies = copies(definition);
    let bodies = modify::body_names(
        feature,
        definition
            .get("bodies")
            .ok_or("its moved bodies are not given")?,
        ctx,
    )?;
    if bodies.iter().collect::<BTreeSet<_>>().len() != bodies.len() {
        return Err("it selects one moved body twice".into());
    }
    // An import carrying `_bodies` restates final geometry. Its body is already
    // moved; only a captured historical import (`_step`) supplies an input here.
    if preceding.iter().any(|earlier| {
        earlier.get("_bodies").is_some()
            && earlier
                .get("body_names")
                .and_then(Value::as_array)
                .is_some_and(|names| {
                    names
                        .iter()
                        .filter_map(Value::as_str)
                        .any(|name| bodies.iter().any(|body| body == name))
                })
    }) {
        return Err("its moved body is available only in the final geometry; moving it without a captured pre-move body is not supported yet".into());
    }
    let (moved, from_states) = match Moved::stated(definition)? {
        Some(moved) => (moved, false),
        None if copies > 0 => return Err(UNRESOLVED.into()),
        None => (
            Moved::of(&stored_motion(feature, definition, ctx)?)?,
            true,
        ),
    };
    let title = name(feature);
    let mapped = if copies == 0 {
        moved.written(title, &bodies, false, ctx.id())
    } else {
        copied(feature, definition, &bodies, &moved, copies, ctx)?
    };
    if from_states {
        report.push_coded(
            Severity::Info,
            describe(feature),
            "history/move-read-from-states",
            "The file doesn't state both points of this move. Its motion was read from the \
             bodies stored right before and right after it, and every vertex agrees",
        );
    }
    Ok(mapped)
}

/// The motion the bodies stored around a move show, the same one for each body it moves.
fn stored_motion(feature: &Value, definition: &Value, ctx: &Context) -> Result<Motion, String> {
    let (Some(id), Some(states)) = (feature.get("id").and_then(Value::as_str), ctx.states())
    else {
        return Err(UNRESOLVED.into());
    };
    let refused = |why: String| format!("{UNRESOLVED}: {why}");
    let mut motion = match definition.get("stated_result").filter(|v| !v.is_null()) {
        Some(result) => {
            let rows = serde_json::from_value(result.clone())
                .map_err(|_| refused("its stated result is not a 3 by 4 matrix".into()))?;
            Some(Motion::from_rows(rows).map_err(refused)?)
        }
        None => None,
    };
    for body in selected(definition).into_iter().flatten() {
        let body = body.as_str().ok_or(UNRESOLVED)?;
        // The motion of the first body has to be the motion of all of them.
        motion = Some(
            states
                .body_motion(id, body, motion.as_ref())
                .map_err(refused)?,
        );
    }
    motion.ok_or_else(|| UNRESOLVED.into())
}

/// The copies a move makes: one feature for each, the last of them returned and the others in
/// `ctx.extra`.
fn copied(
    feature: &Value,
    definition: &Value,
    bodies: &[String],
    moved: &Moved,
    copies: u64,
    ctx: &mut Context,
) -> Result<Value, String> {
    // One copy of one body is the one body the step puts out. Everything else is paired by the
    // stored states.
    if let ([source], 1, Some(output)) = (bodies, copies, sole_output(feature, ctx)) {
        let own = ctx.row("bodies", &output).and_then(|row| row.get("name"));
        let own = own.and_then(Value::as_str).map(str::to_owned);
        let copy = free_name(own.as_deref(), source, &BTreeSet::new(), ctx);
        let mut out = moved.written(name(feature), bodies, true, ctx.id());
        name_copy(&mut out, &copy);
        ctx.named_bodies.push((output, copy));
        return Ok(out);
    }
    let unpaired = |why: &str| {
        format!("a move that makes several copies, or copies several bodies, needs stored bodies that show which copy belongs to which body: {why}")
    };
    let id = feature.get("id").and_then(Value::as_str);
    let (Some(id), Some(states)) = (id, ctx.states()) else {
        return Err(unpaired("the source stores none for this step"));
    };
    let sources: Vec<&str> = selected(definition)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if sources.len() != bodies.len() {
        return Err(unpaired("its copied bodies are not all identified"));
    }
    let count = u32::try_from(copies).map_err(|_| unpaired("it states too many copies"))?;
    let found = states
        .body_copies(id, &sources, &moved.motion()?, count)
        .map_err(|why| unpaired(&why))?;
    // What the step puts out and no earlier step named has to be among the copies.
    let known: BTreeSet<&str> = found.iter().map(|copy| copy.body.as_str()).collect();
    if unnamed_outputs(feature, ctx).any(|output| !known.contains(output)) {
        return Err(unpaired("it puts out a body that is none of the copies"));
    }
    if known
        .iter()
        .any(|copy| ctx.named_bodies.iter().any(|(named, _)| named == copy))
    {
        return Err(unpaired("an earlier step already made one of the copies"));
    }
    let mut steps: BTreeMap<u32, Moved> = BTreeMap::new();
    let mut taken = BTreeSet::new();
    let mut named = Vec::new();
    for copy in &found {
        let source = bodies
            .get(copy.source)
            .ok_or_else(|| unpaired("a copy has no source"))?;
        if let std::collections::btree_map::Entry::Vacant(step) = steps.entry(copy.times) {
            step.insert(moved.repeated(copy.times)?);
        }
        let own = ctx.row("bodies", &copy.body).and_then(|row| row.get("name"));
        let own = own.and_then(Value::as_str).or(copy.name.as_deref());
        let name = free_name(own, source, &taken, ctx);
        taken.insert(name.clone());
        named.push((copy, source, name));
    }
    let mut written = Vec::new();
    for (copy, source, body) in named {
        let step = steps
            .get(&copy.times)
            .ok_or_else(|| unpaired("a copy has no motion"))?;
        let mut out = step.written(name(feature), std::slice::from_ref(source), true, ctx.id());
        name_copy(&mut out, &body);
        ctx.named_bodies.push((copy.body.clone(), body));
        written.push(out);
    }
    let last = written
        .pop()
        .ok_or_else(|| unpaired("it makes no copy"))?;
    ctx.extra.extend(written);
    Ok(last)
}

/// SolidCraft names the copy by the feature's stored name when that name is free.
fn name_copy(out: &mut Value, copy: &str) {
    if let Some(fields) = out.as_object_mut() {
        fields.insert("body_names".into(), json!([copy]));
    }
}

/// The outputs of `feature` that no earlier step named.
fn unnamed_outputs<'v>(feature: &'v Value, ctx: &'v Context) -> impl Iterator<Item = &'v str> {
    feature
        .get("outputs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|output| !ctx.named_bodies.iter().any(|(id, _)| id == output))
}

/// The one body `feature` puts out, when it puts out no other and no earlier step named it.
fn sole_output(feature: &Value, ctx: &Context) -> Option<String> {
    let [output] = feature.get("outputs")?.as_array()?.as_slice() else {
        return None;
    };
    let output = output.as_str()?;
    unnamed_outputs(feature, ctx)
        .any(|unnamed| unnamed == output)
        .then(|| output.to_owned())
}

/// The source's own name for a copy, or else the name of the body it is a copy of, numbered
/// when that name is not free.
fn free_name(
    own: Option<&str>,
    source: &str,
    taken: &BTreeSet<String>,
    ctx: &Context,
) -> String {
    let base = own
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(source);
    let mut name = base.to_owned();
    let mut n = 2;
    while taken.contains(&name) || ctx.body_name_taken(&name) {
        name = format!("{base} ({n})");
        n += 1;
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_names_only_the_selected_earlier_bodies() {
        let model = json!({});
        let mut ctx = Context::testing(&model);
        ctx.named_bodies.extend([
            ("chosen".into(), "Chosen".into()),
            ("other".into(), "Other".into()),
        ]);
        let definition = json!({"bodies": {"kind": "bodies", "value": ["chosen"]},
            "translation": {"x": 3.0, "y": 0.0, "z": 0.0}});
        let moved = map(&json!({}), &definition, &mut ctx, &[], &mut Report::default()).unwrap();
        assert_eq!(moved["bodies"], json!(["Chosen"]));
        assert_eq!(ctx.named_bodies.len(), 2);
        let final_import =
            json!({"type": "import", "_bodies": ["chosen"], "body_names": ["Chosen"]});
        assert!(map(&json!({}), &definition, &mut ctx, &[final_import], &mut Report::default())
            .unwrap_err()
            .contains("pre-move body"));
        let captured = json!({"type": "import", "_step": "captured", "body_names": ["Chosen"]});
        assert!(map(&json!({}), &definition, &mut ctx, &[captured], &mut Report::default()).is_ok());
        let mut duplicated = definition;
        duplicated["bodies"]["value"] = json!(["chosen", "chosen"]);
        assert!(map(&json!({}), &duplicated, &mut ctx, &[], &mut Report::default())
            .unwrap_err()
            .contains("twice"));
    }

    #[test]
    fn a_copying_move_names_its_one_output() {
        let model = json!({});
        let mut ctx = Context::testing(&model);
        ctx.named_bodies.push(("body".into(), "Block".into()));
        let definition = json!({"bodies": {"kind": "bodies", "value": ["body"]},
            "copies": 1, "translation": {"x": 0.0, "y": 0.0, "z": 0.0}});
        let feature = json!({"outputs": ["copy"]});
        let moved = map(&feature, &definition, &mut ctx, &[], &mut Report::default()).unwrap();
        assert_eq!(moved["copy"], json!(true));
        assert_eq!(moved["bodies"], json!(["Block"]));
        assert_eq!(moved["body_names"], json!(["Block (2)"]));
        assert!(ctx
            .named_bodies
            .contains(&("copy".to_owned(), "Block (2)".to_owned())));
        // Every other copy needs the stored states, and this model has none.
        for (outputs, copies) in [
            // An earlier feature named this output, so it is not the copy.
            (json!(["copy"]), 1),
            (json!([]), 1),
            (json!(["a", "b"]), 1),
            (json!(["fresh"]), 2),
        ] {
            let mut definition = definition.clone();
            definition["copies"] = json!(copies);
            let error = map(
                &json!({"id": "move", "outputs": outputs}),
                &definition,
                &mut ctx,
                &[],
                &mut Report::default(),
            )
            .unwrap_err();
            assert!(error.contains("the source stores none"), "{error}");
        }
    }

    #[test]
    fn copies_repeat_the_turn_and_the_translation_together() {
        let definition = json!({"translation": {"x": 0.0, "y": 0.0, "z": 1.0},
            "rotation": {"origin": {"x": 10.0, "y": 0.0, "z": 0.0},
                "direction": {"x": 0.0, "y": 0.0, "z": 2.0},
                "angle": std::f64::consts::FRAC_PI_2}});
        let moved = Moved::stated(&definition).unwrap().unwrap();
        let start = [11.0, 0.0, 0.0];
        for (times, at) in [
            (1, [10.0, 1.0, 1.0]),
            (2, [9.0, 0.0, 2.0]),
            (4, [11.0, 0.0, 4.0]),
        ] {
            let copy = moved.repeated(times).unwrap();
            let (_, angle) = copy.turn.unwrap();
            assert!((angle - std::f64::consts::FRAC_PI_2 * f64::from(times)).abs() < 1e-12);
            let found = copy.motion().unwrap().point(start);
            for (found, at) in found.iter().zip(at) {
                assert!((found - at).abs() < 1e-9, "{times}: {found} is not {at}");
            }
        }
    }

    #[test]
    fn unresolved_or_unrepresentable_motion_never_becomes_a_zero_move() {
        let model = json!({});
        let mut ctx = Context::testing(&model);
        ctx.named_bodies.push(("body".into(), "Block".into()));
        let base = json!({"bodies": {"kind": "bodies", "value": ["body"]},
            "translation": {"x": 0.0, "y": 0.0, "z": 0.0}});
        let mut missing = base.clone();
        missing.as_object_mut().unwrap().remove("translation");
        assert!(map(&json!({}), &missing, &mut ctx, &[], &mut Report::default())
            .unwrap_err()
            .contains("point-to-point"));
        for rotation in [
            json!({"origin": {"x": 0.0, "y": 0.0, "z": 0.0},
                "direction": {"x": 0.0, "y": 0.0, "z": 0.0}, "angle": 1.0}),
            json!({"direction": {"x": 0.0, "y": 0.0, "z": 1.0}, "angle": 1.0}),
            json!({"origin": {"x": f64::MAX, "y": f64::MAX, "z": 0.0},
                "direction": {"x": 0.0, "y": 0.0, "z": 1.0}, "angle": std::f64::consts::PI}),
        ] {
            let mut definition = base.clone();
            definition["rotation"] = rotation;
            assert!(map(&json!({}), &definition, &mut ctx, &[], &mut Report::default()).is_err());
        }
    }
}
