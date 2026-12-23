//! Body splits whose native options the source does not explain.
//!
//! An unread option may choose which pieces a split keeps, so nothing the file states says
//! what the split leaves. Each reading (both pieces, or one of them) is replayed in SolidCraft
//! up to the split and compared with the bodies the source records right after it. The split
//! is kept only when exactly one reading matches; anything unmeasured keeps the refusal.

use super::{Check, Fit, Trial};
use crate::history::{
    captured_state, describe, operation, operation_kind, Context, History, Mapped,
};
use dutchman_core::{Model, Report, Severity};
use serde_json::{json, Value};

pub(in crate::history) const REFUSAL: &str = "split options are not read yet";

/// The refusal with the names of the options and settings that are not read.
pub(in crate::history) fn refusal(definition: &Value) -> String {
    let names = names(definition.get("unread_options"));
    if names.is_empty() {
        REFUSAL.to_owned()
    } else {
        format!("{REFUSAL}: {names}")
    }
}

fn names(options: Option<&Value>) -> String {
    options
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

/// Bodies in a recorded state, at most.
const MAX_BODIES: usize = 256;

/// Which pieces a reading of the split keeps. SolidCraft leaves the split body's own name on
/// the piece the plane's normal points to.
#[derive(Clone, Copy)]
enum Keep {
    Both,
    Front,
    Back,
}

pub(super) fn has_unread_options(feature: &Value) -> bool {
    operation_kind(feature) == Some("split_body")
        && operation(feature).get("unread_options").is_some()
}

/// The solid bodies the source holds right after `feature`: its one complete, current state
/// there in the active configuration, or, when it records none and no later feature builds
/// (`final_state`), its final geometry. `None` when neither says so without doubt.
pub(super) fn recorded(feature: &Value, ctx: &Context, final_state: bool) -> Option<Model> {
    use cadmpeg_ir::design::refs::{Evaluated, Member, Position};
    let source = ctx.source?;
    let ir = &source.ir;
    let id = feature.get("id")?.as_str()?;
    if source.assembly.is_some()
        || source.merge_bodies
        || ir.design.scopes.len() > 4096
        || ir.design.evaluations.len() > 100_000
    {
        return None;
    }
    let mut stated = ir.design.evaluations.iter().filter(|evaluation| {
        matches!(&evaluation.of,
            Evaluated::State(Position::After(Member::Feature(feature))) if feature.as_str() == id)
    });
    let geometry = if let Some(evaluation) = stated.next() {
        // A second state, even an empty or outdated one, leaves the result in doubt.
        if stated.next().is_some() {
            return None;
        }
        let mut scopes = ir
            .design
            .scopes
            .iter()
            .filter(|scope| scope.definition == evaluation.scope);
        let scope = scopes.next()?;
        if scopes.next().is_some() || scope.active_configuration != evaluation.configuration {
            return None;
        }
        captured_state(feature, ctx)?.records().clone()
    } else if final_state && ir.design.scopes.len() == 1 {
        ir.geometry.clone()
    } else {
        return None;
    };
    // Each body must be one solid piece, so the count of bodies is the count SolidCraft gives.
    let one_piece = |body: &cadmpeg_ir::topology::Body| {
        body.kind == cadmpeg_ir::topology::BodyKind::Solid
            && geometry
                .regions
                .iter()
                .filter(|region| region.body == body.id)
                .count()
                == 1
    };
    if geometry.bodies.is_empty()
        || geometry.bodies.len() > MAX_BODIES
        || !geometry.bodies.iter().all(one_piece)
    {
        return None;
    }
    let mut recorded = cadmpeg_ir::CadIr::empty();
    recorded.source.clone_from(&ir.source);
    recorded.tolerances.clone_from(&ir.tolerances);
    recorded.geometry = geometry;
    Some(Model {
        preview: None,
        ir: recorded.into(),
        fidelity: None,
        name: source.name.clone(),
        source_file: source.source_file.clone(),
        assembly: None,
        source_step: None,
        linked_copies: Default::default(),
        merge_bodies: false,
        openscad: None,
        configuration_geometry: Default::default(),
    })
}

/// Maps the split when exactly one reading of it matches `recorded`. A refusal leaves no trace
/// in the mapping: every reading works on its own copy.
pub(super) fn map(
    feature: &Value,
    ctx: &mut Context,
    report: &mut Report,
    history: &mut History,
    params: &[Value],
    recorded: Option<&Model>,
    check: &mut Check<'_>,
) -> Result<Mapped, String> {
    let refusal = || refusal(operation(feature));
    if !crate::VersionGate::MeasuredSplit.supported(ctx.target_version) {
        return Err(format!(
            "{} for SolidCraft older than 0.69 (target {})",
            refusal(),
            ctx.target_version.minor()
        ));
    }
    eprintln!("DIAG split recorded: {}", recorded.is_some());
    let recorded = recorded.ok_or_else(refusal)?;
    let mut candidate = feature.clone();
    let options = candidate
        .pointer_mut("/definition/value/value")
        .and_then(Value::as_object_mut)
        .and_then(|fields| fields.remove("unread_options"))
        .ok_or_else(refusal)?;
    // One recorded body cannot be both pieces, so only the single ones are tried.
    let readings: &[Keep] = if recorded.ir.geometry.bodies.len() == 1 {
        &[Keep::Front, Keep::Back]
    } else {
        &[Keep::Both, Keep::Front, Keep::Back]
    };
    let mut found = None;
    for keep in readings {
        let mut trial = Trial::map(&candidate, None, ctx, history, params, &mut None)
            .ok_or_else(refusal)
            .inspect_err(|_| eprintln!("DIAG split trial not mapped"))?;
        keep_side(&mut trial, feature, *keep).ok_or_else(refusal)?;
        match check.recorded_fit(&trial.prefix, recorded) {
            Fit::Matches(_) if found.is_none() => found = Some(trial),
            Fit::Differs(_) => {}
            // Two readings match, or one could not be measured: no side is proven.
            Fit::Matches(_) | Fit::Unknown | Fit::Exhausted(_) => return Err(refusal()),
        }
    }
    let trial = found.ok_or_else(refusal)?;
    *ctx = trial.ctx;
    history.features = trial.preceding;
    report.append(trial.notes);
    let names = names(Some(&options));
    report.push_coded(
        Severity::Info,
        describe(feature),
        "history/split-options-unread",
        format!(
            "split options were not read: {names}; exactly one rebuilt result matched the recorded body count, volumes, boxes, and centers"
        ),
    );
    Ok(Mapped::Feature(trial.mapped))
}

/// Ends the trial by removing the piece this reading does not keep.
fn keep_side(trial: &mut Trial<'_>, source: &Value, keep: Keep) -> Option<()> {
    let front = trial.mapped.get("body")?.as_str()?.to_owned();
    let back = trial.mapped.pointer("/body_names/0")?.as_str()?.to_owned();
    let (kept, removed) = match keep {
        Keep::Both => return Some(()),
        Keep::Front => (front, back),
        Keep::Back => (back, front),
    };
    let mut remove = json!({"id": trial.ctx.id(), "name": "Remove split piece",
        "type": "remove", "suppressed": false, "bodies": [&removed]});
    let name = trial.ctx.unique_name(&remove, trial.prefix.features.iter());
    remove
        .as_object_mut()?
        .insert("name".to_owned(), json!(name));
    let split = std::mem::replace(&mut trial.mapped, remove.clone());
    trial.ctx.extra.push(split);
    trial.prefix.features.push(remove);
    trial.prefix.next_id = trial.ctx.next_id;
    trial.ctx.named_bodies.retain(|(_, name)| *name != removed);
    trial
        .ctx
        .generated_bodies
        .retain(|(_, name)| *name != removed);
    // The one result the source names is the piece that is left.
    if let Some([output]) = source
        .get("outputs")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        let output = output.as_str()?;
        trial.ctx.named_bodies.retain(|(id, _)| id != output);
        trial.ctx.named_bodies.push((output.to_owned(), kept));
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{datum, infer::Measure};

    /// Answers each comparison with the next fit, and counts them.
    struct Answers(std::collections::VecDeque<Fit>);

    impl super::super::Host for Answers {
        fn fit(
            &mut self,
            _: &History,
            _: Option<&[crate::verify::StoredBody]>,
            _: bool,
            _: bool,
        ) -> Fit {
            Fit::Unknown
        }

        fn recorded_fit(&mut self, _: &History, _: &Model) -> Fit {
            self.0.pop_front().unwrap()
        }
    }

    fn matched() -> Fit {
        Fit::Matches(Measure {
            against: dutchman_core::InferredAgainst::StoredBodies,
            deviation: None,
        })
    }

    fn differs() -> Fit {
        Fit::Differs("a body's box differs".to_owned())
    }

    fn cube() -> Model {
        Model {
            preview: None,
            ir: cadmpeg_ir::examples::unit_cube().unwrap().into(),
            fidelity: None,
            name: "cube".to_owned(),
            source_file: None,
            assembly: None,
            source_step: None,
            linked_copies: Default::default(),
            merge_bodies: false,
            openscad: None,
            configuration_geometry: Default::default(),
        }
    }

    fn split() -> Value {
        json!({"id":"split", "name":"Split", "outputs":["left"],
            "definition":{"kind":"operation","value":{"kind":"split_body","value":{
                "targets":{"kind":"bodies","value":["body"]},
                "tool":{"kind":"plane","value":{"plane":"plane"}},
                "unread_options":["test:side"]}}}})
    }

    fn context(model: &Value) -> Context<'_> {
        let mut ctx = Context::testing(model);
        ctx.target_version = crate::SolidCraftVersion::V0_69_0;
        ctx.named_bodies.push(("body".into(), "Block".into()));
        ctx.planes.insert(
            "plane".into(),
            datum::Frame {
                origin: [0.0, 0.0, 5.0],
                normal: [0.0, 0.0, 1.0],
                x: [1.0, 0.0, 0.0],
            },
        );
        ctx
    }

    #[test]
    fn anything_but_one_proven_side_is_refused_without_a_trace() {
        let model = json!({"features":[],"bodies":[]});
        let cube = cube();
        for (recorded, fits) in [
            (None, vec![]),
            (Some(&cube), vec![matched(), matched()]),
            (Some(&cube), vec![matched(), Fit::Unknown]),
            (Some(&cube), vec![Fit::Unknown]),
            (Some(&cube), vec![Fit::Exhausted("limit".to_owned())]),
            (Some(&cube), vec![differs(), differs()]),
        ] {
            let mut ctx = context(&model);
            let (next, names) = (ctx.next_id, ctx.named_bodies.clone());
            let mut history = History::default();
            let mut report = Report::default();
            let mut answers = Answers(fits.into());
            let result = map(
                &split(),
                &mut ctx,
                &mut report,
                &mut history,
                &[],
                recorded,
                &mut answers,
            );
            assert!(matches!(result, Err(why) if why.starts_with(REFUSAL)));
            assert!(answers.0.is_empty());
            assert_eq!(ctx.next_id, next);
            assert_eq!(ctx.named_bodies, names);
            assert!(ctx.extra.is_empty());
            assert!(history.features.is_empty());
            assert!(report.losses().is_empty());
        }
    }

    #[test]
    fn the_one_matching_side_is_kept_and_named() {
        let model = json!({"features":[],"bodies":[]});
        for (fits, kept, removed) in [
            (vec![matched(), differs()], "Block", "Block (split)"),
            (vec![differs(), matched()], "Block (split)", "Block"),
        ] {
            let mut ctx = context(&model);
            let mut report = Report::default();
            let result = map(
                &split(),
                &mut ctx,
                &mut report,
                &mut History::default(),
                &[],
                Some(&cube()),
                &mut Answers(fits.into()),
            );
            let Ok(Mapped::Feature(remove)) = result else {
                panic!("the proven split was refused");
            };
            assert_eq!(remove["type"], "remove");
            assert_eq!(remove["bodies"], json!([removed]));
            assert_eq!(ctx.extra.len(), 1);
            assert_eq!(ctx.extra[0]["type"], "split");
            assert_eq!(ctx.named_bodies, vec![("left".to_owned(), kept.to_owned())]);
            let note = &report.losses()[0];
            assert_eq!(note.code.as_deref(), Some("history/split-options-unread"));
            assert_eq!(note.severity, Severity::Info);
            assert!(note.detail.contains("test:side"), "{}", note.detail);
        }
    }

    #[test]
    fn a_kept_side_is_found_beside_another_recorded_body() {
        let model = json!({"features":[],"bodies":[]});
        let mut two = cube();
        let other = two.ir.geometry.bodies[0].clone();
        two.ir.geometry.bodies.push(other);
        for (fits, types) in [
            (vec![differs(), differs(), matched()], ("remove", 1)),
            (vec![matched(), differs(), differs()], ("split", 0)),
        ] {
            let mut ctx = context(&model);
            let result = map(
                &split(),
                &mut ctx,
                &mut Report::default(),
                &mut History::default(),
                &[],
                Some(&two),
                &mut Answers(fits.into()),
            );
            let Ok(Mapped::Feature(last)) = result else {
                panic!("the proven split was refused");
            };
            assert_eq!((last["type"].as_str().unwrap(), ctx.extra.len()), types);
        }
    }

    #[test]
    fn an_older_target_is_refused_by_name_without_a_comparison() {
        let model = json!({"features":[],"bodies":[]});
        let mut ctx = context(&model);
        ctx.target_version = crate::SolidCraftVersion::V0_52_0;
        let result = map(
            &split(),
            &mut ctx,
            &mut Report::default(),
            &mut History::default(),
            &[],
            Some(&cube()),
            &mut Answers(Default::default()),
        );
        assert!(matches!(result, Err(why) if why.contains("older than 0.69")));
    }

    #[test]
    fn a_split_never_maps_its_unread_options_without_the_comparison() {
        let model = json!({"features":[],"bodies":[]});
        let mut ctx = context(&model);
        let feature = split();
        let result = crate::history::modify::split(&feature, operation(&feature), &mut ctx);
        assert_eq!(result, Err(format!("{REFUSAL}: test:side")));
    }
}
