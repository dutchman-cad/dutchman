//! Import-report catalog. Unknown reader diagnostics retain their original wording.
use dutchman_core::{note_message, NoteLanguage};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Locale {
    English,
    German,
    French,
    Spanish,
    PortugueseBrazil,
    ChineseSimplified,
}

impl Locale {
    /// The shared note catalog's language; English needs none.
    fn notes(self) -> Option<NoteLanguage> {
        match self {
            Self::English => None,
            Self::German => Some(NoteLanguage::De),
            Self::French => Some(NoteLanguage::Fr),
            Self::Spanish => Some(NoteLanguage::Es),
            Self::PortugueseBrazil => Some(NoteLanguage::PtBr),
            Self::ChineseSimplified => Some(NoteLanguage::ZhCn),
        }
    }

    /// The plugin's own rows and, past German, the ones `build.rs` takes from the app.
    fn catalogs(self) -> [&'static str; 2] {
        macro_rules! with_app {
            ($tag:literal) => {
                [
                    include_str!(concat!("../locales/report-", $tag, ".tsv")),
                    include_str!(concat!(env!("OUT_DIR"), "/app-", $tag, ".tsv")),
                ]
            };
        }
        match self {
            Self::English => ["", ""],
            Self::German => [include_str!("../locales/report-de.tsv"), ""],
            Self::French => with_app!("fr"),
            Self::Spanish => with_app!("es"),
            Self::PortugueseBrazil => with_app!("pt-BR"),
            Self::ChineseSimplified => with_app!("zh-CN"),
        }
    }
}

/// The sole host-language seam. With today's host (no tag), return English.
/// When SolidCraft supplies its UI language, pass that explicit top-level `locale`
/// here for every import, including imports that bypass the dialog. Never consult
/// the environment or stored conversion preferences. Tags are matched as the desktop app
/// matches them.
pub(crate) fn host_locale(tag: Option<&str>) -> Locale {
    match tag.and_then(NoteLanguage::from_tag) {
        None => Locale::English,
        Some(NoteLanguage::De) => Locale::German,
        Some(NoteLanguage::Fr) => Locale::French,
        Some(NoteLanguage::Es) => Locale::Spanish,
        Some(NoteLanguage::PtBr) => Locale::PortugueseBrazil,
        Some(NoteLanguage::ZhCn) => Locale::ChineseSimplified,
    }
}

/// Phrases that are only translated after a number, so that the same words in a file name or a
/// diagnostic stay as they are.
const COUNTED: &[&str] = &[
    "technical note from the file reader",
    "technical notes from the file reader",
    "approximate curve carrier",
    "approximate curve carriers",
    "sketch relation not read",
    "sketch relations not read",
    "appearance scope not resolved",
    "appearance scopes not resolved",
    "component instance",
    "component instances",
    "component instance was",
    "component instances were",
    "component instance was omitted",
    "component instances were omitted",
];

/// The subjects that are the converter's own words. Any other subject is a name from the file,
/// or holds one, and is never rewritten.
const FIXED_SUBJECTS: &[&str] = &[
    "a part of the design",
    "feature history",
    "file reader",
    "history",
    "linked components",
    "plugin limits",
    "report",
];

/// The reader's notes list "1 this, 2 that" before this.
const FULL_LIST: &str = ". Full list under Details.";

/// The reader's notes with the Chinese list mark between their counted phrases, and the Chinese
/// full stop before what follows. `None` for any other text.
fn chinese_reader_list(source: &str) -> Option<String> {
    let list = source.strip_suffix(FULL_LIST)?;
    list.split(", ")
        .all(|item| {
            item == "…"
                || item.split_once(' ').is_some_and(|(count, _)| {
                    !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit())
                })
        })
        .then(|| {
            format!(
                "{}\u{3002}{}",
                list.replace(", ", "\u{3001}"),
                FULL_LIST.trim_start_matches(". ")
            )
        })
}

