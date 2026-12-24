//! Profiles picked as curves of a 3D sketch.
//!
//! An extrude that states its profile plane keeps that frame with an ordered chain. A revolve
//! states only the curves: the writer finds their closed outlines and proves the plane from the
//! solved curves.
use super::json::{kind, payload, rows, text};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

type Selected = Result<Selection, String>;
type Projection = Result<(Value, Vec<String>), String>;

/// The most curves one profile takes from a 3D sketch.
const MAX_PICKS: usize = 2048;

/// The profile of one feature.
struct Selection {
    sketch: String,
    /// The feature that draws the sketch.
    owner: String,
    picked: Picked,
}

enum Picked {
    /// A row of the sketch's profiles, which holds the stated plane and the chain.
    Framed(usize),
    /// The picked curves as they are stated.
    Curves(Vec<String>),
}

#[derive(Default)]
pub(super) struct Profiles {
    pub(super) sketches: BTreeMap<String, Vec<Value>>,
    features: BTreeMap<String, Selected>,
    uses: usize,
}
impl Profiles {
    pub(super) fn new(design: &Value) -> Self {
        let entities: BTreeMap<_, _> = rows(design, "spatial_sketch_entities")
            .filter_map(|e| Some((text(e, "id")?, e)))
            .collect();
        let sketches: BTreeMap<_, _> = rows(design, "spatial_sketches")
            .filter_map(|s| Some((text(s, "id")?, s)))
            .collect();
        let mut result = Self::default();
        for feature in rows(design, "features") {
            let Some(operation) = feature
                .pointer("/definition/operation")
                .filter(|o| matches!(kind(o), Some("extrude" | "revolve")))
            else {
                continue;
            };
            let revolve = kind(operation) == Some("revolve");
            let operation = payload(operation);
            let Some(selection) = operation.get("profile") else {
                continue;
            };
            let picks = selection
                .pointer("/picks/value")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            if !picks.iter().any(|p| {
                p.pointer("/target/kind").and_then(Value::as_str) == Some("spatial_sketch_entity")
            }) {
                continue;
            }
            let Some(id) = text(feature, "id") else {
                continue;
            };
            if revolve {
                let selected =
                    picked_curves(selection, &entities, &sketches).and_then(|(selected, count)| {
                        result.charge(count)?;
                        Ok(selected)
                    });
                result.features.insert(id.to_owned(), selected);
                continue;
            }
            let parsed = (|| -> Result<_, String> {
                if selection.pointer("/at/kind").and_then(Value::as_str) != Some("input")
                    || selection.get("native").is_some()
                    || selection.pointer("/picks/kind").and_then(Value::as_str) != Some("named")
                    || picks.is_empty()
                    || picks.len() > 2048
                {
                    return Err("its spatial profile is not a bounded input chain".into());
                }
                let mut owner = None;
                let mut used = BTreeSet::new();
                let mut boundary = Vec::new();
                for pick in picks {
                    if pick.as_object().is_none_or(|o| o.len() != 1)
                        || pick.pointer("/target/kind").and_then(Value::as_str)
                            != Some("spatial_sketch_entity")
                    {
                        return Err(
                            "its spatial profile mixes selection kinds or orientations".into()
                        );
                    }
                    let entity = pick
                        .pointer("/target/value")
                        .and_then(Value::as_str)
                        .and_then(|id| entities.get(id))
                        .ok_or("its spatial profile entity is missing")?;
                    let sketch =
                        text(entity, "sketch").ok_or("its spatial profile has no sketch")?;
                    if owner.is_some_and(|old| old != sketch)
                        || !used.insert(text(entity, "id").ok_or("its spatial curve has no id")?)
                    {
                        return Err("its spatial profile repeats curves or spans sketches".into());
                    }
                    owner = Some(sketch);
                    boundary.push(json!({"entity":entity.get("id")}));
                }
                let sketch = owner.ok_or("its spatial profile has no sketch")?;
                let producer = sketches
                    .get(sketch)
                    .and_then(|s| text(s, "owner"))
                    .ok_or("its spatial profile owner is missing")?;
                let origin = operation
                    .get("origin")
                    .filter(|o| kind(o) == Some("plane"))
                    .ok_or("its spatial profile needs a source-stated plane")?;
                let frame = super::extent::plane(payload(origin))?;
                Ok((
                    sketch.to_owned(),
                    producer.to_owned(),
                    json!({"origin":frame.get("origin"),
                    "normal":frame.get("normal"),"u_axis":frame.get("u_axis"),"boundary":boundary}),
                ))
            })();
            let selected = parsed.and_then(|(sketch, owner, row)| {
                let profiles = result.sketches.entry(sketch.clone()).or_default();
                let index = profiles
                    .iter()
                    .position(|p| *p == row)
                    .unwrap_or(profiles.len());
                if index == profiles.len() {
                    let count = row
                        .get("boundary")
                        .and_then(Value::as_array)
                        .map_or(0, Vec::len);
                    let total = charged(result.uses, count)?;
                    if profiles.len() >= 2048 {
                        return Err("its spatial sketch has too many profile frames".into());
                    }
                    result.uses = total;
                    profiles.push(row);
                }
                Ok(Selection {
                    sketch,
                    owner,
                    picked: Picked::Framed(index),
                })
            });
            result.features.insert(id.to_owned(), selected);
        }
        result
    }
    fn charge(&mut self, count: usize) -> Result<(), String> {
        self.uses = charged(self.uses, count)?;
        Ok(())
    }

