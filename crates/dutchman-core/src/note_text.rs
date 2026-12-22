//! The converter's notes in the languages the front ends offer.
//!
//! A note is written in English, with its names and numbers inside the sentence, and reports
//! keep it that way. A front end showing another language looks the sentence up here: each
//! entry of `notes/en.json` is one English template with `{name}` placeholders, and
//! `notes/<tag>.json` holds its translation. A note is translated only when a whole template
//! matches it, so a reworded or new note stays in English until its entry follows.
//! `scripts/check-note-text.py` checks every entry against the code that writes the note.

use std::sync::OnceLock;

use serde_json::Value;

/// A language the notes are translated into. English needs no lookup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteLanguage {
    De,
    Fr,
    Es,
    PtBr,
    ZhCn,
}

impl NoteLanguage {
    /// Every language with a catalog.
    pub const ALL: [NoteLanguage; 5] = [Self::De, Self::Fr, Self::Es, Self::PtBr, Self::ZhCn];

    /// The colon between a note's subject and its message.
    pub fn colon(self) -> &'static str {
        match self {
            Self::Fr => "\u{a0}: ",
            Self::ZhCn => "\u{ff1a}",
            _ => ": ",
        }
    }

    fn entries(self) -> &'static [Entry] {
        static DE: OnceLock<Vec<Entry>> = OnceLock::new();
        static FR: OnceLock<Vec<Entry>> = OnceLock::new();
        static ES: OnceLock<Vec<Entry>> = OnceLock::new();
        static PT_BR: OnceLock<Vec<Entry>> = OnceLock::new();
        static ZH_CN: OnceLock<Vec<Entry>> = OnceLock::new();
        let (cell, catalog) = match self {
            Self::De => (&DE, include_str!("../notes/de.json")),
            Self::Fr => (&FR, include_str!("../notes/fr.json")),
            Self::Es => (&ES, include_str!("../notes/es.json")),
            Self::PtBr => (&PT_BR, include_str!("../notes/pt-BR.json")),
            Self::ZhCn => (&ZH_CN, include_str!("../notes/zh-CN.json")),
        };
        cell.get_or_init(|| load(catalog))
    }
}

struct Entry {
    /// The loss code the note carries, when it has one.
    code: Option<String>,
    /// One clause of a sentence whose clauses are joined with "; ".
    clause: bool,
    english: String,
    text: String,
}

const ENGLISH: &str = include_str!("../notes/en.json");

/// How deep a reason inside a reason is followed.
const DEPTH: usize = 8;

/// The entries of one language whose translation was made from today's English, the most
/// specific first.
fn load(catalog: &str) -> Vec<Entry> {
    let (Ok(Value::Object(english)), Ok(translated)) = (
        serde_json::from_str::<Value>(ENGLISH),
        serde_json::from_str::<Value>(catalog),
    ) else {
        return Vec::new();
    };
    let mut entries: Vec<Entry> = english
        .iter()
        .filter_map(|(id, item)| {
            let source = item.get("text")?.as_str()?;
            let translation = translated.get(id)?;
            if translation.get("source")?.as_str()? != source {
                return None;
            }
            Some(Entry {
                code: item.get("code").and_then(Value::as_str).map(str::to_owned),
                clause: item.get("clause").and_then(Value::as_bool) == Some(true),
                english: source.to_owned(),
                text: translation.get("text")?.as_str()?.to_owned(),
            })
        })
        .collect();
    entries.sort_by_key(|entry| std::cmp::Reverse(literal_length(&entry.english)));
    entries
}

/// The length of a template without its placeholders.
fn literal_length(template: &str) -> usize {
    template
        .split('{')
        .map(|piece| piece.split_once('}').map_or(piece, |(_, rest)| rest).len())
        .sum()
}

/// A note's message in `language`, or `None` when no entry matches all of it. `code` is the
/// note's loss code; pass `None` when it has none or the caller does not know it. Reasons
/// inside the message are translated too when they have an entry, and stay in English when
/// not.
pub fn note_message(language: NoteLanguage, code: Option<&str>, message: &str) -> Option<String> {
    translate(language, code, message, 0)
}