/// `text` with every "3 `english`" written "3 `translated`".
fn replace_counted(text: &str, english: &str, translated: &str) -> String {
    let mut pieces = text.split(english);
    let mut out = pieces.next().unwrap_or_default().to_owned();
    for piece in pieces {
        let counted = out
            .strip_suffix(' ')
            .is_some_and(|before| before.ends_with(|c: char| c.is_ascii_digit()));
        let whole = !piece.starts_with(char::is_alphanumeric);
        out.push_str(if counted && whole {
            translated
        } else {
            english
        });
        out.push_str(piece);
    }
    out
}

/// "Converted; Losses: 1 Info, 2 Dropped", or `None` when `source` is not such a summary.
fn summary(source: &str, locale: Locale, rows: &[(&str, &str)]) -> Option<String> {
    let row = |english: &str| {
        rows.iter()
            .find_map(|(key, value)| (*key == english).then_some(*value))
    };
    let (status, losses) = source.split_once("; Losses: ")?;
    let losses = losses
        .split(", ")
        .map(|item| {
            let (count, level) = item.split_once(' ')?;
            count
                .bytes()
                .all(|byte| byte.is_ascii_digit())
                .then_some(())?;
            Some(format!("{count} {}", row(level)?))
        })
        .collect::<Option<Vec<_>>>()?;
    let heading = row("Losses:")?;
    Some(match locale {
        Locale::ChineseSimplified => {
            format!(
                "{}\u{ff1b}{heading}{}",
                row(status)?,
                losses.join("\u{3001}")
            )
        }
        Locale::French => format!("{}\u{a0}; {heading} {}", row(status)?, losses.join(", ")),
        _ => format!("{}; {heading} {}", row(status)?, losses.join(", ")),
    })
}

pub(crate) fn text(source: &str, locale: Locale) -> String {
    let Some(language) = locale.notes() else {
        return source.to_owned();
    };
    let mut rows: Vec<(&str, &str)> = locale
        .catalogs()
        .into_iter()
        .flat_map(str::lines)
        .filter_map(|line| line.split_once('\t'))
        .collect();
    if let Some((_, translated)) = rows.iter().find(|(english, _)| *english == source) {
        return (*translated).to_owned();
    }
    let chinese = locale == Locale::ChineseSimplified;
    if let Some(why) = source.strip_prefix("Incomplete. ") {
        if let Some((_, incomplete)) = rows.iter().find(|(english, _)| *english == "Incomplete") {
            let stop = if chinese { "\u{3002}" } else { ". " };
            return format!("{incomplete}{stop}{}", text(why, locale));
        }
    }
    if let Some(summary) = summary(source, locale, &rows) {
        return summary;
    }
    // A whole note the shared catalog knows is translated as one sentence.
    if let Some(note) = note_message(language, None, source) {
        return note;
    }
    // Longer English keys first, so a short key never rewrites part of a longer phrase that
    // has its own row.
    rows.sort_by_key(|row| std::cmp::Reverse(row.0.len()));
    // A title is clipped to 120 bytes before it gets here: it keeps the start of its sentence.
    if source.len() >= 117 {
        if let Some((_, translated)) = rows
            .iter()
            .find(|(english, _)| english.ends_with('.') && english.starts_with(source))
        {
            return (*translated).to_owned();
        }
    }
    let mut result = chinese
        .then(|| chinese_reader_list(source))
        .flatten()
        .unwrap_or_else(|| source.to_owned());
    // Only whole sentences and counted phrases are replaced inside other text; labels are
    // translated only when they are all of it, so names and diagnostics keep their words.
    for (english, translated) in rows {
        if COUNTED.contains(&english) {
            result = replace_counted(&result, english, translated);
        } else if english != "Losses:" && english.ends_with(['.', '?', ':']) {
            // Chinese puts no space after full-width punctuation.
            if chinese && translated.ends_with(['\u{3002}', '\u{ff1f}', '\u{ff1a}']) {
                result = result.replace(&format!("{english} "), translated);
            }
            result = result.replace(english, translated);
        }
    }
    result
}

