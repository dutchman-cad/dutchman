//! Shared presentation state for automatic prompts and Settings.
use super::model::{Offer, Preferences, Snapshot};
use crate::i18n::{self, Locale, Text};
use eframe::egui;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Prompt {
    offers: BTreeMap<String, Offer>,
    selected: BTreeSet<String>,
    seen: BTreeSet<(String, String)>,
    pub open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Update,
    Remind,
    Skip,
}

impl Prompt {
    pub(super) fn dismiss(&mut self) {
        self.seen.extend(
            self.offers
                .iter()
                .map(|(id, offer)| (id.clone(), offer.version.clone())),
        );
        self.open = false;
    }

    pub(crate) fn allow_reminder(&mut self, item: &str, version: &str) {
        self.seen.remove(&(item.into(), version.into()));
    }

    /// Keep pending offers while work is active. New versions start checked.
    pub fn refresh(
        &mut self,
        snapshot: &Snapshot,
        preferences: &Preferences,
        now: u64,
        busy: bool,
    ) {
        let offers: BTreeMap<_, _> = snapshot
            .offers
            .iter()
            .filter(|(id, offer)| {
                snapshot.applicable(id)
                    && preferences.automatic
                    && preferences.eligible(id, &offer.version, now)
            })
            .map(|(id, offer)| (id.clone(), offer.clone()))
            .collect();
        for (id, offer) in &offers {
            if self
                .offers
                .get(id)
                .is_none_or(|old| old.version != offer.version)
            {
                self.selected.insert(id.clone());
            }
        }
        self.selected.retain(|id| offers.contains_key(id));
        self.offers = offers;
        if busy || self.offers.is_empty() {
            self.open = false;
        } else if self
            .offers
            .iter()
            .any(|(id, offer)| !self.seen.contains(&(id.clone(), offer.version.clone())))
        {
            self.open = true;
        }
    }

    /// Recheck activity on click, then return an immutable ordered installation plan.
    pub fn decide(
        &mut self,
        decision: Decision,
        preferences: &mut Preferences,
        now: u64,
        busy: bool,
    ) -> Vec<Offer> {
        if busy {
            self.open = false;
            return Vec::new();
        }
        let mut plan = Vec::new();
        for (id, offer) in &self.offers {
            match decision {
                Decision::Skip => preferences.skip(id, &offer.version),
                Decision::Remind => preferences.remind(id, &offer.version, now),
                Decision::Update if self.selected.contains(id) => plan.push(offer.clone()),
                Decision::Update => {}
            }
            if decision == Decision::Update {
                self.seen.insert((id.clone(), offer.version.clone()));
            }
        }
        // Modules and exporter finish before the app can restart.
        plan.sort_by_key(|offer| offer.item == "app");
        self.open = false;
        plan
    }

