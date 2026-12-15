//! Usage statistics in the desktop app: the first-start notice, Settings > Privacy and the
//! viewer of the pending report. The counting and the sending rules are in `dutchman-telemetry`
//! and [`crate::telemetry_send`]; this module is only what the reader sees and chooses.
//!
//! Sharing is opt-in: nothing is counted or sent until the reader chooses "Send daily conversion
//! counts". Choosing Settings from the notice leaves it pending for the next start; "No thanks",
//! closing the notice with its X, or turning sharing off dismisses it for good.

use crate::i18n::{self, Locale, Text};
use crate::telemetry_send::Uploader;
use dutchman_telemetry::{Consent, OffReason, TelemetryEnv};
use eframe::egui;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

/// How often the shared file is looked at while a window shows it.
const REFRESH: Duration = Duration::from_secs(2);

/// What the windows show, read from the shared `telemetry.json`.
#[derive(Default)]
struct View {
    consent: Option<Consent>,
    reason: Option<OffReason>,
    error: Option<String>,
    /// Each pending day with the exact JSON that would be sent for it.
    pending: Vec<(String, String)>,
}

/// What the notice's buttons asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoticeAnswer {
    OpenSettings,
}

pub(crate) struct Privacy {
    env: Arc<dyn Fn() -> Option<TelemetryEnv> + Send + Sync>,
    locale: Locale,
    view: View,
    loaded: Option<Instant>,
    /// Sent to Settings in this run; it comes back at the next start.
    notice_hidden: bool,
    viewer_open: bool,
    uploader: Uploader,
}

impl Privacy {
    pub(crate) fn new() -> Self {
        Self::with_env(Arc::new(TelemetryEnv::current), Uploader::production())
    }
    pub(crate) fn with_env(
        env: Arc<dyn Fn() -> Option<TelemetryEnv> + Send + Sync>,
        uploader: Uploader,
    ) -> Self {
        let mut privacy = Self {
            env,
            locale: i18n::current_locale(),
            view: View::default(),
            loaded: None,
            notice_hidden: false,
            viewer_open: false,
            uploader,
        };
        privacy.reload();
        privacy
    }

    fn reload(&mut self) {
        self.loaded = Some(Instant::now());
        let Some(env) = (self.env)() else {
            self.view = View {
                consent: Some(Consent::Off),
                reason: Some(OffReason::SourceBuild),
                ..View::default()
            };
            return;
        };
        let mut view = View {
            reason: env.off_reason(),
            ..View::default()
        };
        match env.consent() {
            Ok(consent) => view.consent = Some(consent),
            Err(error) => view.error = Some(error.to_string()),
        }
        if view.reason.is_none() && view.consent == Some(Consent::Accepted) {
            match env.pending_days() {
                Ok(days) => {
                    for day in days {
                        if let Ok(Some(report)) = env.peek_report(&day) {
                            view.pending
                                .push((day, dutchman_telemetry::report_json(&report)));
                        }
                    }
                }
                Err(error) => view.error = Some(error.to_string()),
            }
        }
        self.view = view;
    }
    fn refresh(&mut self) {
        if self.loaded.is_none_or(|at| at.elapsed() >= REFRESH) {
            self.reload();
        }
    }

    /// Whether the first-start notice is waiting for an answer.
    pub(crate) fn notice_pending(&self) -> bool {
        self.view.consent == Some(Consent::Unset)
            && self.view.reason.is_none()
            && !self.notice_hidden
    }
    /// Sharing is on and nothing overrides it.
    pub(crate) fn sharing(&self) -> bool {
        self.view.consent == Some(Consent::Accepted) && self.view.reason.is_none()
    }
    fn set(&mut self, consent: Consent) {
        if let Some(env) = (self.env)() {
            if let Err(error) = env.set_consent(consent) {
                log::debug!("Could not save the usage statistics choice: {error}");
            }
        }
        self.reload();
    }
    /// "Send daily conversion counts" on the notice, or the switch turned on in Settings.
    pub(crate) fn opt_in(&mut self) {
        self.set(Consent::Accepted);
    }
    /// The switch turned off in Settings.
    pub(crate) fn decline(&mut self) {
        self.set(Consent::Off);
    }
    pub(crate) fn reset_id(&mut self) {
        if let Some(env) = (self.env)() {
            if let Err(error) = env.reset() {
                log::debug!("Could not reset the usage statistics ID: {error}");
            }
        }
        self.reload();
    }
    /// Choosing Settings from the notice leaves it pending for the next start.
    pub(crate) fn hide_notice_for_now(&mut self) {
        self.notice_hidden = true;
    }
    pub(crate) fn batch_finished(&mut self) {
        self.uploader.batch_finished();
    }
    pub(crate) fn poll(&mut self, idle: bool, updates_allowed: bool) {
        self.uploader.poll(idle, updates_allowed);
    }
    pub(crate) fn uploading(&self) -> bool {
        self.uploader.uploading()
    }
    /// The JSON the pending-report viewer shows, one text per day.
    #[cfg(test)]
    pub(crate) fn pending(&self) -> &[(String, String)] {
        &self.view.pending
    }
    #[cfg_attr(not(feature = "test-support"), allow(dead_code))]
    pub(crate) fn set_locale(&mut self, locale: Locale) {
        self.locale = locale;
    }