/// Translate human prose only. Identifiers, schema values, file/feature names and
/// severity protocol enums are deliberately outside the catalog.
pub(crate) fn translate(value: &Value, locale: Locale) -> Value {
    if locale == Locale::English {
        return value.clone();
    }
    match value {
        Value::Array(values) => Value::Array(values.iter().map(|v| translate(v, locale)).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, value)| {
                    let prose = matches!(
                        key.as_str(),
                        "subject"
                            | "summary"
                            | "title"
                            | "message"
                            | "result"
                            | "reason"
                            | "level"
                            | "help"
                            | "meaning"
                            | "editable_part"
                            | "placement_summary"
                            | "use_the_dutchman_app"
                    );
                    let fixed = key != "subject"
                        || value
                            .as_str()
                            .is_some_and(|source| FIXED_SUBJECTS.contains(&source));
                    let translated = if prose && fixed {
                        value
                            .as_str()
                            .map(|source| {
                                let mut translated = text(source, locale);
                                let max = match key.as_str() {
                                    "summary" => 240,
                                    "title" => 120,
                                    "message" => 1024,
                                    _ => usize::MAX,
                                };
                                if translated.len() > max {
                                    // Say that a sentence was cut; "…" is 3 bytes.
                                    let mut end = max.saturating_sub(3);
                                    while !translated.is_char_boundary(end) {
                                        end -= 1;
                                    }
                                    translated.truncate(end);
                                    translated.push('…');
                                }
                                Value::String(translated)
                            })
                            .unwrap_or_else(|| translate(value, locale))
                    } else {
                        translate(value, locale)
                    };
                    (key.clone(), translated)
                })
                .collect(),
        ),
        _ => value.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRANSLATED: [Locale; 5] = [
        Locale::German,
        Locale::French,
        Locale::Spanish,
        Locale::PortugueseBrazil,
        Locale::ChineseSimplified,
    ];

    /// What a translation may not change: numbers and the names of programs and formats.
    fn kept(text: &str) -> Vec<&str> {
        [
            "Dutchman",
            "Dutchy",
            "SolidCraft",
            "STEP",
            "Onshape",
            "Fusion",
            "Google Drive",
            "Discord",
            "GitHub",
            "CAD Lifeboat",
            ".onshape-bundle",
            "1",
        ]
        .into_iter()
        .filter(|name| text.contains(name))
        .collect()
    }

    // English literals are frozen independently of the translated catalogs.
    #[test]
    fn all_catalog_literals_keep_english_and_exist_in_every_language() {
        for english in include_str!("../locales/report-en.txt").lines() {
            assert_eq!(text(english, Locale::English), english);
            for locale in TRANSLATED {
                let translated = text(english, locale);
                assert!(!translated.trim().is_empty(), "{locale:?}: {english}");
                // "Info" is also the French and Spanish word.
                if !(english == "Info" && matches!(locale, Locale::French | Locale::Spanish)) {
                    assert_ne!(translated, english, "{locale:?}: {english}");
                }
                for name in kept(english) {
                    // German joins a name into a compound with hyphens.
                    assert!(
                        translated.contains(name) || translated.contains(&name.replace(' ', "-")),
                        "{locale:?} {name}: {translated}"
                    );
                }
            }
        }
        let pinned: Vec<_> = include_str!("../locales/report-plain-en.txt")
            .lines()
            .collect();
        let current: Vec<_> = dutchman_core::PLAIN_NOTES
            .iter()
            .map(|row| row.sentence)
            .collect();
        assert_eq!(current, pinned);
        for english in pinned {
            assert_eq!(text(english, Locale::English), english);
            for locale in TRANSLATED {
                assert_ne!(text(english, locale), english, "{locale:?}: {english}");
            }
        }
    }

    // The plugin's own sentences are the ones the report writes, not a copy that drifted.
    #[test]
    fn the_plugins_own_texts_are_in_the_english_list() {
        let listed: Vec<_> = include_str!("../locales/report-en.txt").lines().collect();
        let help = crate::notice::help();
        assert!(listed.contains(&crate::notice::QUESTION), "{help}");
        for line in [
            crate::notice::onshape_needs_app(),
            crate::notice::missing_parts_need_app(),
        ] {
            let cant = line
                .split(" Use the Dutchman app:")
                .next()
                .unwrap_or_default();
            assert!(listed.contains(&cant), "{cant}");
        }
        for locale in TRANSLATED {
            for source in [
                help.clone(),
                crate::notice::onshape_needs_app(),
                crate::notice::missing_parts_need_app(),
            ] {
                let translated = text(&source, locale);
                for english in [
                    "Is there",
                    "Join our",
                    "DM Dutchy",
                    "GitHub issue: ",
                    "The plugin",
                    "Use the Dutchman app",
                ] {
                    // German says "GitHub-Issue", Chinese "GitHub issue" with its own colon.
                    assert!(!translated.contains(english), "{locale:?}: {translated}");
                }
                for url in source
                    .split_whitespace()
                    .filter(|word| word.starts_with("https:"))
                {
                    assert!(translated.contains(url), "{locale:?}: {translated}");
                }
            }
        }
    }

    #[test]
    fn terms_are_the_apps() {
        let english: std::collections::BTreeMap<String, String> =
            serde_json::from_str(include_str!("../../dutchman-gui/locales/en.json"))
                .unwrap_or_default();
        assert!(!english.is_empty());
        for (locale, app) in [
            (
                Locale::French,
                include_str!("../../dutchman-gui/locales/fr.json"),
            ),
            (
                Locale::Spanish,
                include_str!("../../dutchman-gui/locales/es.json"),
            ),
            (
                Locale::PortugueseBrazil,
                include_str!("../../dutchman-gui/locales/pt-BR.json"),
            ),
            (
                Locale::ChineseSimplified,
                include_str!("../../dutchman-gui/locales/zh-CN.json"),
            ),
        ] {
            let app: Value = serde_json::from_str(app).unwrap_or_default();
            let [own, shared] = locale.catalogs();
            assert!(shared.lines().count() >= 25, "{locale:?}");
            for line in own.lines() {
                let source = line.split('\t').next().unwrap_or_default();
                // What the app says is taken from the app, never written a second time.
                assert!(
                    !english.values().any(|text| text == source),
                    "{locale:?}: {source}"
                );
            }
            for (id, source) in [
                ("result.dropped", "Dropped"),
                ("result.degraded", "Degraded"),
                ("doctor.status_converted", "Converted"),
                ("result.status_partly", "Partly converted"),
            ] {
                assert_eq!(
                    app[id]["text"],
                    text(source, locale),
                    "{locale:?}: {source}"
                );
            }
        }
    }

    #[test]
    fn names_codes_and_diagnostics_keep_their_words() {
        for locale in TRANSLATED {
            for source in [
                "report.sldprt: Info panel was omitted by the reader",
                "Converted Left out.f3d",
                "plugin limits 3 report",
            ] {
                assert_eq!(text(source, locale), source, "{locale:?}");
            }
        }
    }

    #[test]
    fn subjects_are_translated_only_when_they_are_our_own_words() {
        for locale in TRANSLATED {
            for subject in [
                "Kit 2 component instances",
                "3 technical notes from the file reader",
                "feature \"Lid\"",
                "Converted",
                "Info",
            ] {
                let row = serde_json::json!({ "subject": subject });
                assert_eq!(translate(&row, locale), row, "{locale:?}");
            }
            for subject in ["file reader", "plugin limits", "report", "history"] {
                let row = serde_json::json!({ "subject": subject });
                assert_ne!(translate(&row, locale), row, "{locale:?}: {subject}");
            }
        }
    }

    // No template of the note catalog has the reason in parentheses, and no row did before.
    #[test]
    fn a_reason_in_parentheses_stays_as_it_was() {
        let note = "not written (Keep editable history is turned off)";
        for locale in TRANSLATED {
            assert_eq!(text(note, locale), note, "{locale:?}");
        }
    }

    // French sets a no-break space before these marks and inside quotes, so a line never
    // wraps there.
    #[test]
    fn french_punctuation_takes_no_break_spaces() {
        let [own, shared] = Locale::French.catalogs();
        let dialog = include_str!("../locales/fr.json");
        let translations = own
            .lines()
            .chain(shared.lines())
            .filter_map(|line| line.split_once('\t').map(|(_, french)| french))
            .chain(dialog.lines().filter_map(|line| {
                // A JSON line is `"key": "value"`; the space after the key's colon is JSON's.
                line.split_once("\": \"").map(|(_, french)| french)
            }));
        for french in translations {
            for spaced in [" :", " ;", " ?", " !", "« ", " »"] {
                assert!(!french.contains(spaced), "{spaced:?} in {french}");
            }
        }
    }

    #[test]
    fn chinese_lists_the_readers_notes_with_its_own_mark() {
        let mut report = dutchman_core::Report::default();
        for code in [
            "sldprt/geometry.carrier-approximated",
            "sldprt/sketch.listed-curve-relation-dropped",
        ] {
            report.push_coded(
                dutchman_core::Severity::Degraded,
                code,
                code,
                "Reader detail",
            );
        }
        let host: Value = serde_json::from_str(
            &crate::report::encode_locale(&report, false, Locale::ChineseSimplified)
                .unwrap_or_default(),
        )
        .unwrap_or_default();
        assert_eq!(
            host["items"][0]["message"],
            "1 个近似的曲线载体\u{3001}1 个草图关系未读取\u{3002}完整列表见“详情”。"
        );
    }

    #[test]
    fn folded_descriptions_follow_counts_in_both_languages() {
        for (singular, plural, one, many) in [
            (
                "technical note from the file reader",
                "technical notes from the file reader",
                "technischer Hinweis des Dateilesers",
                "technische Hinweise des Dateilesers",
            ),
            (
                "approximate curve carrier",
                "approximate curve carriers",
                "angenäherter Kurventräger",
                "angenäherte Kurventräger",
            ),
            (
                "sketch relation not read",
                "sketch relations not read",
                "nicht gelesene Skizzenbeziehung",
                "nicht gelesene Skizzenbeziehungen",
            ),
            (
                "appearance scope not resolved",
                "appearance scopes not resolved",
                "nicht zugeordneter Darstellungsbereich",
                "nicht zugeordnete Darstellungsbereiche",
            ),
        ] {
            for (count, noun, german) in [(1, singular, one), (3, plural, many)] {
                let english = format!("{count} {noun}");
                assert_eq!(text(&english, Locale::English), english);
                assert_eq!(text(&english, Locale::German), format!("{count} {german}"));
            }
        }
    }

    #[test]
    fn whole_notes_come_from_the_shared_catalog() {
        let note = "sketch left out: loft is not mapped yet";
        assert_eq!(text(note, Locale::English), note);
        assert_eq!(
            text(note, Locale::German),
            "Skizze ausgelassen: loft wird noch nicht übertragen"
        );
    }

    #[test]
    fn explicit_tags_only() {
        for tag in [
            None,
            Some(""),
            Some("en-US"),
            Some("it"),
            Some("deutsch"),
            Some("zh-TW"),
            Some("zh_HK.UTF-8"),
            Some("zh-MO"),
            Some("zh-Hant"),
            Some("zh-Hant-CN"),
        ] {
            assert_eq!(host_locale(tag), Locale::English, "{tag:?}");
        }
        for (tags, locale) in [
            (&["de", "de-DE", "DE_at"][..], Locale::German),
            (&["fr", "fr-CA", "FR"], Locale::French),
            (&["es", "es-MX", "es_ES.UTF-8"], Locale::Spanish),
            (&["pt", "pt-BR", "pt_PT"], Locale::PortugueseBrazil),
            (
                &[
                    "zh",
                    "zh-CN",
                    "zh-Hans",
                    "zh-Hans-HK",
                    "zh_CN.UTF-8",
                    "zh-SG",
                ],
                Locale::ChineseSimplified,
            ),
        ] {
            for tag in tags {
                assert_eq!(host_locale(Some(tag)), locale, "{tag}");
            }
        }
    }

    #[test]
    fn counted_instances_in_both_languages() {
        for (source, german) in [
            (
                "1 component instance was omitted",
                "1 Komponenteninstanz wurde ausgelassen",
            ),
            (
                "3 component instances were omitted",
                "3 Komponenteninstanzen wurden ausgelassen",
            ),
        ] {
            assert_eq!(text(source, Locale::English), source);
            assert_eq!(text(source, Locale::German), german);
        }
    }

    #[test]
    fn catalog_keeps_identifiers_and_unknown_diagnostics() {
        let source = serde_json::json!({"severity":"dropped", "code":"Info", "name":"Converted", "message":"A reader-specific diagnostic"});
        assert_eq!(translate(&source, Locale::German), source);
    }

    #[test]
    fn every_summary_status_and_row_type_has_pinned_wording() {
        for english in [
            "Converted",
            "Converted, no history",
            "Partly converted",
            "Incomplete",
            "Info",
            "Degraded",
            "Dropped",
            "Not needed",
            "Left out",
            "Not supported yet",
            "Checked against the original shape",
            "Partly checked",
            "The rebuilt shape differs",
            "Not checked",
            "Original shape kept without editable history",
            "No editable history to check",
        ] {
            assert_eq!(text(english, Locale::English), english);
            assert_ne!(text(english, Locale::German), english);
            assert!(!text(english, Locale::German).is_empty());
        }
        for english in [
            "Converted; Losses: 1 Info, 1 Degraded, 1 Dropped",
            "Converted; Losses: 3 Info, 3 Degraded, 3 Dropped",
        ] {
            assert_eq!(text(english, Locale::English), english);
            assert_ne!(text(english, Locale::German), english);
        }
    }

    #[test]
    fn short_types_and_summary() {
        assert_eq!(
            text("Converted; Losses: 3 Dropped", Locale::German),
            "Konvertiert; Verluste: 3 Fehlt"
        );
        assert_eq!(text("Dropped", Locale::German), "Fehlt");
        assert_eq!(text("Degraded", Locale::German), "Geändert");
        assert_eq!(text("Info", Locale::German), "Hinweis");
        assert_eq!(
            text("Converted; Losses: 1 Dropped", Locale::German),
            "Konvertiert; Verluste: 1 Fehlt"
        );
    }

    #[test]
    fn one_report_per_language() {
        let mut report = dutchman_core::Report::default();
        report.push(
            dutchman_core::Severity::Dropped,
            "Lid 7.sldprt",
            "3 component instances were omitted",
        );
        report.push_coded(
            dutchman_core::Severity::Degraded,
            "file reader",
            "sldprt/geometry.carrier-approximated",
            "Reader detail",
        );
        for (locale, summary, title, notes) in [
            (
                Locale::German,
                "Konvertiert; Verluste: 1 Geändert, 1 Fehlt",
                "3 Komponenteninstanzen wurden ausgelassen",
                "1 angenäherter Kurventräger. Vollständige Liste unter Details.",
            ),
            (
                Locale::French,
                "Converti\u{a0}; Pertes\u{a0}: 1 Dégradé, 1 Omis",
                "3 instances de composant omises",
                "1 support de courbe approximé. Liste complète sous Détails.",
            ),
            (
                Locale::Spanish,
                "Convertido; Pérdidas: 1 Degradado, 1 Descartado",
                "3 instancias de componente omitidas",
                "1 soporte de curva aproximado. Lista completa en Detalles.",
            ),
            (
                Locale::PortugueseBrazil,
                "Convertido; Perdas: 1 Degradado, 1 Descartado",
                "3 instâncias de componente deixadas de fora",
                "1 suporte de curva aproximado. Lista completa em Detalhes.",
            ),
            (
                Locale::ChineseSimplified,
                "已转换\u{ff1b}损失项：1 降级\u{3001}1 丢弃",
                "3 个组件实例被略去",
                "1 个近似的曲线载体\u{3002}完整列表见“详情”。",
            ),
        ] {
            let host: Value = serde_json::from_str(
                &crate::report::encode_locale(&report, false, locale).unwrap_or_default(),
            )
            .unwrap_or_default();
            assert_eq!(host["summary"], summary, "{locale:?}");
            assert_eq!(host["items"][0]["title"], title, "{locale:?}");
            assert_eq!(host["items"][0]["subject"], "Lid 7.sldprt", "{locale:?}");
            assert_eq!(host["items"][0]["severity"], "dropped", "{locale:?}");
            assert_eq!(host["items"][1]["message"], notes, "{locale:?}");
            assert_eq!(host["items"][1]["code"], "dutchman.reader-notes");
        }
    }
}
