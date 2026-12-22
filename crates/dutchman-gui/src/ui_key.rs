//! Stable control identities for UI automation. They never depend on displayed text.
use eframe::egui;

pub(crate) fn tag(response: egui::Response, key: &str) -> egui::Response {
    // Automation metadata is absent from released apps and does not change painting or IDs.
    #[cfg(any(test, debug_assertions, feature = "test-support"))]
    response.ctx.accesskit_node_builder(response.id, |node| {
        let help = node.description().unwrap_or("").to_owned();
        node.set_description(format!("{help}\n[dutchman-control:{key}]"));
    });
    #[cfg(not(any(test, debug_assertions, feature = "test-support")))]
    let _ = key;
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{self, Locale, Text};
    use egui_kittest::kittest::{NodeT, Queryable};

    #[test]
    fn a_control_keeps_its_key_and_help_in_both_languages() {
        for locale in [Locale::En, Locale::De] {
            let mut harness = egui_kittest::Harness::new_ui(|ui| {
                let response = ui.button(i18n::text(locale, Text::SettingsTitle));
                response.ctx.accesskit_node_builder(response.id, |node| {
                    node.set_description("Existing help");
                });
                tag(response, "settings.title");
            });
            harness.run();
            let node = harness.get_by_role(egui::accesskit::Role::Button);
            let description = node
                .accesskit_node()
                .description()
                .unwrap_or_default()
                .to_owned();
            assert!(description.contains("Existing help"));
            assert!(description.contains("[dutchman-control:settings.title]"));
            assert!(harness
                .query_by_label(i18n::text(locale, Text::SettingsTitle))
                .is_some());
        }
    }
}