    pub(crate) fn window(
        &mut self,
        ctx: &egui::Context,
        busy: bool,
        locale: Locale,
    ) -> Option<Decision> {
        if !self.open || busy {
            return None;
        }
        let mut decision = None;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("combined-updates-prompt"))
            .area(
                egui::Modal::default_area(egui::Id::new("combined-updates-prompt")).fade_in(false),
            )
            .frame(
                egui::Frame::popup(&ctx.style())
                    .fill(ctx.style().visuals.window_fill().to_opaque()),
            )
            .show(ctx, |ui| {
                ui.set_width(520.0);
                ui.horizontal(|ui| {
                    ui.heading(i18n::text(locale, Text::UpdatesTitle));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (rect, response) = ui.allocate_exact_size(
                            egui::Vec2::splat(ui.spacing().icon_width),
                            egui::Sense::click(),
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                ui.is_enabled(),
                                i18n::text(locale, Text::UpdatesClose),
                            )
                        });
                        let visuals = ui.style().interact(&response);
                        let icon = rect.shrink(2.0).expand(visuals.expansion);
                        ui.painter().line_segment(
                            [icon.left_top(), icon.right_bottom()],
                            visuals.fg_stroke,
                        );
                        ui.painter().line_segment(
                            [icon.right_top(), icon.left_bottom()],
                            visuals.fg_stroke,
                        );
                        let response =
                            response.on_hover_text(i18n::text(locale, Text::UpdatesClose));
                        close = response.clicked();
                    });
                });
                ui.separator();
                for (id, offer) in &self.offers {
                    ui.horizontal_wrapped(|ui| {
                        let mut checked = self.selected.contains(id);
                        if ui
                            .checkbox(
                                &mut checked,
                                egui::RichText::new(name(id, locale, NamePlace::Prompt))
                                    .heading()
                                    .size(15.0)
                                    .strong(),
                            )
                            .changed()
                        {
                            if checked {
                                self.selected.insert(id.clone());
                            } else {
                                self.selected.remove(id);
                            }
                        }
                        ui.label(i18n::format(
                            locale,
                            Text::UpdatesPromptVersions,
                            &[("installed", &offer.installed), ("version", &offer.version)],
                        ));
                        let summary = offer
                            .summary
                            .lines()
                            .map(str::trim)
                            .find(|line| !line.is_empty())
                            .unwrap_or(i18n::text(locale, Text::UpdatesPromptFallback));
                        summary_label(ui, summary, 0.0);
                    });
                    ui.separator();
                }
                if self.selected.contains("app") {
                    ui.label(i18n::text(locale, Text::UpdatesRestart));
                }
                if self.offers.contains_key("solidcraft") {
                    ui.label(i18n::text(locale, Text::UpdatesSolidCraftHint));
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !self.selected.is_empty(),
                            egui::Button::new(i18n::text(locale, Text::UpdatesUpdate)),
                        )
                        .clicked()
                    {
                        decision = Some(Decision::Update);
                    }
                    if ui.button(i18n::text(locale, Text::UpdatesRemind)).clicked() {
                        decision = Some(Decision::Remind);
                    }
                    if ui.button(i18n::text(locale, Text::UpdatesSkip)).clicked() {
                        decision = Some(Decision::Skip);
                    }
                });
            });
        if decision.is_none() && (close || modal.should_close()) {
            self.dismiss();
        }
        decision
    }
}

/// A compact summary; reserve the trailing controls and show its full text on hover.
pub(super) fn summary_label(ui: &mut egui::Ui, summary: &str, tail: f32) {
    let spacing = ui.spacing().item_spacing.x;
    let available = ui.available_size_before_wrap().x - tail - spacing;
    let width = if available >= 80.0 {
        available
    } else {
        (ui.max_rect().width() - tail - spacing).max(80.0)
    };
    ui.add_sized(
        egui::vec2(width, ui.spacing().interact_size.y),
        egui::Label::new(summary).truncate(),
    )
    .on_hover_text(summary);
}

