//! The result card's notes and losses in the app's language. Each function takes the English
//! the shared presenter built; what has no translation is shown as it is, and English is
//! unchanged. The sentences are in `dutchman-core/notes`. The card is drawn every frame, so each
//! translation is worked out once, when its text is first drawn, and kept.

use std::cell::RefCell;
use std::collections::HashMap;

use dutchman::json;
use dutchman::present::{ComponentView, LossLine};
use dutchman_core::{note_message, note_subject, NoteLanguage};
use serde_json::Value;

use crate::i18n::{self, Locale};

fn language(locale: Locale) -> Option<NoteLanguage> {
    match locale {
        Locale::De => Some(NoteLanguage::De),
        Locale::Fr => Some(NoteLanguage::Fr),
        Locale::Es => Some(NoteLanguage::Es),
        Locale::PtBr => Some(NoteLanguage::PtBr),
        Locale::ZhCn => Some(NoteLanguage::ZhCn),
        _ => None,
    }
}

/// How many translations are kept before starting over.
const KEPT: usize = 4096;

thread_local! {
    static TRANSLATED: RefCell<HashMap<(&'static str, u8, String), String>> =
        const { RefCell::new(HashMap::new()) };
}

/// The translation of `source`, made by `make` the first time it is asked for.
fn once(
    kind: &'static str,
    language: NoteLanguage,
    source: &str,
    make: impl FnOnce() -> String,
) -> String {
    let key = (kind, language as u8, source.to_owned());
    if let Some(known) = TRANSLATED.with(|kept| kept.borrow().get(&key).cloned()) {
        return known;
    }
    // Not under the borrow: `make` may ask for another translation.
    let made = make();
    TRANSLATED.with(|kept| {
        let mut kept = kept.borrow_mut();
        if kept.len() >= KEPT {
            kept.clear();
        }
        kept.insert(key, made.clone());
    });
    made
}

/// A loss line with its message translated, or `None` to show it as before.
pub(crate) fn line(locale: Locale, loss: &LossLine) -> Option<String> {
    let language = language(locale)?;
    let source = loss.source.as_ref()?;
    let code = source.code.as_deref();
    // The empty string stands for "no translation", which no translation is.
    let key = format!(
        "{}\n{}\n{}",
        code.unwrap_or_default(),
        source.subject,
        source.message
    );
    let text = once("line", language, &key, || {
        let Some(message) = note_message(language, code, &source.message) else {
            return String::new();
        };
        // A cadmpeg note's subject is its code, which stays as written.
        let subject = if code == Some(source.subject.as_str()) {
            source.subject.clone()
        } else {
            note_subject(language, &source.subject)
        };
        format!("{subject}{}{message}", language.colon())
    });
    (!text.is_empty()).then_some(text)
}

/// One sentence of the converter's, translated when there is an entry for it.
pub(crate) fn sentence(locale: Locale, source: &str) -> String {
    let Some(language) = language(locale) else {
        return source.to_owned();
    };
    once("sentence", language, source, || {
        note_message(language, None, source).unwrap_or_else(|| source.to_owned())
    })
}

/// A text of several lines, each a sentence of its own.
pub(crate) fn lines(locale: Locale, source: &str) -> String {
    source
        .split('\n')
        .map(|line| sentence(locale, line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A component's heading, `pin.ipt: history flattened (…); 1 Dropped`.
pub(crate) fn heading(locale: Locale, component: &ComponentView) -> String {
    let Some(language) = language(locale) else {
        return component.heading.clone();
    };
    let chinese = language == NoteLanguage::ZhCn;
    let (comma, semicolon) = if chinese {
        ("\u{ff0c}", "\u{ff1b}")
    } else {
        (", ", "; ")
    };
    let mut parts = Vec::new();
    if let Some(reason) = &component.flattened {
        let (reason, _) = json::first_sentence(reason);
        parts.push(sentence(locale, &format!("history flattened ({reason})")));
    }
    let counts: Vec<String> = [
        (component.dropped, "Dropped"),
        (component.degraded, "Degraded"),
        (component.info, "Info"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, level)| format!("{count} {}", i18n::result_text(level)))
    .collect();
    if !counts.is_empty() {
        parts.push(counts.join(comma));
    }
    let name = component
        .file
        .clone()
        .unwrap_or_else(|| sentence(locale, "The design"));
    format!("{name}{}{}", language.colon(), parts.join(semicolon))
}

/// The assembly line, `18 of 20 components placed, no joints. 2 parts couldn't be placed …`.
pub(crate) fn assembly(locale: Locale, report: Option<&Value>, summary: &str) -> String {
    let Some(language) = language(locale) else {
        return summary.to_owned();
    };
    let unplaced = report.and_then(json::unplaced_message);
    let split = unplaced.as_deref().and_then(|unplaced| {
        let base = summary.strip_suffix(unplaced)?.strip_suffix(". ")?;
        Some((base, unplaced))
    });
    match split {
        Some((base, unplaced)) => {
            let stop = if language == NoteLanguage::ZhCn {
                "\u{3002}"
            } else {
                ". "
            };
            format!(
                "{}{stop}{}",
                sentence(locale, base),
                sentence(locale, unplaced)
            )
        }
        None => sentence(locale, summary),
    }
}

/// The outcome text with the notes the presenter put into it translated: what is missing, the
/// source file's own errors, and why a history or a feature was not kept.
pub(crate) fn within(locale: Locale, report: Option<&Value>, text: &str) -> String {
    let (Some(language), Some(report)) = (language(locale), report) else {
        return text.to_owned();
    };
    once("outcome", language, text, || {
        translated_within(locale, language, report, text)
    })
}

fn translated_within(locale: Locale, language: NoteLanguage, report: &Value, text: &str) -> String {
    let mut notes: Vec<String> = [
        json::missing_links_message(report),
        json::unplaced_message(report),
        report
            .pointer("/source_errors/message")
            .and_then(Value::as_str)
            .map(str::to_owned),
    ]
    .into_iter()
    .flatten()
    .collect();
    let rows = |pointer| {
        report
            .pointer(pointer)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    notes.extend(
        rows("/losses")
            .filter_map(|loss| loss.get("message")?.as_str()?.strip_prefix("flattened: "))
            .map(str::to_owned),
    );
    notes.extend(
        rows("/history/features")
            .filter_map(|feature| feature.get("reason")?.as_str())
            .map(str::to_owned),
    );
    // A longer note first, so that one holding a shorter one is replaced whole.
    notes.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    notes.dedup();
    let mut out = text.to_owned();
    if let Some((english, translated)) = missing_geometry(locale, language, report) {
        out = out.replace(&english, &translated);
    }
    for note in notes.iter().filter(|note| !note.is_empty()) {
        if let Some(translated) = note_message(language, None, note) {
            out = out.replace(note.as_str(), &translated);
        }
    }
    out
}

/// The missing geometry message and its translation. The report joins a sentence for each
/// part, and then what else is left out, with spaces; each is translated on its own, so
/// nothing of one part's sentence can move to another's.
fn missing_geometry(
    locale: Locale,
    language: NoteLanguage,
    report: &Value,
) -> Option<(String, String)> {
    /// The parts the message names; the rest are only counted.
    const NAMED: usize = 3;
    let message = json::missing_geometry_message(report)?;
    let mut rest = message.as_str();
    let mut said = Vec::new();
    for part in report
        .pointer("/missing_geometry/parts")?
        .as_array()?
        .iter()
        .take(NAMED)
    {
        let part = part.get("message")?.as_str()?;
        rest = rest.strip_prefix(part)?.trim_start();
        said.push(sentence(locale, part));
    }
    // What follows the parts names nothing, so a full stop ends each sentence.
    said.extend(
        rest.split_inclusive(". ")
            .map(|more| sentence(locale, more.trim_end())),
    );
    let gap = if language == NoteLanguage::ZhCn {
        ""
    } else {
        " "
    };
    Some((message, said.join(gap)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dutchman::present::FileView;
    use serde_json::json;

    fn report() -> Value {
        json!({"ok": true, "input": {"path": "a.f3d"}, "losses": [
            {"level": "Degraded", "subject": "sketch \"Sketch1\"",
             "message": "sketch left out: loft is not mapped yet"},
            {"level": "Degraded", "code": "step/geometry.carrier-not-written",
             "subject": "step/geometry.carrier-not-written",
             "message": "2 geometry carriers were not written: 'a', 'b'"},
            {"level": "Info", "subject": "history", "message": "flattened: loft is not mapped yet"}
        ]})
    }

    #[test]
    fn each_part_of_the_missing_geometry_keeps_its_own_count() {
        let parts = [
            "2 of 8 faces are missing from \"Lid\".",
            "1 of 4 faces is missing from \"Base\".",
        ];
        let report = json!({"missing_geometry": {
            "message": format!("{} {} 1 more part is incomplete.", parts[0], parts[1]),
            "parts": [{"message": parts[0]}, {"message": parts[1]}]
        }});
        let text = format!(
            "Geometry without history. {} {} 1 more part is incomplete.",
            parts[0], parts[1]
        );
        assert_eq!(
            within(Locale::De, Some(&report), &text),
            "Geometry without history. 2 von 8 Flächen fehlen in \"Lid\". 1 von 4 Flächen \
             fehlt in \"Base\". 1 weiteres Teil ist unvollständig."
        );
    }

    #[test]
    fn card_notes_follow_the_language_and_english_is_unchanged() {
        let report = report();
        let view = FileView::from_report(&report);
        let loss = view
            .components
            .iter()
            .flat_map(|component| &component.lines)
            .find(|line| line.text.starts_with("sketch "));
        assert_eq!(
            loss.and_then(|loss| line(Locale::De, loss)).as_deref(),
            Some("Skizze „Sketch1“: Skizze ausgelassen: loft wird noch nicht übertragen")
        );
        assert_eq!(loss.and_then(|loss| line(Locale::En, loss)), None);
        let cadmpeg = view
            .developer_details
            .iter()
            .find_map(|loss| line(Locale::De, loss));
        assert_eq!(
            cadmpeg.as_deref(),
            Some(
                "step/geometry.carrier-not-written: 2 Geometrieträger wurden nicht \
                 geschrieben: 'a', 'b'"
            )
        );
        for component in &view.components {
            assert_eq!(heading(Locale::En, component), component.heading);
            assert!(heading(Locale::De, component).starts_with("Die Konstruktion: "));
        }
        let outcome = "Geometry without history: loft is not mapped yet.";
        assert_eq!(within(Locale::En, Some(&report), outcome), outcome);
        assert_eq!(
            within(Locale::De, Some(&report), outcome),
            "Geometry without history: loft wird noch nicht übertragen."
        );
    }
}
