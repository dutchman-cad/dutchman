//! The desktop app's translations.
//!
//! Every translated string has a stable id, listed once in [`Text`]. The English text for each
//! id is in `locales/en.json`, the source catalog. Each other language has two files:
//! `locales/<tag>.json` holds the translations, each with the English it was made from, and
//! `locales/<tag>.pending.json` lists the ids still waiting for one, with their English. The
//! app shows English for a pending id, and for a translation whose English has since changed,
//! so a reworded string never shows a stale translation.
//!
//! The language is never global state: the code that draws text is handed the [`Locale`].
//! Windows move over to the catalog one at a time; see `docs/translations.md`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

macro_rules! texts {
    ($($(#[$doc:meta])* $variant:ident => $id:literal,)*) => {
        /// A translated string, by its stable id in the catalogs.
        // Each name starts with its window's name, which is one window until more move over.
        #[allow(clippy::enum_variant_names)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Text {
            $($(#[$doc])* $variant,)*
        }

        impl Text {
            /// Every string, in catalog order.
            #[cfg(test)]
            pub(crate) const ALL: &'static [Text] = &[$(Text::$variant,)*];

            /// The id the catalogs file this string under.
            pub(crate) fn id(self) -> &'static str {
                match self {
                    $(Text::$variant => $id,)*
                }
            }
        }
    };
}

texts! {
    /// The title of the diagnosis window.
    DiagnoseTitle => "diagnose.title",
    DiagnoseWorksLocally => "diagnose.works_locally",
    DiagnoseResumesFromCheckpoint => "diagnose.resumes_from_checkpoint",
    /// Shown while the diagnosis starts, before its first progress line.
    DiagnoseStarting => "diagnose.starting",
    /// The title of the file dialog for the small rebuilt file.
    DiagnoseChooseSmallFile => "diagnose.choose_small_file",
    DiagnoseResume => "diagnose.resume",
    DiagnoseCheckSmallFile => "diagnose.check_small_file",
    DiagnoseMakeReport => "diagnose.make_report",
    DiagnoseReportReady => "diagnose.report_ready",
    DiagnoseOpenFolder => "diagnose.open_folder",
    DiagnoseClose => "diagnose.close",
}

/// A language the app has a catalog for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Locale {
    #[default]
    En,
    /// Not chosen anywhere yet: the language setting comes with the first translated windows,
    /// so the app stays all English until then.
    #[cfg_attr(not(test), allow(dead_code))]
    De,
}

impl Locale {
    /// Every language with a catalog.
    #[cfg(test)]
    pub(crate) const ALL: &'static [Locale] = &[Locale::En, Locale::De];
}

#[derive(Debug, Default, Deserialize)]
struct Entry {
    /// The English the translation was made from.
    source: String,
    text: String,
}

#[derive(Debug, Default)]
struct Translation {
    done: BTreeMap<String, Entry>,
    pending: BTreeMap<String, String>,
}

#[derive(Debug, Default)]
struct Catalogs {
    en: BTreeMap<String, String>,
    de: Translation,
}

impl Catalogs {
    fn translation(&self, locale: Locale) -> Option<&Translation> {
        match locale {
            Locale::En => None,
            Locale::De => Some(&self.de),
        }
    }
}

const EN: &str = include_str!("../locales/en.json");
const DE: &str = include_str!("../locales/de.json");
const DE_PENDING: &str = include_str!("../locales/de.pending.json");

fn catalogs() -> &'static Catalogs {
    static CATALOGS: OnceLock<Catalogs> = OnceLock::new();
    // The catalogs are built into the app and the tests read every one, so an empty map
    // here (showing ids) can only come from a catalog edit that skipped the tests.
    CATALOGS.get_or_init(|| Catalogs {
        en: serde_json::from_str(EN).unwrap_or_default(),
        de: Translation {
            done: serde_json::from_str(DE).unwrap_or_default(),
            pending: serde_json::from_str(DE_PENDING).unwrap_or_default(),
        },
    })
}

fn lookup<'a>(catalogs: &'a Catalogs, locale: Locale, id: &'a str) -> &'a str {
    let english = catalogs.en.get(id).map_or(id, String::as_str);
    let Some(translation) = catalogs.translation(locale) else {
        return english;
    };
    if translation.pending.contains_key(id) {
        return english;
    }
    match translation.done.get(id) {
        Some(entry) if entry.source == english => &entry.text,
        _ => english,
    }
}

