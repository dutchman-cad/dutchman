//! Each rebuilt step against the solid the source stores right after it: the stored solid
//! measured from its own B-rep, the rebuilt one by rolling the written timeline back to the
//! step. The bodies are compared as the finished shape is ([`match_bodies`]).
use super::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::units::Tolerances;
use cadmpeg_measure::value::{BoxKind, Quantity};
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection, WorkProfile};
use dutchman_core::time::Instant;
use sha2::{Digest, Sha256};

/// The most faces a stored state may have to be measured: a larger one is not compared, so
/// one step cannot take over the conversion's time.
const FACE_LIMIT: usize = 20_000;

/// The most records a stored state may have to be told apart body by body.
const RECORD_LIMIT: usize = 500_000;

/// The bytes the measure may keep beyond the decoder's own allowance.
const INPUT_ALLOWANCE: u64 = 16 << 20;

pub(crate) const TOO_LARGE: &str = "the stored solid is too large to measure";
pub(crate) const NOT_SOLIDS: &str = "the stored state is not made of solids only";
pub(crate) const UNMEASURED: &str = "the stored solid could not be measured";
pub(crate) const NO_ANSWER: &str = "SolidCraft gave no measure of this step";
pub(crate) const OUT_OF_TIME: &str = "the time allowed for comparing steps ran out";
const REBUILT_UNMEASURED: &str = "the rebuilt bodies could not be measured";
const OTHER_SPLIT: &str = "the same material is split into bodies another way";

/// How a rebuilt step compares with the solid stored for it.
#[derive(Debug, PartialEq)]
pub(crate) enum StepShape {
    Equal,
    /// The reason gives the measures of both.
    Differs(String),
    NotCompared(&'static str),
}

/// One stored solid, in millimeters.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Solid {
    volume: f64,
    area: f64,
    min: [f64; 3],
    max: [f64; 3],
}

/// The measures of the bodies already measured, by what their records hold: a body one
/// step leaves alone is the same in the next step's state.
pub(crate) type Measures = HashMap<[u8; 32], Option<Solid>>;

/// The solids of a stored state, measured from its exact B-rep. An error says why the state
/// proves the step neither right nor wrong: it holds no body, a body other than a solid, or
/// a measure that is not available.
pub(crate) fn measure_state(
    records: &Topology,
    tolerances: Tolerances,
    memo: &mut Measures,
) -> Result<Vec<Solid>, &'static str> {
    if records.bodies.is_empty()
        || records
            .bodies
            .iter()
            .any(|body| body.kind != BodyKind::Solid)
    {
        return Err(NOT_SOLIDS);
    }
    if records.faces.len() > FACE_LIMIT {
        return Err(TOO_LARGE);
    }
    let keys = fingerprints(records).ok_or(TOO_LARGE)?;
    let new: Vec<_> = records
        .bodies
        .iter()
        .filter(|body| {
            keys.get(body.id.as_str())
                .is_some_and(|key| !memo.contains_key(key))
        })
        .map(|body| body.id.clone())
        .collect();
    if !new.is_empty() {
        measure_bodies(records, tolerances, new, &keys, memo).ok_or(UNMEASURED)?;
    }
    records
        .bodies
        .iter()
        .map(|body| *memo.get(keys.get(body.id.as_str())?)?)
        .collect::<Option<Vec<_>>>()
        .ok_or(UNMEASURED)
}

