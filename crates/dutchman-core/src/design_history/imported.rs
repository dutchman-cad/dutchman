//! SolidWorks imports have no recipe. Never replay a changed final body as their base.
use super::{json::kind, states::StateIndex, Plan};
use cadmpeg_ir::CadIr;
use serde_json::{json, Value};

fn is_imported(operation: &Value) -> bool {
    let native = operation.pointer("/value/kind");
    kind(operation) == Some("native")
        && native.is_some_and(|v| {
            v.as_str() == Some("sldprt:Imported")
                || (v.get("codec").and_then(Value::as_str) == Some("sldprt")
                    && v.pointer("/value/kind").and_then(Value::as_str) == Some("text")
                    && v.pointer("/value/value").and_then(Value::as_str) == Some("Imported"))
        })
}

fn harmless(operation: &Value) -> bool {
    matches!(kind(operation), Some("sketch" | "datum"))
}

fn adds_only(operation: &Value) -> bool {
    matches!(
        kind(operation),
        Some("extrude" | "revolve" | "sweep" | "loft")
    ) && operation
        .pointer("/value/output/boolean/kind")
        .and_then(Value::as_str)
        == Some("new_body")
}

fn base(bodies: &[String]) -> Value {
    json!({"kind":"base_feature","value":{"bodies":{"kind":"resolved","value":{"bodies":bodies,"native":"SolidWorks Imported body"}}}})
}

pub(super) fn prepare(plan: &mut Plan, ir: &CadIr, states: &StateIndex<'_>) {
    for (ordinal, id) in plan.order.members.iter().enumerate() {
        let operation = |id: &String| {
            plan.features
                .get(id)
                .and_then(|f| f.pointer("/definition/operation"))
        };
        let Some(op) = operation(id) else { continue };
        if !is_imported(op) {
            continue;
        }
        // Tool evaluations and ordinal model evaluations are resolved by the shared
        // state index, including topology retained outside the final geometry.
        let captured = states.made_by(id);
        let result = if captured.len() == 1 {
            Ok(json!({"kind":"base_feature","value":{"bodies":{"kind":"unresolved"}}}))
        } else {
            let before_clear = plan
                .order
                .members
                .iter()
                .take(ordinal)
                .all(|id| operation(id).is_some_and(harmless));
            let later: Vec<_> = plan
                .order
                .members
                .iter()
                .skip(ordinal.saturating_add(1))
                .collect();
            let later_clear = later
                .iter()
                .all(|id| operation(id).is_some_and(|op| harmless(op) || adds_only(op)));
            let mut excluded = std::collections::BTreeSet::new();
            let identities_known = later.iter().all(|id| {
                if operation(id).is_some_and(harmless) {
                    return true;
                }
                let bodies = states.named_outputs(id);
                let known = !bodies.is_empty();
                excluded.extend(bodies);
                known
            });
            let bodies: Vec<String> = ir
                .geometry
                .bodies
                .iter()
                .filter(|b| !excluded.contains(b.id.as_str()))
                .map(|b| b.id.as_str().to_owned())
                .collect();
            if before_clear
                && later_clear
                && identities_known
                && !bodies.is_empty()
                && plan.order.scopes.len() == 1
            {
                Ok(base(&bodies))
            } else {
                Err("Imported body is not supported yet: no feature body payload or unique body state at its ordinal; the final body cannot be used because a first solid feature with only later independent new bodies is not proven".into())
            }
        };
        plan.imported.insert(id.clone(), result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_new_bodies_preserve_an_import() {
        assert!(adds_only(
            &json!({"kind":"extrude","value":{"output":{"boolean":{"kind":"new_body"}}}})
        ));
        assert!(!adds_only(
            &json!({"kind":"extrude","value":{"output":{"boolean":{"kind":"apply","op":{"kind":"cut"}}}}})
        ));
        assert!(!adds_only(&json!({"kind":"native"})));
    }
}
