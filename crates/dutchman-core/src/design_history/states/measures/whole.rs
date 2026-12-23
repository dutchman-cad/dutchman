//! A stored state that is known to hold every body, as a SolidWorks partition does, measured as
//! the states of a Fusion design are. A body one step leaves alone is measured once.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_ir::document::Topology;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::CadIr;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{measure_allowing, MeasuredBody, StoredStep};

/// The most faces a state may have to be measured: a larger one is not compared, so one step
/// cannot take over the conversion's time.
const FACE_LIMIT: usize = 20_000;

/// The most records a state may have to be told apart body by body.
const RECORD_LIMIT: usize = 500_000;

/// The input the measure's allowance is stated for.
const INPUT_ALLOWANCE: u64 = 16 << 20;

const TOO_LARGE: &str = "the stored solid is too large to measure";
const NOT_SOLIDS: &str = "the stored state is not made of solids only";
const UNMEASURED: &str = "the stored solid could not be measured";

/// The measures of the bodies already measured, by what their records hold.
#[derive(Debug, Default)]
pub struct Memo {
    bodies: HashMap<[u8; 32], MeasuredBody>,
    /// How many bodies were measured.
    #[cfg(test)]
    measured: usize,
}

/// The bodies of a state holding `records`, all of the part's. An error says why it proves a
/// step neither right nor wrong.
pub fn whole_step(
    ir: &CadIr,
    records: &Topology,
    memo: &mut Memo,
) -> Result<StoredStep, &'static str> {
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
    let new: BTreeSet<&str> = records
        .bodies
        .iter()
        .map(|body| body.id.as_str())
        .filter(|id| {
            keys.get(*id)
                .is_some_and(|key| !memo.bodies.contains_key(key))
        })
        .collect();
    if !new.is_empty() {
        #[cfg(test)]
        {
            memo.measured += new.len();
        }
        let mut fresh = records.clone();
        fresh.bodies.retain(|body| new.contains(body.id.as_str()));
        crate::ir_retain::drop_unowned_shells(&mut fresh);
        // Measuring is third-party code on file-controlled geometry, as decoding is.
        let measured = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            measure_allowing(ir, fresh, INPUT_ALLOWANCE)
        }))
        .map_err(|_| UNMEASURED)?;
        for body in measured {
            if let Some(key) = keys.get(&body.id) {
                memo.bodies.insert(*key, body);
            }
        }
    }
    let bodies = records
        .bodies
        .iter()
        .map(|body| {
            let id = body.id.as_str();
            let mut found = memo.bodies.get(keys.get(id)?)?.clone();
            // Without a box or a volume there is nothing to tell the body by.
            found.bounds.as_ref()?;
            found.volume?;
            found.id = id.to_owned();
            Some(found)
        })
        .collect::<Option<Vec<_>>>()
        .ok_or(UNMEASURED)?;
    Ok(StoredStep {
        bodies,
        counted: true,
        complete: true,
        may_be_short: false,
    })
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    #[test]
    fn a_body_is_measured_once_and_a_broken_one_says_why() {
        let cube = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut memo = Memo::default();
        let step = whole_step(&cube, &cube.geometry, &mut memo).unwrap();
        assert_eq!(step.bodies.len(), 1);
        assert!((step.bodies[0].volume.unwrap().0 - 1000.0).abs() < 1e-6);
        assert!(step.complete && step.counted && !step.may_be_short);
        assert_eq!(memo.measured, 1);
        assert_eq!(whole_step(&cube, &cube.geometry, &mut memo).unwrap(), step);
        assert_eq!(memo.measured, 1, "the same body was measured again");
        // Without its surfaces the solid is still one, and cannot be measured.
        let mut broken = cube.geometry.clone();
        broken.surfaces.clear();
        assert_eq!(
            whole_step(&cube, &broken, &mut Memo::default()).unwrap_err(),
            UNMEASURED
        );
        assert_eq!(
            whole_step(&cube, &Topology::default(), &mut memo).unwrap_err(),
            NOT_SOLIDS
        );
    }
}