/// A note's subject in `language`: the converter's own words ("history") and the words around
/// a name (`feature "Fillet1"`) are translated, and every name is kept.
pub fn note_subject(language: NoteLanguage, subject: &str) -> String {
    if let Some(translated) = translate(language, None, subject, 0) {
        return translated;
    }
    if let Some((part, last)) = subject.rsplit_once(": ") {
        if let Some(translated) = translate(language, None, last, 0) {
            return format!("{part}{}{translated}", language.colon());
        }
    }
    subject.to_owned()
}

fn translate(
    language: NoteLanguage,
    code: Option<&str>,
    message: &str,
    depth: usize,
) -> Option<String> {
    if depth > DEPTH {
        return None;
    }
    let found = language
        .entries()
        .iter()
        .filter(|entry| {
            !entry.clause
                && (code.is_none() || entry.code.is_none() || entry.code.as_deref() == code)
        })
        .find_map(|entry| {
            captures(&entry.english, message).map(|values| (entry.text.as_str(), values))
        });
    match found {
        Some((text, values)) => Some(fill(language, text, &values, depth)),
        None => clauses(language, message, depth),
    }
}

/// "a; b." with every clause translated, or `None` when any clause has no entry.
fn clauses(language: NoteLanguage, message: &str, depth: usize) -> Option<String> {
    let mut said = Vec::new();
    for part in message.strip_suffix('.')?.split("; ") {
        let (text, values) = language
            .entries()
            .iter()
            .filter(|entry| entry.clause)
            .find_map(|entry| {
                captures(&entry.english, part).map(|values| (entry.text.as_str(), values))
            })?;
        said.push(fill(language, text, &values, depth));
    }
    let (join, stop) = match language {
        NoteLanguage::ZhCn => ("\u{ff1b}", "\u{3002}"),
        _ => ("; ", "."),
    };
    Some(format!("{}{stop}", said.join(join)))
}

/// What each placeholder of `template` stands for in `message`, when the whole message is an
/// instance of the template.
fn captures<'t, 'm>(template: &'t str, message: &'m str) -> Option<Vec<(&'t str, &'m str)>> {
    let Some((prefix, mut pattern)) = template.split_once('{') else {
        return (template == message).then(Vec::new);
    };
    let mut rest = message.strip_prefix(prefix)?;
    let mut values = Vec::new();
    loop {
        let (name, after) = pattern.split_once('}')?;
        let Some((literal, tail)) = after.split_once('{') else {
            values.push((name, rest.strip_suffix(after)?));
            break;
        };
        if literal.is_empty() {
            return None;
        }
        let (value, remaining) = rest.split_once(literal)?;
        values.push((name, value));
        rest = remaining;
        pattern = tail;
    }
    values
        .iter()
        .all(|(name, value)| fits(name, value))
        .then_some(values)
}

/// Whether `value` is the kind of thing the placeholder `name` stands for.
fn fits(name: &str, value: &str) -> bool {
    match name {
        "count" | "missing" | "total" | "rebuilt" | "placed" | "empty" => {
            !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
        }
        "kind" | "version" => !value.is_empty() && !value.contains(char::is_whitespace),
        _ => !value.is_empty(),
    }
}

/// Fills `text` with the values, each once: a name holding braces is shown as it is.
fn fill(language: NoteLanguage, text: &str, values: &[(&str, &str)], depth: usize) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let found = after.split_once('}').and_then(|(name, tail)| {
            let (_, value) = values.iter().find(|(key, _)| *key == name)?;
            Some((name, *value, tail))
        });
        let Some((name, value, tail)) = found else {
            out.push('{');
            rest = after;
            continue;
        };
        // Reasons are sentences of their own; "the part" is what an unnamed part is called.
        let translated = match name {
            "reason" | "why" | "names" | "components" => {
                translate(language, None, value, depth + 1)
            }
            "name" if value == "the part" => translate(language, None, value, depth + 1),
            _ => None,
        };
        let value = translated.as_deref().unwrap_or(value);
        // Chinese puts no space between two Chinese characters.
        let chinese = language == NoteLanguage::ZhCn;
        if chinese && value.chars().next().is_some_and(is_chinese) && out.ends_with(' ') {
            out.pop();
        }
        out.push_str(value);
        rest = if chinese && value.chars().next_back().is_some_and(is_chinese) {
            tail.strip_prefix(' ').unwrap_or(tail)
        } else {
            tail
        };
    }
    out.push_str(rest);
    out
}