    /// The first-start notice. Settings leaves it pending for the next start; closing it with
    /// its X counts as "No thanks".
    pub(crate) fn notice(&mut self, ctx: &egui::Context) -> Option<NoticeAnswer> {
        self.refresh();
        if !self.notice_pending() {
            return None;
        }
        let locale = self.locale;
        let mut answer = None;
        let mut open = true;
        let mut choice = None;
        egui::Window::new(i18n::text(locale, Text::PrivacyNoticeTitle))
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .collapsible(false)
            .resizable(false)
            .default_width(440.0)
            .open(&mut open)
            .show(ctx, |ui| {
                crate::ui_key::tag(
                    ui.label(i18n::text(locale, Text::PrivacyNotice)),
                    "privacy.notice",
                );
                ui.add_space(crate::theme::SPACE_2);
                ui.horizontal_wrapped(|ui| {
                    // No nudge: the two answers are identical plain buttons of the same size,
                    // and "No thanks" comes first, so the sharing answer is not the first,
                    // highlighted or default one.
                    if crate::ui_key::tag(
                        ui.button(i18n::text(locale, Text::PrivacyNoticeNo)),
                        "privacy.notice_no",
                    )
                    .clicked()
                    {
                        choice = Some(false);
                    }
                    if crate::ui_key::tag(
                        ui.button(i18n::text(locale, Text::PrivacyNoticeYes)),
                        "privacy.notice_yes",
                    )
                    .clicked()
                    {
                        choice = Some(true);
                    }
                    if crate::ui_key::tag(
                        ui.button(i18n::text(locale, Text::PrivacyNoticeSettings)),
                        "privacy.notice_settings",
                    )
                    .clicked()
                    {
                        answer = Some(NoticeAnswer::OpenSettings);
                    }
                });
            });
        match choice {
            Some(true) => self.opt_in(),
            Some(false) => self.decline(),
            // Closing the notice with its X is "No thanks": nothing is sent, sharing stays off
            // and the question is not asked again.
            None if !open => self.decline(),
            None if answer.is_some() => self.hide_notice_for_now(),
            None => {}
        }
        answer
    }

