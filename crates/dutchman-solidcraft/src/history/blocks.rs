//! Explain missing neutral block data without treating definitions as empty sketches.

use serde_json::Value;

pub(super) fn refusal(kind: Option<&str>, definition: &Value) -> String {
    match kind {
        Some("sketch_block_definition") if definition.get("sketch").is_none_or(Value::is_null) =>
            "its sketch block has no resolved sketch binding: cadmpeg must supply the block's sketch geometry before it can be inserted; this is not supported yet".to_owned(),
        Some("sketch_block_instance") if definition.get("block").is_none_or(Value::is_null) =>
            "its sketch block instance has no resolved block definition; this is not supported yet".to_owned(),
        Some("sketch_block_instance") if definition.get("placement").is_none_or(Value::is_null) =>
            "its sketch block instance has no resolved placement; this is not supported yet".to_owned(),
        Some("sketch_block_instance") => "sketch_block_instance is not mapped yet".to_owned(),
        _ => "sketch_block_definition is not mapped yet".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_block_geometry_is_not_an_empty_sketch() {
        for definition in [json!({}), json!({"sketch": null})] {
            assert!(refusal(Some("sketch_block_definition"), &definition)
                .contains("no resolved sketch binding"));
        }
        assert_eq!(
            refusal(
                Some("sketch_block_definition"),
                &json!({"sketch":"sketch:1"})
            ),
            "sketch_block_definition is not mapped yet"
        );
    }

    #[test]
    fn instances_need_both_a_definition_and_a_placement() {
        assert!(refusal(Some("sketch_block_instance"), &json!({}))
            .contains("no resolved block definition"));
        assert!(
            refusal(Some("sketch_block_instance"), &json!({"block":"feature:1"}))
                .contains("no resolved placement")
        );
        assert_eq!(
            refusal(
                Some("sketch_block_instance"),
                &json!({
                    "block":"feature:1", "placement":{"kind":"identity"}
                })
            ),
            "sketch_block_instance is not mapped yet"
        );
    }
}