fn measure_bodies(
    records: &Topology,
    tolerances: Tolerances,
    bodies: Vec<cadmpeg_ir::ids::BodyId>,
    keys: &HashMap<String, [u8; 32]>,
    memo: &mut Measures,
) -> Option<()> {
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry = records.clone();
    ir.tolerances = tolerances;
    ir.finalize();
    let arena = DecodeArena::new();
    let ctx =
        DecodeContext::for_loaded_input(&arena, &DecodePolicy::service(), INPUT_ALLOWANCE).ok()?;
    let input = MeasureInput {
        ir: &ir,
        fidelity: None,
        geometry_transferred: true,
    };
    let options = MeasureOptions {
        work: WorkProfile::Service,
        ..MeasureOptions::default()
    };
    let selection = Selection {
        bodies,
        ..Selection::default()
    };
    let report = Measurer::new(input, options).measure(&ctx, &selection);
    ctx.finish_session().ok()?;
    for body in report.ok()?.bodies() {
        let Some(key) = keys.get(body.body().as_str()) else {
            continue;
        };
        let solid = (|| {
            let volume = match body.volume() {
                Some(Quantity::Measured(volume)) => volume.value().value.get(),
                _ => return None,
            };
            let area = match body.area() {
                Some(Quantity::Measured(area)) => area.value().value.get(),
                _ => return None,
            };
            let bbox = body.bbox().measured()?.value();
            if bbox.kind != BoxKind::Tight || !volume.is_finite() || volume <= NO_VOLUME {
                return None;
            }
            let (min, max) = (bbox.min.get(), bbox.max.get());
            Some(Solid {
                volume,
                area,
                min: [min.x, min.y, min.z],
                max: [max.x, max.y, max.z],
            })
        })();
        memo.insert(*key, solid);
    }
    Some(())
}

/// A digest of each body's records: the body and everything it reaches.
fn fingerprints(records: &Topology) -> Option<HashMap<String, [u8; 32]>> {
    let value = serde_json::to_value(records).ok()?;
    let arenas = value.as_object()?;
    let mut by_id = HashMap::new();
    for rows in arenas.values().filter_map(Value::as_array) {
        for row in rows {
            if let Some(id) = row.get("id").and_then(Value::as_str) {
                by_id.insert(id, row);
            }
        }
    }
    if by_id.len() > RECORD_LIMIT {
        return None;
    }
    // The records that name their owner, not the other way round.
    let mut children = HashMap::<&str, Vec<&str>>::new();
    for (arena, parent) in [
        ("regions", "body"),
        ("shells", "region"),
        ("faces", "shell"),
        ("loops", "face"),
        ("coedges", "owner_loop"),
    ] {
        for row in arenas
            .get(arena)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let (Some(owner), Some(id)) = (
                row.get(parent).and_then(Value::as_str),
                row.get("id").and_then(Value::as_str),
            ) {
                children.entry(owner).or_default().push(id);
            }
        }
    }
    let mut found = HashMap::new();
    for body in arenas.get("bodies")?.as_array()? {
        let body_id = body.get("id")?.as_str()?;
        let mut seen = BTreeSet::from([body_id]);
        let mut pending = vec![body_id];
        while let Some(id) = pending.pop() {
            let mut values: Vec<&Value> = by_id.get(id).copied().into_iter().collect();
            while let Some(value) = values.pop() {
                match value {
                    Value::String(name) => {
                        if by_id.contains_key(name.as_str()) && seen.insert(name) {
                            pending.push(name);
                        }
                    }
                    Value::Array(items) => values.extend(items),
                    Value::Object(fields) => values.extend(fields.values()),
                    _ => {}
                }
            }
            for child in children.get(id).into_iter().flatten() {
                if seen.insert(child) {
                    pending.push(child);
                }
            }
        }
        let mut hash = Sha256::new();
        for id in &seen {
            hash.update(serde_json::to_vec(by_id.get(id)?).ok()?);
        }
        found.insert(body_id.to_owned(), <[u8; 32]>::from(hash.finalize()));
    }
    Some(found)
}

