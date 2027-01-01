//! "About Dutchman": the version, the license, the credits, and every reason the app connects
//! to the network, in one window. It opens from the end of Settings.
//!
//! The lines under "What leaves your computer" describe the code. Change them, both catalogs,
//! and `docs/privacy.md` together with anything that adds or changes a network request.

use crate::i18n::{self, Locale, Text};
use crate::theme;
use eframe::egui;

const LICENSE_URL: &str = "https://github.com/dutchman-cad/dutchman/blob/main/LICENSE";
const CONTRIBUTORS_URL: &str = "https://github.com/dutchman-cad/dutchman/graphs/contributors";
const CADMPEG_URL: &str = "https://github.com/cadmpeg/cadmpeg";
/// The repository's NOTICE file, English in every language.
const NOTICE: &str = include_str!("../../../NOTICE");
/// The widest the window's contents get, in points.
const WIDTH: f32 = 520.0;
/// The height kept free around the scrolling part, for the margins and the Close button.
const AROUND: f32 = 112.0;

#[derive(Default)]
pub(crate) struct About {
    open: bool,
    /// Give Close the keyboard focus on the first frame.
    focus: bool,
}

impl About {
    pub(crate) fn open(&mut self) {
        self.open = true;
        self.focus = true;
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Draws the window while it is open. `sharing` is whether the daily counts are on now.
    pub(crate) fn window(&mut self, ctx: &egui::Context, locale: Locale, sharing: bool) {
        if !self.open {
            return;
        }
        let screen = ctx.content_rect();
        let width = WIDTH.min(screen.width() - 48.0).max(200.0);
        let height = (screen.height() - AROUND).max(120.0);
        let focus = std::mem::take(&mut self.focus);
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("about-dutchman")).show(ctx, |ui| {
            ui.set_width(width);
            egui::ScrollArea::vertical()
                .id_salt("about-contents")
                .max_height(height)
                .auto_shrink([false, true])
                .show(ui, |ui| contents(ui, locale, sharing));
            ui.separator();
            let button = ui.button(i18n::text(locale, Text::AboutClose));
            if focus {
                button.request_focus();
            }
            close = button.clicked();
        });
        modal
            .response
            .ctx
            .accesskit_node_builder(modal.response.id, |node| {
                node.set_role(egui::accesskit::Role::Dialog);
                node.set_label(i18n::text(locale, Text::AboutOpen));
            });
        if close || modal.should_close() {
            self.open = false;
        }
    }
}

fn heading(ui: &mut egui::Ui, locale: Locale, text: Text) {
    ui.add_space(theme::SPACE_2);
    let heading = ui.heading(i18n::text(locale, text));
    heading.ctx.accesskit_node_builder(heading.id, |node| {
        node.set_role(egui::accesskit::Role::Heading);
        node.set_label(i18n::text(locale, text));
    });
}

fn contents(ui: &mut egui::Ui, locale: Locale, sharing: bool) {
    let t = |text| i18n::text(locale, text);
    // The same mark as in the header: its dark hull has a light copy for the night theme.
    let mark = if ui.visuals().dark_mode {
        egui::include_image!("../assets/dutchman-mark-night.svg")
    } else {
        egui::include_image!("../assets/dutchman-mark.svg")
    };
    ui.horizontal(|ui| {
        ui.add(egui::Image::new(mark).fit_to_exact_size(egui::vec2(48.0, 48.0)));
        ui.vertical(|ui| {
            // The product's name is the same in every language.
            ui.heading(t(Text::AboutName));
            ui.label(i18n::format(
                locale,
                Text::AboutVersion,
                &[("version", dutchman::BUILD_VERSION)],
            ));
        });
    });
    ui.label(t(Text::HeaderSubtitle));

    heading(ui, locale, Text::AboutLicenseHeading);
    ui.label(t(Text::AboutLicense));
    ui.hyperlink_to(t(Text::AboutLicenseLink), LICENSE_URL);

    heading(ui, locale, Text::AboutCreditsHeading);
    ui.hyperlink_to(t(Text::AboutContributors), CONTRIBUTORS_URL);
    ui.hyperlink_to(t(Text::AboutCadmpeg), CADMPEG_URL);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("about-notice")
            .max_height(120.0)
            .auto_shrink([false, true])
            .show(ui, |ui| ui.small(NOTICE));
    });

    heading(ui, locale, Text::AboutNetworkHeading);
    let counts = if sharing {
        Text::AboutCountsOn
    } else {
        Text::AboutCountsOff
    };
    for line in [
        Text::AboutNetworkConvert,
        Text::AboutNetworkUpdates,
        Text::AboutNetworkInstall,
        counts,
        Text::AboutNetworkReports,
        Text::AboutNetworkOnshape,
        Text::AboutNetworkLinks,
        Text::AboutNetworkDownloads,
        Text::AboutNetworkBrowser,
    ] {
        ui.label(t(line));
        ui.add_space(theme::SPACE_2);
    }
}
