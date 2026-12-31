//! Bridge captured typed links to the neutral Insert Design writer payload.
use base64::Engine;
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

use super::Links;

const MISSING: &str = "this Derived insert is not supported yet: the design reader did not supply its referenced Part Studio as a design, so no companion can be written; the final geometry is kept. Export the referenced Part Studio as STEP and convert it separately";

/// The most text all captured designs of one file may take together.
const BUDGET: usize = 256 << 20;

pub(super) fn references(
    ir: &CadIr,
    features: &BTreeMap<String, &Value>,
) -> BTreeMap<String, Result<String, String>> {
    let mut budget = BUDGET;
    features
        .iter()
        .filter_map(|(id, feature)| {
            let op = feature.pointer("/definition/operation")?;
            inserts_design(id, op)
                .then(|| (id.clone(), within(&mut budget, || payload(ir, id, op))))
        })
        .collect()
}

/// Whether the operation `op` of the step `id` inserts another Part Studio.
fn inserts_design(id: &str, op: &Value) -> bool {
    id.starts_with("onshape:")
        && op.pointer("/value/origin/kind").and_then(Value::as_str) == Some("linked")
}

/// The bodies of the designs that Derived steps insert, taken out of the document that holds
/// them. The reader files them beside the bodies of the Part Studio, but they are no parts of
/// it: a body that is inserted and stays is stated again as a body of the studio, and one that a
/// later cut uses up is gone.
pub(crate) struct LinkedBodies {
    bodies: Vec<cadmpeg_ir::topology::Body>,
    /// The bodies each inserted design's definition stated.
    definitions: BTreeMap<String, Vec<cadmpeg_ir::ids::BodyId>>,
}

impl LinkedBodies {
    /// Takes them out of `ir`. `None` when no step inserts a design.
    pub(crate) fn take(ir: &mut CadIr) -> Option<Self> {
        let rows = serde_json::to_value(&ir.design.features).ok()?;
        let mut linked = BTreeSet::new();
        let mut inserted = BTreeSet::new();
        for row in rows.as_array()? {
            let id = row.get("id").and_then(Value::as_str).unwrap_or_default();
            let Some(value) = row
                .pointer("/definition/operation")
                .filter(|op| inserts_design(id, op))
                .and_then(|op| op.get("value"))
            else {
                continue;
            };
            linked.extend(
                value
                    .pointer("/origin/document/definition")
                    .and_then(Value::as_str),
            );
            let bindings = value.pointer("/source_settings/onshape:body_bindings/value");
            for binding in bindings.and_then(Value::as_array).into_iter().flatten() {
                inserted.extend(
                    binding
                        .pointer("/value/1/value/picks/value/0/resolved/0/value")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                );
            }
        }
        if linked.is_empty() {
            return None;
        }
        let mut definitions = BTreeMap::new();
        for definition in &mut ir.model.product_definitions {
            if linked.contains(definition.id.as_str()) {
                let bodies = std::mem::take(&mut definition.bodies);
                inserted.extend(bodies.iter().map(|body| body.as_str().to_owned()));
                definitions.insert(definition.id.as_str().to_owned(), bodies);
            }
        }
        let (bodies, own): (Vec<_>, Vec<_>) = std::mem::take(&mut ir.geometry.bodies)
            .into_iter()
            .partition(|body| inserted.contains(body.id.as_str()));
        ir.geometry.bodies = own;
        Some(Self {
            bodies,
            definitions,
        })
    }

    /// The designs that the steps of `ir` insert, read with these bodies in their place.
    pub(crate) fn links(&self, ir: &CadIr) -> Links {
        let mut whole = ir.clone();
        whole.geometry.bodies.extend(self.bodies.iter().cloned());
        for definition in &mut whole.model.product_definitions {
            if let Some(bodies) = self.definitions.get(definition.id.as_str()) {
                definition.bodies.clone_from(bodies);
            }
        }
        let rows = serde_json::to_value(&whole.design.features).unwrap_or_default();
        let features = rows
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| Some((row.get("id")?.as_str()?.to_owned(), row)))
            .collect();
        references(&whole, &features)
    }
}

/// Charge a captured design to what is left of the budget; none is read once it is used up.
fn within(
    budget: &mut usize,
    read: impl FnOnce() -> Result<String, String>,
) -> Result<String, String> {
    let over =
        "the captured neutral designs exceed the 256 MiB reference limit; convert a smaller studio";
    if *budget == 0 {
        return Err(over.into());
    }
    let text = read()?;
    match budget.checked_sub(text.len()) {
        Some(left) => {
            *budget = left;
            Ok(text)
        }
        None => {
            *budget = 0;
            Err(over.into())
        }
    }
}

