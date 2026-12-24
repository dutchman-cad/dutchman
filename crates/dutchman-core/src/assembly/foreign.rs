//! Planes, axes, points and sketches of other components that a part's steps use.
//!
//! A step may use what another component or the design's root holds (designing in the context
//! of an assembly). The part takes it over as its own, moved from that component's coordinates
//! into the part's by where both components are when the step runs. A part never takes one
//! over at a position the design does not state.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use super::{definition_key, scope, strings, transform, MAX_DEPTH};
use crate::design_history::references::{self, Target};
use crate::design_history::ScopeHistory;
use crate::placement::{compose, inverse, rigid, Placement3x4, IDENTITY};

/// What the references of a design's steps are looked up in, read once for all its parts.
pub(super) struct Lookup {
    /// The sketch of every sketch curve and point.
    sketch_of: BTreeMap<String, String>,
    /// The datum features, and the sketch each sketch feature builds.
    datums: BTreeSet<String>,
    built: BTreeMap<String, String>,
    /// The steps that can move components, joints and captured positions, each with the
    /// occurrences it names.
    movers: BTreeMap<String, BTreeSet<String>>,
    /// The occurrences for which a stored state states another place than the design's own.
    posed: BTreeSet<String>,
}

/// The datums and sketches a step needs to be there.
#[derive(Default)]
pub(super) struct Needs {
    pub datums: BTreeSet<String>,
    pub sketches: BTreeSet<String>,
}

impl Lookup {
    pub fn new(ir: &CadIr) -> Result<Self, String> {
        let mut lookup = Self {
            sketch_of: ir
                .design
                .sketch_entities
                .iter()
                .map(|entity| {
                    (
                        entity.id.as_str().to_owned(),
                        entity.sketch.as_str().to_owned(),
                    )
                })
                .collect(),
            datums: BTreeSet::new(),
            built: BTreeMap::new(),
            movers: BTreeMap::new(),
            posed: BTreeSet::new(),
        };
        let occurrences: BTreeSet<&str> = ir
            .model
            .occurrences
            .iter()
            .map(|occurrence| occurrence.id.as_str())
            .collect();
        for feature in &ir.design.features {
            let id = feature.id.as_str().to_owned();
            let row = serde_json::to_value(&feature.definition).map_err(|err| err.to_string())?;
            let text = |path: &str| row.pointer(path).and_then(Value::as_str);
            let named = || {
                let mut ids = Vec::new();
                strings(&row, &mut ids);
                ids.retain(|id| occurrences.contains(id));
                ids.into_iter().map(str::to_owned).collect()
            };
            match text("/operation/kind") {
                Some("datum") => {
                    lookup.datums.insert(id);
                }
                Some("sketch") => {
                    if let Some(sketch) = text("/operation/value") {
                        lookup.built.insert(id, sketch.to_owned());
                    }
                }
                Some("joint") => {
                    lookup.movers.insert(id, named());
                }
                Some("native") if text("/operation/value/kind") == Some("f3d:Position") => {
                    lookup.movers.insert(id, named());
                }
                Some("unresolved") if text("/operation/value/family") == Some("joint") => {
                    lookup.movers.insert(id, named());
                }
                _ => {}
            }
        }
        let evaluated = ir
            .design
            .evaluations
            .iter()
            .filter_map(|evaluation| evaluation.content.as_ref())
            .flat_map(|content| content.delta.poses.keys());
        let current = ir
            .design
            .scopes
            .iter()
            .flat_map(|scope| &scope.current)
            .flat_map(|state| state.poses.keys());
        for path in evaluated.chain(current) {
            let path = serde_json::to_value(path).map_err(|err| err.to_string())?;
            let mut ids = Vec::new();
            strings(&path, &mut ids);
            lookup.posed.extend(ids.into_iter().map(str::to_owned));
        }
        Ok(lookup)
    }

    /// The datums and sketches the step `feature` needs. What a step states the solved result of
    /// (an extrude's end plane, a sketch's plane, a projected curve) it does not need.
    pub fn needs(&self, ir: &CadIr, feature: &Feature) -> Result<Needs, String> {
        let row = serde_json::to_value(feature).map_err(|err| err.to_string())?;
        let own = self.built.get(feature.id.as_str());
        let sketch = own
            .and_then(|id| ir.design.sketches.iter().find(|s| s.id.as_str() == id))
            .map(serde_json::to_value)
            .transpose()
            .map_err(|err| err.to_string())?;
        // Only an unsolved projection needs its source, and a curve without a solved form is
        // not drawn, so the sketch's curves add nothing here.
        let mut needs = Needs::default();
        for reference in references::of(&row, sketch.as_ref(), std::iter::empty::<&Value>()) {
            if reference.solved {
                continue;
            }
            match reference.target {
                Target::Feature(id) if self.datums.contains(&id) => {
                    needs.datums.insert(id);
                }
                Target::Feature(id) => {
                    needs.sketches.extend(self.built.get(&id).cloned());
                }
                Target::Sketch(id) | Target::SketchPart(id) => {
                    needs.sketches.insert(id);
                }
                Target::SketchEntity(id) => {
                    needs.sketches.extend(self.sketch_of.get(&id).cloned());
                }
            }
        }
        if let Some(own) = own {
            needs.sketches.remove(own);
        }
        Ok(needs)
    }

    /// The sketch the sketch feature `id` builds.
    pub fn sketch_of_step(&self, id: &str) -> Option<&str> {
        self.built.get(id).map(String::as_str)
    }