fn is_chinese(character: char) -> bool {
    matches!(character, '\u{3000}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}')
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    fn names(template: &str) -> Vec<&str> {
        let mut names: Vec<&str> = template
            .split('{')
            .skip(1)
            .filter_map(|piece| piece.split_once('}').map(|(name, _)| name))
            .collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn every_translation_keeps_the_placeholders_of_its_english() {
        for language in NoteLanguage::ALL {
            assert!(!language.entries().is_empty(), "{language:?}");
            for entry in language.entries() {
                assert_eq!(
                    names(&entry.english),
                    names(&entry.text),
                    "{language:?}: {}",
                    entry.english
                );
            }
        }
    }

    #[test]
    fn reasons_are_translated_inside_the_note_and_names_are_kept() {
        let note = "flattened: feature \"history\": its inferred profile region could not be \
                    confirmed by the source body check";
        assert_eq!(
            note_message(NoteLanguage::De, None, note).unwrap(),
            "ohne Verlauf übernommen: Feature „history“: sein abgeleiteter Profilbereich konnte \
             nicht durch die Prüfung mit dem Quellkörper bestätigt werden"
        );
        assert_eq!(
            note_message(NoteLanguage::De, None, "flattened: a reason nobody listed").unwrap(),
            "ohne Verlauf übernommen: a reason nobody listed"
        );
        assert_eq!(note_message(NoteLanguage::De, None, "Something new."), None);
        assert_eq!(
            note_subject(NoteLanguage::Fr, "pin.ipt: history"),
            "pin.ipt\u{a0}: historique"
        );
        assert_eq!(note_subject(NoteLanguage::Fr, "body 3"), "body 3");
    }

    #[test]
    fn a_generic_template_does_not_take_a_sentence_apart() {
        assert_eq!(
            note_message(
                NoteLanguage::De,
                None,
                "a thing nobody listed is not mapped yet"
            ),
            None
        );
        assert_eq!(
            note_message(NoteLanguage::De, None, "loft is not mapped yet").unwrap(),
            "loft wird noch nicht übertragen"
        );
        // A coded entry does not answer for another code.
        let carriers = "2 geometry carriers were not written: 'a', 'b'";
        assert!(note_message(
            NoteLanguage::Es,
            Some("step/geometry.carrier-not-written"),
            carriers
        )
        .is_some());
        assert_eq!(
            note_message(NoteLanguage::Es, Some("step/other"), carriers),
            None
        );
    }

    #[test]
    fn missing_geometry_is_translated_from_what_the_core_writes() {
        let part = crate::MissingGeometry {
            name: String::new(),
            faces: 8,
            faces_missing: 2,
            edges_unread: 1,
            unchecked: true,
            ..Default::default()
        };
        assert_eq!(
            note_message(NoteLanguage::De, None, &part.message()).unwrap(),
            "2 von 8 Flächen fehlen in (unbenanntes Teil); 1 Kante ist unvollständig: Wir können ihre Kurve \
             noch nicht lesen; SolidCraft hat das Ergebnis nicht geprüft."
        );
        // One clause without an entry leaves the whole sentence in English.
        let unknown = "a body is missing from \"A\"; something new.";
        assert_eq!(note_message(NoteLanguage::De, None, unknown), None);
    }

    #[test]
    fn chinese_takes_no_space_beside_chinese_values() {
        let note = note_message(
            NoteLanguage::ZhCn,
            None,
            "not written: loft is not mapped yet",
        )
        .unwrap();
        assert_eq!(note, "未写出：暂未支持映射 loft");
    }
}
