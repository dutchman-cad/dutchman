//! What a pick may state beyond its target.
use serde_json::Value;

/// The fields a pick may carry that the source states about the pick itself, not about where it
/// resolves: its own `native` name and the geometry it `witness`es. Neither changes which entity
/// the pick names, so a projection that reads the target ignores them.
pub(super) const NAME_AND_WITNESS: &[&str] = &["target", "native", "witness"];

/// The same, and the `resolved` cache, for a projection that reads the target and not the cache.
pub(super) const WITH_RESOLVED: &[&str] = &["target", "native", "witness", "resolved"];

/// The same as [`NAME_AND_WITNESS`], and the component the pick resolves in, to say why it is
/// refused.
pub(super) const WITH_CONTEXT: &[&str] = &["target", "native", "witness", "context"];

/// Whether `pick` states nothing beyond `allowed`. `context` (an occurrence or definition the pick
/// resolves in) and `domain` (the part of the entity it is restricted to) are never in the list a
/// caller passes unless it reads them, so they stay refusals.
pub(super) fn states_only(pick: &Value, allowed: &[&str]) -> bool {
    pick.as_object()
        .is_some_and(|fields| fields.keys().all(|key| allowed.contains(&key.as_str())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn name_and_witness_do_not_change_the_target() {
        let target = json!({"kind":"sketch_entity","value":"e"});
        assert!(states_only(&json!({"target":target}), NAME_AND_WITNESS));
        assert!(states_only(
            &json!({"target":target,"native":{"kind":"name","value":"n"},"witness":{}}),
            NAME_AND_WITNESS
        ));
    }

    #[test]
    fn occurrence_domain_and_unknown_fields_are_refused() {
        let target = json!({"kind":"sketch_entity","value":"e"});
        for field in ["context", "domain", "resolved", "other"] {
            let pick = json!({"target":target, field: {}});
            assert!(!states_only(&pick, NAME_AND_WITNESS), "{field}");
        }
        assert!(!states_only(&json!("pick"), NAME_AND_WITNESS));
    }
}