    pub(super) fn selection(&self, feature: &str, plan: &super::Plan) -> Option<Projection> {
        self.features.get(feature).map(|selected| {
            let Selection {
                sketch,
                owner,
                picked,
            } = selected.as_ref().map_err(Clone::clone)?;
            let earlier = plan
                .positions
                .get(owner)
                .zip(plan.positions.get(feature))
                .is_some_and(|(a, b)| a < b)
                && plan.owners.get(owner) == plan.owners.get(feature);
            let value =
                match picked {
                    Picked::Framed(_) if !earlier => {
                        return Err("its spatial sketch is not available before the extrude".into())
                    }
                    Picked::Curves(_) if !earlier => return Err(
                        "its profile's 3D sketch is not an earlier step of the same component, \
                         which is not supported yet"
                            .into(),
                    ),
                    Picked::Framed(index) => json!({"sketch":sketch,"profiles":[index]}),
                    Picked::Curves(curves) => json!({"sketch":sketch,"curves":curves}),
                };
            Ok((
                json!({"kind":"spatial_sketch_profiles","value":value}),
                vec![owner.clone()],
            ))
        })
    }
}

fn charged(uses: usize, count: usize) -> Result<usize, String> {
    uses.checked_add(count)
        .filter(|n| *n <= 100_000)
        .ok_or_else(|| "its spatial profile inventory exceeds the projection limit".to_owned())
}

