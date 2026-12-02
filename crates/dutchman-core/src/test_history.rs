//! Synthetic evaluation fixtures built from cadmpeg's public cube generator.
use serde_json::json;

pub(crate) fn cube() -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let body = ir.geometry.bodies[0].id.clone();
    let scope = ir.model.product_definitions[0].id.clone();
    let feature = "test:model:feature#base";
    let container = "test:design:container#history";
    ir.model.features.push(serde_json::from_value(json!({"id":feature,"ordinal":0,
        "dependencies":[],"source_properties":{},"source_content":[],"outputs":[body],
        "definition":{"kind":"operation","value":{"kind":"base_feature","value":{"bodies":{"kind":"bodies","value":[body]}}}}})).unwrap());
    ir.design.features.push(serde_json::from_value(json!({"id":feature,
        "definition":{"operation":{"kind":"stored","value":{"bodies":[body],"tessellations":[],"origin":{"kind":"base"},"native_options":{},"source_settings":{}}}}})).unwrap());
    ir.design.containers.push(serde_json::from_value(json!({"kind":"ordered","value":{
        "id":container,"kind":"timeline","members":[{"kind":"feature","value":feature}],"folders":[]}})).unwrap());
    let at = json!({"kind":"after","value":{"kind":"feature","value":feature}});
    ir.design.scopes.push(
        serde_json::from_value(json!({"definition":scope,"roots":[container],
        "active_arrangements":[],"occurrences":{},"unproduced":[],
        "current":[{"at":{"kind":"after","value":{"kind":"container","value":container}},"bodies":[body],"poses":[],"status":"current"}]}))
        .unwrap(),
    );
    ir.design.evaluations.push(serde_json::from_value(json!({"id":"test:design:evaluation#base", "scope":scope,
        "of":{"kind":"state","value":at},"status":"current","content":{"base":{"kind":"empty"},
        "delta":{"records":ir.geometry,"removed":[],"names":[],"owners":{},"members":{},"instance_bodies":[],"poses":[]}}})).unwrap());
    ir
}
