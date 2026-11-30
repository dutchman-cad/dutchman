//! Settings rows use the same snapshot and preferences as the prompt.
use super::{
    model::{Preferences, Snapshot},
    prompt::{name, NamePlace},
};
use crate::i18n::{self, Locale, Text};
use eframe::egui;

/// Returns true when the reader requests a shared check pass.
pub(crate) fn show(
    ui: &mut egui::Ui,
    snapshot: &Snapshot,
    preferences: &Preferences,
    allowed: bool,
    locale: Locale,
) -> bool {
    show_platform(
        ui,
        snapshot,
        preferences,
        allowed,
        locale,
        cfg!(any(target_os = "windows", target_os = "macos")),
    )
}
pub(super) fn show_platform(
    ui: &mut egui::Ui,
    snapshot: &Snapshot,
    preferences: &Preferences,
    allowed: bool,
    locale: Locale,
    fusion: bool,
) -> bool {
    let check = ui
        .add_enabled(
            allowed && preferences.automatic,
            egui::Button::new(i18n::text(locale, Text::UpdatesCheck)),
        )
        .clicked();
    for id in ["app", "electronics", "fusion", "solidcraft"] {
        if id == "fusion" && !fusion {
            continue;
        }
        let frame = egui::Frame::group(ui.style());
        let width = (ui.available_width() - frame.total_margin().sum().x).max(0.0);
        frame.show(ui, |ui| {
            ui.set_width(width);
            if id == "electronics" {
                ui.set_min_height(140.0);
                let heading = ui.label(
                    egui::RichText::new(name(id, locale, NamePlace::Settings))
                        .heading()
                        .size(15.0),
                );
                heading.ctx.accesskit_node_builder(heading.id, |node| {
                    node.set_role(egui::accesskit::Role::Heading);
                    node.set_label(name(id, locale, NamePlace::Settings));
                });
                if let Some(installed) = &snapshot.electronics {
                    ui.label(installed.label(locale));
                }
            } else {
                ui.strong(name(id, locale, NamePlace::Settings));
            }
            if let Some(error) = snapshot.errors.get(id) {
                if id == "electronics" && error.trim().is_empty() {
                    ui.label(i18n::text(locale, Text::ModuleUpdateFailed));
                } else {
                    ui.label(error);
                }
            } else if let Some(offer) = snapshot.offers.get(id) {
                if id == "electronics" {
                    ui.label(i18n::format(
                        locale,
                        Text::ModuleUpdateAvailable,
                        &[("version", &offer.version)],
                    ));
                }
                ui.label(i18n::format(
                    locale,
                    Text::UpdatesSettingsVersions,
                    &[("installed", &offer.installed), ("version", &offer.version)],
                ));
                if preferences.is_skipped(id, &offer.version) {
                    ui.label(i18n::format(
                        locale,
                        Text::UpdatesSkipped,
                        &[("version", offer.version.as_str())],
                    ));
                } else {
                    let summary = offer
                        .summary
                        .lines()
                        .map(str::trim)
                        .find(|line| !line.is_empty())
                        .unwrap_or(i18n::text(locale, Text::UpdatesSettingsFallback));
                    super::prompt::summary_label(ui, summary);
                }
            } else if snapshot.generation > 0 && (id != "app" || allowed) {
                if id == "electronics" {
                    if let Some(version) = &snapshot.module_updated {
                        ui.label(i18n::format(
                            locale,
                            Text::ModuleUpdateUpdated,
                            &[("version", version)],
                        ));
                    } else {
                        ui.label(i18n::text(locale, Text::ModuleUpdateUpToDate));
                    }
                } else if id == "app" {
                    ui.label(format!(
                        "Dutchman {} is up to date.",
                        env!("CARGO_PKG_VERSION")
                    ));
                } else {
                    ui.label(i18n::text(locale, Text::UpdatesCurrent));
                }
            } else {
                ui.label(i18n::text(locale, Text::UpdatesUnchecked));
            }
        });
    }
    for id in ["install", "storage"] {
        if let Some(error) = snapshot.errors.get(id) {
            ui.label(error);
        }
    }
    check
}