    /// The Privacy section of the Settings window. `updates_on` is the reader's own automatic
    /// update switch, which sending follows.
    pub(crate) fn settings_ui(&mut self, ui: &mut egui::Ui, updates_on: bool) {
        self.refresh();
        let locale = self.locale;
        let heading = crate::ui_key::tag(
            ui.heading(i18n::text(locale, Text::PrivacyHeading)),
            "privacy.heading",
        );
        heading.ctx.accesskit_node_builder(heading.id, |node| {
            node.set_role(egui::accesskit::Role::Heading);
            node.set_label(i18n::text(locale, Text::PrivacyHeading));
        });
        let controlled = self.view.reason.is_some();
        let mut on = self.sharing();
        let changed = crate::ui_key::tag(
            ui.add_enabled(
                !controlled && self.view.error.is_none(),
                egui::Checkbox::new(&mut on, i18n::text(locale, Text::PrivacyShare)),
            ),
            "privacy.notice_yes",
        )
        .changed();
        if changed {
            if on {
                self.opt_in();
            } else {
                self.decline();
            }
        }
        let explanation = match self.view.reason {
            Some(OffReason::SourceBuild) => Some(Text::PrivacySourceBuild),
            Some(OffReason::DoNotTrack) => Some(Text::PrivacyDoNotTrack),
            Some(OffReason::NoTelemetry) => Some(Text::PrivacyNoTelemetry),
            Some(OffReason::Policy) => Some(Text::PrivacyPolicy),
            None => None,
        };
        if let Some(text) = explanation {
            ui.label(i18n::text(locale, text));
        } else {
            crate::ui_key::tag(
                ui.label(i18n::text(locale, Text::PrivacyExplain)),
                "privacy.explain",
            );
            if self.sharing() && !updates_on {
                crate::ui_key::tag(
                    ui.label(i18n::text(locale, Text::PrivacyUpdatesOff)),
                    "privacy.updates_off",
                );
            }
        }
        if let Some(error) = &self.view.error {
            crate::ui_key::tag(
                ui.label(i18n::format(
                    locale,
                    Text::PrivacyReadError,
                    &[("error", error)],
                )),
                "privacy.read_error",
            );
        }
        ui.horizontal(|ui| {
            let label = if self.viewer_open {
                Text::PrivacyHidePending
            } else {
                Text::PrivacyShowPending
            };
            if ui
                .add_enabled(self.sharing(), egui::Button::new(i18n::text(locale, label)))
                .clicked()
            {
                self.viewer_open = !self.viewer_open;
                self.reload();
            }
            if crate::ui_key::tag(
                ui.add_enabled(
                    self.sharing(),
                    egui::Button::new(i18n::text(locale, Text::PrivacyResetId)),
                ),
                "privacy.reset_id",
            )
            .on_hover_text(i18n::text(locale, Text::PrivacyResetHelp))
            .clicked()
            {
                self.reset_id();
            }
        });
    }