/// A string in `locale`, or in English when it has no current translation.
pub(crate) fn text(locale: Locale, text: Text) -> &'static str {
    lookup(catalogs(), locale, text.id())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

    use std::collections::BTreeSet;

    use super::*;

    fn en() -> BTreeMap<String, String> {
        serde_json::from_str(EN).unwrap()
    }

    /// Each language other than English, with its translations and its pending file.
    fn translations() -> Vec<(Locale, &'static str, &'static str)> {
        vec![(Locale::De, DE, DE_PENDING)]
    }

    #[test]
    fn every_language_but_english_has_its_two_files() {
        let tested: BTreeSet<_> = translations()
            .iter()
            .map(|(locale, ..)| format!("{locale:?}"))
            .collect();
        let all: BTreeSet<_> = Locale::ALL
            .iter()
            .filter(|locale| **locale != Locale::En)
            .map(|locale| format!("{locale:?}"))
            .collect();
        assert_eq!(tested, all);
    }

    #[test]
    fn every_id_in_code_has_english_and_the_english_catalog_has_no_others() {
        let en = en();
        let code: BTreeSet<&str> = Text::ALL.iter().map(|text| text.id()).collect();
        assert_eq!(code.len(), Text::ALL.len(), "an id is used twice");
        let catalog: BTreeSet<&str> = en.keys().map(String::as_str).collect();
        assert_eq!(code, catalog);
        for value in en.values() {
            assert!(!value.trim().is_empty());
        }
    }

    #[test]
    fn each_language_translates_or_lists_as_pending_every_english_id() {
        let en = en();
        for (locale, done, pending) in translations() {
            let done: BTreeMap<String, Entry> = serde_json::from_str(done).unwrap();
            let pending: BTreeMap<String, String> = serde_json::from_str(pending).unwrap();
            for id in done.keys() {
                assert!(
                    !pending.contains_key(id),
                    "{locale:?}: {id} is both done and pending"
                );
            }
            let covered: BTreeSet<&String> = done.keys().chain(pending.keys()).collect();
            let english: BTreeSet<&String> = en.keys().collect();
            assert_eq!(
                covered, english,
                "{locale:?} does not cover the English ids"
            );
            for (id, entry) in &done {
                assert_eq!(
                    &entry.source, &en[id],
                    "{locale:?}: {id} was translated from older English; translate it again"
                );
                assert!(!entry.text.trim().is_empty(), "{locale:?}: {id} is empty");
            }
            for (id, english) in &pending {
                assert_eq!(
                    english, &en[id],
                    "{locale:?}: pending {id} is not the current English"
                );
            }
        }
    }

    #[test]
    fn the_built_in_catalogs_load() {
        let catalogs = catalogs();
        assert_eq!(catalogs.en.len(), Text::ALL.len());
        assert_eq!(
            catalogs.de.done.len() + catalogs.de.pending.len(),
            Text::ALL.len()
        );
    }

    #[test]
    fn english_is_the_english_catalog_word_for_word() {
        let en = en();
        for &id in Text::ALL {
            assert_eq!(text(Locale::En, id), en[id.id()]);
        }
        assert_eq!(text(Locale::En, Text::DiagnoseTitle), "Diagnose this file");
    }

    #[test]
    fn a_language_shows_english_for_every_pending_id() {
        let pending: BTreeMap<String, String> = serde_json::from_str(DE_PENDING).unwrap();
        for &id in Text::ALL {
            if pending.contains_key(id.id()) {
                assert_eq!(text(Locale::De, id), text(Locale::En, id));
            }
        }
    }

    #[test]
    fn lookup_falls_back_to_english_for_pending_stale_and_missing_strings() {
        let english = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
                .collect::<BTreeMap<_, _>>()
        };
        let entry = |source: &str, text: &str| Entry {
            source: source.to_owned(),
            text: text.to_owned(),
        };
        // Synthetic catalog entries: placeholder translations, not app text.
        let catalogs = Catalogs {
            en: english(&[
                ("a.done", "Save"),
                ("a.pending", "Open"),
                ("a.stale", "Close the window"),
                ("a.untranslated", "Help"),
            ]),
            de: Translation {
                done: [
                    ("a.done".to_owned(), entry("Save", "[Save]")),
                    ("a.stale".to_owned(), entry("Close", "[Close]")),
                    ("a.pending".to_owned(), entry("Open", "[Open]")),
                ]
                .into_iter()
                .collect(),
                pending: english(&[("a.pending", "Open")]),
            },
        };
        assert_eq!(lookup(&catalogs, Locale::De, "a.done"), "[Save]");
        assert_eq!(lookup(&catalogs, Locale::En, "a.done"), "Save");
        // Pending wins over a leftover translation.
        assert_eq!(lookup(&catalogs, Locale::De, "a.pending"), "Open");
        // The English changed after the translation was made.
        assert_eq!(lookup(&catalogs, Locale::De, "a.stale"), "Close the window");
        assert_eq!(lookup(&catalogs, Locale::De, "a.untranslated"), "Help");
        // No English at all shows the id, never an empty label.
        assert_eq!(lookup(&catalogs, Locale::De, "a.missing"), "a.missing");
        assert_eq!(lookup(&Catalogs::default(), Locale::En, "a.done"), "a.done");
    }
}