pub(crate) enum NamePlace {
    Prompt,
    Settings,
    Progress,
}
pub(crate) fn name(id: &str, locale: Locale, place: NamePlace) -> &str {
    let text = match (place, id) {
        (NamePlace::Prompt, "app") => Text::UpdatesPromptAppName,
        (NamePlace::Prompt, "electronics") => Text::UpdatesPromptElectronicsName,
        (NamePlace::Prompt, "fusion") => Text::UpdatesPromptFusionName,
        (NamePlace::Prompt, "solidcraft") => Text::UpdatesPromptSolidCraftName,
        (NamePlace::Settings, "app") => Text::UpdatesSettingsAppName,
        (NamePlace::Settings, "electronics") => Text::UpdatesSettingsElectronicsName,
        (NamePlace::Settings, "fusion") => Text::UpdatesSettingsFusionName,
        (NamePlace::Settings, "solidcraft") => Text::UpdatesSettingsSolidCraftName,
        (NamePlace::Progress, "app") => Text::UpdatesProgressAppName,
        (NamePlace::Progress, "electronics") => Text::UpdatesProgressElectronicsName,
        (NamePlace::Progress, "fusion") => Text::UpdatesProgressFusionName,
        (NamePlace::Progress, "solidcraft") => Text::UpdatesProgressSolidCraftName,
        (_, other) => return other,
    };
    i18n::text(locale, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::model::Action;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn escape_and_close_dismiss_without_skip_or_reminder() {
        for escape in [true, false] {
            let mut snapshot = snapshot(&["app"]);
            let preferences = Preferences::default();
            let before = serde_json::to_value(&preferences).unwrap();
            let mut prompt = Prompt::default();
            prompt.refresh(&snapshot, &preferences, 100, false);
            let mut h = egui_kittest::Harness::builder().build_state(
                |ctx, prompt: &mut Prompt| {
                    assert!(prompt.window(ctx, false, Locale::En).is_none());
                },
                prompt,
            );
            h.run_steps(3);
            if escape {
                h.key_press(egui::Key::Escape);
            } else {
                h.get_by_label("Close").click_accesskit();
            }
            h.run_steps(3);
            assert!(!h.state().open);
            h.state_mut().refresh(&snapshot, &preferences, 101, false);
            assert!(!h.state().open);
            assert_eq!(serde_json::to_value(&preferences).unwrap(), before);
            assert!(preferences.eligible("app", "0.4.4", 101));
            snapshot.offers.get_mut("app").unwrap().version = "0.5.0".into();
            h.state_mut().refresh(&snapshot, &preferences, 101, false);
            assert!(h.state().open);
        }
    }

    #[test]
    fn both_views_use_the_same_platform_sources() {
        for fusion in [false, true] {
            let mut snapshot = snapshot(&["app", "electronics", "fusion"]);
            snapshot.fusion_supported = Some(fusion);
            let prefs = Preferences::default();
            let mut prompt = Prompt::default();
            prompt.refresh(&snapshot, &prefs, 0, false);
            let mut h = egui_kittest::Harness::builder()
                .with_size(egui::vec2(800.0, 800.0))
                .build_ui(move |ui| {
                    super::super::settings::show(ui, &snapshot, &prefs, true, false, Locale::En);
                });
            h.run_steps(3);
            for id in ["app", "electronics", "fusion"] {
                let in_settings = h
                    .query_by_label(name(id, Locale::En, NamePlace::Settings))
                    .is_some();
                assert_eq!(
                    in_settings,
                    prompt.offers.contains_key(id),
                    "{id}, fusion={fusion}"
                );
            }
        }
    }

    #[test]
    fn restart_line_tracks_the_dutchman_checkbox_live() {
        let mut prompt = Prompt::default();
        prompt.refresh(
            &snapshot(&["app", "electronics", "fusion"]),
            &Preferences::default(),
            0,
            false,
        );
        let mut h = egui_kittest::Harness::builder().build_state(
            |ctx, prompt: &mut Prompt| {
                prompt.window(ctx, false, Locale::En);
            },
            prompt,
        );
        h.run_steps(3);
        let restart = "Dutchman restarts at the end to finish its own update.";
        h.get_by_label(restart);
        h.get_by_label("Dutchman").click_accesskit();
        h.run_steps(3);
        assert!(h.query_by_label(restart).is_none());
        h.get_by_label("Dutchman").click_accesskit();
        h.run_steps(3);
        h.get_by_label(restart);
    }

    fn snapshot(ids: &[&str]) -> Snapshot {
        Snapshot {
            fusion_supported: Some(true),
            offers: ids
                .iter()
                .map(|id| {
                    (
                        (*id).into(),
                        Offer {
                            item: (*id).into(),
                            installed: "0.4.1".into(),
                            version: "0.4.4".into(),
                            summary: "New release".into(),
                            action: Action::Releases("https://example.test".into()),
                        },
                    )
                })
                .collect(),
            ..Snapshot::default()
        }
    }

    #[test]
    fn one_and_many_defer_until_idle_and_recheck_on_click() {
        for ids in [vec!["app"], vec!["app", "electronics", "fusion"]] {
            let mut prompt = Prompt::default();
            let mut prefs = Preferences::default();
            let snapshot = snapshot(&ids);
            prompt.refresh(&snapshot, &prefs, 0, true);
            assert!(!prompt.open);
            prompt.refresh(&snapshot, &prefs, 0, false);
            assert!(prompt.open);
            assert!(prompt
                .decide(Decision::Update, &mut prefs, 0, true)
                .is_empty());
            prompt.refresh(&snapshot, &prefs, 0, false);
            assert!(prompt.open);
            let plan = prompt.decide(Decision::Update, &mut prefs, 0, false);
            assert_eq!(plan.len(), ids.len());
            assert_eq!(plan.last().unwrap().item, "app");
        }
    }

    #[test]
    fn reminders_and_skips_are_per_version_and_survive_serialization() {
        for decision in [Decision::Skip, Decision::Remind] {
            let mut prompt = Prompt::default();
            let mut prefs = Preferences::default();
            let mut snapshot = snapshot(&["app", "electronics"]);
            prompt.refresh(&snapshot, &prefs, 100, false);
            prompt.decide(decision, &mut prefs, 100, false);
            let prefs: Preferences =
                serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
            assert!(!prefs.eligible("app", "0.4.4", 101));
            assert!(prefs.eligible("app", "0.4.5", 101));
            assert_eq!(
                prefs.eligible("app", "0.4.4", 100 + 3 * 86400),
                decision == Decision::Remind
            );
            snapshot.offers.get_mut("app").unwrap().version = "0.4.5".into();
            prompt.refresh(&snapshot, &prefs, 101, false);
            assert!(prompt.open);
        }
    }

    #[test]
    fn empty_snapshot_has_no_window_and_partial_error_keeps_healthy_offer() {
        let mut prompt = Prompt::default();
        let prefs = Preferences::default();
        prompt.refresh(&Snapshot::default(), &prefs, 0, false);
        assert!(!prompt.open);
        let mut snapshot = snapshot(&["electronics"]);
        snapshot
            .errors
            .insert("app".into(), "Try again later.".into());
        prompt.refresh(&snapshot, &prefs, 0, false);
        assert!(prompt.open);
        assert_eq!(prompt.offers.len(), 1);
    }
}

#[cfg(all(test, feature = "test-support"))]
mod screenshots {
    use super::super::model::Action;
    use super::*;
    #[cfg(feature = "test-support")]
    #[test]
    #[ignore = "renders GPU screenshots; set DUTCHMAN_GUI_SCREENSHOTS"]
    fn combined_update_screenshots() {
        let directory =
            std::path::PathBuf::from(std::env::var_os("DUTCHMAN_GUI_SCREENSHOTS").unwrap());
        let directory = if directory.is_absolute() {
            directory
        } else {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(directory)
        };
        std::fs::create_dir_all(&directory).unwrap();
        for (language, locale) in [("en", Locale::En), ("de-DE", Locale::De)] {
            for (theme, dark) in [("day", false), ("night", true)] {
                for view in ["three", "one", "settings"] {
                    let mut snapshot = Snapshot {
                        generation: 1,
                        fusion_supported: Some(true),
                        installed: [("solidcraft".into(), "0.52.0".into())].into(),
                        ..Snapshot::default()
                    };
                    if view != "one" {
                        snapshot.electronics =
                            Some(crate::module_update::Installed::Included("0.1.3".into()));
                    }
                    for id in if view == "one" {
                        vec!["app"]
                    } else {
                        vec!["app", "electronics", "fusion"]
                    } {
                        snapshot.offers.insert(
                            id.into(),
                            Offer {
                                item: id.into(),
                                installed: match id { "app" => "0.4.0", "electronics" => "0.1.3", _ => "0.4.3" }.into(),
                                version: match id { "app" => "0.5.0", "electronics" => "0.1.4", _ => "0.4.4" }.into(),
                                summary: match id {
                                    "app" => "Choose and install desktop updates together in one window.",
                                    "electronics" => "Keep component names and board placements when exporting assemblies.",
                                    _ => "Resume interrupted exports without repeating completed designs.",
                                }.into(),
                                action: Action::Releases("https://example.test/releases".into()),
                            },
                        );
                    }
                    let preferences = Preferences::default();
                    let mut prompt = Prompt::default();
                    prompt.refresh(&snapshot, &preferences, 0, false);
                    let updater = crate::update::Updater::preview_updates(snapshot.clone(), locale);
                    struct Preview {
                        app: crate::App,
                        updater: crate::update::Updater,
                        prompt: Prompt,
                        locale: Locale,
                        settings: bool,
                    }
                    impl eframe::App for Preview {
                        fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
                            self.app.ui(ctx);
                            if self.settings {
                                self.updater.windows(ctx, true, 72.0);
                            } else {
                                self.prompt.window(ctx, false, self.locale);
                            }
                        }
                    }
                    let mut harness = egui_kittest::Harness::builder()
                        .with_size(egui::vec2(1280.0, 800.0))
                        .build_eframe(move |cc| {
                            crate::worker::convert_in_process_for_tests();
                            crate::set_diagnostics_folder(std::path::PathBuf::from(
                                "/tmp/demo/diagnostics",
                            ));
                            let mut app = crate::App::new(cc);
                            app.preview_solidcraft(Some("0.52.0"));
                            Preview {
                                app,
                                updater,
                                prompt,
                                locale,
                                settings: view == "settings",
                            }
                        });
                    harness.ctx.set_theme(if dark {
                        egui::Theme::Dark
                    } else {
                        egui::Theme::Light
                    });
                    harness.run_steps(8);
                    let image = harness.render().unwrap();
                    assert_eq!(image.dimensions(), (1280, 800));
                    image
                        .save(directory.join(format!("{language}-{theme}-{view}.png")))
                        .unwrap();
                }
            }
        }
    }
}