/// The curves of one 3D sketch that `selection` picks, and how many there are.
fn picked_curves(
    selection: &Value,
    entities: &BTreeMap<&str, &Value>,
    sketches: &BTreeMap<&str, &Value>,
) -> Result<(Selection, usize), String> {
    let picks = selection
        .pointer("/picks/value")
        .and_then(Value::as_array)
        .filter(|_| {
            selection.pointer("/at/kind").and_then(Value::as_str) == Some("input")
                && selection.get("native").is_none()
                && selection.pointer("/picks/kind").and_then(Value::as_str) == Some("named")
        })
        .ok_or(
            "its 3D sketch profile is not a plain pick of the step's input, which is not supported yet",
        )?;
    if picks.len() > MAX_PICKS {
        return Err(format!(
            "a profile of more than {MAX_PICKS} 3D sketch curves is not supported yet"
        ));
    }
    let mut sketch = None;
    let mut used = BTreeSet::new();
    let mut curves = Vec::with_capacity(picks.len());
    for pick in picks {
        let target = pick.get("target").unwrap_or(&Value::Null);
        if kind(target) != Some("spatial_sketch_entity") {
            return Err(
                "its profile mixes curves of a 3D sketch with other picks, which is not supported yet"
                    .into(),
            );
        }
        if pick.as_object().is_none_or(|fields| fields.len() != 1) {
            return Err(
                "a 3D sketch profile pick that states more than its curve is not supported yet"
                    .into(),
            );
        }
        let id = payload(target)
            .as_str()
            .ok_or("its profile picks a 3D sketch curve without saying which one")?;
        let entity = entities
            .get(id)
            .ok_or("its profile picks a 3D sketch curve that the design does not hold")?;
        let of = text(entity, "sketch").ok_or("its 3D sketch profile curve has no sketch")?;
        if sketch.is_some_and(|sketch| sketch != of) {
            return Err(
                "its profile takes curves of several 3D sketches, which is not supported yet"
                    .into(),
            );
        }
        if !used.insert(id) {
            return Err(
                "its profile picks one 3D sketch curve twice, which is not supported yet".into(),
            );
        }
        sketch = Some(of);
        curves.push(id.to_owned());
    }
    let sketch = sketch.ok_or("its 3D sketch profile picks no curve")?;
    let owner = sketches
        .get(sketch)
        .and_then(|sketch| text(sketch, "owner"))
        .ok_or("the step that draws its profile's 3D sketch is not stated")?;
    let count = curves.len();
    Ok((
        Selection {
            sketch: sketch.to_owned(),
            owner: owner.to_owned(),
            picked: Picked::Curves(curves),
        },
        count,
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::design_history::tests::{design_only, feature, feature_id};
    fn design() -> Value {
        let selection = json!({"at":{"kind":"input"},"picks":{"kind":"named","value":[
            {"target":{"kind":"spatial_sketch_entity","value":"test:design:spatial-sketch-entity#1"}},
            {"target":{"kind":"spatial_sketch_entity","value":"test:design:spatial-sketch-entity#2"}}]}});
        let op = json!({"kind":"extrude","value":{"profile":selection,
            "direction":{"kind":"profile_normal"},"origin":{"kind":"plane","value":{
                "inputs":[],"after":[],"resolved_in":{},"resolved":{"origin":{"x":0.0,"y":0.0,"z":0.0},
                    "normal":{"x":0.0,"y":0.0,"z":1.0},"x_axis":{"x":1.0,"y":0.0,"z":0.0}}}},
            "span":{"kind":"between","start":{"kind":"at_origin"},"end":{"kind":"amount","value":{"kind":"literal","value":10.0}}},
            "output":{"body":{"kind":"solid"},"boolean":{"kind":"new_body"}},"native_options":{},"source_settings":{}}});
        let _: cadmpeg_ir::design::feature::FeatureOperation =
            serde_json::from_value(op.clone()).unwrap();
        let ir = design_only(
            vec![
                feature(
                    1,
                    "Rail",
                    json!({"kind":"spatial_sketch","value":"test:design:spatial-sketch#1"}),
                ),
                feature(2, "Block", op),
            ],
            Vec::new(),
            None,
        );
        let mut design = serde_json::to_value(&ir.design).unwrap();
        design["spatial_sketches"] =
            json!([{"id":"test:design:spatial-sketch#1","owner":feature_id(1)}]);
        design["spatial_sketch_entities"] = json!((1..=2)
            .map(
                |i| json!({"id":format!("test:design:spatial-sketch-entity#{i}"),
            "sketch":"test:design:spatial-sketch#1"})
            )
            .collect::<Vec<_>>());
        design
    }
    #[test]
    fn profiles_need_a_stated_frame_unique_chain_and_earlier_owner() {
        let design = design();
        let plan = super::super::Plan::new(&design).unwrap();
        let index = Profiles::new(&design);
        let (selected, deps) = index.selection(&feature_id(2), &plan).unwrap().unwrap();
        assert_eq!(selected["value"]["profiles"], json!([0]));
        assert_eq!(deps, vec![feature_id(1)]);
        assert_eq!(
            index.sketches["test:design:spatial-sketch#1"][0]["boundary"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        for case in ["unstated plane", "duplicate curve", "later owner"] {
            let mut changed = design.clone();
            match case {
                "unstated plane" => {
                    changed["features"][1]["definition"]["operation"]["value"]["origin"] =
                        json!({"kind":"profile_plane"})
                }
                "duplicate curve" => {
                    changed["features"][1]["definition"]["operation"]["value"]["profile"]["picks"]
                        ["value"][1] = changed["features"][1]["definition"]["operation"]["value"]
                        ["profile"]["picks"]["value"][0]
                        .clone()
                }
                _ => changed["spatial_sketches"][0]["owner"] = json!(feature_id(2)),
            }
            let plan = super::super::Plan::new(&changed).unwrap();
            assert!(
                Profiles::new(&changed)
                    .selection(&feature_id(2), &plan)
                    .unwrap()
                    .is_err(),
                "{case}"
            );
        }
    }

    /// [`design`] with its block turned instead of extruded.
    fn turned() -> Value {
        let mut design = design();
        design["features"][1]["definition"]["operation"]["kind"] = json!("revolve");
        design
    }

    fn selected(design: &Value) -> Result<(Value, Vec<String>), String> {
        let plan = super::super::Plan::new(design).unwrap();
        Profiles::new(design)
            .selection(&feature_id(2), &plan)
            .unwrap()
    }

    #[test]
    fn a_revolve_states_its_curves() {
        let design = turned();
        let (profile, deps) = selected(&design).unwrap();
        assert_eq!(deps, vec![feature_id(1)]);
        assert_eq!(
            profile,
            json!({"kind":"spatial_sketch_profiles","value":{
                "sketch":"test:design:spatial-sketch#1",
                "curves":["test:design:spatial-sketch-entity#1",
                    "test:design:spatial-sketch-entity#2"]}})
        );
        assert!(Profiles::new(&design).sketches.is_empty());
    }

    #[test]
    fn curves_that_state_no_one_profile_stop_with_their_reason() {
        let picks = "/features/1/definition/operation/value/profile/picks/value";
        for (case, reason) in [
            ("mixed", "mixes curves of a 3D sketch with other picks"),
            ("sketches", "several 3D sketches"),
            ("twice", "twice"),
            ("missing", "the design does not hold"),
            ("later", "not an earlier step"),
        ] {
            let mut design = turned();
            match case {
                "mixed" => {
                    design.pointer_mut(picks).unwrap()[1]["target"] =
                        json!({"kind":"sketch_entity","value":"test:design:sketch-entity#1"})
                }
                "sketches" => {
                    design["spatial_sketch_entities"][1]["sketch"] =
                        json!("test:design:spatial-sketch#2")
                }
                "twice" => {
                    let picks = design.pointer_mut(picks).unwrap();
                    picks[1] = picks[0].clone();
                }
                "missing" => {
                    design["spatial_sketch_entities"]
                        .as_array_mut()
                        .unwrap()
                        .pop();
                }
                _ => design["spatial_sketches"][0]["owner"] = json!(feature_id(2)),
            }
            let refusal = selected(&design).unwrap_err();
            assert!(refusal.contains(reason), "{case}: {refusal}");
        }
    }
}