    /// The pending-report viewer: the exact JSON each request would carry.
    pub(crate) fn viewer(&mut self, ctx: &egui::Context) {
        if self.viewer_open && !self.sharing() {
            self.viewer_open = false;
        }
        if !self.viewer_open {
            return;
        }
        self.refresh();
        let locale = self.locale;
        let mut open = true;
        egui::Window::new(i18n::text(locale, Text::PrivacyPendingTitle))
            .open(&mut open)
            .collapsible(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                crate::ui_key::tag(
                    ui.label(i18n::text(locale, Text::PrivacyPendingIntro)),
                    "privacy.pending_intro",
                );
                egui::ScrollArea::vertical()
                    .max_height(420.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if self.view.pending.is_empty() {
                            crate::ui_key::tag(
                                ui.label(i18n::text(locale, Text::PrivacyNothingPending)),
                                "privacy.nothing_pending",
                            );
                        }
                        for (day, json) in &self.view.pending {
                            ui.strong(i18n::format(
                                locale,
                                Text::PrivacyPendingDay,
                                &[("day", day)],
                            ));
                            ui.add(
                                egui::Label::new(egui::RichText::new(json).monospace())
                                    .selectable(true),
                            );
                        }
                    });
            });
        self.viewer_open = open;
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use dutchman_telemetry::{Conversion, EntryPoint, Outcome};
    use std::sync::Mutex;

    struct Nowhere;
    impl crate::telemetry_send::Transport for Nowhere {
        fn post(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
    }
    type Controls = Arc<Mutex<(Option<String>, Option<String>, bool)>>;
    fn privacy(dir: &std::path::Path) -> (Privacy, Controls) {
        let controls: Controls = Arc::new(Mutex::new((None, None, true)));
        let (path, seen) = (dir.to_owned(), controls.clone());
        let make = move || {
            let (dnt, none, build) = seen.lock().unwrap().clone();
            Some(TelemetryEnv {
                enabled_build: build,
                config: path.join("config"),
                policy: path.join("policy.json"),
                do_not_track: dnt,
                no_telemetry: none,
                today: 20000,
            })
        };
        let uploader = Uploader::with(make.clone(), Arc::new(Nowhere), || 20000 * 86400);
        (Privacy::with_env(Arc::new(make), uploader), controls)
    }
    fn count(dir: &std::path::Path) {
        let e = TelemetryEnv {
            enabled_build: true,
            config: dir.join("config"),
            policy: dir.join("policy.json"),
            do_not_track: None,
            no_telemetry: None,
            today: 20000,
        };
        e.record(Conversion {
            format: "onshape",
            entry_point: EntryPoint::App,
            outcome: Outcome::Partial,
            loss_codes: vec![],
            size: None,
            elapsed: None,
        })
        .unwrap();
    }
    fn run(privacy: &mut Privacy, show: impl FnOnce(&mut Privacy, &egui::Context)) {
        let ctx = egui::Context::default();
        let mut show = Some(show);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            if let Some(show) = show.take() {
                show(privacy, ctx);
            }
        });
    }

    #[test]
    fn nothing_is_counted_before_yes_and_settings_leaves_the_notice_pending() {
        let dir = tempfile::tempdir().unwrap();
        let (mut p, _) = privacy(dir.path());
        assert!(p.notice_pending());
        count(dir.path());
        assert!(p.pending().is_empty());
        assert!(!dir.path().join("config").exists());
        // Going to Settings hides it for this run only: a new start shows it again.
        p.hide_notice_for_now();
        assert!(!p.notice_pending());
        assert!(!dir.path().join("config").exists());
        let (next, _) = privacy(dir.path());
        assert!(next.notice_pending());
        // Saying yes turns counting on.
        let (mut p, _) = privacy(dir.path());
        p.opt_in();
        assert!(!p.notice_pending() && p.sharing());
        count(dir.path());
        p.reload();
        assert_eq!(p.pending().len(), 1);
    }

    #[test]
    fn turning_sharing_off_dismisses_the_notice_and_on_counts_as_ok() {
        let dir = tempfile::tempdir().unwrap();
        let (mut p, _) = privacy(dir.path());
        p.decline();
        assert!(!p.notice_pending() && !p.sharing());
        let (next, _) = privacy(dir.path());
        assert!(!next.notice_pending());
        let (mut p, _) = privacy(dir.path());
        p.opt_in();
        assert!(p.sharing());
    }

    #[test]
    fn each_off_control_hides_the_notice_and_the_switch_with_its_reason() {
        for (index, reason) in [
            (0, OffReason::DoNotTrack),
            (1, OffReason::NoTelemetry),
            (2, OffReason::SourceBuild),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let (mut p, controls) = privacy(dir.path());
            p.opt_in();
            count(dir.path());
            {
                let mut c = controls.lock().unwrap();
                match index {
                    0 => c.0 = Some("1".into()),
                    1 => c.1 = Some("yes".into()),
                    _ => c.2 = false,
                }
            }
            p.reload();
            assert_eq!(p.view.reason, Some(reason));
            assert!(!p.notice_pending() && !p.sharing());
            assert!(p.pending().is_empty());
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("policy.json"), r#"{"UsageStatistics": 0}"#).unwrap();
        let (p, _) = privacy(dir.path());
        assert_eq!(p.view.reason, Some(OffReason::Policy));
        assert!(!p.notice_pending());
    }

    #[test]
    fn the_viewer_shows_the_json_a_send_posts_and_reset_makes_a_new_id() {
        let dir = tempfile::tempdir().unwrap();
        let (mut p, _) = privacy(dir.path());
        p.opt_in();
        count(dir.path());
        p.reload();
        let (day, shown) = p.pending()[0].clone();
        let env = (p.env)().unwrap();
        let reservation = env.reserve_send(&day, 20000 * 86400).unwrap().unwrap();
        assert_eq!(reservation.body, shown);
        let before: serde_json::Value = serde_json::from_str(&shown).unwrap();
        p.reset_id();
        assert!(p.pending().is_empty());
        count(dir.path());
        p.reload();
        let after: serde_json::Value = serde_json::from_str(&p.pending()[0].1).unwrap();
        assert_ne!(before["install_id"], after["install_id"]);
    }

    #[test]
    fn the_notice_and_settings_draw_without_counting() {
        let dir = tempfile::tempdir().unwrap();
        let (mut p, _) = privacy(dir.path());
        run(&mut p, |p, ctx| {
            assert_eq!(p.notice(ctx), None);
        });
        run(&mut p, |p, ctx| {
            egui::CentralPanel::default().show(ctx, |ui| p.settings_ui(ui, true));
            p.viewer(ctx);
        });
        assert!(!dir.path().join("config").exists());
    }
}