/// `document.inspect` at each of `ids`, rolling the timeline back to each, or why there is no
/// answer for it. A run that fails or answers short is tried again in halves, down to one
/// step, until `deadline`.
pub(crate) fn rolled_back(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    deadline: Instant,
    design: &[u8],
    ids: &[u64],
) -> BTreeMap<u64, Result<Value, &'static str>> {
    let mut measured = BTreeMap::new();
    let mut groups: VecDeque<&[u64]> = ids.chunks(checkpoints::LIMIT).collect();
    while let Some(group) = groups.pop_front() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            measured.extend(group.iter().map(|id| (*id, Err(OUT_OF_TIME))));
            continue;
        }
        let commands: Vec<Value> = group
            .iter()
            .flat_map(|id| {
                [
                    serde_json::json!({"command":"timeline.roll_to", "params":{"feature":id}}),
                    serde_json::json!({"command":"document.inspect", "params":{"measure":true}}),
                ]
            })
            .collect();
        // A group gets half of what is left, so that one which never answers leaves time
        // to try its halves.
        let allowed = if group.len() > 1 { left / 2 } else { left };
        match cli.run(design, &commands, allowed.min(timeout), "steps") {
            Ok(results) if results.len() == commands.len() => {
                for (id, pair) in group.iter().zip(results.as_chunks::<2>().0) {
                    let [rolled, inspected] = pair;
                    let failed =
                        |value: &Value| value.get("error").is_some_and(|why| !why.is_null());
                    let answer = if !rolled.is_object()
                        || failed(rolled)
                        || rolled.get("ok") == Some(&Value::Bool(false))
                        || failed(inspected)
                        || inspected.get("evaluation_failed").is_some()
                    {
                        Err(NO_ANSWER)
                    } else {
                        Ok(inspected.clone())
                    };
                    measured.insert(*id, answer);
                }
            }
            _ if group.len() > 1 => {
                let (first, second) = group.split_at(group.len() / 2);
                groups.push_front(second);
                groups.push_front(first);
            }
            _ => {
                let why = if Instant::now() >= deadline {
                    OUT_OF_TIME
                } else {
                    NO_ANSWER
                };
                measured.extend(group.iter().map(|id| (*id, Err(why))));
            }
        }
    }
    measured
}

/// Compares the bodies `document.inspect` gave at a step with the solids stored for it, in
/// any order, within the tolerances of the finished shape's comparison.
pub(crate) fn compare(stored: &[Solid], inspected: &Value) -> StepShape {
    let Ok(eval) = parse(inspected) else {
        return StepShape::NotCompared(REBUILT_UNMEASURED);
    };
    // A timeline error or a body SolidCraft could not measure leaves nothing to compare.
    if !eval.errors.is_empty() || eval.bodies.iter().any(|body| body.unmeasured) {
        return StepShape::NotCompared(REBUILT_UNMEASURED);
    }
    // Sheets and wires bound no volume and are no part of the stored solids.
    let rebuilt: Vec<Measured> = eval
        .bodies
        .into_iter()
        .filter(|body| body.volume.is_finite() && body.volume > NO_VOLUME)
        .collect();
    if rebuilt
        .iter()
        .any(|body| body.area.is_none() || body.bounds.is_none())
    {
        return StepShape::NotCompared(REBUILT_UNMEASURED);
    }
    let stored: Vec<Measured> = stored
        .iter()
        .map(|solid| measured(solid.volume, solid.area, solid.min, solid.max))
        .collect();
    let both = |why: &str| {
        format!(
            "its result differs from the solid the file stores after this step: {why}; \
             rebuilt {}, stored {}",
            describe(&rebuilt),
            describe(&stored)
        )
    };
    if rebuilt.len() == stored.len() {
        return match match_bodies(&rebuilt, &stored) {
            Outcome::Matches => StepShape::Equal,
            Outcome::Differs(why) => StepShape::Differs(both(&why)),
            Outcome::Unverified(_) => StepShape::NotCompared(REBUILT_UNMEASURED),
        };
    }
    // The same material split into bodies another way is neither proven equal nor different.
    match (total(&rebuilt), total(&stored)) {
        (Some(one), Some(other))
            if match_bodies(std::slice::from_ref(&one), std::slice::from_ref(&other))
                == Outcome::Matches =>
        {
            StepShape::NotCompared(OTHER_SPLIT)
        }
        _ => StepShape::Differs(both("the number of bodies and their total differ")),
    }
}

