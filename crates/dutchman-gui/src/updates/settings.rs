//! Settings rows use the same snapshot and preferences as the prompt.
use super::{
    model::{Preferences, Snapshot},
    prompt::{name, NamePlace},
};
use crate::i18n::{self, Locale, Text};
use eframe::egui;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Update(String),
    Skip(String),
}

pub(crate) fn check(ui: &mut egui::Ui, allowed: bool, automatic: bool, locale: Locale) -> bool {
    ui.add_enabled(
        allowed && automatic,
        egui::Button::new(i18n::text(locale, Text::UpdatesCheck)),
    )
    .clicked()
}

pub(crate) fn show(
    ui: &mut egui::Ui,
    snapshot: &Snapshot,
    preferences: &Preferences,
    allowed: bool,
    busy: bool,
    locale: Locale,
) -> Option<Action> {
    let mut action = None;
    for id in ["app", "electronics", "fusion", "solidcraft"] {
        if !snapshot.applicable(id) {
            continue;
        }
        ui.push_id(id, |ui| {
            let frame = egui::Frame::group(ui.style());
            let width = (ui.available_width() - frame.total_margin().sum().x).max(0.0);
            frame.show(ui, |ui| {
                ui.set_width(width);
                ui.set_min_height(
                    crate::theme::control_height(ui).max(ui.spacing().interact_size.y),
                );
                ui.horizontal_wrapped(|ui| {
                    let heading = ui.label(
                        egui::RichText::new(name(id, locale, NamePlace::Settings))
                            .heading()
                            .size(15.0)
                            .strong(),
                    );
                    heading.ctx.accesskit_node_builder(heading.id, |node| {
                        node.set_role(egui::accesskit::Role::Heading);
                        node.set_label(name(id, locale, NamePlace::Settings));
                    });
                    let versions = if let Some(offer) = snapshot.offers.get(id) {
                        i18n::format(
                            locale,
                            Text::UpdatesSettingsVersions,
                            &[
                                ("installed", snapshot.installed(id)),
                                ("version", &offer.version),
                            ],
                        )
                    } else {
                        snapshot.installed(id).to_owned()
                    };
                    let version = ui.label(versions);
                    if id == "electronics" {
                        if let Some(origin) = &snapshot.electronics {
                            version.on_hover_text(origin.label(locale));
                        }
                    }
                    if let Some(error) = snapshot.errors.get(id) {
                        ui.label(if id == "electronics" && error.trim().is_empty() {
                            i18n::text(locale, Text::ModuleUpdateFailed)
                        } else {
                            error
                        });
                    } else if let Some(offer) = snapshot.offers.get(id) {
                        let summary = offer
                            .summary
                            .lines()
                            .map(str::trim)
                            .find(|line| !line.is_empty())
                            .unwrap_or(i18n::text(locale, Text::UpdatesSettingsFallback));
                        let update = i18n::text(locale, Text::UpdatesRowUpdate);
                        let skip = i18n::text(locale, Text::UpdatesRowSkip);
                        let tail = [update, skip]
                            .into_iter()
                            .map(|label| {
                                ui.fonts_mut(|fonts| {
                                    fonts.layout_no_wrap(
                                        label.into(),
                                        egui::TextStyle::Button.resolve(ui.style()),
                                        ui.visuals().text_color(),
                                    )
                                })
                                .size()
                                .x + 2.0 * ui.spacing().button_padding.x
                                    + ui.spacing().item_spacing.x
                            })
                            .sum();
                        super::prompt::summary_label(ui, summary, tail);
                        if action_button(
                            ui,
                            allowed && preferences.automatic && !busy,
                            locale,
                            Text::UpdatesRowUpdate,
                            Text::UpdatesRowUpdateAccessible,
                            id,
                        )
                        .clicked()
                        {
                            action = Some(Action::Update(id.into()));
                        }
                        let skipped = preferences.is_skipped(id, &offer.version);
                        let response = action_button(
                            ui,
                            !skipped,
                            locale,
                            Text::UpdatesRowSkip,
                            Text::UpdatesRowSkipAccessible,
                            id,
                        );
                        if response.clicked() {
                            action = Some(Action::Skip(id.into()));
                        }
                        if skipped {
                            response.on_disabled_hover_text(i18n::format(
                                locale,
                                Text::UpdatesSkipped,
                                &[("version", &offer.version)],
                            ));
                        }
                    } else if snapshot.generation > 0 && (id != "app" || allowed) {
                        ui.label(i18n::text(locale, Text::UpdatesCurrent));
                    } else {
                        ui.label(i18n::text(locale, Text::UpdatesUnchecked));
                    }
                });
            });
        });
    }
    for id in ["install", "storage"] {
        if let Some(error) = snapshot.errors.get(id) {
            ui.label(error);
        }
    }
    action
}