fn payload(ir: &CadIr, feature: &str, op: &Value) -> Result<String, String> {
    let missing = || MISSING.to_owned();
    let link = op.pointer("/value/origin").ok_or_else(missing)?;
    if ["transform", "scale"]
        .iter()
        .any(|key| link.get(key).is_some_and(|v| !v.is_null()))
    {
        return Err(
            "transformed linked designs are not supported yet; kept the final geometry".into(),
        );
    }
    let definition = link
        .pointer("/document/definition")
        .and_then(Value::as_str)
        .ok_or_else(missing)?;
    let wire = serde_json::to_value(ir).map_err(|e| e.to_string())?;
    let product = wire
        .pointer("/model/product_definitions")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|row| row.get("id").and_then(Value::as_str) == Some(definition))
        })
        .ok_or_else(missing)?;
    let path = product
        .pointer("/storage/document/path")
        .and_then(Value::as_str)
        .ok_or_else(missing)?;
    let assets = wire
        .pointer("/model/assets")
        .and_then(Value::as_array)
        .ok_or_else(missing)?;
    let matches: Vec<_> = assets
        .iter()
        .filter(|asset| asset.get("name").and_then(Value::as_str) == Some(path))
        .collect();
    let [asset] = matches.as_slice() else {
        return Err(missing());
    };
    let data = asset
        .pointer("/content/data")
        .and_then(Value::as_str)
        .filter(|data| data.len() <= 256 << 20)
        .ok_or_else(missing)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| e.to_string())?;
    let step = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    let view = crate::ir_read::ReadView::from_document(wire.clone());
    let retained = super::retention::read(&view, definition, &[]).rows;
    let [retained] = retained.as_slice() else {
        return Err(missing());
    };
    let keep = |id: &str| retained.ids.contains(id);
    let mut source = ir.clone();
    source.model = crate::ir_retain::model(&ir.model, &keep)?;
    source.geometry = crate::ir_retain::geometry(&ir.geometry, &keep);
    source.design = crate::ir_retain::design(&ir.design, &keep);
    let bindings = op
        .pointer("/value/source_settings/onshape:body_bindings/value")
        .and_then(Value::as_array)
        .filter(|rows| !rows.is_empty() && rows.len() <= 10_000)
        .ok_or_else(missing)?;
    let host_bodies = super::states::StateIndex::new(ir).made_by(feature);
    let mut bodies = Vec::new();
    for binding in bindings {
        let pair = binding
            .get("value")
            .and_then(Value::as_array)
            .ok_or_else(missing)?;
        let native = pair
            .first()
            .and_then(|v| v.pointer("/value/value"))
            .and_then(Value::as_str)
            .ok_or_else(missing)?;
        let body_id = pair
            .get(1)
            .and_then(|v| v.pointer("/value/picks/value/0/resolved/0/value"))
            .and_then(Value::as_str)
            .ok_or_else(missing)?;
        let body = source
            .geometry
            .bodies
            .iter_mut()
            .find(|body| body.id.as_str() == body_id)
            .ok_or_else(missing)?;
        let host_id = format!(
            "onshape:model:body#{}",
            cadmpeg_ir::ids::IdentityKey::encode_key_text(native)
        );
        let name = host_bodies
            .iter()
            .find(|body| body.id == host_id)
            .and_then(|body| body.name.clone())
            .or_else(|| body.name.clone())
            .ok_or_else(missing)?;
        body.name = Some(name.clone());
        bodies.push(json!({"id":format!("onshape:model:body#{}", cadmpeg_ir::ids::IdentityKey::encode_key_text(native)),"name":name}));
    }
    for product in &mut source.model.product_definitions {
        if product.id.as_str() == definition {
            product.storage = cadmpeg_ir::products::Storage::File {
                document: Default::default(),
                source: None,
            };
        }
    }
    let name = ["label", "title", "source_name"]
        .iter()
        .filter_map(|key| product.get(*key).and_then(Value::as_str))
        .find(|name| !name.trim().is_empty())
        .unwrap_or("Referenced design");
    Ok(json!({"schema":"dutchman.design-reference/1","ir":crate::ir_wire::to_value(&source).map_err(|e|e.to_string())?,"step":step,"name":name,"bodies":bodies}).to_string())
}

#[cfg(test)]
#[cfg(feature = "onshape")]
mod tests {
    use super::*;

    const DERIVED: &[u8] = include_bytes!("../../tests/fixtures/onshape-derived.onshape-bundle");