fn measured(volume: f64, area: f64, min: [f64; 3], max: [f64; 3]) -> Measured {
    let size = min
        .iter()
        .zip(&max)
        .map(|(lo, hi)| (hi - lo) * (hi - lo))
        .sum::<f64>()
        .sqrt();
    let [x, y, z] = min;
    let [a, b, c] = max;
    Measured {
        volume,
        unmeasured: false,
        closed: None,
        faces: None,
        area: Some(area),
        size: Some(size),
        center: Some([(x + a) * 0.5, (y + b) * 0.5, (z + c) * 0.5]),
        bounds: Some((min, max)),
    }
}

/// All `bodies` as one: their volume and area together, in the box around them.
fn total(bodies: &[Measured]) -> Option<Measured> {
    let mut volume = 0.0;
    let mut area = 0.0;
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for body in bodies {
        let (low, high) = body.bounds?;
        volume += body.volume;
        area += body.area?;
        for (min, value) in min.iter_mut().zip(low) {
            *min = min.min(value);
        }
        for (max, value) in max.iter_mut().zip(high) {
            *max = max.max(value);
        }
    }
    (!bodies.is_empty()).then(|| measured(volume, area, min, max))
}

fn describe(bodies: &[Measured]) -> String {
    let Some(all) = total(bodies) else {
        return "no solid body".to_owned();
    };
    let count = bodies.len();
    let size = all
        .bounds
        .map_or_else(String::new, |([x, y, z], [a, b, c])| {
            format!(", {:.3} x {:.3} x {:.3} mm", a - x, b - y, c - z)
        });
    format!(
        "{count} bod{} of {:.3} mm³ and {:.3} mm²{size}",
        if count == 1 { "y" } else { "ies" },
        all.volume,
        all.area.unwrap_or_default()
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn solid(x: f64, side: f64) -> Solid {
        Solid {
            volume: side * side * side,
            area: 6.0 * side * side,
            min: [x, 0.0, 0.0],
            max: [x + side, side, side],
        }
    }

    fn body(x: f64, side: f64) -> Value {
        json!({"volume_mm3": side * side * side, "area_mm2": 6.0 * side * side,
            "bbox": {"min": [x, 0, 0], "max": [x + side, side, side]}})
    }

    fn inspected(bodies: Vec<Value>) -> Value {
        json!({"bodies": bodies})
    }

    #[test]
    fn a_step_with_the_stored_solid_is_equal() {
        assert_eq!(
            compare(&[solid(0.0, 10.0)], &inspected(vec![body(0.0, 10.0)])),
            StepShape::Equal
        );
    }

    #[test]
    fn a_different_step_gives_the_measures_of_both() {
        let StepShape::Differs(why) =
            compare(&[solid(0.0, 10.0)], &inspected(vec![body(0.0, 12.0)]))
        else {
            panic!("not different")
        };
        assert!(
            why.contains("1728.000 mm³") && why.contains("1000.000 mm³"),
            "{why}"
        );
        // Two bodies of less material than the one stored.
        let two = inspected(vec![body(0.0, 5.0), body(5.0, 5.0)]);
        let StepShape::Differs(why) = compare(&[solid(0.0, 10.0)], &two) else {
            panic!("not different")
        };
        assert!(why.contains("2 bodies of 250.000 mm³"), "{why}");
        // The same size and volume in another place.
        assert!(matches!(
            compare(&[solid(0.0, 10.0)], &inspected(vec![body(1.0, 10.0)])),
            StepShape::Differs(_)
        ));
        assert!(matches!(
            compare(&[solid(0.0, 10.0)], &inspected(Vec::new())),
            StepShape::Differs(_)
        ));
    }

    #[test]
    fn several_bodies_are_paired_in_any_order() {
        let stored = [solid(0.0, 10.0), solid(30.0, 5.0)];
        let rebuilt = inspected(vec![body(30.0, 5.0), body(0.0, 10.0)]);
        assert_eq!(compare(&stored, &rebuilt), StepShape::Equal);
    }

    #[test]
    fn an_unmeasured_answer_and_another_split_are_not_compared() {
        let stored = [solid(0.0, 10.0)];
        for answer in [
            inspected(vec![
                json!({"volume_mm3": 0, "error": "nonpositive volume"}),
            ]),
            inspected(vec![json!({"volume_mm3": 1000.0})]),
            json!({}),
            json!({"bodies": [], "timeline": [{"name": "Cut", "error": "no profile"}]}),
        ] {
            assert_eq!(
                compare(&stored, &answer),
                StepShape::NotCompared(REBUILT_UNMEASURED),
                "{answer}"
            );
        }
        // Two halves that together are the stored block.
        let half = |x: f64| {
            json!({"volume_mm3": 500.0, "area_mm2": 300.0,
                "bbox": {"min": [x, 0, 0], "max": [x + 5.0, 10, 10]}})
        };
        assert_eq!(
            compare(&stored, &inspected(vec![half(0.0), half(5.0)])),
            StepShape::NotCompared(OTHER_SPLIT)
        );
    }

    #[test]
    fn a_stored_solid_is_measured_once_and_a_broken_one_says_why() {
        let cube = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut memo = Measures::new();
        let measure =
            |records: &Topology, memo: &mut Measures| measure_state(records, cube.tolerances, memo);
        let solids = measure(&cube.geometry, &mut memo).unwrap();
        assert_eq!(solids.len(), 1);
        assert!((solids[0].volume - 1000.0).abs() < 1e-6, "{solids:?}");
        assert!((solids[0].area - 600.0).abs() < 1e-6, "{solids:?}");
        assert_eq!(memo.len(), 1);
        assert_eq!(measure(&cube.geometry, &mut memo).unwrap().len(), 1);
        assert_eq!(memo.len(), 1);
        // Without its surfaces the solid is still one, and cannot be measured.
        let mut broken = cube.geometry.clone();
        broken.surfaces.clear();
        assert_eq!(
            measure(&broken, &mut Measures::new()).unwrap_err(),
            UNMEASURED
        );
        assert_eq!(
            measure(&Topology::default(), &mut Measures::new()).unwrap_err(),
            NOT_SOLIDS
        );
    }

    /// Answers each roll and inspect pair, except that a run holding `bad` fails, or with
    /// `short` answers too little.
    #[derive(Debug)]
    struct Failing {
        bad: u64,
        short: bool,
    }

    impl SolidCraftEvaluator for Failing {
        fn evaluate(&self, _: &[u8], _: Duration, _: &str) -> Result<Value, String> {
            Err("not used".to_owned())
        }
        fn run(
            &self,
            _: &[u8],
            commands: &[Value],
            _: Duration,
            _: &str,
        ) -> Result<Vec<Value>, String> {
            if commands
                .iter()
                .any(|command| command.pointer("/params/feature") == Some(&json!(self.bad)))
            {
                return if self.short {
                    Ok(vec![json!({"ok": true})])
                } else {
                    Err("timed out".to_owned())
                };
            }
            Ok(commands.iter().map(|_| json!({"ok": true})).collect())
        }
    }

    #[test]
    fn a_failed_or_short_rollback_leaves_only_its_step_without_an_answer() {
        let ids: Vec<u64> = (1..=70).collect();
        for short in [false, true] {
            let later = Instant::now() + Duration::from_secs(600);
            let answers = rolled_back(
                &Failing { bad: 3, short },
                Duration::from_secs(60),
                later,
                &[],
                &ids,
            );
            assert_eq!(answers.len(), 70);
            for (id, answer) in &answers {
                assert_eq!(answer.is_ok(), *id != 3, "{id}: {answer:?}");
            }
            assert_eq!(answers[&3], Err(NO_ANSWER));
        }
        let over = rolled_back(
            &Failing {
                bad: 0,
                short: false,
            },
            Duration::from_secs(60),
            Instant::now(),
            &[],
            &ids,
        );
        assert!(over.values().all(|answer| *answer == Err(OUT_OF_TIME)));
        assert_eq!(over.len(), 70);
    }
}
