//! Format notes depend only on selected paths and the pending Onshape link.
use super::*;
use crate::i18n::{text, Text};

pub(super) struct Note {
    extensions: &'static [&'static str],
    message: Text,
    more: Text,
    page: &'static str,
}

const NOTES: &[Note] = &[
    Note {
        extensions: &["f3d", "f3z"],
        message: Text::ExpectFusion,
        more: Text::ExpectFusionMore,
        page: "fusion.md#linked-components",
    },
    Note {
        extensions: &["onshape-bundle"],
        message: Text::ExpectOnshape,
        more: Text::ExpectOnshapeMore,
        page: "onshape.md",
    },
];

impl App {
    pub(super) fn expectation_notes(&self) -> impl Iterator<Item = &'static Note> + '_ {
        NOTES.iter().filter(|note| {
            self.inputs.iter().any(|path| {
                path.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        note.extensions
                            .iter()
                            .any(|known| ext.eq_ignore_ascii_case(known))
                    })
            }) || (note.extensions.contains(&"onshape-bundle")
                && !self.onshape.link.trim().is_empty())
        })
    }

    pub(super) fn format_expectation_ui(&self, ui: &mut egui::Ui) {
        if self.running() {
            return;
        }
        let p = *theme::palette(ui);
        for note in self.expectation_notes() {
            ui.scope(|ui| {
                ui.spacing_mut().interact_size.y = 0.0;
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(text(self.onshape_locale, note.message))
                            .small()
                            .color(p.tide),
                    );
                    if ui
                        .add(egui::Link::new(
                            RichText::new(text(self.onshape_locale, note.more)).small(),
                        ))
                        .clicked()
                    {
                        // Use the same release/commit selection as the existing footer link.
                        let base = footer_docs_url(dutchman::BUILD_VERSION);
                        if let Some((root, _)) = base.rsplit_once("/docs/") {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(format!(
                                "{root}/docs/{}",
                                note.page
                            )));
                        }
                    }
                });
            });
        }
    }
}
