//! The result card's notes and losses in the app's language. Each function takes the English
//! the shared presenter built; what has no translation is shown as it is, and English is
//! unchanged. The sentences are in `dutchman-core/notes`.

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

/// A loss line with its message translated, or `None` to show it as before.
pub(crate) fn line(locale: Locale, loss: &LossLine) -> Option<String> {
    let language = language(locale)?;
    let source = loss.source.as_ref()?;
    let message = note_message(language, source.code.as_deref(), &source.message)?;
    // A cadmpeg note's subject is its code, which stays as written.
    let subject = if source.code.as_deref() == Some(source.subject.as_str()) {
        source.subject.clone()
    } else {
        note_subject(language, &source.subject)
    };
    Some(format!("{subject}{}{message}", language.colon()))
}

/// One sentence of the converter's, translated when there is an entry for it.
pub(crate) fn sentence(locale: Locale, source: &str) -> String {
    language(locale)
        .and_then(|language| note_message(language, None, source))
        .unwrap_or_else(|| source.to_owned())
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
    let mut notes: Vec<String> = [
        json::missing_links_message(report),
        json::unplaced_message(report),
        json::missing_geometry_message(report),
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
    notes.sort_by_key(|note| std::cmp::Reverse(note.len()));
    notes.dedup();
    let mut out = text.to_owned();
    for note in notes.iter().filter(|note| !note.is_empty()) {
        if let Some(translated) = note_message(language, None, note) {
            out = out.replace(note.as_str(), &translated);
        }
    }
    out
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