    /// The document as the reader gives it, the inserted design's bodies beside the studio's.
    fn captured() -> (CadIr, String, Value) {
        let ir = crate::decode::onshape_codec_document(DERIVED);
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| {
                let value = serde_json::to_value(feature).unwrap();
                value
                    .pointer("/definition/operation/value/origin/kind")
                    .and_then(Value::as_str)
                    == Some("linked")
            })
            .unwrap();
        let id = feature.id.to_string();
        let value = serde_json::to_value(feature).unwrap();
        (ir, id, value["definition"]["operation"].clone())
    }

    #[test]
    fn a_design_a_step_inserts_is_no_part_of_the_studio() {
        let (raw, id, op) = captured();
        let count = raw.geometry.bodies.len();
        let model = crate::decode::onshape_typed_test_input(DERIVED).unwrap();
        // The tool is used up by the cut, so the plate alone is left.
        assert_eq!((count, model.ir.geometry.bodies.len()), (2, 1));
        assert_eq!(model.ir.geometry.bodies[0].name.as_deref(), Some("Plate"));
        // Every later reading of the history still finds the design the step inserts.
        let stated = payload(&raw, &id, &op).unwrap();
        for _ in 0..2 {
            let history = model.ir.take_history();
            assert!(history
                .rows()
                .unwrap()
                .to_string()
                .contains("dutchman.design-reference/1"));
        }
        let mut changed = model.ir.clone();
        changed.model.tessellations.clear();
        assert!(changed
            .history()
            .rows()
            .unwrap()
            .to_string()
            .contains("dutchman.design-reference/1"));
        let mut again = raw;
        let linked = LinkedBodies::take(&mut again).unwrap();
        assert_eq!(again.geometry.bodies.len(), 1);
        assert_eq!(linked.links(&again).get(&id), Some(&Ok(stated)));
    }

    #[test]
    fn captured_link_can_be_projected_twice_without_consuming_its_design() {
        let (ir, id, op) = captured();
        let first = payload(&ir, &id, &op).unwrap();
        assert_eq!(first, payload(&ir, &id, &op).unwrap());
        let reference: Value = serde_json::from_str(&first).unwrap();
        assert_eq!(reference["bodies"][0]["name"], "Tool");
        assert!(
            reference["ir"]["design"]["sketch_entities"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty()),
            "captured sketches must retain their geometry"
        );
        assert_eq!(
            reference["ir"]["model"]["features"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(reference["step"]
            .as_str()
            .unwrap()
            .starts_with("ISO-10303-21;"));
    }

    #[test]
    fn derived_host_history_keeps_linked_source_features_in_the_companion() {
        let (ir, _, _) = captured();
        let wire = crate::ir_wire::to_value(&ir).unwrap();
        let features = wire["model"]["features"].as_array().unwrap();
        assert_eq!(features.len(), 4);
        assert!(features.iter().all(|feature| feature["id"]
            .as_str()
            .unwrap()
            .starts_with("onshape:model:feature#")));
    }

    #[test]
    fn onshape_port_unlinked_scopes_remain_in_the_host_plan() {
        let (ir, _, _) = captured();
        let mut design = serde_json::to_value(&ir.design).unwrap();
        for feature in design["features"].as_array_mut().unwrap() {
            if feature.pointer("/definition/operation/value/origin/kind") == Some(&json!("linked"))
            {
                feature["definition"]["operation"]["value"]["origin"]["kind"] = json!("embedded");
            }
        }
        let stated = super::super::timeline::order(&design).unwrap();
        let plan = super::super::Plan::new(&design).unwrap();
        assert_eq!(plan.order.scopes.len(), stated.scopes.len());
        assert_eq!(plan.order.members.len(), stated.members.len());
    }

    #[test]
    fn two_inserts_share_the_source_design_but_keep_their_host_bindings() {
        let (mut ir, id, op) = captured();
        let first: Value = serde_json::from_str(&payload(&ir, &id, &op).unwrap()).unwrap();
        let source_body = op.pointer("/value/source_settings/onshape:body_bindings/value/0/value/1/value/picks/value/0/resolved/0/value").unwrap().as_str().unwrap();
        ir.geometry
            .bodies
            .iter_mut()
            .find(|body| body.id.as_str() == source_body)
            .unwrap()
            .name = Some("Tool".into());
        let second_id = "onshape:model:feature#Second".to_owned();
        let mut second_op = op.clone();
        second_op["value"]["source_settings"]["onshape:body_bindings"]["value"][0]["value"][0]
            ["value"]["value"] = json!("second-tool");
        let first_row = json!({"definition":{"operation":op}});
        let second_row = json!({"definition":{"operation":second_op}});
        let features = BTreeMap::from([(id, &first_row), (second_id.clone(), &second_row)]);
        let projected = references(&ir, &features);
        assert_eq!(projected.len(), 2);
        let second: Value =
            serde_json::from_str(projected.get(&second_id).unwrap().as_ref().unwrap()).unwrap();
        assert_eq!(first["ir"]["design"], second["ir"]["design"]);
        assert_eq!(first["step"], second["step"]);
        assert_ne!(first["bodies"][0]["id"], second["bodies"][0]["id"]);
    }

    #[test]
    fn captured_designs_share_one_size_limit() {
        let mut budget = 5;
        assert_eq!(within(&mut budget, || Ok("abc".into())).unwrap(), "abc");
        assert!(within(&mut budget, || Ok("abc".into())).is_err());
        assert!(within(&mut budget, || Ok(String::new())).is_err());
    }

    #[test]
    fn uncaptured_link_keeps_the_named_refusal() {
        let (mut ir, id, op) = captured();
        ir.model.assets.clear();
        assert_eq!(payload(&ir, &id, &op).unwrap_err(), MISSING);
    }
}