fn action_button(
    ui: &mut egui::Ui,
    enabled: bool,
    locale: Locale,
    text: Text,
    accessible: Text,
    id: &str,
) -> egui::Response {
    let label = i18n::format(
        locale,
        accessible,
        &[("name", name(id, locale, NamePlace::Settings))],
    );
    let response = ui.add_enabled(enabled, egui::Button::new(i18n::text(locale, text)));
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_label(label.clone()));
    response.on_hover_text(label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::model::{Action as InstallAction, Offer};
    use egui_kittest::kittest::Queryable;
    fn snapshot() -> Snapshot {
        Snapshot {
            generation: 1,
            fusion_supported: Some(true),
            offers: ["app", "electronics", "fusion"]
                .into_iter()
                .map(|id| {
                    (
                        id.into(),
                        Offer {
                            item: id.into(),
                            installed: "0.1.3".into(),
                            version: "0.1.4".into(),
                            summary: "Preserve names when exporting assemblies.".into(),
                            action: InstallAction::Releases("https://example.test".into()),
                        },
                    )
                })
                .collect(),
            ..Default::default()
        }
    }
    #[test]
    fn every_available_row_has_installed_version_summary_and_its_own_actions() {
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(800.0, 800.0))
            .build_state(
                |ctx, state: &mut (Snapshot, Option<Action>)| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        if let Some(action) = show(
                            ui,
                            &state.0,
                            &Preferences::default(),
                            true,
                            false,
                            Locale::En,
                        ) {
                            state.1 = Some(action);
                        }
                    });
                },
                (snapshot(), None),
            );
        h.run_steps(3);
        assert_eq!(h.query_all_by_label("0.1.3 → 0.1.4").count(), 3);
        assert_eq!(
            h.query_all_by_label("Preserve names when exporting assemblies.")
                .count(),
            3
        );
        for (index, id) in ["app", "electronics", "fusion"].into_iter().enumerate() {
            let y = h
                .get_by_label(name(id, Locale::En, NamePlace::Settings))
                .rect()
                .center()
                .y;
            for item in ["0.1.3 → 0.1.4", "Preserve names when exporting assemblies."] {
                let other = h
                    .query_all_by_label(item)
                    .nth(index)
                    .unwrap()
                    .rect()
                    .center()
                    .y;
                assert!(
                    (other - y).abs() < 4.0,
                    "{id}: {item} wrapped at normal width (name y={y}, item y={other})"
                );
            }
        }
        for (id, source) in [
            ("app", "Dutchman"),
            ("electronics", "Electronics module"),
            ("fusion", "Fusion exporter"),
        ] {
            let y = h
                .get_by_label(name(id, Locale::En, NamePlace::Settings))
                .rect()
                .center()
                .y;
            for action in ["Update", "Skip"] {
                let other = h
                    .get_by_label(&format!("{action} {source}"))
                    .rect()
                    .center()
                    .y;
                assert!(
                    (other - y).abs() < 4.0,
                    "{source}: {action} wrapped at normal width"
                );
            }
        }
        assert_eq!(h.query_all_by_label_contains("Update ").count(), 3);
        assert_eq!(h.query_all_by_label_contains("Skip ").count(), 3);
        h.query_all_by_label_contains("Update ")
            .nth(2)
            .unwrap()
            .click_accesskit();
        h.run_steps(3);
        assert_eq!(h.state().1, Some(Action::Update("fusion".into())));
        h.query_all_by_label_contains("Skip ")
            .nth(1)
            .unwrap()
            .click_accesskit();
        h.run_steps(3);
        assert_eq!(h.state().1, Some(Action::Skip("electronics".into())));
        h.state_mut().0.offers.clear();
        h.run_steps(3);
        assert_eq!(h.query_all_by_label("Up to date").count(), 4);
        assert_eq!(h.query_all_by_label_contains("Update ").count(), 0);
        assert_eq!(h.query_all_by_label_contains("Skip ").count(), 0);
    }
    #[test]
    fn skipped_rows_keep_the_offer_and_busy_rows_disable_update() {
        use egui_kittest::kittest::NodeT;
        let snapshot = snapshot();
        let mut prefs = Preferences::default();
        prefs.skip("fusion", "0.1.4");
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(800.0, 800.0))
            .build_ui(move |ui| {
                show(ui, &snapshot, &prefs, true, true, Locale::En);
            });
        h.run_steps(3);
        assert_eq!(h.query_all_by_label("0.1.3 → 0.1.4").count(), 3);
        for update in h.query_all_by_label_contains("Update ") {
            assert!(update.accesskit_node().is_disabled());
        }
        let skip = h.query_all_by_label_contains("Skip ").nth(2).unwrap();
        assert!(skip.accesskit_node().is_disabled());
    }
}