    /// Whether components can have been somewhere else when `step` ran than they are at the end:
    /// a joint or a captured position follows it, stands in the other history that holds
    /// `datum`, or stands in a further one and names an occurrence of `carriers`, those that
    /// carry the datum but not the part. The order of other histories against this one is not
    /// stated.
    fn moved_since(
        &self,
        histories: &[ScopeHistory],
        (step, datum): (&str, &str),
        carriers: &BTreeSet<String>,
    ) -> bool {
        let holds = |history: &&ScopeHistory, id: &str| history.members.iter().any(|m| m == id);
        let own = histories.iter().find(|history| holds(history, step));
        let after = own.is_none_or(|history| {
            history
                .members
                .iter()
                .skip_while(|id| *id != step)
                .any(|id| self.movers.contains_key(id))
        });
        after
            || histories
                .iter()
                .filter(|history| own.is_none_or(|own| own.definition != history.definition))
                .any(|history| {
                    let datums = holds(&history, datum);
                    history
                        .members
                        .iter()
                        .filter_map(|id| self.movers.get(id))
                        .any(|named| datums || !named.is_disjoint(carriers))
                })
    }

    /// How a datum of the component `there` moves into the coordinates of `here`, for `step`.
    pub fn movement(
        &self,
        histories: &[ScopeHistory],
        occurrences: &[Value],
        (step, datum): (&str, &str),
        here: (Option<&str>, Option<Placement3x4>),
        there: (Option<&str>, Option<Placement3x4>),
    ) -> Result<Placement3x4, String> {
        const SCALED: &str = "one of the components is scaled or mirrored where it is placed";
        let world = |(id, world): (Option<&str>, Option<Placement3x4>), whose: &str| {
            world.ok_or_else(|| {
                let chain = id.map_or_else(Vec::new, |id| chain(occurrences, id));
                let placed = occurrences
                    .iter()
                    .filter(|row| scope(row) == Some("local") && definition_key(row) == id)
                    .count();
                if placed == 0 {
                    format!("the design doesn't state where {whose} is")
                } else if chain.iter().any(|row| transform(row).is_err()) {
                    SCALED.to_owned()
                } else {
                    format!("{whose}, or one that holds it, is placed more than once")
                }
            })
        };
        let from = world(there, "the component it belongs to")?;
        let to = world(here, "this part's component")?;
        if super::poses::close(&from, &to) {
            return Ok(IDENTITY);
        }
        let around = |id: Option<&str>| -> BTreeSet<&str> {
            id.into_iter()
                .flat_map(|id| chain(occurrences, id))
                .filter_map(|row| row.get("id").and_then(Value::as_str))
                .collect()
        };
        let (part, datums) = (around(here.0), around(there.0));
        // What holds both moves them together. A joint names an occurrence as the source does.
        let carriers = datums
            .difference(&part)
            .map(|id| super::products::source_occurrence_id(id).into_owned())
            .collect();
        if self.moved_since(histories, (step, datum), &carriers)
            || part.union(&datums).any(|id| self.posed.contains(*id))
        {
            return Err(
                "the components can have moved after this step, and the design doesn't state where they were"
                    .to_owned(),
            );
        }
        match rigid(&compose(&inverse(&to), &from)) {
            // A placement that scales or mirrors has no inverse this reads.
            Ok((movement, false)) if rigid(&to).is_ok_and(|(_, mirrored)| !mirrored) => {
                Ok(movement)
            }
            _ => Err(SCALED.to_owned()),
        }
    }
}

/// The occurrence that places component `definition`, and those around it.
fn chain<'a>(occurrences: &'a [Value], definition: &str) -> Vec<&'a Value> {
    let mut found = Vec::new();
    let mut row = occurrences
        .iter()
        .find(|row| definition_key(row) == Some(definition));
    while let Some(current) = row.filter(|_| found.len() < MAX_DEPTH) {
        found.push(current);
        row = current
            .pointer("/parent/occurrence")
            .and_then(Value::as_str)
            .and_then(|parent| {
                occurrences
                    .iter()
                    .find(|row| row.get("id").and_then(Value::as_str) == Some(parent))
            });
    }
    found
}

/// Whether the constraints and dimensions of `sketch` use its own curves only, none of them
/// taken from other geometry. Then they hold in any part the sketch is taken over into.
pub(super) fn dimensions_stand_alone(ir: &CadIr, sketch: &str) -> Result<bool, String> {
    let mut own: BTreeSet<&str> = BTreeSet::new();
    for entity in &ir.design.sketch_entities {
        if entity.sketch.as_str() != sketch {
            continue;
        }
        own.insert(entity.id.as_str());
        let row = serde_json::to_value(&entity.definition).map_err(|err| err.to_string())?;
        if row.pointer("/value/form/kind").and_then(Value::as_str) == Some("derived") {
            return Ok(false);
        }
    }
    let elsewhere: BTreeSet<&str> = ir
        .design
        .sketch_entities
        .iter()
        .map(|entity| entity.id.as_str())
        .chain(ir.design.features.iter().map(|feature| feature.id.as_str()))
        .chain(ir.design.sketches.iter().map(|row| row.id.as_str()))
        .filter(|id| !own.contains(id) && *id != sketch)
        .collect();
    for constraint in &ir.design.sketch_constraints {
        if constraint.sketch.as_str() != sketch {
            continue;
        }
        let row = serde_json::to_value(constraint).map_err(|err| err.to_string())?;
        // An operand that is no curve of the sketch picks other geometry.
        let mut ids = Vec::new();
        strings(row.get("relation").unwrap_or(&Value::Null), &mut ids);
        if ids.iter().any(|id| elsewhere.contains(id)) || picks(&row) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a pick of other geometry is anywhere in `value`.
fn picks(value: &Value) -> bool {
    match value {
        Value::Array(values) => values.iter().any(picks),
        Value::Object(fields) => fields.contains_key("picks") || fields.values().any(picks),
        _ => false,
    }
}
