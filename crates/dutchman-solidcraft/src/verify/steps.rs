//! Each rebuilt step against the solid the source stores right after it: the stored solid
//! measured from its own B-rep, the rebuilt one by rolling the written timeline back to the
//! step. The bodies are compared as the finished shape is ([`match_bodies`]).
use super::*;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_measure::value::{BoxKind, Quantity};
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection, WorkProfile};

mod unchanged;
pub(crate) use unchanged::unchanged_steps;

/// The most faces a stored state may have to be measured: a larger one is not compared, so
/// one step cannot take over the conversion's time.
const FACE_LIMIT: usize = 20_000;

/// How a rebuilt step compares with the solid stored for it.
#[derive(Debug, PartialEq)]
pub(crate) enum StepShape {
    Equal,
    /// The reason gives the measures of both.
    Differs(String),
    NotCompared,
}

/// One stored solid, in millimeters.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Solid {
    volume: f64,
    area: f64,
    min: [f64; 3],
    max: [f64; 3],
}

/// The solids of a stored state, measured from its exact B-rep. `None` when the state holds
/// no body, a body other than a solid, or any measure is not available: there is then nothing
/// that proves the step right or wrong.
pub(crate) fn measure_state(records: Topology, mut ir: cadmpeg_ir::CadIr) -> Option<Vec<Solid>> {
    if records.bodies.is_empty()
        || records.faces.len() > FACE_LIMIT
        || records
            .bodies
            .iter()
            .any(|body| body.kind != BodyKind::Solid)
    {
        return None;
    }
    let bodies = records.bodies.len();
    ir.geometry = records;
    ir.finalize();
    let arena = DecodeArena::new();
    let ctx = DecodeContext::for_loaded_input(&arena, &DecodePolicy::service(), 0).ok()?;
    let input = MeasureInput {
        ir: &ir,
        fidelity: None,
        geometry_transferred: true,
    };
    let options = MeasureOptions {
        work: WorkProfile::Service,
        ..MeasureOptions::default()
    };
    let report = Measurer::new(input, options).measure(&ctx, &Selection::default());
    ctx.finish_session().ok()?;
    let report = report.ok()?;
    if report.bodies().len() != bodies {
        return None;
    }
    report
        .bodies()
        .iter()
        .map(|body| {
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
        })
        .collect()
}

/// `document.inspect` at each of `ids`, from one run that rolls the timeline back to each in
/// turn. A step SolidCraft could not give an answer for is left out.
pub(crate) fn rolled_back(
    cli: &(impl SolidCraftEvaluator + ?Sized),
    timeout: Duration,
    design: &[u8],
    ids: &[u64],
) -> std::collections::BTreeMap<u64, Value> {
    let mut measured = std::collections::BTreeMap::new();
    if !cli.supports_measured_rollbacks() || timeout.is_zero() {
        return measured;
    }
    for ids in ids.chunks(checkpoints::LIMIT) {
        let commands: Vec<Value> = ids
            .iter()
            .flat_map(|id| {
                [
                    serde_json::json!({"command":"timeline.roll_to", "params":{"feature":id}}),
                    serde_json::json!({"command":"document.inspect", "params":{"measure":true}}),
                ]
            })
            .collect();
        let Ok(results) = cli.run(design, &commands, timeout, "steps") else {
            break;
        };
        for (id, pair) in ids.iter().zip(results.as_chunks::<2>().0) {
            let [rolled, inspected] = pair;
            let failed = |value: &Value| value.get("error").is_some_and(|why| !why.is_null());
            if !rolled.is_object()
                || failed(rolled)
                || rolled.get("ok") == Some(&Value::Bool(false))
                || failed(inspected)
                || inspected.get("evaluation_failed").is_some()
            {
                continue;
            }
            measured.insert(*id, inspected.clone());
        }
    }
    measured
}

/// Compares the bodies `document.inspect` gave at a step with the solids stored for it, in
/// any order, within the tolerances of the finished shape's comparison.
pub(crate) fn compare(stored: &[Solid], inspected: &Value) -> StepShape {
    let Ok(eval) = parse(inspected) else {
        return StepShape::NotCompared;
    };
    // A timeline error or a body SolidCraft could not measure leaves nothing to compare.
    if !eval.errors.is_empty() || eval.bodies.iter().any(|body| body.unmeasured) {
        return StepShape::NotCompared;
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
        return StepShape::NotCompared;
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
            Outcome::Unverified(_) => StepShape::NotCompared,
        };
    }
    // The same material split into bodies another way is neither proven equal nor different.
    match (total(&rebuilt), total(&stored)) {
        (Some(one), Some(other))
            if match_bodies(std::slice::from_ref(&one), std::slice::from_ref(&other))
                == Outcome::Matches =>
        {
            StepShape::NotCompared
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
                StepShape::NotCompared,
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
            StepShape::NotCompared
        );
    }

    #[test]
    fn a_state_without_solids_is_not_measured() {
        assert!(measure_state(Topology::default(), cadmpeg_ir::CadIr::empty()).is_none());
    }
}
